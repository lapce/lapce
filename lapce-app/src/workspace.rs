use std::{
    collections::HashMap, fmt::Display, net::Ipv6Addr, path::PathBuf, str::FromStr,
};

use lapce_rpc::source_control::ReviewBase;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    debug::LapceBreakpoint, editor::unified::DiffView, main_split::SplitInfo,
    panel::data::PanelInfo, review::Reviewing,
};

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum SshHostError {
    #[error("SSH host cannot be empty.")]
    EmptyHost,
    #[error("SSH host cannot begin with a dash (`-`).")]
    HostStartsWithDash,
    #[error("SSH host contains invalid characters.")]
    InvalidHost,
    #[error("SSH user cannot be empty.")]
    EmptyUser,
    #[error("SSH user cannot begin with a dash (`-`).")]
    UserStartsWithDash,
    #[error("SSH user contains invalid characters.")]
    InvalidUser,
    #[error("SSH port must be a number between 1 and 65535.")]
    InvalidPort,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct SshHost {
    pub user: Option<String>,
    pub host: String,
    pub port: Option<usize>,
}

impl SshHost {
    pub fn parse(s: &str) -> Result<Self, SshHostError> {
        let (user, host_port) = match s.rsplit_once('@') {
            Some((user, host_port)) => {
                validate_ssh_user(user)?;
                (Some(user.to_string()), host_port)
            }
            None => (None, s),
        };

        let (host, port) = if let Some(rest) = host_port.strip_prefix('[') {
            let Some((inner, after)) = rest.split_once(']') else {
                return Err(SshHostError::InvalidHost);
            };
            if inner.is_empty() {
                return Err(SshHostError::EmptyHost);
            }
            if inner.starts_with('-') {
                return Err(SshHostError::HostStartsWithDash);
            }
            if !is_valid_ipv6_host(inner) {
                return Err(SshHostError::InvalidHost);
            }
            let port = if after.is_empty() {
                None
            } else if let Some(port_str) = after.strip_prefix(':') {
                Some(parse_ssh_port(port_str)?)
            } else {
                return Err(SshHostError::InvalidHost);
            };
            (inner.to_string(), port)
        } else if host_port.matches(':').count() >= 2 {
            (host_port.to_string(), None)
        } else if let Some((host, port_str)) = host_port.split_once(':') {
            validate_ssh_host(host)?;
            (host.to_string(), Some(parse_ssh_port(port_str)?))
        } else {
            (host_port.to_string(), None)
        };

        let ssh = Self { user, host, port };
        ssh.validate()?;
        Ok(ssh)
    }

    pub fn validate(&self) -> Result<(), SshHostError> {
        if let Some(user) = self.user.as_deref() {
            validate_ssh_user(user)?;
        }
        validate_ssh_host(&self.host)?;
        if let Some(port) = self.port
            && (port == 0 || port > usize::from(u16::MAX))
        {
            return Err(SshHostError::InvalidPort);
        }
        Ok(())
    }

    pub fn user_host(&self) -> String {
        if let Some(user) = self.user.as_ref() {
            format!("{user}@{}", self.host)
        } else {
            self.host.clone()
        }
    }

    pub fn scp_target(&self, remote: &str) -> String {
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        if let Some(user) = self.user.as_ref() {
            format!("{user}@{host}:{remote}")
        } else {
            format!("{host}:{remote}")
        }
    }
}

impl FromStr for SshHost {
    type Err = SshHostError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

fn has_control_or_whitespace(s: &str) -> bool {
    s.chars().any(|c| c.is_whitespace() || c.is_control())
}

fn parse_ssh_port(port: &str) -> Result<usize, SshHostError> {
    if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
        return Err(SshHostError::InvalidPort);
    }
    let port: u16 = port.parse().map_err(|_| SshHostError::InvalidPort)?;
    if port == 0 {
        return Err(SshHostError::InvalidPort);
    }
    Ok(usize::from(port))
}

fn is_valid_ipv6_host(host: &str) -> bool {
    let (addr, zone) = match host.split_once('%') {
        Some((addr, zone)) => (addr, Some(zone)),
        None => (host, None),
    };
    if addr.parse::<Ipv6Addr>().is_err() {
        return false;
    }
    if let Some(zone) = zone
        && (zone.is_empty()
            || has_control_or_whitespace(zone)
            || zone.contains(['[', ']', ':', '@', '/', '\\']))
    {
        return false;
    }
    true
}

fn validate_ssh_user(user: &str) -> Result<(), SshHostError> {
    if user.is_empty() {
        return Err(SshHostError::EmptyUser);
    }
    if user.starts_with('-') {
        return Err(SshHostError::UserStartsWithDash);
    }
    if has_control_or_whitespace(user) || user.contains([':', '/', '\\', '[', ']']) {
        return Err(SshHostError::InvalidUser);
    }
    Ok(())
}

fn validate_ssh_host(host: &str) -> Result<(), SshHostError> {
    if host.is_empty() {
        return Err(SshHostError::EmptyHost);
    }
    if host.starts_with('-') {
        return Err(SshHostError::HostStartsWithDash);
    }
    if has_control_or_whitespace(host) || host.contains(['@', '[', ']', '/', '\\']) {
        return Err(SshHostError::InvalidHost);
    }
    if host.contains(':') && !is_valid_ipv6_host(host) {
        return Err(SshHostError::InvalidHost);
    }
    Ok(())
}

impl Display for SshHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(user) = self.user.as_ref() {
            write!(f, "{user}@")?;
        }
        if self.host.contains(':') {
            write!(f, "[{}]", self.host)?;
        } else {
            write!(f, "{}", self.host)?;
        }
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

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LapceWorkspaceType {
    Local,
    RemoteSSH(SshHost),
    #[cfg(windows)]
    RemoteWSL(WslHost),
}

impl LapceWorkspaceType {
    /// The name of the other machine that it is on.
    pub fn machine(&self) -> Option<&str> {
        match self {
            Self::Local => None,
            Self::RemoteSSH(host) => Some(&host.host),
            #[cfg(windows)]
            Self::RemoteWSL(host) => Some(&host.host),
        }
    }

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
    /// Of this machine.
    pub fn from_folder(folder: PathBuf) -> Self {
        Self {
            path: Some(folder),
            ..Self::default()
        }
    }

    /// Another folder of the same machine.
    pub fn with_folder(&self, folder: PathBuf) -> Self {
        Self {
            kind: self.kind.clone(),
            path: Some(folder),
            last_open: 0,
        }
    }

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

    /// Whether it is a folder of the worktree at `other`, by the disk of this machine. A repository
    /// or another worktree can be within that one, and is not of it.
    pub fn is_within(&self, other: &LapceWorkspace) -> bool {
        let (Some(folder), Some(of_other)) = (&self.path, &other.path) else {
            return false;
        };
        let real = |path: &PathBuf| std::fs::canonicalize(path).ok();
        let (true, Some(folder), Some(of_other)) = (
            self.kind.is_local() && other.kind.is_local(),
            real(folder),
            real(of_other),
        ) else {
            return false;
        };
        let mut above = folder.ancestors();
        above.find(|folder| folder.join(".git").exists()) == Some(&of_other)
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
    use super::{LapceWorkspace, LapceWorkspaceType, SshHost, SshHostError};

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
        let host = LapceWorkspaceType::RemoteSSH(SshHost::parse("me@host").unwrap());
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

    #[test]
    fn a_folder_is_within_its_own_worktree_alone() {
        let folder = tempfile::tempdir().unwrap();
        let main = folder.path().join("main");
        for folder in ["src/of", "trees/a/src", ".git", "../beside"] {
            std::fs::create_dir_all(main.join(folder)).unwrap();
        }
        std::fs::write(main.join("trees/a/.git"), "gitdir: elsewhere").unwrap();
        let of = |path: &str| LapceWorkspace::from_folder(main.join(path));
        for (path, of_main, of_tree) in [
            ("src/of", true, false),
            ("trees", true, false),
            ("trees/a", false, true),
            ("trees/a/src", false, true),
            ("../beside", false, false),
            ("gone", false, false),
        ] {
            assert_eq!(of(path).is_within(&of("")), of_main, "{path}");
            assert_eq!(of(path).is_within(&of("trees/a")), of_tree, "{path}");
        }
        let there = LapceWorkspace {
            kind: LapceWorkspaceType::RemoteSSH(SshHost::parse("me@host").unwrap()),
            ..of("")
        };
        assert!(!there.with_folder(main.join("src")).is_within(&there));
    }

    #[test]
    fn ssh_host_accepts_valid_targets_and_round_trips() {
        let cases = [
            ("example.com", None, "example.com", None, "example.com"),
            (
                "my-host.local",
                None,
                "my-host.local",
                None,
                "my-host.local",
            ),
            ("sub-1.host-2", None, "sub-1.host-2", None, "sub-1.host-2"),
            ("my_server", None, "my_server", None, "my_server"),
            ("prod-01", None, "prod-01", None, "prod-01"),
            ("127.0.0.1", None, "127.0.0.1", None, "127.0.0.1"),
            ("::1", None, "::1", None, "[::1]"),
            ("[::1]", None, "::1", None, "[::1]"),
            ("[::1]:2222", None, "::1", Some(2222), "[::1]:2222"),
            ("fe80::1%eth0", None, "fe80::1%eth0", None, "[fe80::1%eth0]"),
            (
                "[fe80::1%eth0]:22",
                None,
                "fe80::1%eth0",
                Some(22),
                "[fe80::1%eth0]:22",
            ),
            (
                "alice@my-host",
                Some("alice"),
                "my-host",
                None,
                "alice@my-host",
            ),
            (
                "alice-1@10.0.0.1",
                Some("alice-1"),
                "10.0.0.1",
                None,
                "alice-1@10.0.0.1",
            ),
            (
                "user-1@prod-01.example.com:2222",
                Some("user-1"),
                "prod-01.example.com",
                Some(2222),
                "user-1@prod-01.example.com:2222",
            ),
            (
                "alice@[::1]:2222",
                Some("alice"),
                "::1",
                Some(2222),
                "alice@[::1]:2222",
            ),
            ("alice@::1", Some("alice"), "::1", None, "alice@[::1]"),
            (
                "alice@corp.com@bastion.example.com",
                Some("alice@corp.com"),
                "bastion.example.com",
                None,
                "alice@corp.com@bastion.example.com",
            ),
        ];

        for (input, user, host, port, displayed) in cases {
            let parsed: SshHost = input
                .parse()
                .unwrap_or_else(|e| panic!("expected `{input}` to parse: {e}"));
            assert_eq!(parsed.user.as_deref(), user, "{input}");
            assert_eq!(parsed.host, host, "{input}");
            assert_eq!(parsed.port, port, "{input}");
            assert_eq!(parsed.to_string(), displayed, "{input}");
            assert_eq!(
                SshHost::parse(&parsed.to_string()).unwrap(),
                parsed,
                "round-trip failed for {input}"
            );
        }
    }

    #[test]
    fn ssh_host_rejects_dash_prefixed_and_malformed_targets() {
        let cases = [
            ("", SshHostError::EmptyHost),
            ("alice@", SshHostError::EmptyHost),
            (":22", SshHostError::EmptyHost),
            ("[]", SshHostError::EmptyHost),
            ("-V", SshHostError::HostStartsWithDash),
            ("-oProxyCommand=id", SshHostError::HostStartsWithDash),
            ("--help", SshHostError::HostStartsWithDash),
            ("-", SshHostError::HostStartsWithDash),
            ("alice@-oProxyCommand=id", SshHostError::HostStartsWithDash),
            ("alice@-V", SshHostError::HostStartsWithDash),
            ("-oProxyCommand=id:22", SshHostError::HostStartsWithDash),
            ("[-oProxyCommand=id]", SshHostError::HostStartsWithDash),
            ("@example.com", SshHostError::EmptyUser),
            (
                "-oProxyCommand=id@example.com",
                SshHostError::UserStartsWithDash,
            ),
            ("-v@example.com", SshHostError::UserStartsWithDash),
            ("alice bob@example.com", SshHostError::InvalidUser),
            ("alice\n@example.com", SshHostError::InvalidUser),
            ("alice\r@example.com", SshHostError::InvalidUser),
            ("alice\0@example.com", SshHostError::InvalidUser),
            ("alice\t@example.com", SshHostError::InvalidUser),
            ("a:b@example.com", SshHostError::InvalidUser),
            ("a/b@example.com", SshHostError::InvalidUser),
            ("a\\b@example.com", SshHostError::InvalidUser),
            ("ssh://alice@example.com", SshHostError::InvalidUser),
            ("[u]@example.com", SshHostError::InvalidUser),
            ("example.com -V", SshHostError::InvalidHost),
            (" example.com", SshHostError::InvalidHost),
            ("example.com ", SshHostError::InvalidHost),
            ("example.com\n-oProxyCommand=id", SshHostError::InvalidHost),
            ("example.com\r", SshHostError::InvalidHost),
            ("example.com\0", SshHostError::InvalidHost),
            ("example.com\tfoo", SshHostError::InvalidHost),
            ("[::1", SshHostError::InvalidHost),
            ("[::1]extra", SshHostError::InvalidHost),
            ("[example.com]", SshHostError::InvalidHost),
            ("foo:bar:baz", SshHostError::InvalidHost),
            ("fe80::1%", SshHostError::InvalidHost),
            ("example.com/path", SshHostError::InvalidHost),
            ("example.com:", SshHostError::InvalidPort),
            ("example.com:abc", SshHostError::InvalidPort),
            ("example.com:0", SshHostError::InvalidPort),
            ("example.com:65536", SshHostError::InvalidPort),
            ("example.com:+22", SshHostError::InvalidPort),
            ("[::1]:0", SshHostError::InvalidPort),
            ("[::1]:abc", SshHostError::InvalidPort),
        ];

        for (input, expected) in cases {
            assert_eq!(
                SshHost::parse(input),
                Err(expected.clone()),
                "input `{input:?}`"
            );
        }
    }

    #[test]
    fn ssh_host_validate_rejects_unvalidated_struct_values() {
        let invalid = [
            SshHost {
                user: None,
                host: "-oProxyCommand=id".to_string(),
                port: None,
            },
            SshHost {
                user: Some("-oProxyCommand=id".to_string()),
                host: "example.com".to_string(),
                port: None,
            },
            SshHost {
                user: Some(String::new()),
                host: "example.com".to_string(),
                port: None,
            },
            SshHost {
                user: Some("a:b".to_string()),
                host: "example.com".to_string(),
                port: None,
            },
            SshHost {
                user: Some("a/b".to_string()),
                host: "example.com".to_string(),
                port: None,
            },
            SshHost {
                user: Some("a\\b".to_string()),
                host: "example.com".to_string(),
                port: None,
            },
            SshHost {
                user: Some("ssh://alice".to_string()),
                host: "example.com".to_string(),
                port: None,
            },
            SshHost {
                user: Some("[u]".to_string()),
                host: "example.com".to_string(),
                port: None,
            },
            SshHost {
                user: None,
                host: "example.com\n-V".to_string(),
                port: None,
            },
            SshHost {
                user: None,
                host: "example.com".to_string(),
                port: Some(0),
            },
            SshHost {
                user: None,
                host: "example.com".to_string(),
                port: Some(70000),
            },
        ];

        for host in invalid {
            assert!(host.validate().is_err(), "expected invalid: {host:?}");
        }
    }
}
