mod cli;
mod codec;
mod request;
mod session;
mod socket;

use std::{net::TcpStream, os::unix::net::UnixStream, process::ExitCode};

use anyhow::{Context, Result};
use dtshim_core::model::Start;

use crate::cli::Cli;
use crate::socket::Endpoint;

fn main() -> Result<ExitCode> {
    let cli = Cli::from_env()?;
    let endpoint = Endpoint::new(cli.transport, cli.tcp_addr, cli.socket)?;
    let start = request::from_env(cli.token)?;
    run(endpoint, start)
}

fn run(endpoint: Endpoint, start: Start) -> Result<ExitCode> {
    match endpoint {
        Endpoint::Tcp(address) => {
            let stream = TcpStream::connect(address.as_str())
                .with_context(|| format!("failed to connect to TCP socket {address}"))?;
            session::run(stream, start)
        }
        Endpoint::Unix(path) => {
            let stream = UnixStream::connect(&path)
                .with_context(|| format!("failed to connect to Unix socket {}", path.display()))?;
            session::run(stream, start)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start() -> Start {
        Start {
            token: None,
            command: "tool".into(),
            args: vec![],
            env: vec![],
            cwd: "/".into(),
        }
    }

    #[test]
    fn connection_errors_identify_the_transport_and_endpoint() {
        let error = run(Endpoint::Tcp("invalid address".into()), start()).unwrap_err();
        assert_eq!(
            error.to_string(),
            "failed to connect to TCP socket invalid address"
        );
        let error = run(Endpoint::Unix(std::path::PathBuf::new()), start()).unwrap_err();
        assert_eq!(error.to_string(), "failed to connect to Unix socket ");
    }
}
