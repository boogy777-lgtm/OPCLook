//! MCP Apps (SEP-1865). A view gets its handle through _meta, never via
//! model-visible text/structuredContent. Visibility is only discovery policy.
use super::*;
use opclook_control::{DEFAULT_TIMEOUT_MS, MAX_SELECTION, Operation, VERSION, valid_client};
use serde_json::{Map, Value};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

pub(super) const URI: &str = "ui://opclook/monitor";
const MIME: &str = "text/html;profile=mcp-app";
const UI: &str = "io.modelcontextprotocol/ui";
const HTML: &str = include_str!("../../monitor/index.html");
const CACHE_TIMEOUT_MS: u32 = 3_000;
const SELECTION_TTL: Duration = Duration::from_secs(600);
const MAX_SELECTION_BYTES: usize = 16 * 1024;
const MAX_ENTRIES: usize = 32;

struct Panel {
    id: String,
    owner: Option<String>,
}

struct Selection {
    id: String,
    owner: Option<String>,
    session: u64,
    epoch: String,
    created: Instant,
    sample: Box<RawValue>,
}

#[derive(Default)]
pub(super) struct State {
    pub(super) enabled: bool,
    panels: VecDeque<Panel>,
    selections: VecDeque<Selection>,
}

pub(super) fn resources() -> Value {
    json!({"resources":[{"uri":URI,"name":"OPCLook Live Monitor","mimeType":MIME,"size":HTML.len()}]})
}

pub(super) fn read(params: Option<&RawValue>, out: &mut impl Write, id: Id<'_>) -> io::Result<()> {
    #[derive(Deserialize)]
    struct Read {
        uri: String,
    }
    match params.and_then(|p| serde_json::from_str::<Read>(p.get()).ok()) {
        Some(r) if r.uri == URI => reply(
            out,
            id,
            json!({"contents":[{
                "uri":URI,"mimeType":MIME,"text":HTML,
                "_meta":{"ui":{"prefersBorder":false,"permissions":{},"csp":{
                    "connectDomains":[],"resourceDomains":[],"frameDomains":[],"baseUriDomains":[]
                }}}
            }]}),
        ),
        Some(_) => error(out, Some(id), -32002, "Resource not found"),
        None => error(out, Some(id), -32602, "Missing resource URI"),
    }
}

fn token() -> Result<String, &'static str> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| "random_unavailable")?;
    let n = u128::from_be_bytes(bytes);
    Ok(format!("{n:032x}"))
}

fn failure(out: &mut impl Write, id: Id<'_>, code: &str) -> io::Result<()> {
    reply(
        out,
        id,
        ToolResult {
            is_error: true,
            structured_content: Response::failed(code),
            content: [Text {
                r#type: "text",
                text: code,
            }],
        },
    )
}

impl State {
    pub(super) fn initialize(&mut self, params: Option<&RawValue>) -> Value {
        *self = Self::default();
        self.enabled = params
            .and_then(|p| serde_json::from_str::<Value>(p.get()).ok())
            .is_some_and(|p| {
                p["capabilities"]["extensions"][UI]["mimeTypes"]
                    .as_array()
                    .is_some_and(|types| types.iter().any(|t| t == MIME))
            });
        let mut caps = json!({"tools":{}});
        if self.enabled {
            caps["resources"] = json!({});
            caps["extensions"] = json!({(UI):{"mimeTypes":[MIME]}});
        }
        let mut init = json!({"protocolVersion":"2025-11-25","capabilities":caps,
               "serverInfo":{"name":"opclook","version":env!("CARGO_PKG_VERSION")}});
        if self.enabled {
            init["instructions"] = json!(
                "For interactive OPC monitoring call open_monitor({}) once. Never fetch the UI or poll. Only analyze a user-prepared selection_id via get_selection."
            );
        }
        init
    }

    pub(super) fn expire(&mut self, now: Instant) {
        self.selections
            .retain(|s| now.saturating_duration_since(s.created) < SELECTION_TTL);
    }

    pub(super) fn dispatch(
        &mut self,
        call: Call<'_>,
        out: &mut impl Write,
        id: Id<'_>,
        rpc: &mut impl FnMut(&Request) -> Bytes,
    ) -> io::Result<()> {
        self.expire(Instant::now());
        let client = call.meta.session;
        if client.as_deref().is_some_and(|s| !valid_client(s)) {
            return error(out, Some(id), -32602, "invalid_client");
        }
        let Ok(mut args) =
            serde_json::from_str::<Map<String, Value>>(call.arguments.map_or("{}", RawValue::get))
        else {
            return error(out, Some(id), -32602, "invalid_arguments");
        };
        match call.name.as_ref() {
            "open_monitor" if args.is_empty() => {
                let panel_id = match token() {
                    Ok(t) => t,
                    Err(e) => return failure(out, id, e),
                };
                if self.panels.len() >= MAX_ENTRIES {
                    self.panels.pop_front();
                }
                self.panels.push_back(Panel {
                    id: panel_id.clone(),
                    owner: client,
                });
                return reply(
                    out,
                    id,
                    json!({"isError":false,
                    "content":[{"type":"text","text":"OPCLook Live Monitor"}],
                    "structuredContent":{"ok":true},
                    "_meta":{"panel_id":panel_id}}),
                );
            }
            "get_selection" if args.len() == 1 => {
                let Some(key) = args.get("selection_id").and_then(Value::as_str) else {
                    return error(out, Some(id), -32602, "invalid_arguments");
                };
                let Some(selection) = self
                    .selections
                    .iter()
                    .find(|s| s.owner == client && s.id == key)
                else {
                    return failure(out, id, "selection_unavailable");
                };
                // Recheck the GUI generation even on a hit. Never silently
                // associate a frozen sample with reused session numbers.
                let check = rpc(&Request {
                    v: VERSION,
                    source: Source::Mcp,
                    client,
                    timeout_ms: CACHE_TIMEOUT_MS,
                    op: Operation::UiSnapshot {
                        session: selection.session,
                        epoch: selection.epoch.clone(),
                        offset: 0,
                        limit: 0,
                        keys: vec![],
                        filter: None,
                        quality: None,
                        sort: None,
                        desc: false,
                    },
                });
                let checked = Response::decode(&check);
                if let Some(e) = checked.error {
                    return failure(out, id, e);
                }
                if selection.created.elapsed() >= SELECTION_TTL {
                    return failure(out, id, "selection_unavailable");
                }
                // Direct tools consume text, Code Mode consumes structuredContent.
                // Both projections are limited to the exact same frozen sample.
                return reply(
                    out,
                    id,
                    json!({"isError":false,"content":[{"type":"text","text":selection.sample.get()}],
                    "structuredContent":{"ok":true,"data":&selection.sample}}),
                );
            }
            "open_monitor" | "get_selection" => {
                return error(out, Some(id), -32602, "invalid_arguments");
            }
            _ => {}
        }
        let Some(Value::String(panel)) = args.remove("panel_id") else {
            return error(out, Some(id), -32602, "missing_panel");
        };
        if !self
            .panels
            .iter()
            .any(|p| p.id == panel && p.owner == client)
        {
            return failure(out, id, "panel_expired");
        }
        let request = match ui_request(&call.name, args, client) {
            Ok(r) => r,
            Err(e) => return error(out, Some(id), -32602, e),
        };
        let packet = rpc(&request);
        let result = Response::decode(&packet);
        if call.name == "ui_select" && result.ok {
            return match self.capture(request, result.data) {
                Ok(data) => reply(
                    out,
                    id,
                    json!({"isError":false,"content":[{"type":"text","text":"selection_ready"}],
                    "structuredContent":{"ok":true,"data":data}}),
                ),
                Err(code) => failure(out, id, code),
            };
        }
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

    fn capture(
        &mut self,
        request: Request,
        data: Option<&RawValue>,
    ) -> Result<Value, &'static str> {
        let Operation::UiSnapshot {
            session,
            epoch,
            keys,
            ..
        } = request.op
        else {
            return Err("invalid_selection");
        };
        let raw = data.ok_or("invalid_response")?;
        let mut page: Value = serde_json::from_str(raw.get()).map_err(|_| "invalid_response")?;
        let rows = page["rows"].as_array().ok_or("invalid_response")?;
        if page["session"].as_u64() != Some(session)
            || rows.len() != keys.len()
            || !keys.iter().all(|k| {
                rows.iter()
                    .any(|row| row.get(0).and_then(Value::as_str) == Some(k.to_string().as_str()))
            })
        {
            return Err("watch_changed");
        }
        // Allow-list the selected projection only, never totals, extra pages,
        // browse results or server-supplied free-form instructions.
        let frozen = json!({"session":session,"untrusted_opc_data":true,
                          "columns":page["columns"].take(),"rows":page["rows"].take()});
        let sample = serde_json::value::to_raw_value(&frozen).map_err(|_| "invalid_response")?;
        if sample.get().len() > MAX_SELECTION_BYTES {
            return Err("selection_too_large");
        }
        let id = token()?;
        if self.selections.len() >= MAX_ENTRIES {
            self.selections.pop_front();
        }
        self.selections.push_back(Selection {
            id: id.clone(),
            owner: request.client,
            session,
            epoch,
            created: Instant::now(),
            sample,
        });
        Ok(json!({"selection_id":id,"count":keys.len(),"ttl_seconds":SELECTION_TTL.as_secs()}))
    }
}

// Decode only the allow-listed app verbs. The caller cannot supply a raw
// operation, use connect/write, or ask ui_select for an unfiltered snapshot.
fn ui_request(
    name: &str,
    mut args: Map<String, Value>,
    client: Option<String>,
) -> Result<Request, &'static str> {
    let timeout_ms = match args.remove("timeout_ms") {
        None if matches!(name, "ui_snapshot" | "ui_sessions") => CACHE_TIMEOUT_MS,
        None => DEFAULT_TIMEOUT_MS,
        Some(v) => v
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or("invalid_timeout")?,
    };
    if args.contains_key("op") {
        return Err("invalid_arguments");
    }
    let op = match name {
        "ui_select" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Select {
                session: u64,
                epoch: String,
                keys: Vec<String>,
            }
            let s: Select =
                serde_json::from_value(Value::Object(args)).map_err(|_| "invalid_selection")?;
            if !(1..=MAX_SELECTION).contains(&s.keys.len()) {
                return Err("invalid_selection");
            }
            let keys = s
                .keys
                .iter()
                .map(|key| {
                    key.parse::<u64>()
                        .ok()
                        .filter(|n| n.to_string() == *key)
                        .ok_or("invalid_selection")
                })
                .collect::<Result<Vec<_>, _>>()?;
            Operation::UiSnapshot {
                session: s.session,
                epoch: s.epoch,
                limit: keys.len() as u16,
                keys,
                offset: 0,
                filter: None,
                quality: None,
                sort: None,
                desc: false,
            }
        }
        "ui_sessions" if args.is_empty() => Operation::UiSessions,
        "ui_browse" | "ui_watch" | "ui_snapshot" if !args.contains_key("keys") => {
            args.insert("op".into(), Value::String(name.into()));
            serde_json::from_value(Value::Object(args)).map_err(|_| "invalid_arguments")?
        }
        _ => return Err("invalid_arguments"),
    };
    let request = Request {
        v: VERSION,
        source: Source::Mcp,
        client,
        timeout_ms,
        op,
    };
    request.validate()?;
    Ok(request)
}
