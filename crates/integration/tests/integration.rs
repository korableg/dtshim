#![cfg(unix)]

use std::{fs, os::unix::process::CommandExt, process::Stdio, time::Duration};

use assert_cmd::{
    Command,
    cargo::{CommandCargoExt, cargo_bin},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    time::timeout,
};

const TIMEOUT: Duration = Duration::from_secs(10);
const TOKEN: &str = "integration-secret-token";

#[tokio::test]
async fn unix() {
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("socket");
    let mut daemon = tokio::process::Command::new(cargo_bin("dtshimd"))
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .args(["--transport", "unix", "--socket"])
        .arg(&socket)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut stdout = BufReader::new(daemon.stdout.take().unwrap()).lines();
    let address = timeout(TIMEOUT, stdout.next_line())
        .await
        .expect("daemon readiness timed out")
        .unwrap()
        .expect("daemon exited before announcing its address");
    assert_eq!(address, socket.to_str().unwrap());

    let mut client = std::process::Command::cargo_bin("dtshim").unwrap();
    client.arg0("sh");
    Command::from_std(client)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("DTSHIM_TRANSPORT", "unix")
        .env("DTSHIM_SOCKET_PATH", address)
        .env("DTSHIM_TEST_ENV", "env value")
        .arg("-c")
        .arg(r#"read -r input; printf '%s|%s|%s\n' "$input" "$1" "$DTSHIM_TEST_ENV"; printf 'stderr\n' >&2; exit 7"#)
        .arg("sh")
        .arg("arg with spaces")
        .write_stdin("stdin\n")
        .timeout(TIMEOUT)
        .assert()
        .code(7)
        .stdout("stdin|arg with spaces|env value\n")
        .stderr("stderr\n");

    daemon.kill().await.unwrap();
}

#[tokio::test]
async fn client_exits_with_remote_status_while_stdin_is_open() {
    let directory = tempfile::tempdir_in("/tmp").unwrap();
    let socket = directory.path().join("socket");
    let mut daemon = tokio::process::Command::new(cargo_bin("dtshimd"))
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .args(["--transport", "unix", "--socket"])
        .arg(&socket)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut daemon_stdout = BufReader::new(daemon.stdout.take().unwrap()).lines();
    let address = timeout(TIMEOUT, daemon_stdout.next_line())
        .await
        .expect("daemon readiness timed out")
        .unwrap()
        .expect("daemon exited before announcing its address");

    let mut command = std::process::Command::new(cargo_bin("dtshim"));
    command.arg0("sh");
    let mut client = tokio::process::Command::from(command)
        .env_clear()
        .env("DTSHIM_TRANSPORT", "unix")
        .env("DTSHIM_SOCKET_PATH", address)
        .args([
            "-c",
            r#"read -r input; printf '%s' "$input"; printf 'stderr' >&2; exit 7"#,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut stdin = client.stdin.take().unwrap();
    stdin.write_all(b"stdin\n").await.unwrap();
    let output = timeout(TIMEOUT, client.wait_with_output())
        .await
        .expect("client did not exit while its stdin was open")
        .unwrap();
    drop(stdin);

    assert_eq!(output.status.code(), Some(7));
    assert_eq!(output.stdout, b"stdin");
    assert_eq!(output.stderr, b"stderr");

    daemon.kill().await.unwrap();
}

#[tokio::test]
async fn tcp_logs_command_and_status_by_default() {
    check_tcp_logging(false).await;
}

#[tokio::test]
async fn tcp_debug_logs_command_arguments_and_stream_contents() {
    check_tcp_logging(true).await;
}

async fn check_tcp_logging(debug: bool) {
    let mut daemon = tokio::process::Command::new(cargo_bin("dtshimd"));
    daemon
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .args(["--transport", "tcp", "--token", TOKEN])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if debug {
        daemon.arg("--debug");
    }
    let mut daemon = daemon.spawn().unwrap();
    let mut stdout = BufReader::new(daemon.stdout.take().unwrap()).lines();
    let address = timeout(TIMEOUT, stdout.next_line())
        .await
        .expect("daemon readiness timed out")
        .unwrap()
        .expect("daemon exited before announcing its address");

    let mut client = std::process::Command::cargo_bin("dtshim").unwrap();
    client.arg0("sh");
    Command::from_std(client)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("DTSHIM_TRANSPORT", "tcp")
        .env("DTSHIM_TOKEN", TOKEN)
        .env("DTSHIM_TCP_ADDR", address)
        .env("DTSHIM_TEST_ENV", "env value~")
        .env("DTSHIM_TEST_ERR", "stderr value^")
        .arg("-c")
        .arg(r#"read -r input; printf '%s|%s|%s\n' "$input" "$1" "$DTSHIM_TEST_ENV"; printf '%s\n' "$DTSHIM_TEST_ERR" >&2; exit 7"#)
        .arg("sh")
        .arg("arg with spaces")
        .write_stdin("stdin value@\n")
        .timeout(TIMEOUT)
        .assert()
        .code(7)
        .stdout("stdin value@|arg with spaces|env value~\n")
        .stderr("stderr value^\n");

    daemon.start_kill().unwrap();
    let output = timeout(TIMEOUT, daemon.wait_with_output())
        .await
        .expect("daemon shutdown timed out")
        .unwrap();
    assert!(stdout.next_line().await.unwrap().is_none());
    let logs = String::from_utf8(output.stderr).unwrap();
    if debug {
        assert!(
            logs.lines().any(|line| {
                line.starts_with("start: \"sh\" ") && line.contains("\"arg with spaces\"")
            }),
            "{logs}"
        );
    } else {
        assert!(logs.lines().any(|line| line == "start: \"sh\""), "{logs}");
        assert!(!logs.contains("arg with spaces"), "{logs}");
    }
    for (stream, marker) in [("stdin:", '@'), ("stdout:", '~'), ("stderr:", '^')] {
        let logged = if debug {
            logs.lines()
                .any(|line| line.starts_with(stream) && line.contains(marker))
        } else {
            logs.contains(marker)
        };
        assert_eq!(logged, debug, "{stream} {logs}");
    }
    assert!(logs.lines().any(|line| line == "code: 7"), "{logs}");
}

#[tokio::test]
async fn policy() {
    let directory = tempfile::tempdir_in("/tmp").unwrap();
    let policy = directory.path().join("policy.yaml");
    fs::write(
        &policy,
        "commands:\n  dtshim:\n    executable: /bin/echo\n    allow:\n      - prefix: [allowed]\n",
    )
    .unwrap();
    let mut daemon = tokio::process::Command::new(cargo_bin("dtshimd"))
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .args(["--transport", "tcp", "--token", TOKEN, "--policy"])
        .arg(policy)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut stdout = BufReader::new(daemon.stdout.take().unwrap()).lines();
    let address = timeout(TIMEOUT, stdout.next_line())
        .await
        .expect("daemon readiness timed out")
        .unwrap()
        .expect("daemon exited before announcing its address");

    Command::cargo_bin("dtshim")
        .unwrap()
        .arg("allowed")
        .env_clear()
        .env("DTSHIM_TRANSPORT", "tcp")
        .env("DTSHIM_TCP_ADDR", &address)
        .env("DTSHIM_TOKEN", TOKEN)
        .timeout(TIMEOUT)
        .assert()
        .success()
        .stdout("allowed\n")
        .stderr("");

    Command::cargo_bin("dtshim")
        .unwrap()
        .arg("denied")
        .env_clear()
        .env("DTSHIM_TRANSPORT", "tcp")
        .env("DTSHIM_TCP_ADDR", &address)
        .env("DTSHIM_TOKEN", TOKEN)
        .timeout(TIMEOUT)
        .assert()
        .code(1)
        .stdout("")
        .stderr("Error: command failed: policy denied: arguments for command \"dtshim\" do not match any allowed invocation\n");

    let mut client = std::process::Command::cargo_bin("dtshim").unwrap();
    client.arg0("unknown");
    Command::from_std(client)
        .env_clear()
        .env("DTSHIM_TRANSPORT", "tcp")
        .env("DTSHIM_TCP_ADDR", &address)
        .env("DTSHIM_TOKEN", TOKEN)
        .timeout(TIMEOUT)
        .assert()
        .code(1)
        .stdout("")
        .stderr("Error: command failed: policy denied: command \"unknown\" is not allowed\n");

    daemon.kill().await.unwrap();
}

#[tokio::test]
async fn tcp_rejects_missing_or_wrong_tokens_without_running_the_command() {
    let directory = tempfile::tempdir_in("/tmp").unwrap();
    let marker = directory.path().join("executed");
    let mut daemon = tokio::process::Command::new(cargo_bin("dtshimd"))
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("DTSHIM_TOKEN", TOKEN)
        .args(["--transport", "tcp"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut stdout = BufReader::new(daemon.stdout.take().unwrap()).lines();
    let address = timeout(TIMEOUT, stdout.next_line())
        .await
        .expect("daemon readiness timed out")
        .unwrap()
        .expect("daemon exited before announcing its address");

    for token in [None, Some("wrong-token"), Some("")] {
        let mut client = std::process::Command::cargo_bin("dtshim").unwrap();
        client.arg0("sh");
        let mut client = Command::from_std(client);
        client
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("DTSHIM_TRANSPORT", "tcp")
            .env("DTSHIM_TCP_ADDR", &address)
            .args(["-c", "printf executed > \"$1\"", "sh"])
            .arg(&marker)
            .timeout(TIMEOUT);
        if let Some(token) = token {
            client.env("DTSHIM_TOKEN", token);
        }
        client
            .assert()
            .code(1)
            .stdout("")
            .stderr("Error: command failed: authentication failed\n");
        assert!(!marker.exists(), "unauthenticated command was executed");
    }

    let mut client = std::process::Command::cargo_bin("dtshim").unwrap();
    client.arg0("sh");
    Command::from_std(client)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("DTSHIM_TRANSPORT", "tcp")
        .env("DTSHIM_TCP_ADDR", &address)
        .env("DTSHIM_TOKEN", TOKEN)
        .args(["-c", "printf executed > \"$1\"", "sh"])
        .arg(&marker)
        .timeout(TIMEOUT)
        .assert()
        .success()
        .stdout("")
        .stderr("");
    assert_eq!(fs::read_to_string(marker).unwrap(), "executed");
    daemon.kill().await.unwrap();
}

#[tokio::test]
async fn daemon_shuts_down_cleanly_on_sigint_and_sigterm() {
    for transport in ["tcp", "unix"] {
        for signal in ["-INT", "-TERM"] {
            let directory = tempfile::tempdir_in("/tmp").unwrap();
            let socket = directory.path().join("socket");
            let mut command = tokio::process::Command::new(cargo_bin("dtshimd"));
            command
                .env_clear()
                .env("PATH", "/usr/bin:/bin")
                .args(["--transport", transport])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .kill_on_drop(true);
            if transport == "tcp" {
                command.args(["--token", TOKEN]);
            } else {
                command.arg("--socket").arg(&socket);
            }
            let mut daemon = command.spawn().unwrap();
            let mut stdout = BufReader::new(daemon.stdout.take().unwrap()).lines();
            timeout(TIMEOUT, stdout.next_line())
                .await
                .expect("daemon readiness timed out")
                .unwrap()
                .expect("daemon exited before announcing its address");
            let status = timeout(
                TIMEOUT,
                tokio::process::Command::new("/bin/kill")
                    .arg(signal)
                    .arg(daemon.id().unwrap().to_string())
                    .kill_on_drop(true)
                    .status(),
            )
            .await
            .expect("signal delivery timed out")
            .unwrap();
            assert!(status.success());
            let status = timeout(TIMEOUT, daemon.wait())
                .await
                .expect("daemon shutdown timed out")
                .unwrap();
            assert!(status.success(), "{transport}, {signal}: {status}");
            if transport == "unix" {
                assert!(!socket.exists(), "socket remains after shutdown");
            }
        }
    }
}
