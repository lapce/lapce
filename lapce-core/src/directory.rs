use std::{ffi::OsString, path::PathBuf, sync::OnceLock};

use directories::{BaseDirs, ProjectDirs};

use crate::meta::NAME;

/// The environment variable that names a profile folder when `--profile-dir` is not given.
pub const PROFILE_DIR_VAR: &str = "LAPCE_PROFILE_DIR";

static PROFILE_DIR: OnceLock<PathBuf> = OnceLock::new();

/// The profile folder: the one set by the command line, else the variable's when it is not empty.
fn profile_dir_from(
    set: Option<&PathBuf>,
    var: Option<OsString>,
) -> Option<PathBuf> {
    set.cloned()
        .or_else(|| var.filter(|v| !v.is_empty()).map(PathBuf::from))
}

fn profile_dir() -> Option<PathBuf> {
    profile_dir_from(PROFILE_DIR.get(), std::env::var_os(PROFILE_DIR_VAR))
}

fn created(dir: PathBuf) -> PathBuf {
    if !dir.exists() {
        if let Err(err) = std::fs::create_dir_all(&dir) {
            tracing::error!("{:?}", err);
        }
    }
    dir
}

pub struct Directory {}

impl Directory {
    /// Puts every Lapce directory under `dir`, config in `config` and everything else in `data`,
    /// for this process. Call it before any directory is read. Returns false if a profile folder
    /// was already set.
    pub fn set_profile_dir(dir: PathBuf) -> bool {
        let dir = std::path::absolute(&dir).unwrap_or(dir);
        PROFILE_DIR.set(dir).is_ok()
    }

    /// The profile folder in use, if any.
    pub fn profile_dir() -> Option<PathBuf> {
        profile_dir()
    }

    pub fn home_dir() -> Option<PathBuf> {
        BaseDirs::new().map(|d| PathBuf::from(d.home_dir()))
    }

    #[cfg(not(feature = "portable"))]
    fn project_dirs() -> Option<ProjectDirs> {
        ProjectDirs::from("dev", "lapce", NAME)
    }

    /// Return path adjacent to lapce executable when built as portable
    #[cfg(feature = "portable")]
    fn project_dirs() -> Option<ProjectDirs> {
        if let Ok(current_exe) = std::env::current_exe() {
            if let Some(parent) = current_exe.parent() {
                return ProjectDirs::from_path(parent.join("lapce-data"));
            }
            unreachable!("Couldn't obtain current process parent path");
        }
        unreachable!("Couldn't obtain current process path");
    }

    // Get path of local data directory
    // Local data directory differs from data directory
    // on some platforms and is not transferred across
    // machines
    pub fn data_local_directory() -> Option<PathBuf> {
        if let Some(profile) = profile_dir() {
            return Some(created(profile.join("data")));
        }
        Self::project_dirs().map(|dir| created(dir.data_local_dir().to_path_buf()))
    }

    /// Get the path to logs directory
    /// Each log file is for individual application startup
    pub fn logs_directory() -> Option<PathBuf> {
        if let Some(dir) = Self::data_local_directory() {
            let dir = dir.join("logs");
            if !dir.exists() {
                if let Err(err) = std::fs::create_dir(&dir) {
                    tracing::error!("{:?}", err);
                }
            }
            Some(dir)
        } else {
            None
        }
    }

    /// Get the path to cache directory
    pub fn cache_directory() -> Option<PathBuf> {
        if let Some(dir) = Self::data_local_directory() {
            let dir = dir.join("cache");
            if !dir.exists() {
                if let Err(err) = std::fs::create_dir(&dir) {
                    tracing::error!("{:?}", err);
                }
            }
            Some(dir)
        } else {
            None
        }
    }

    /// Directory to store proxy executables used on local
    /// host as well, as ones uploaded to remote host when
    /// connecting
    pub fn proxy_directory() -> Option<PathBuf> {
        if let Some(dir) = Self::data_local_directory() {
            let dir = dir.join("proxy");
            if !dir.exists() {
                if let Err(err) = std::fs::create_dir(&dir) {
                    tracing::error!("{:?}", err);
                }
            }
            Some(dir)
        } else {
            None
        }
    }
    /// Get the path to the themes folder
    /// Themes are stored within as individual toml files
    pub fn themes_directory() -> Option<PathBuf> {
        if let Some(dir) = Self::data_local_directory() {
            let dir = dir.join("themes");
            if !dir.exists() {
                if let Err(err) = std::fs::create_dir(&dir) {
                    tracing::error!("{:?}", err);
                }
            }
            Some(dir)
        } else {
            None
        }
    }
    // Get the path to plugins directory
    // Each plugin has own directory that contains
    // metadata file and plugin wasm
    pub fn plugins_directory() -> Option<PathBuf> {
        if let Some(dir) = Self::data_local_directory() {
            let dir = dir.join("plugins");
            if !dir.exists() {
                if let Err(err) = std::fs::create_dir(&dir) {
                    tracing::error!("{:?}", err);
                }
            }
            Some(dir)
        } else {
            None
        }
    }

    // Config directory contain only configuration files
    pub fn config_directory() -> Option<PathBuf> {
        if let Some(profile) = profile_dir() {
            return Some(created(profile.join("config")));
        }
        Self::project_dirs().map(|dir| created(dir.config_dir().to_path_buf()))
    }

    pub fn local_socket() -> Option<PathBuf> {
        Self::data_local_directory().map(|dir| dir.join("local.sock"))
    }

    pub fn updates_directory() -> Option<PathBuf> {
        if let Some(dir) = Self::data_local_directory() {
            let dir = dir.join("updates");
            if !dir.exists() {
                if let Err(err) = std::fs::create_dir(&dir) {
                    tracing::error!("{:?}", err);
                }
            }
            Some(dir)
        } else {
            None
        }
    }

    pub fn queries_directory() -> Option<PathBuf> {
        if let Some(dir) = Self::config_directory() {
            let dir = dir.join("queries");
            if !dir.exists() {
                if let Err(err) = std::fs::create_dir(&dir) {
                    tracing::error!("{:?}", err);
                }
            }

            Some(dir)
        } else {
            None
        }
    }

    pub fn grammars_directory() -> Option<PathBuf> {
        if let Some(dir) = Self::data_local_directory() {
            let dir = dir.join("grammars");
            if !dir.exists() {
                if let Err(err) = std::fs::create_dir(&dir) {
                    tracing::error!("{:?}", err);
                }
            }

            Some(dir)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        ffi::OsString,
        path::{Path, PathBuf},
    };

    use super::{Directory, PROFILE_DIR_VAR, profile_dir_from};
    use crate::process::Start as _;

    fn assert_every_directory_is_under(profile: &Path) {
        let config = Directory::config_directory().unwrap();
        let data = Directory::data_local_directory().unwrap();
        assert_ne!(config, data, "config and data share a folder");
        for (name, dir) in [
            ("config", Some(config)),
            ("data", Some(data)),
            ("logs", Directory::logs_directory()),
            ("cache", Directory::cache_directory()),
            ("proxy", Directory::proxy_directory()),
            ("themes", Directory::themes_directory()),
            ("plugins", Directory::plugins_directory()),
            ("updates", Directory::updates_directory()),
            ("queries", Directory::queries_directory()),
            ("grammars", Directory::grammars_directory()),
        ] {
            let dir = dir.unwrap();
            assert!(dir.starts_with(profile), "{name}: {dir:?}");
            assert!(dir.is_dir(), "{name}: {dir:?} was not made");
        }
        let socket = Directory::local_socket().unwrap();
        assert!(socket.starts_with(profile), "socket: {socket:?}");
    }

    /// The variable the flag test's child reads its profile folder from.
    const FLAG_TEST_DIR: &str = "LAPCE_TEST_PROFILE_FLAG";

    /// Runs the ignored test `name` in a child process with `var` set to a new profile folder.
    /// A profile folder set in this process would stay set for every later test in it.
    fn in_child(name: &str, var: &str) {
        let profile = tempfile::tempdir().unwrap();
        let profile = std::fs::canonicalize(profile.path()).unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--ignored", "--nocapture"])
            .env_remove(PROFILE_DIR_VAR)
            .env_remove(FLAG_TEST_DIR)
            .env(var, &profile)
            .start_for_output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    #[ignore = "run in a child process"]
    fn every_directory_is_under_the_profile_flag() {
        let Some(profile) = std::env::var_os(FLAG_TEST_DIR) else {
            return;
        };
        assert!(Directory::set_profile_dir(PathBuf::from(&profile)));
        assert_every_directory_is_under(Path::new(&profile));
    }

    #[test]
    #[ignore = "run in a child process"]
    fn every_directory_is_under_the_profile_variable() {
        let Some(profile) = std::env::var_os(PROFILE_DIR_VAR) else {
            return;
        };
        assert_every_directory_is_under(Path::new(&profile));
    }

    #[test]
    fn a_profile_folder_holds_every_lapce_directory() {
        in_child(
            "directory::tests::every_directory_is_under_the_profile_flag",
            FLAG_TEST_DIR,
        );
    }

    #[test]
    fn the_profile_variable_holds_every_lapce_directory() {
        in_child(
            "directory::tests::every_directory_is_under_the_profile_variable",
            PROFILE_DIR_VAR,
        );
    }

    #[test]
    fn the_flag_wins_over_the_variable_and_an_empty_variable_is_unset() {
        let flag = PathBuf::from("/flag");
        let var = || Some(OsString::from("/var"));
        assert_eq!(profile_dir_from(Some(&flag), var()), Some(flag.clone()));
        assert_eq!(profile_dir_from(None, var()), Some(PathBuf::from("/var")));
        assert_eq!(profile_dir_from(None, Some(OsString::new())), None);
        assert_eq!(profile_dir_from(None, None), None);
    }
}
