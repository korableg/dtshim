use std::{ffi::OsString, path::PathBuf};

use anyhow::{Result, anyhow};
use dtshim_core::{env, socket::Transport};

#[derive(Debug)]
pub(crate) struct Cli {
    pub(crate) token: Option<String>,
    pub(crate) transport: Transport,
    pub(crate) tcp_addr: Option<String>,
    pub(crate) socket: Option<PathBuf>,
}

impl Cli {
    pub(crate) fn from_env() -> Result<Self> {
        Self::from_vars(|name| std::env::var_os(name))
    }

    fn from_vars(var: impl Fn(&str) -> Option<OsString>) -> Result<Self> {
        let get_env = |name: &str| {
            var(name)
                .map(OsString::into_string)
                .transpose()
                .map_err(|_| anyhow!("{name} is not valid UTF-8"))
        };

        Ok(Self {
            token: get_env(env::TOKEN)?,
            transport: get_env(env::TRANSPORT)?
                .map(|value| {
                    value
                        .parse()
                        .map_err(|err| anyhow!("invalid {}: {err}", env::TRANSPORT))
                })
                .transpose()?
                .unwrap_or_default(),
            tcp_addr: get_env(env::TCP_ADDR)?,
            socket: get_env(env::SOCKET_PATH)?.map(PathBuf::from),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::ffi::OsStringExt;

    use super::*;

    fn cli(vars: &[(&str, &[u8])]) -> Result<Cli> {
        Cli::from_vars(|name| {
            vars.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| OsString::from_vec(value.to_vec()))
        })
    }

    #[test]
    fn defaults_to_tcp_without_optional_settings() {
        let cli = cli(&[]).unwrap();
        assert_eq!(cli.transport, Transport::Tcp);
        assert!(cli.token.is_none());
        assert!(cli.tcp_addr.is_none());
        assert!(cli.socket.is_none());
    }

    #[test]
    fn reads_every_setting_from_its_variable() {
        let cli = cli(&[
            ("DTSHIM_TOKEN", b"secret"),
            ("DTSHIM_TRANSPORT", b"unix"),
            ("DTSHIM_TCP_ADDR", b"host:1"),
            ("DTSHIM_SOCKET_PATH", "/tmp/dtshim сокет.sock".as_bytes()),
        ])
        .unwrap();
        assert_eq!(cli.token.as_deref(), Some("secret"));
        assert_eq!(cli.transport, Transport::Unix);
        assert_eq!(cli.tcp_addr.as_deref(), Some("host:1"));
        assert_eq!(cli.socket, Some(PathBuf::from("/tmp/dtshim сокет.sock")));
    }

    #[test]
    fn invalid_values_name_the_variable() {
        for (name, value, expected) in [
            (
                "DTSHIM_TRANSPORT",
                &b"udp"[..],
                "invalid DTSHIM_TRANSPORT: transport must be tcp or unix",
            ),
            (
                "DTSHIM_TRANSPORT",
                b"",
                "invalid DTSHIM_TRANSPORT: transport must be tcp or unix",
            ),
            (
                "DTSHIM_TRANSPORT",
                b"\xff",
                "DTSHIM_TRANSPORT is not valid UTF-8",
            ),
            ("DTSHIM_TOKEN", b"\xff", "DTSHIM_TOKEN is not valid UTF-8"),
            (
                "DTSHIM_TCP_ADDR",
                b"\xff",
                "DTSHIM_TCP_ADDR is not valid UTF-8",
            ),
            (
                "DTSHIM_SOCKET_PATH",
                b"/tmp/\xff.sock",
                "DTSHIM_SOCKET_PATH is not valid UTF-8",
            ),
        ] {
            let error = cli(&[(name, value)]).unwrap_err();
            assert_eq!(error.to_string(), expected);
        }
    }
}
