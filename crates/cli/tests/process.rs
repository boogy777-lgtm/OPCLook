use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(8);

// All one-shot fixtures produce only a few hundred bytes. MCP stdout is
// drained concurrently. Never leave a wedged child holding a profile lock.
fn finish(mut child: Child, timeout: Duration) -> Output {
    let deadline = Instant::now() + timeout;
    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("process {} timed out after {timeout:?}", child.id());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    child.wait_with_output().unwrap()
}

fn cli() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_opclook-cli"));
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

#[test]
fn missing_gui_exits_three_without_creating_state() {
    // Use a nonexistent profile, never a developer's real running GUI.
    let home = std::env::temp_dir().join(format!("opclook-cli-absent-{}", std::process::id()));
    assert!(!home.exists());
    for command in ["sessions", "mcp", "write", "--help", "--version"] {
        let child = cli()
            .env("HOME", &home)
            .env("LOCALAPPDATA", &home)
            .arg(command)
            .spawn()
            .unwrap();
        let output = finish(child, WAIT);
        if matches!(command, "--help" | "--version") {
            assert!(output.status.success());
            assert!(output.stdout.starts_with(b"opclook-cli"));
        } else {
            assert_eq!(output.status.code(), Some(3), "{command}: {output:?}");
            let json = if command == "mcp" {
                assert!(output.stdout.is_empty());
                output.stderr
            } else {
                assert!(output.stderr.is_empty());
                output.stdout
            };
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&json).unwrap(),
                serde_json::json!({"ok":false, "error":"gui_not_running"})
            );
        }
        assert!(!home.exists());
    }
}

#[test]
fn local_listener_cli_and_mcp_follow_the_running_gui() {
    // Change the test profile in a dedicated process. This avoids mutating
    // process-wide env in the threaded test runner, or touching a real GUI.
    const PROFILE: &str = "OPCLOOK_CLI_INTEGRATION_PROFILE";
    if let Some(home) = std::env::var_os(PROFILE) {
        assert_eq!(std::env::var_os("HOME").as_ref(), Some(&home));
        assert_eq!(std::env::var_os("LOCALAPPDATA").as_ref(), Some(&home));
        exercise_local_transport();
        return;
    }
    #[cfg(unix)]
    let tmp = std::path::PathBuf::from("/tmp");
    #[cfg(windows)]
    let tmp = std::env::temp_dir();
    let home = tmp.join(format!("opclook-cli-live-{}", std::process::id()));
    std::fs::create_dir(&home).unwrap();
    let runner = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "--nocapture",
            "local_listener_cli_and_mcp_follow_the_running_gui",
        ])
        .env(PROFILE, &home)
        .env("HOME", &home)
        .env("LOCALAPPDATA", &home)
        .spawn()
        .unwrap();
    let child = finish(runner, Duration::from_secs(60));
    std::fs::remove_dir_all(&home).unwrap();
    assert!(child.status.success(), "{child:?}");
}

fn exercise_local_transport() {
    use opclook_control::{Request, transport};
    use serde_json::Value;
    use std::io::{BufRead, BufReader, Write};
    use std::sync::{Mutex, mpsc};

    // Echo the validated request. No OPC endpoint is contacted in this test.
    let (entered, pending) = mpsc::sync_channel(1);
    let (release, gate) = mpsc::sync_channel(1);
    let gate = Mutex::new(gate);
    let server = transport::serve(move |bytes| {
        let request: Request = serde_json::from_slice(bytes).unwrap();
        request.validate().unwrap();
        if request.client.as_deref() == Some("ses_held") {
            entered.try_send(()).unwrap();
            gate.lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(25))
                .unwrap();
        }
        serde_json::to_vec(&serde_json::json!({"ok":true,"data":request})).unwrap()
    })
    .unwrap();

    let mut mcp = Command::new(env!("CARGO_BIN_EXE_opclook-cli"))
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = mcp.stdin.take().unwrap();
    let output = mcp.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(output).lines() {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let rpc = |input: &mut std::process::ChildStdin, method: &str, params: Value, id: u32| {
        let request = serde_json::json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
        writeln!(input, "{request}").unwrap();
        let line = rx.recv_timeout(WAIT).unwrap().unwrap();
        let answer: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(answer["id"], id);
        answer
    };
    let init = rpc(
        &mut input,
        "initialize",
        serde_json::json!({"protocolVersion":"2025-11-25"}),
        1,
    );
    assert_eq!(init["result"]["protocolVersion"], "2025-11-25");
    writeln!(
        input,
        "{}",
        serde_json::json!({"jsonrpc":"2.0","method":"notifications/initialized"})
    )
    .unwrap();
    let listed = rpc(&mut input, "tools/list", serde_json::json!({}), 2);
    assert!(!listed["result"]["tools"].as_array().unwrap().is_empty());
    #[cfg(target_os = "linux")]
    report_idle_memory(mcp.id());

    // Prove overlap, not just fast serial completion. Keep one CLI request
    // inside the server until both another CLI and MCP have received replies.
    let mut held = cli()
        .env("OPENCODE_SESSION_ID", "ses_held")
        .args([
            "--timeout-ms",
            "30000",
            "read",
            "42",
            "ns=2;s=A",
            "ns=2;s=B",
            "--limit",
            "0",
        ])
        .spawn()
        .unwrap();
    pending.recv_timeout(WAIT).unwrap();
    let other = cli()
        .env("OPENCODE_SESSION_ID", "ses_cli")
        .arg("sessions")
        .spawn()
        .unwrap();
    let tool =
        || serde_json::json!({"name":"sessions","_meta":{"ai.opencode/sessionID":"ses_mcp"}});
    let result = rpc(&mut input, "tools/call", tool(), 3);
    let request = &result["result"]["structuredContent"]["data"];
    assert_eq!(request["source"], "mcp");
    assert_eq!(request["client"], "ses_mcp");
    let other = finish(other, WAIT);
    assert!(other.status.success(), "{other:?}");
    let other: Value = serde_json::from_slice(&other.stdout).unwrap();
    assert_eq!(other["data"]["source"], "cli");
    assert_eq!(other["data"]["client"], "ses_cli");
    assert_eq!(other["data"]["op"]["op"], "sessions");
    assert!(held.try_wait().unwrap().is_none());
    release.send(()).unwrap();
    let output = finish(held, WAIT);
    assert!(output.status.success(), "{output:?}");
    let result: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["data"]["source"], "cli");
    assert_eq!(result["data"]["client"], "ses_held");
    assert_eq!(result["data"]["op"]["op"], "watch");
    assert_eq!(result["data"]["op"]["limit"], 0);

    drop(server);
    let closed = rpc(&mut input, "tools/call", tool(), 4);
    assert_eq!(closed["result"]["isError"], true);
    assert_eq!(
        closed["result"]["structuredContent"]["error"],
        "gui_not_running"
    );
    let _next = transport::serve(|_| br#"{"ok":true,"data":{"restarted":true}}"#.to_vec()).unwrap();
    let after = rpc(&mut input, "tools/call", tool(), 5);
    assert_eq!(
        after["result"]["structuredContent"]["data"]["restarted"],
        true
    );
    drop(input);
    assert!(finish(mcp, WAIT).status.success());
    reader.join().unwrap();
}

// One snapshot of the initialized MCP process with the tool list served,
// before any GUI operation. RSS includes shared pages, PSS apportions them.
// This is a measurement, not an absolute CI threshold or a peak estimate.
#[cfg(target_os = "linux")]
fn report_idle_memory(pid: u32) {
    if let Ok(rollup) = std::fs::read_to_string(format!("/proc/{pid}/smaps_rollup")) {
        for line in rollup
            .lines()
            .filter(|line| line.starts_with("Rss:") || line.starts_with("Pss:"))
        {
            eprintln!("opclook-cli mcp idle after tools/list (pid {pid}) {line}");
        }
    } else {
        eprintln!("opclook-cli mcp idle memory unavailable (cannot read smaps_rollup)");
    }
}
