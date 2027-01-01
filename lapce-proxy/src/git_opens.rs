//! How libgit2 opens the files of a repository.

/// Without it git cannot rename what libgit2 has open on Windows, and `git gc` fails.
#[cfg(windows)]
pub(crate) fn share_with_git() {
    use std::{
        ffi::{c_int, c_ulong},
        sync::Once,
    };

    use libgit2_sys::{GIT_OPT_SET_WINDOWS_SHAREMODE, git_libgit2_opts};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };

    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let mode: c_ulong = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
        // SAFETY: the option takes one unsigned long. libgit2 reads it with no lock as it opens
        // a file, and the first dispatcher comes here before any repository is opened.
        let set = unsafe {
            git_libgit2_opts(GIT_OPT_SET_WINDOWS_SHAREMODE as c_int, mode)
        };
        if set < 0 {
            tracing::error!("libgit2 does not take the share mode: {set}");
        }
    });
}

#[cfg(test)]
mod tests {
    use std::{ffi::OsStr, fs, path::PathBuf};

    use git2::{Oid, Repository};
    use lapce_rpc::{core::CoreRpcHandler, proxy::ProxyRpcHandler};

    use crate::{dispatch::Dispatcher, piece_of_work::tests::Repo};

    /// `git gc` writes a pack under a name of its own and then gives it its last one. libgit2
    /// takes it for a pack before that.
    #[test]
    fn git_renames_a_pack_that_is_being_read() {
        let _dispatcher =
            Dispatcher::new(CoreRpcHandler::new(), ProxyRpcHandler::new());
        let mut repo = Repo::new();
        let head = Oid::from_str(repo.git("rev-parse HEAD").trim()).unwrap();
        repo.git("repack -a -d -q");
        let folder = repo.root.join(".git/objects/pack");
        let files: Vec<PathBuf> = fs::read_dir(&folder)
            .unwrap()
            .map(|file| file.unwrap().path())
            .filter(|file| {
                let kind = file.extension().and_then(OsStr::to_str);
                matches!(kind, Some("pack" | "idx"))
            })
            .collect();
        assert_eq!(files.len(), 2, "{files:?}");
        let early = |file: &PathBuf| {
            let name = file.file_name().unwrap().to_str().unwrap();
            folder.join(format!(".tmp-77-{name}"))
        };
        for file in &files {
            fs::rename(file, early(file)).unwrap();
        }

        let opened = Repository::open(&repo.root).unwrap();
        opened.odb().unwrap().read(head).unwrap();
        for file in &files {
            fs::rename(early(file), file)
                .unwrap_or_else(|err| panic!("{}: {err}", file.display()));
        }
        let anew = Repository::open(&repo.root).unwrap();
        for repo in [&opened, &anew] {
            repo.odb().unwrap().read(head).unwrap();
        }
    }
}
