//! MCP stdio. The GUI owns all state. Only tools/call opens a local IPC request.
use serde::{Deserialize, Serialize};
use serde_json::{json, value::RawValue};
use std::borrow::Cow;
use std::io::{self, BufRead, Read, Write};

use super::{Bytes, Response, args::Args};
use opclook_control::{MAX_REQUEST, Request, Source};

#[derive(Deserialize)]
struct Message<'a> {
    #[serde(borrow)]
    jsonrpc: Cow<'a, str>,
    #[serde(borrow)]
    method: Cow<'a, str>,
    #[serde(borrow)]
    id: Option<Id<'a>>,
    #[serde(borrow)]
    params: Option<&'a RawValue>,
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum Id<'a> {
    Number(i64),
    Text(#[serde(borrow)] Cow<'a, str>),
}

#[derive(Serialize)]
struct Reply<'a, T> {
    jsonrpc: &'static str,
    id: Id<'a>,
    result: T,
}

fn reply(out: &mut impl Write, id: Id<'_>, result: impl Serialize) -> io::Result<()> {
    super::write_json(
        out,
        &Reply {
            jsonrpc: "2.0",
            id,
            result,
        },
    )
}

fn error(out: &mut impl Write, id: Option<Id<'_>>, code: i32, message: &str) -> io::Result<()> {
    super::write_json(
        out,
        &json!({
            "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message }
        }),
    )
}

#[derive(Deserialize)]
struct Call<'a> {
    #[serde(borrow)]
    name: Cow<'a, str>,
    #[serde(default)]
    arguments: Args,
    #[serde(rename = "_meta", default)]
    meta: Meta,
}

#[derive(Default, Deserialize)]
struct Meta {
    #[serde(rename = "ai.opencode/sessionID")]
    session: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ToolResult<'a, T> {
    is_error: bool,
    structured_content: T,
    content: [Text<'a>; 1],
}

#[derive(Serialize)]
struct Text<'a> {
    r#type: &'static str,
    text: &'a str,
}

fn handle(
    line: &[u8],
    out: &mut impl Write,
    rpc: &mut impl FnMut(&Request) -> Bytes,
) -> io::Result<()> {
    let request = match serde_json::from_slice::<Message>(line) {
        Ok(request) if request.jsonrpc == "2.0" => request,
        Err(err) if err.is_syntax() || err.is_eof() => {
            return error(out, None, -32700, "Parse error");
        }
        _ => return error(out, None, -32600, "Invalid Request"),
    };
    // JSON-RPC notifications (including notifications/initialized) have no
    // response and must never be treated as permission to invoke a tool.
    let Some(id) = request.id else { return Ok(()) };
    match request.method.as_ref() {
        "initialize" => reply(
            out,
            id,
            json!({
                "protocolVersion": "2025-11-25",
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "opclook", "version": env!("CARGO_PKG_VERSION") }
            }),
        ),
        "ping" => reply(out, id, json!({})),
        "tools/list" => reply(out, id, super::catalog::tools()),
        "tools/call" => {
            let Some(call) = request
                .params
                .and_then(|raw| serde_json::from_str::<Call>(raw.get()).ok())
            else {
                return error(out, Some(id), -32602, "Invalid tool call");
            };
            let request = match call
                .arguments
                .request(&call.name, Source::Mcp, call.meta.session)
            {
                Ok(request) => request,
                Err(code) => return error(out, Some(id), -32602, code),
            };
            let packet = rpc(&request);
            let result = Response::decode(&packet);
            // Code Mode consumes structuredContent directly. Do not duplicate
            // the entire watch list in a second model-facing text block.
            reply(
                out,
                id,
                ToolResult {
                    is_error: !result.ok,
                    content: [Text {
                        r#type: "text",
                        text: result.error.unwrap_or("ok"),
                    }],
                    structured_content: result,
                },
            )
        }
        // OpenCode's automatic protocol probe falls back to initialize.
        _ => error(out, Some(id), -32601, "Method not found"),
    }
}

pub fn serve(
    mut input: impl BufRead,
    out: &mut impl Write,
    mut rpc: impl FnMut(&Request) -> Bytes,
) -> io::Result<()> {
    let mut line = Vec::new();
    loop {
        line.clear();
        // Bound memory even for a peer that never sends a line terminator.
        let size = input
            .by_ref()
            .take(MAX_REQUEST as u64 + 1)
            .read_until(b'\n', &mut line)?;
        if size == 0 {
            return Ok(());
        }
        if size > MAX_REQUEST {
            if !line.ends_with(b"\n") {
                input.skip_until(b'\n')?;
            }
            error(out, None, -32600, "Request too large")?;
            continue;
        }
        handle(&line, out, &mut rpc)?;
    }
}
