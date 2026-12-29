use super::*;
use opclook_control::{DEFAULT_LIMIT, MAX_NODES};
use serde_json::{Value, json};

fn tokens(args: &[&str]) -> impl Iterator<Item = String> {
    args.iter().map(|arg| arg.to_string())
}

fn parse(args: &[&str]) -> Result<Request, &'static str> {
    args::cli(tokens(args), None)
}

fn success() -> Bytes {
    Ok(br#"{"ok":true,"data":{"session":42}}"#.to_vec())
}

fn lines(bytes: Vec<u8>) -> Vec<Value> {
    String::from_utf8(bytes)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn run_cli(args: &[&str], rpc: impl FnMut(&Request) -> Bytes) -> (u8, Vec<u8>, Vec<u8>) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run(
        Ok(tokens(args).collect()),
        io::empty(),
        &mut out,
        &mut err,
        rpc,
    )
    .unwrap();
    (code, out, err)
}

#[test]
fn help_and_version_are_available_offline() {
    for command in ["--help", "--version"] {
        let (code, out, err) = run_cli(&[command], |_| panic!("unexpected IPC"));
        assert_eq!(code, 0);
        assert!(out.starts_with(b"opclook-cli"));
        assert!(err.is_empty());
    }
}

#[test]
fn cli_and_monitor_advertise_the_bounds_enforced_by_control() {
    use opclook_control::{MAX_FILTER_BYTES, MAX_NODE_BYTES, MAX_TIMEOUT_MS, MIN_TIMEOUT_MS};

    let catalog = catalog::monitor_tools("ui://test");
    let tools = catalog["tools"].as_array().unwrap();
    let properties = |name: &str| {
        let tool = tools.iter().find(|t| t["name"] == name).unwrap();
        &tool["inputSchema"]["properties"]
    };
    let default = parse(&["ping"]).unwrap().timeout_ms;
    assert_eq!(properties("ping")["timeout_ms"]["default"], default);
    for name in ["inspect", "ui_snapshot"] {
        let fields = properties(name);
        assert_eq!(fields["filter"]["maxLength"], MAX_FILTER_BYTES);
        assert!(
            fields["filter"]["description"]
                .as_str()
                .unwrap()
                .contains(&format!("{MAX_FILTER_BYTES} UTF-8 bytes"))
        );
        assert_eq!(fields["timeout_ms"]["minimum"], MIN_TIMEOUT_MS);
        assert_eq!(fields["timeout_ms"]["maximum"], MAX_TIMEOUT_MS);
    }
    for name in ["browse", "ui_browse"] {
        assert_eq!(properties(name)["node"]["maxLength"], MAX_NODE_BYTES);
    }
    for ms in [MIN_TIMEOUT_MS, MAX_TIMEOUT_MS] {
        assert!(parse(&["--timeout-ms", &ms.to_string(), "ping"]).is_ok());
    }
    let filter = "я".repeat(MAX_FILTER_BYTES / 2);
    assert!(parse(&["inspect", "1", "--filter", &filter]).is_ok());
    assert!(parse(&["inspect", "1", "--filter", &(filter + "я")]).is_err());
}

#[test]
fn no_gui_takes_precedence_even_for_obsolete_commands_and_mcp() {
    for args in [
        vec![],
        vec!["mcp"],
        vec!["sessions"],
        vec!["--ua", "server", "write"],
        vec!["watch"],
    ] {
        let (code, out, err) = run_cli(&args, |_| Err("gui_not_running"));
        assert_eq!(code, 3);
        let expected = vec![json!({"ok":false, "error":"gui_not_running"})];
        if args == ["mcp"] {
            assert!(out.is_empty());
            assert_eq!(lines(err), expected);
        } else {
            assert!(err.is_empty());
            assert_eq!(lines(out), expected);
        }
    }
}

#[test]
fn cli_issues_exactly_one_validated_request_and_preserves_numbers() {
    let mut calls = 0;
    let (code, out, err) = run_cli(&["read", "42", "a", "b", "--limit", "0"], |request| {
        calls += 1;
        assert_eq!(request.source, Source::Cli);
        assert_eq!(request.v, VERSION);
        assert_eq!(request.timeout_ms, 15_000);
        assert!(
            matches!(&request.op, Operation::Watch { session:42, nodes, folder:None, limit:0 }
            if nodes == &["a", "b"])
        );
        Ok(br#"{"ok":true,"data":{"value":"18446744073709551615"}}"#.to_vec())
    });
    assert_eq!(calls, 1);
    assert_eq!(code, 0);
    assert!(err.is_empty());
    assert_eq!(lines(out)[0]["data"]["value"], "18446744073709551615");
}

#[test]
fn no_fallback_on_transport_or_gui_errors() {
    for (packet, expected) in [
        (Err("timeout"), "timeout"),
        (
            Ok(br#"{"ok":false,"error":"unknown_session"}"#.to_vec()),
            "unknown_session",
        ),
        (Ok(b"{bad".to_vec()), "invalid_response"),
        (
            Ok(b"{\"ok\":true,\"data\":[1,\n2]}".to_vec()),
            "invalid_response",
        ),
        (Ok(vec![b' '; MAX_RESPONSE + 1]), "invalid_response"),
    ] {
        let mut once = Some(packet);
        let (code, out, _) = run_cli(&["sessions"], |_| once.take().unwrap());
        assert_eq!(code, 1);
        assert_eq!(lines(out), [json!({"ok":false,"error":expected})]);
    }
}

#[test]
fn adapter_resolution_and_recursive_ua_connect_remain_single_operations() {
    let adapter = "{f94c23ea-ab4b-46c1-8dcb-8894a714008f}";
    let probe = parse(&["network", "--adapter", adapter]).unwrap();
    assert!(
        matches!(probe.op, Operation::Network { adapter:Some(key), ip:None } if key == adapter)
    );
    let connect = args::cli(
        tokens(&[
            "--timeout-ms",
            "20000",
            "connect",
            "opc.tcp://192.0.2.2:4840",
            "--adapter",
            adapter,
            "--ip",
            "192.0.2.1",
            "--folder",
            "ns=2;s=Plant",
        ]),
        Some("ses_7".into()),
    )
    .unwrap();
    assert_eq!(connect.timeout_ms, 20_000);
    assert_eq!(connect.client.as_deref(), Some("ses_7"));
    assert!(matches!(connect.op, Operation::Connect {
        adapter:Some(key), ip:Some(ip), folder:Some(folder), ..
    } if key == adapter && ip.to_string() == "192.0.2.1" && folder == "ns=2;s=Plant"));
}

#[test]
fn browse_inspect_and_folder_watch_support_bounds() {
    assert!(matches!(
        parse(&["browse", "1", "ns=2;s=A"]).unwrap().op,
        Operation::Browse {
            session: 1,
            node: Some(_),
            limit: DEFAULT_LIMIT
        }
    ));
    assert!(
        matches!(parse(&["inspect","3","--issues","--limit","1","--filter","Pump"]).unwrap().op,
        Operation::Inspect { session:3, limit:1, issues:true, filter:Some(text) } if text == "Pump")
    );
    assert!(
        matches!(parse(&["watch","4","--folder","Plant"]).unwrap().op,
        Operation::Watch { session:4, folder:Some(_), nodes, .. } if nodes.is_empty())
    );
}

#[test]
fn malformed_cli_input_cannot_change_gui_state() {
    for args in [
        vec!["write", "1", "tag", "bool", "true"],
        vec!["--timeout-ms", "60001", "ping"],
        vec!["connect", "opc.tcp://user:pass@host"],
        vec!["connect", "opc.tcp://host", "--adapter", "A"],
        vec!["network", "--ip", "192.0.2.1"],
        vec!["network", "--ip", "invalid"],
        vec!["sessions", "--issues"],
        vec!["browse", "0"],
        vec!["watch", "1", "A", "--folder", "B"],
        vec!["read", "1", "--folder", "B"],
        vec!["inspect", "1", "--limit", "101"],
        vec!["inspect", "1", "--limit", "1", "--limit", "2"],
    ] {
        let (code, out, _) = run_cli(&args, |request| {
            assert!(matches!(request.op, Operation::Ping));
            success()
        });
        assert_eq!(code, 2, "{args:?}");
        assert_eq!(lines(out)[0]["ok"], false);
    }
    let mut too_many = vec!["watch", "1"];
    too_many.extend(std::iter::repeat_n("a", MAX_NODES + 1));
    assert!(parse(&too_many).is_err());
    assert!(arguments(std::iter::once("a".repeat(MAX_REQUEST + 1).into())).is_err());
}

fn serve(input: &[u8], rpc: impl FnMut(&Request) -> Bytes) -> Vec<Value> {
    let mut out = Vec::new();
    mcp::serve(input, &mut out, rpc).unwrap();
    lines(out)
}

#[test]
fn mcp_legacy_handshake_and_discovery_need_only_startup_ping() {
    let input = br#"{"jsonrpc":"2.0","id":0,"method":"server/discover"}
{"jsonrpc":"2.0","id":"abc","method":"initialize","params":{"protocolVersion":"2025-11-25"}}
{"jsonrpc":"2.0","method":"notifications/initialized"}
{"jsonrpc":"2.0","id":2,"method":"tools/list"}
{"jsonrpc":"2.0","id":3,"method":"ping"}
"#;
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut calls = 0;
    let code = run(
        Ok(vec!["mcp".to_string()]),
        &input[..],
        &mut out,
        &mut err,
        |request| {
            calls += 1;
            assert!(matches!(request.op, Operation::Ping));
            assert_eq!(request.source, Source::Mcp);
            assert_eq!(request.timeout_ms, 1_000);
            success()
        },
    )
    .unwrap();
    assert_eq!(calls, 1);
    assert_eq!(code, 0);
    assert!(err.is_empty());
    let output = lines(out);
    assert_eq!(output.len(), 4);
    assert_eq!(output[0]["error"]["code"], -32601);
    assert_eq!(output[1]["id"], "abc");
    assert_eq!(output[1]["result"]["protocolVersion"], "2025-11-25");
    let tools = output[2]["result"]["tools"].as_array().unwrap();
    let names: Vec<_> = tools
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "ping", "sessions", "network", "connect", "browse", "inspect", "watch"
        ]
    );
    for tool in tools {
        assert_eq!(tool["inputSchema"]["additionalProperties"], false);
        assert_eq!(tool["outputSchema"]["type"], "object");
    }
    assert_eq!(output[3]["result"], json!({}));
}

#[test]
fn mcp_forwards_session_metadata_and_recovers_after_gui_restart() {
    let input = br#"{"jsonrpc":"2.0","id":"one","method":"tools/call","params":{"name":"connect","arguments":{"url":"opc.tcp://localhost:4840","folder":"Plant"},"_meta":{"ai.opencode/sessionID":"ses_42","other":"ignore"}}}
{"jsonrpc":"2.0","id":"two","method":"tools/call","params":{"name":"sessions"}}
{"jsonrpc":"2.0","id":"three","method":"tools/call","params":{"name":"inspect","arguments":{"session":42,"issues":true,"limit":0}}}
"#;
    let mut calls = 0;
    let output = serve(input, |request| {
        calls += 1;
        assert_eq!(request.source, Source::Mcp);
        match calls {
            1 => {
                assert_eq!(request.client.as_deref(), Some("ses_42"));
                assert!(
                    matches!(&request.op, Operation::Connect {folder:Some(name),..} if name == "Plant")
                );
                success()
            }
            2 => Err("gui_not_running"),
            3 => {
                assert!(request.client.is_none());
                assert!(matches!(
                    request.op,
                    Operation::Inspect {
                        session: 42,
                        issues: true,
                        limit: 0,
                        ..
                    }
                ));
                success()
            }
            _ => panic!("unexpected extra IPC"),
        }
    });
    assert_eq!(calls, 3);
    assert_eq!(
        output[0]["result"]["structuredContent"]["data"]["session"],
        42
    );
    assert_eq!(output[1]["result"]["isError"], true);
    assert_eq!(
        output[1]["result"]["structuredContent"]["error"],
        "gui_not_running"
    );
    assert_eq!(output[2]["result"]["isError"], false);
}

#[test]
fn mcp_rejects_bad_calls_and_silently_ignores_notifications() {
    let input = br#"{"jsonrpc":"2.0","method":"tools/call","params":{"name":"sessions"}}
{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"write","arguments":{}}}
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"connect","arguments":{"url":"opc.tcp://host","trust":true}}}
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"watch","arguments":{"session":1,"nodes":["A"],"folder":"B"}}}
{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"sessions","_meta":{"ai.opencode/sessionID":"forged\nmarker"}}}
{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"network","arguments":{"op":"write"}}}
"#;
    let output = serve(input, |_| panic!("unexpected IPC"));
    assert_eq!(output.len(), 5);
    for (index, response) in output.iter().enumerate() {
        assert_eq!(response["error"]["code"], -32602);
        assert_eq!(response["id"], index + 1);
    }
}

#[test]
fn oversized_and_invalid_lines_do_not_corrupt_the_next_rpc() {
    let mut input = vec![b'x'; MAX_REQUEST * 4];
    input.extend_from_slice(b"\n{\n\xff\n{\"id\":12,\"jsonrpc\":\"2.0\",\"method\":\"ping\"}\r\n");
    let output = serve(&input, |_| panic!("unexpected IPC"));
    assert_eq!(output.len(), 4);
    assert_eq!(output[0]["error"]["code"], -32600);
    assert_eq!(output[1]["error"]["code"], -32700);
    assert_eq!(output[2]["error"]["code"], -32700);
    assert_eq!(output[3]["id"], 12);
}

#[test]
fn oversize_after_json_escaping_is_not_sent_over_ipc() {
    // The total argv fits in the local budget. Encoding each backslash twice
    // pushes the packet past the wire budget before transport::call.
    let mut args = vec!["watch".to_owned(), "1".to_owned()];
    args.extend(std::iter::repeat_n("\\".repeat(2048), 17));
    let mut probes = 0;
    let mut out = Vec::new();
    let code = run(
        Ok(args),
        io::empty(),
        &mut out,
        &mut Vec::new(),
        |request| {
            if matches!(request.op, Operation::Ping) {
                probes += 1;
                return Err("gui_not_running");
            }
            encode(request)
        },
    )
    .unwrap();
    assert_eq!(probes, 1);
    assert_eq!(code, 3);
}

#[global_allocator]
static ALLOC: &stats_alloc::StatsAlloc<std::alloc::System> = &stats_alloc::INSTRUMENTED_SYSTEM;

// Run alone: the allocator is process-wide. The IPC input and stdout buffer
// already exist. This isolates the cost of forwarding the response body.
#[test]
#[ignore = "run separately with --test-threads=1"]
fn response_forwarding_allocations() {
    let mut baseline = None;
    for count in [1, 100] {
        let row = json!([42, "ns=2;s=Pump", "good", 0, "18446744073709551615", "u64"]);
        let expected = json!({"ok":true,"data":{"rows":vec![row;count]}});
        let bytes = serde_json::to_vec(&expected).unwrap();
        let mut output = Vec::with_capacity(bytes.len() + 1);
        let input = Ok(bytes);
        let region = stats_alloc::Region::new(ALLOC);
        let result = Response::decode(&input);
        write_json(&mut output, &result).unwrap();
        let change = region.change();
        eprintln!(
            "{count} rows: {} allocations, {} reallocations, {} bytes",
            change.allocations, change.reallocations, change.bytes_allocated
        );
        assert!(result.ok);
        assert_eq!(serde_json::from_slice::<Value>(&output).unwrap(), expected);
        let cost = (
            change.allocations,
            change.reallocations,
            change.bytes_allocated,
        );
        assert!(change.allocations <= 1 && change.reallocations == 0);
        assert_eq!(*baseline.get_or_insert(cost), cost);
    }
}
