use std::{
    borrow::Cow,
    path::{Component, Path},
    process::Command,
};

use anyhow::Result;
use lapce_core::process::Start as _;
use tracing::debug;

use super::remote::Remote;
use crate::{proxy::new_command, workspace::SshHost};

pub struct SshRemote {
    pub ssh: SshHost,
}

impl SshRemote {
    #[cfg(windows)]
    const SSH_ARGS: &'static [&'static str] = &[];

    #[cfg(unix)]
    const SSH_ARGS: &'static [&'static str] = &[
        "-o",
        "ControlMaster=auto",
        "-o",
        "ControlPath=~/.ssh/cm_%C",
        "-o",
        "ControlPersist=30m",
        "-o",
        "ConnectTimeout=15",
    ];

    fn ssh_command(&self, verbose: bool) -> Result<Command> {
        self.ssh.validate()?;

        let mut cmd = new_command("ssh");
        cmd.args(Self::SSH_ARGS);

        if let Some(port) = self.ssh.port {
            cmd.arg("-p").arg(port.to_string());
        }

        if verbose {
            cmd.arg("-v");
        }

        cmd.arg("--").arg(self.ssh.user_host());

        Ok(cmd)
    }

    fn scp_command(&self, local: impl AsRef<Path>, remote: &str) -> Result<Command> {
        self.ssh.validate()?;

        let local = local.as_ref();
        let local = if local.is_relative()
            && matches!(local.components().next(), Some(Component::Normal(_)))
        {
            Cow::Owned(Path::new(".").join(local))
        } else {
            Cow::Borrowed(local)
        };

        let mut cmd = new_command("scp");
        cmd.args(Self::SSH_ARGS);

        if let Some(port) = self.ssh.port {
            cmd.arg("-P").arg(port.to_string());
        }

        cmd.arg("--")
            .arg(local.as_ref())
            .arg(self.ssh.scp_target(remote));

        Ok(cmd)
    }
}

impl Remote for SshRemote {
    fn upload_file(&self, local: impl AsRef<Path>, remote: &str) -> Result<()> {
        let output = self.scp_command(local, remote)?.start_for_output()?;

        debug!("{}", String::from_utf8_lossy(&output.stderr));
        debug!("{}", String::from_utf8_lossy(&output.stdout));

        Ok(())
    }

    fn command_builder(&self) -> Result<Command> {
        let verbose = !std::env::var("LAPCE_DEBUG").unwrap_or_default().is_empty();
        self.ssh_command(verbose)
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;

    use super::*;

    #[test]
    fn ssh_command_places_double_dash_after_all_options_and_before_host() {
        let remote = SshRemote {
            ssh: SshHost::parse("alice@my-host.example.com:2222").unwrap(),
        };

        for verbose in [false, true] {
            let cmd = remote.ssh_command(verbose).unwrap();
            assert_eq!(cmd.get_program(), "ssh");
            let args: Vec<&OsStr> = cmd.get_args().collect();
            let sep = args
                .iter()
                .position(|a| *a == "--")
                .expect("ssh command must include `--` before destination");
            assert_eq!(args[sep + 1..], ["alice@my-host.example.com"]);
            let before = &args[..sep];
            assert!(
                before.windows(2).any(|w| w == ["-p", "2222"]),
                "expected `-p 2222` before `--`: {args:?}"
            );
            assert_eq!(
                before.contains(&OsStr::new("-v")),
                verbose,
                "verbose={verbose}: {args:?}"
            );
        }
    }

    #[test]
    fn scp_command_places_double_dash_after_all_options_and_before_operands() {
        let remote = SshRemote {
            ssh: SshHost::parse("alice@my-host.example.com:2222").unwrap(),
        };
        let cmd = remote
            .scp_command("/tmp/lapce-proxy", "~/.local/share/lapce/proxy/lapce")
            .unwrap();
        assert_eq!(cmd.get_program(), "scp");
        let args: Vec<&OsStr> = cmd.get_args().collect();
        let sep = args
            .iter()
            .position(|a| *a == "--")
            .expect("scp command must include `--` before operands");
        assert!(
            args[..sep].windows(2).any(|w| w == ["-P", "2222"]),
            "expected `-P 2222` before `--`: {args:?}"
        );
        assert_eq!(
            args[sep + 1..],
            [
                "/tmp/lapce-proxy",
                "alice@my-host.example.com:~/.local/share/lapce/proxy/lapce",
            ]
        );
    }

    #[test]
    fn ssh_and_scp_commands_format_ipv6_hosts_for_each_tool() {
        let remote = SshRemote {
            ssh: SshHost::parse("alice@[::1]:2222").unwrap(),
        };

        let ssh_cmd = remote.ssh_command(false).unwrap();
        let ssh_args: Vec<&OsStr> = ssh_cmd.get_args().collect();
        let ssh_sep = ssh_args.iter().position(|a| *a == "--").unwrap();
        assert_eq!(ssh_args[ssh_sep + 1..], ["alice@::1"]);

        let scp_cmd = remote.scp_command("/tmp/file", "/remote/file").unwrap();
        let scp_args: Vec<&OsStr> = scp_cmd.get_args().collect();
        let scp_sep = scp_args.iter().position(|a| *a == "--").unwrap();
        assert_eq!(
            scp_args[scp_sep + 1..],
            ["/tmp/file", "alice@[::1]:/remote/file"]
        );
    }

    #[test]
    fn ssh_and_scp_commands_reject_invalid_ssh_hosts() {
        let invalid_hosts = [
            SshHost {
                user: None,
                host: "-oProxyCommand=id".to_string(),
                port: None,
            },
            SshHost {
                user: None,
                host: "-V".to_string(),
                port: None,
            },
            SshHost {
                user: Some("-oProxyCommand=id".to_string()),
                host: "example.com".to_string(),
                port: None,
            },
            SshHost {
                user: Some("alice".to_string()),
                host: "-evil".to_string(),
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
        ];

        for ssh in invalid_hosts {
            let remote = SshRemote { ssh };
            assert!(remote.ssh_command(false).is_err());
            assert!(remote.scp_command("/tmp/local", "/tmp/remote").is_err());
        }
    }

    #[test]
    fn scp_command_prefixes_bare_relative_local_paths_to_avoid_remote_syntax() {
        use std::path::PathBuf;

        let remote = SshRemote {
            ssh: SshHost::parse("alice@my-host.example.com").unwrap(),
        };

        let bare = PathBuf::from("foo:bar").join("lapce-proxy");
        let prefixed = Path::new(".").join(&bare);
        let parent = Path::new("..").join(&bare);
        let absolute = std::env::temp_dir().join(&bare);
        let empty = PathBuf::new();

        let cases = [
            (&bare, &prefixed),
            (&absolute, &absolute),
            (&prefixed, &prefixed),
            (&parent, &parent),
            (&empty, &empty),
        ];

        for (local, expected) in cases {
            let cmd = remote.scp_command(local, "/remote/proxy").unwrap();
            let args: Vec<&OsStr> = cmd.get_args().collect();
            let sep = args.iter().position(|a| *a == "--").unwrap();
            assert_eq!(
                args[sep + 1..],
                [
                    expected.as_os_str(),
                    OsStr::new("alice@my-host.example.com:/remote/proxy"),
                ],
                "local={}",
                local.display()
            );
        }
    }
}
