//! How much room worktrees take on the disk, added up on a thread of its own.

use std::{
    collections::{HashMap, HashSet},
    fs::Metadata,
    path::{Path, PathBuf},
    thread,
    time::SystemTime,
};

use crossbeam_channel::{Receiver, Sender, unbounded};
use lapce_rpc::core::{CoreNotification, CoreRpcHandler};
use parking_lot::Mutex;
use walkdir::WalkDir;

/// How many files are counted between two looks at what is wanted.
const AT_ONCE: usize = 1_000;

/// Adds up one worktree after the other while the app asks for them.
#[derive(Default)]
pub(crate) struct AddsUpWorktrees {
    thread: Mutex<Option<Sender<Vec<PathBuf>>>>,
}

impl AddsUpWorktrees {
    pub(crate) fn want(&self, folders: Vec<PathBuf>, core_rpc: &CoreRpcHandler) {
        let mut thread = self.thread.lock();
        if folders.is_empty() && thread.is_none() {
            return;
        }
        let sender = thread.get_or_insert_with(|| {
            let (sender, news) = unbounded();
            let core_rpc = core_rpc.clone();
            thread::spawn(move || {
                run(&news, &mut |folder, size| {
                    let folder = folder.to_path_buf();
                    let it = CoreNotification::WorktreeAddedUp { folder, size };
                    core_rpc.notification(it);
                })
            });
            sender
        });
        if let Err(err) = sender.send(folders) {
            tracing::error!("{err:?}");
        }
    }
}

fn run(news: &Receiver<Vec<PathBuf>>, tell: &mut dyn FnMut(&Path, u64)) {
    // With the time that the folder itself had before it was added up.
    let mut known: HashMap<PathBuf, (SystemTime, u64)> = HashMap::new();
    let mut wanted: Vec<PathBuf> = Vec::new();
    loop {
        let first = match wanted.is_empty() {
            true => match news.recv() {
                Ok(first) => Some(first),
                Err(_) => return,
            },
            false => None,
        };
        if let Some(last) = first.into_iter().chain(news.try_iter()).last() {
            wanted = last;
        }
        if wanted.is_empty() {
            continue;
        }
        let folder = wanted.remove(0);
        let written = std::fs::metadata(&folder).and_then(|of| of.modified());
        let Ok(written) = written else {
            continue;
        };
        if let Some((at, size)) = known.get(&folder)
            && *at == written
        {
            tell(&folder, *size);
            continue;
        }
        // What is asked for meanwhile does not begin it anew.
        let goes_on = &mut || match news.try_iter().last() {
            None => true,
            Some(last) => {
                wanted = last;
                let is_it = |of: &PathBuf| *of == folder;
                let is_wanted = wanted.iter().any(is_it);
                wanted.retain(|of| !is_it(of));
                is_wanted
            }
        };
        if let Some(size) = size_of(&folder, goes_on) {
            known.insert(folder.clone(), (written, size));
            tell(&folder, size);
        }
    }
}

/// None if it was stopped.
fn size_of(folder: &Path, goes_on: &mut dyn FnMut() -> bool) -> Option<u64> {
    let mut size = 0;
    let mut seen = HashSet::new();
    let all = WalkDir::new(folder).into_iter().flatten();
    for (n, entry) in all.enumerate() {
        if n % AT_ONCE == AT_ONCE - 1 && !goes_on() {
            return None;
        }
        if let Ok(of) = entry.metadata() {
            size += on_disk(&of, &mut seen);
        }
    }
    Some(size)
}

/// A file that has two names in the folder is there once.
#[cfg(unix)]
fn on_disk(of: &Metadata, seen: &mut HashSet<(u64, u64)>) -> u64 {
    use std::os::unix::fs::MetadataExt;

    let is_new = of.is_dir() || of.nlink() < 2 || seen.insert((of.dev(), of.ino()));
    if is_new { of.blocks() * 512 } else { 0 }
}

#[cfg(not(unix))]
fn on_disk(of: &Metadata, _: &mut HashSet<(u64, u64)>) -> u64 {
    of.len()
}
