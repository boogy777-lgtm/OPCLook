use super::*;
use opclook_control::Operation;
use serde_json::Value;

fn invoke(
    s: &mut monitor::State,
    method: &str,
    params: Value,
    mut rpc: impl FnMut(&Request) -> Bytes,
) -> Value {
    let line = json!({"jsonrpc":"2.0","id":9,"method":method,"params":params}).to_string();
    let mut out = Vec::new();
    handle(s, line.as_bytes(), &mut out, &mut rpc).unwrap();
    assert_eq!(out.iter().filter(|b| **b == b'\n').count(), 1);
    serde_json::from_slice(&out).unwrap()
}

fn no_ipc(_: &Request) -> Bytes {
    panic!("unexpected IPC")
}

fn enabled() -> monitor::State {
    let mut s = monitor::State::default();
    let init = invoke(
        &mut s,
        "initialize",
        json!({"capabilities":{"extensions":{
            "io.modelcontextprotocol/ui":{"mimeTypes":["text/html;profile=mcp-app"]}
        }}}),
        no_ipc,
    );
    assert_eq!(init["result"]["capabilities"]["resources"], json!({}));
    assert!(s.enabled);
    s
}

fn call(
    s: &mut monitor::State,
    name: &str,
    args: Value,
    owner: &str,
    rpc: impl FnMut(&Request) -> Bytes,
) -> Value {
    invoke(
        s,
        "tools/call",
        json!({"name":name,"arguments":args,
        "_meta":{"ai.opencode/sessionID":owner}}),
        rpc,
    )
}

fn panel(s: &mut monitor::State) -> Value {
    let result = call(s, "open_monitor", json!({}), "chat_a", no_ipc);
    let r = &result["result"];
    assert_eq!(r["structuredContent"], json!({"ok":true}));
    assert_eq!(r["content"][0]["text"], "OPCLook Live Monitor");
    let id = r["_meta"]["panel_id"].clone();
    assert_eq!(id.as_str().unwrap().len(), 32);
    id
}

#[test]
fn discovery_and_content_are_gated_by_the_exact_mime_type() {
    let mut s = enabled();
    let catalog = invoke(&mut s, "tools/list", json!({}), no_ipc);
    let list = catalog["result"]["tools"].as_array().unwrap();
    assert_eq!(list.len(), 14);
    for tool in list {
        let name = tool["name"].as_str().unwrap();
        let ui = &tool["_meta"]["ui"];
        assert_eq!(
            ui["visibility"],
            if name.starts_with("ui_") {
                json!(["app"])
            } else {
                json!(["model"])
            }
        );
        assert_eq!(ui.get("resourceUri").is_some(), name == "open_monitor");
        assert_eq!(tool["inputSchema"]["additionalProperties"], false);
    }
    let listed = invoke(&mut s, "resources/list", json!({}), no_ipc);
    assert_eq!(listed["result"]["resources"][0]["uri"], monitor::URI);
    let doc = invoke(
        &mut s,
        "resources/read",
        json!({"uri":monitor::URI}),
        no_ipc,
    );
    let contents = &doc["result"]["contents"][0];
    assert_eq!(contents["mimeType"], "text/html;profile=mcp-app");
    assert_eq!(contents["_meta"]["ui"]["csp"]["connectDomains"], json!([]));
    let html = contents["text"].as_str().unwrap();
    assert!(html.contains("Content-Security-Policy") && html.len() < 8 * 1024 * 1024);
    assert!(!html.contains("<script src="));
    assert_eq!(
        invoke(
            &mut s,
            "resources/read",
            json!({"uri":"file:///invalid"}),
            no_ipc
        )["error"]["code"],
        -32002
    );
    for ui in [json!({}), json!({"mimeTypes":["text/html"]}), Value::Null] {
        let init = invoke(
            &mut s,
            "initialize",
            json!({"capabilities":{"extensions":{"io.modelcontextprotocol/ui":ui}}}),
            no_ipc,
        );
        assert_eq!(init["result"]["capabilities"], json!({"tools":{}}));
        assert_eq!(
            invoke(&mut s, "tools/list", json!({}), no_ipc)["result"],
            crate::catalog::tools()
        );
        assert_eq!(
            invoke(
                &mut s,
                "resources/read",
                json!({"uri":monitor::URI}),
                no_ipc
            )["error"]["code"],
            -32601
        );
        for name in [
            "open_monitor",
            "get_selection",
            "ui_snapshot",
            "ui_browse",
            "ui_watch",
            "ui_sessions",
            "ui_select",
        ] {
            assert_eq!(
                call(&mut s, name, json!({}), "chat_a", no_ipc)["error"]["code"],
                -32602
            );
        }
    }
}

#[test]
fn handles_cannot_cross_chats_or_widen_operations() {
    let mut s = enabled();
    let p = panel(&mut s);
    assert_eq!(
        call(
            &mut s,
            "ui_sessions",
            json!({"panel_id":p}),
            "chat_b",
            no_ipc
        )["result"]["isError"],
        true
    );
    for (name, fields) in [
        ("ui_snapshot", json!({"op":"connect"})),
        ("ui_sessions", json!({"url":"opc.tcp://host"})),
        ("ui_browse", json!({"session":1,"epoch":"bad"})),
        (
            "ui_watch",
            json!({"session":1,"epoch":"abcdef0123456789","nodes":["x"],"write":true}),
        ),
        (
            "ui_select",
            json!({"session":1,"epoch":"abcdef0123456789","keys":[]}),
        ),
        (
            "ui_select",
            json!({"session":1,"epoch":"abcdef0123456789","keys":["1","1"]}),
        ),
        (
            "ui_snapshot",
            json!({"session":1,"epoch":"abcdef0123456789","keys":[2]}),
        ),
        (
            "ui_snapshot",
            json!({"session":1,"epoch":"abcdef0123456789","limit":101}),
        ),
    ] {
        let mut args = fields;
        args["panel_id"] = p.clone();
        assert_eq!(
            call(&mut s, name, args, "chat_a", no_ipc)["error"]["code"],
            -32602
        );
    }
    for code in ["ipc_access_denied", "timeout", "gui_not_running", "busy"] {
        let failed = call(
            &mut s,
            "ui_sessions",
            json!({"panel_id":p}),
            "chat_a",
            |_| Err(code),
        );
        assert_eq!(failed["result"]["structuredContent"]["error"], code);
    }
    for _ in 0..32 {
        panel(&mut s);
    }
    assert_eq!(
        call(
            &mut s,
            "ui_sessions",
            json!({"panel_id":p}),
            "chat_a",
            no_ipc
        )["result"]["isError"],
        true
    );
}

#[test]
fn selection_is_frozen_scoped_and_expires() {
    let mut s = enabled();
    let p = panel(&mut s);
    let args = json!({"panel_id":p,"session":4,"epoch":"abcdef0123456789","keys":["1"]});
    let result = call(&mut s, "ui_select", args.clone(), "chat_a", |r| {
        assert!(matches!(&r.op,Operation::UiSnapshot{session:4,keys,limit:1,..} if keys==&[1]));
        Ok(serde_json::to_vec(
            &json!({"ok":true,"data":{"session":4,"rows":[["1","<img>","18446744073709551615"]],
            "columns":["key","node","value"],"unrelated":"do not send"}}),
        )
        .unwrap())
    });
    let key = result["result"]["structuredContent"]["data"]["selection_id"].clone();
    assert_eq!(key.as_str().unwrap().len(), 32);
    assert!(!result.to_string().contains("18446744073709551615"));
    let get = json!({"selection_id":key});
    let denied = call(&mut s, "get_selection", get.clone(), "chat_b", no_ipc);
    assert_eq!(denied["result"]["isError"], true);
    let read = call(&mut s, "get_selection", get.clone(), "chat_a", |r| {
        assert!(matches!(
            &r.op,
            Operation::UiSnapshot {
                session: 4,
                limit: 0,
                ..
            }
        ));
        Ok(br#"{"ok":true,"data":{"total":400}}"#.to_vec())
    });
    let data = &read["result"]["structuredContent"]["data"];
    assert_eq!(data["rows"][0][2], "18446744073709551615");
    assert_eq!(data["untrusted_opc_data"], true);
    assert!(!read.to_string().contains("do not send"));
    let changed = call(&mut s, "get_selection", get.clone(), "chat_a", |_| {
        Err("session_changed")
    });
    assert_eq!(changed["result"]["isError"], true);
    let mismatch = call(&mut s, "ui_select", args, "chat_a", |_| {
        Ok(br#"{"ok":true,"data":{"session":4,"rows":[["2"]]}}"#.to_vec())
    });
    assert_eq!(mismatch["result"]["isError"], true);
    s.expire(std::time::Instant::now() + std::time::Duration::from_secs(601));
    assert_eq!(
        call(&mut s, "get_selection", get, "chat_a", no_ipc)["result"]["isError"],
        true
    );
}

// For CI environments where AF_UNIX is disallowed. This test-only adapter
// exercises both real codecs and GUI dispatch over child pipes. It is not
// built into opclook-cli. Production never falls back to another transport.
#[test]
#[ignore = "Driven by scripts/test-live-monitor.py --inbox"]
fn monitor_bridge() {
    use std::process::{Command, Stdio};
    let mut gui = Command::new(std::env::var_os("OPCLOOK_GUI_TEST").unwrap())
        .args([
            "--exact",
            "app::automation::tests::monitor_fixture",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("OPCLOOK_MONITOR_INBOX", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut writer = gui.stdin.take().unwrap();
    let mut reader = io::BufReader::new(gui.stdout.take().unwrap());
    let mut ready = String::new();
    while !ready.contains("OPCLOOK_FIXTURE_READY") {
        assert_ne!(
            reader.read_line(&mut ready).unwrap(),
            0,
            "GUI fixture failed: {ready}"
        );
    }
    println!("OPCLOOK_BRIDGE_READY");
    io::stdout().flush().unwrap();
    let mut out = io::stdout().lock();
    let status = crate::run(
        Ok(vec!["mcp".into()]),
        io::stdin().lock(),
        &mut out,
        &mut io::stderr(),
        |req| {
            let packet = crate::encode(req)?;
            writer.write_all(&packet).unwrap();
            writer.write_all(b"\n").unwrap();
            writer.flush().unwrap();
            let mut line = Vec::new();
            reader
                .by_ref()
                .take((opclook_control::MAX_RESPONSE + 1) as u64)
                .read_until(b'\n', &mut line)
                .unwrap();
            assert_eq!(line.pop(), Some(b'\n'));
            Ok(line)
        },
    )
    .unwrap();
    drop(writer);
    assert!(gui.wait().unwrap().success());
    assert_eq!(status, 0);
}
