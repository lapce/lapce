//! The files of a piece of work as they are at one moment, for who keeps what is reviewed of it.

use std::collections::HashSet;

use anyhow::{Result, bail};
use git2::Oid;
use lapce_rpc::source_control::{ReviewFile, WorkFile, WorkFiles};

use super::{
    COUNTED_AT_MOST, Changed, Ids, Now, Reading, Seen, changed_files, changed_work,
    review_texts,
};
use crate::dispatch::WorkspaceRepository;

/// How often it is read anew while somebody writes.
const TRIES: usize = 3;

/// How many bytes of text one answer has. A file whose text does not fit any more goes without it.
const TEXTS_AT_MOST: u64 = 20_000_000;

/// Those that are others in `now` than in `commit`. None for more than are counted. `head` is the last
/// commit of the work.
pub(crate) fn work_files(
    files: &WorkspaceRepository,
    commit: Option<Oid>,
    head: Option<Oid>,
    now: Now,
) -> Result<Option<WorkFiles>> {
    let (mut seen, mut of_head, mut ids) =
        (Seen::default(), Seen::default(), Ids::default());
    for _ in 0..TRIES {
        let reading = Reading::begin();
        let Changed {
            files: changed,
            content,
        } = changed_work(files, commit, now, &mut seen, Some(&mut ids))?;
        if changed.len() > COUNTED_AT_MOST {
            return Ok(None);
        }
        let not_committed: HashSet<_> = match now {
            Now::Commit(_) => HashSet::new(),
            Now::Disk => changed_files(files, head, &mut of_head)?
                .into_iter()
                .map(|file| file.diff.path().clone())
                .collect(),
        };
        let mut all = Vec::new();
        let mut room = TEXTS_AT_MOST;
        let has_content = content.is_some();
        let is_read = changed.into_iter().all(|file| {
            // Nobody keeps the texts of what has no content.
            let is_committed =
                !has_content || !not_committed.contains(file.diff.path());
            let file = with_text(files, file, is_committed, &mut room);
            file.map(|file| all.push(file)).is_some()
        });
        if is_read {
            return Ok(Some(WorkFiles {
                content,
                read: reading.end(),
                root: files.root().to_path_buf(),
                commit: commit.map(|commit| commit.to_string()),
                head: head.map(|head| head.to_string()),
                files: all,
            }));
        }
    }
    bail!("Its files are being written")
}

/// `room` is what is left of [`TEXTS_AT_MOST`]. None if it was written since its id was found.
fn with_text(
    files: &WorkspaceRepository,
    file: ReviewFile,
    is_committed: bool,
    room: &mut u64,
) -> Option<WorkFile> {
    let id = file.texts.as_ref().and_then(|[_, new]| new.as_ref());
    let mut not_committed = None;
    let size = file.diff.path().symlink_metadata().map(|of| of.len());
    let has_room = size.map_or(true, |size| size <= *room);
    if let Some(id) = id.filter(|_| !is_committed && !file.is_repository && has_room)
    {
        let new = (file.diff.path().as_path(), file.left_out.is_some());
        let [_, text] = review_texts(files.root(), None, Some(new)).ok()?;
        let text = text.filter(|text| text.id == *id)?;
        // The size on disk says nothing of a file that is staged and left out there.
        not_committed = text.text.filter(|text| text.len() as u64 <= *room);
        *room -= not_committed.as_ref().map_or(0, |text| text.len() as u64);
    }
    Some(WorkFile {
        diff: file.diff,
        texts: file.texts,
        not_committed,
    })
}
