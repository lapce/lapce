//! The other worktrees of the window's repository that open files are in, and the work each is at.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use git2::{Repository, RepositoryOpenFlags};
use lapce_rpc::{
    core::{CoreNotification, CoreRpcHandler},
    source_control::{PieceOfWork, ReviewBase},
};
use parking_lot::Mutex;

use crate::{piece_of_work::piece_of_work, review::seconds_since_1970};

/// Another worktree of a repository.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct OtherWorktree {
    /// By the path of the file it was asked for.
    pub(crate) root: PathBuf,
    /// What git keeps for it alone, as its HEAD.
    pub(crate) git_folder: PathBuf,
}

/// The one that `path` is in, if that is not the one of `workspace`.
pub(crate) fn other_worktree(
    workspace: &Path,
    path: &Path,
) -> Option<OtherWorktree> {
    let root = root_of(path.parent()?)?;
    let own = root_of(workspace)?;
    if root == own {
        return None;
    }
    let git_folders = |root: &Path| {
        let flags = RepositoryOpenFlags::NO_SEARCH;
        let repo = Repository::open_ext(root, flags, &[] as &[&Path]).ok()?;
        let real = |path: &Path| path.canonicalize().ok();
        Some((real(repo.path())?, real(repo.commondir())?))
    };
    let (own, own_common) = git_folders(own)?;
    let (git_folder, common) = git_folders(root)?;
    // git gives an editor its own files too, as the message of a commit.
    let is_gits = || {
        path.canonicalize()
            .is_ok_and(|path| path.starts_with(&common))
    };
    (common == own_common && git_folder != own && !is_gits()).then(|| {
        OtherWorktree {
            root: root.to_path_buf(),
            git_folder,
        }
    })
}

/// The nearest folder with a `.git`, which a worktree has as a file.
fn root_of(folder: &Path) -> Option<&Path> {
    folder.ancestors().find(|above| above.join(".git").exists())
}

/// What the app was told of the work in each, by its folder.
#[derive(Default)]
pub(crate) struct OtherWorks {
    told: Mutex<BTreeMap<PathBuf, Option<PieceOfWork>>>,
}

impl OtherWorks {
    /// Tells of the work in `root` from now on. Whether it is a new one.
    pub(crate) fn add(&self, root: &Path, core_rpc: &CoreRpcHandler) -> bool {
        let mut told = self.told.lock();
        if told.contains_key(root) {
            return false;
        }
        let work = look_at(root).unwrap_or_default();
        tell(root, &work, core_rpc);
        told.insert(root.to_path_buf(), work);
        true
    }

    /// Tells of those that are at other work than they were.
    pub(crate) fn look(&self, core_rpc: &CoreRpcHandler) {
        for (root, told) in self.told.lock().iter_mut() {
            // What was told holds if the work cannot be read now.
            if let Some(work) = look_at(root)
                && work != *told
            {
                tell(root, &work, core_rpc);
                *told = work;
            }
        }
    }
}

fn look_at(root: &Path) -> Option<Option<PieceOfWork>> {
    // One that is gone can be in the folder of another.
    if !root.join(".git").exists() {
        return None;
    }
    piece_of_work(root, &ReviewBase::Automatic)
        .inspect_err(|err| tracing::error!("{err:?}"))
        .ok()
}

fn tell(root: &Path, work: &Option<PieceOfWork>, core_rpc: &CoreRpcHandler) {
    core_rpc.notification(CoreNotification::OtherWork {
        root: root.to_path_buf(),
        work: work.clone(),
        now: seconds_since_1970(),
    });
}

#[cfg(test)]
mod tests {
    use std::{fs, path::Path, time::Duration};

    use lapce_rpc::{
        buffer::BufferId,
        core::{CoreNotification, CoreRpc, CoreRpcHandler},
        proxy::{ProxyRequest, ProxyRpcHandler},
        source_control::WorkName,
    };

    use super::other_worktree;
    use crate::{
        dispatch::{Dispatcher, git_without_upkeep, leave_out_settings_of_the_user},
        piece_of_work::tests::{assert_is_as_before, contents},
    };

    #[track_caller]
    fn git(folder: &Path, args: &str) {
        let mut git = git_without_upkeep();
        git.args(["-c", "user.name=Fixture"])
            .args(["-c", "user.email=fixture@example.invalid"])
            .args(["-c", "protocol.file.allow=always"])
            .args(args.split(' '))
            .current_dir(folder);
        let output = git.output().unwrap();
        assert!(output.status.success(), "git {args}: {output:?}");
    }

    /// A folder with the clone "repo", its worktree "low" beside it and "in/high" within it.
    fn repo() -> tempfile::TempDir {
        leave_out_settings_of_the_user();
        let folder = tempfile::tempdir().unwrap();
        let repo = folder.path().join("repo");
        fs::create_dir_all(repo.join("src")).unwrap();
        fs::write(repo.join("src/a.txt"), "alpha\n").unwrap();
        git(&repo, "init -q -b main");
        git(&repo, "add src");
        git(&repo, "commit -q -m first");
        git(&repo, "worktree add -q ../low -b low");
        git(&repo, "worktree add -q in/high -b high");
        folder
    }

    #[test]
    fn a_file_is_of_the_nearest_worktree() {
        let folder = repo();
        let folder = folder.path();
        let root = |workspace: &str, path: &str| {
            let of = other_worktree(&folder.join(workspace), &folder.join(path));
            of.map(|of| {
                let root = of.root.strip_prefix(folder).unwrap();
                root.to_str().unwrap().replace('\\', "/")
            })
        };
        let of_low = Some("low".to_string());
        let of_high = Some("repo/in/high".to_string());
        for workspace in ["repo", "repo/src"] {
            assert_eq!(root(workspace, "repo/src/a.txt"), None);
            assert_eq!(root(workspace, "repo/not/there.txt"), None);
            assert_eq!(root(workspace, "low/src/a.txt"), of_low);
            assert_eq!(root(workspace, "low/not/there.txt"), of_low);
            assert_eq!(root(workspace, "repo/in/high/src/a.txt"), of_high);
        }
        assert_eq!(root("low", "low/src/a.txt"), None);
        let of_main = Some("repo".to_string());
        assert_eq!(root("low", "repo/src/a.txt"), of_main);
        assert_eq!(root("low", "repo/in/high/src/a.txt"), of_high);
        // The message of a commit in low, which git has an editor open.
        let message = "repo/.git/worktrees/low/COMMIT_EDITMSG";
        fs::write(folder.join(message), "").unwrap();
        assert_eq!(root("low", message), None);

        // Neither another repository nor a submodule nor no repository at all is one.
        let other = folder.join("other");
        fs::create_dir(&other).unwrap();
        fs::write(other.join("b.txt"), "beta\n").unwrap();
        assert_eq!(root("repo", "other/b.txt"), None);
        assert_eq!(root("other", "repo/src/a.txt"), None);
        git(&other, "init -q -b main");
        git(&other, "add b.txt");
        git(&other, "commit -q -m first");
        assert_eq!(root("repo", "other/b.txt"), None);
        git(&folder.join("repo"), "submodule add -q ../other sub");
        assert_eq!(root("repo", "repo/sub/b.txt"), None);
    }

    #[test]
    fn the_app_is_told_the_work_of_an_open_file_as_it_changes() {
        let folder = repo();
        let (repo, low) = (folder.path().join("repo"), folder.path().join("low"));
        let before = contents(folder.path());
        let (core, proxy) = (CoreRpcHandler::new(), ProxyRpcHandler::new());
        let mut dispatcher = Dispatcher::new(core.clone(), proxy.clone());
        let rpc = proxy.clone();
        std::thread::spawn(move || rpc.mainloop(&mut dispatcher));
        let none = Default::default();
        proxy.initialize(Some(repo.clone()), vec![], vec![], none, 0, 0);
        let open = |path: &str| {
            let (sender, answers) = std::sync::mpsc::channel();
            let request = ProxyRequest::NewBuffer {
                buffer_id: BufferId::next(),
                path: folder.path().join(path),
            };
            proxy.request_async(request, move |answer| {
                sender.send(answer.is_ok()).unwrap();
            });
            assert!(answers.recv_timeout(Duration::from_secs(20)).unwrap());
        };
        let told_within = |seconds| {
            let end = std::time::Instant::now() + Duration::from_secs(seconds);
            while let Ok(rpc) = core.rx().recv_deadline(end) {
                let CoreRpc::Notification(rpc) = rpc else {
                    continue;
                };
                if let CoreNotification::OtherWork { root, work, .. } = *rpc {
                    let work = work.unwrap();
                    assert_eq!(work.root, root);
                    let WorkName::Branch(name) = work.name else {
                        panic!("{work:?}");
                    };
                    return Some((root, name));
                }
            }
            None
        };
        let branch = |root: &Path, name: &str| {
            Some((root.to_path_buf(), format!("refs/heads/{name}")))
        };
        open("low/src/a.txt");
        assert_eq!(told_within(0), branch(&low, "low"), "before the answer");
        open("repo/src/a.txt");
        fs::remove_file(folder.path().join("low/src/a.txt")).unwrap();
        open("low/src/a.txt");
        fs::write(folder.path().join("low/src/a.txt"), "alpha\n").unwrap();
        assert_eq!(told_within(2), None, "once, and not of the window's own");
        assert_is_as_before(&before, folder.path());

        git(&low, "switch -q -c lower");
        assert_eq!(told_within(20), branch(&low, "lower"));
        open("repo/in/high/src/a.txt");
        let high = repo.join("in/high");
        assert_eq!(told_within(0), branch(&high, "high"));
        proxy.shutdown();
    }
}
