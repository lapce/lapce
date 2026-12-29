use std::{collections::HashMap, fmt::Display, path::PathBuf};

use lapce_rpc::source_control::ReviewBase;
use serde::{Deserialize, Serialize};

use crate::{
    debug::LapceBreakpoint, editor::unified::DiffView, main_split::SplitInfo,
    panel::data::PanelInfo, review::Reviewing,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct SshHost {
    pub user: Option<String>,
    pub host: String,
    pub port: Option<usize>,
}

impl SshHost {
    pub fn from_string(s: &str) -> Self {
        let mut whole_splits = s.split(':');
        let splits = whole_splits
            .next()
            .unwrap()
            .split('@')
            .collect::<Vec<&str>>();
        let mut splits = splits.iter().rev();
        let host = splits.next().unwrap().to_string();
        let user = splits.next().map(|s| s.to_string());
        let port = whole_splits.next().and_then(|s| s.parse::<usize>().ok());
        Self { user, host, port }
    }

    pub fn user_host(&self) -> String {
        if let Some(user) = self.user.as_ref() {
            format!("{user}@{}", self.host)
        } else {
            self.host.clone()
        }
    }
}

impl Display for SshHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(user) = self.user.as_ref() {
            write!(f, "{user}@")?;
        }
        write!(f, "{}", self.host)?;
        if let Some(port) = self.port {
            write!(f, ":{port}")?;
        }
        Ok(())
    }
}

#[cfg(windows)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct WslHost {
    pub host: String,
}

#[cfg(windows)]
impl Display for WslHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.host)?;
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LapceWorkspaceType {
    Local,
    RemoteSSH(SshHost),
    #[cfg(windows)]
    RemoteWSL(WslHost),
}

impl LapceWorkspaceType {
    pub fn is_local(&self) -> bool {
        matches!(self, LapceWorkspaceType::Local)
    }

    pub fn is_remote(&self) -> bool {
        use LapceWorkspaceType::*;

        #[cfg(not(windows))]
        return matches!(self, RemoteSSH(_));

        #[cfg(windows)]
        return matches!(self, RemoteSSH(_) | RemoteWSL(_));
    }
}

impl std::fmt::Display for LapceWorkspaceType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LapceWorkspaceType::Local => f.write_str("Local"),
            LapceWorkspaceType::RemoteSSH(remote) => {
                write!(f, "ssh://{remote}")
            }
            #[cfg(windows)]
            LapceWorkspaceType::RemoteWSL(remote) => {
                write!(f, "{remote} (WSL)")
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LapceWorkspace {
    pub kind: LapceWorkspaceType,
    pub path: Option<PathBuf>,
    pub last_open: u64,
}

impl LapceWorkspace {
    /// Whether both are the same folder of the same machine.
    pub fn is_at(&self, other: &LapceWorkspace) -> bool {
        let (Some(folder), Some(of_other)) = (&self.path, &other.path) else {
            return false;
        };
        let is_one_on_disk = || {
            let real = |path: &PathBuf| std::fs::canonicalize(path).ok();
            real(folder).is_some_and(|folder| Some(folder) == real(of_other))
        };
        self.kind == other.kind
            && (folder == of_other || self.kind.is_local() && is_one_on_disk())
    }

    pub fn display(&self) -> Option<String> {
        let path = self.path.as_ref()?;
        let path = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .to_string();
        let remote = match &self.kind {
            LapceWorkspaceType::Local => String::new(),
            LapceWorkspaceType::RemoteSSH(remote) => {
                format!(" [SSH: {}]", remote.host)
            }
            #[cfg(windows)]
            LapceWorkspaceType::RemoteWSL(remote) => {
                format!(" [WSL: {}]", remote.host)
            }
        };
        Some(format!("{path}{remote}"))
    }
}

impl Default for LapceWorkspace {
    fn default() -> Self {
        Self {
            kind: LapceWorkspaceType::Local,
            path: None,
            last_open: 0,
        }
    }
}

impl std::fmt::Display for LapceWorkspace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}:{}",
            self.kind,
            self.path.as_ref().and_then(|p| p.to_str()).unwrap_or("")
        )
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct WorkspaceInfo {
    pub split: SplitInfo,
    pub panel: PanelInfo,
    pub breakpoints: HashMap<PathBuf, Vec<LapceBreakpoint>>,
    #[serde(default = "automatic")]
    pub review_base: ReviewBase,
    /// The text of the field for a commit's message.
    #[serde(default)]
    pub commit_message: String,
    #[serde(default)]
    pub reviewing: Option<Reviewing>,
    #[serde(default)]
    pub diff_view: Option<DiffView>,
}

fn automatic() -> ReviewBase {
    ReviewBase::Automatic
}

#[cfg(test)]
mod tests {
    use super::{LapceWorkspace, LapceWorkspaceType, SshHost};

    #[test]
    fn a_folder_is_the_same_by_another_name_of_it_on_this_machine() {
        let folder = tempfile::tempdir().unwrap();
        let inner = folder.path().join("inner");
        std::fs::create_dir(&inner).unwrap();
        let of =
            |kind: &LapceWorkspaceType, path: &std::path::Path| LapceWorkspace {
                kind: kind.clone(),
                path: Some(path.to_path_buf()),
                last_open: 0,
            };
        let local = LapceWorkspaceType::Local;
        let host = LapceWorkspaceType::RemoteSSH(SshHost::from_string("me@host"));
        let by_dots = inner.join("..").join("inner");
        assert!(of(&local, &inner).is_at(&of(&local, &by_dots)));
        assert!(!of(&local, &inner).is_at(&of(&local, folder.path())));
        let gone = folder.path().join("gone");
        assert!(!of(&local, &gone).is_at(&of(&local, &folder.path().join("too"))));

        assert!(of(&host, &inner).is_at(&of(&host, &inner)));
        assert!(!of(&host, &inner).is_at(&of(&host, &by_dots)));
        assert!(!of(&host, &inner).is_at(&of(&local, &inner)));
        let none = LapceWorkspace::default();
        assert!(!none.is_at(&none));
    }
}
