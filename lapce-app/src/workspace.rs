use std::{collections::HashMap, fmt::Display, path::PathBuf};

use serde::{Deserialize, Serialize};

use crate::{debug::LapceBreakpoint, main_split::SplitInfo, panel::data::PanelInfo};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct SshHost {
    pub user: Option<String>,
    pub host: String,
    pub port: Option<usize>,
}

impl SshHost {
    pub fn from_string(s: &str) -> Self {
        // The host and the optional port follow the last '@', as in ssh.
        let (user, host_port) = match s.rsplit_once('@') {
            Some((user, host_port)) => (Some(user.to_string()), host_port),
            None => (None, s),
        };
        let (host, port) = Self::split_host_port(host_port);
        Self {
            user,
            host: host.to_string(),
            port,
        }
    }

    /// Splits `host[:port]`. An IPv6 address needs brackets to carry a port
    /// (`[::1]:2222`); without brackets, a host with several colons is taken
    /// as a whole address (`::1`).
    fn split_host_port(s: &str) -> (&str, Option<usize>) {
        if let Some((host, rest)) =
            s.strip_prefix('[').and_then(|s| s.split_once(']'))
        {
            return (host, rest.strip_prefix(':').and_then(|p| p.parse().ok()));
        }
        match s.split_once(':') {
            Some((host, port)) if !port.contains(':') => (host, port.parse().ok()),
            _ => (s, None),
        }
    }

    /// The `[user@]host` destination for ssh, which takes IPv6 addresses
    /// without brackets.
    pub fn user_host(&self) -> String {
        if let Some(user) = self.user.as_ref() {
            format!("{user}@{}", self.host)
        } else {
            self.host.clone()
        }
    }

    /// The `[user@]host` part of an scp `[user@]host:path` target. scp needs
    /// brackets around an IPv6 address to tell the host from the path.
    pub fn scp_user_host(&self) -> String {
        if self.host.contains(':') {
            match self.user.as_ref() {
                Some(user) => format!("{user}@[{}]", self.host),
                None => format!("[{}]", self.host),
            }
        } else {
            self.user_host()
        }
    }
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
}

#[cfg(test)]
mod tests {
    use super::SshHost;

    fn host(user: Option<&str>, host: &str, port: Option<usize>) -> SshHost {
        SshHost {
            user: user.map(str::to_string),
            host: host.to_string(),
            port,
        }
    }

    #[test]
    fn ssh_host_from_string() {
        let cases = [
            ("example.com", host(None, "example.com", None)),
            ("me@example.com", host(Some("me"), "example.com", None)),
            (
                "me@example.com:2222",
                host(Some("me"), "example.com", Some(2222)),
            ),
            ("::1", host(None, "::1", None)),
            ("me@2001:db8::5", host(Some("me"), "2001:db8::5", None)),
            ("[::1]", host(None, "::1", None)),
            (
                "me@[2001:db8::5]:2222",
                host(Some("me"), "2001:db8::5", Some(2222)),
            ),
            (
                "me@example.org@host",
                host(Some("me@example.org"), "host", None),
            ),
        ];
        for (input, expected) in cases {
            assert_eq!(SshHost::from_string(input), expected, "{input}");
        }
    }

    #[test]
    fn ssh_host_display_round_trips() {
        for input in ["me@example.com:2222", "me@[2001:db8::5]:2222", "[::1]"] {
            let parsed = SshHost::from_string(input);
            assert_eq!(parsed.to_string(), input);
            assert_eq!(SshHost::from_string(&parsed.to_string()), parsed);
        }
    }

    #[test]
    fn ssh_host_destinations() {
        let ipv6 = SshHost::from_string("me@[2001:db8::5]:2222");
        assert_eq!(ipv6.user_host(), "me@2001:db8::5");
        assert_eq!(ipv6.scp_user_host(), "me@[2001:db8::5]");
        assert_eq!(SshHost::from_string("::1").scp_user_host(), "[::1]");

        let name = SshHost::from_string("me@example.com:2222");
        assert_eq!(name.user_host(), "me@example.com");
        assert_eq!(name.scp_user_host(), "me@example.com");
    }
}
