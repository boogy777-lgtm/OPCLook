//! Discovery only. No schema construction or JSON trees on the call path.
use opclook_control::{DEFAULT_LIMIT, MAX_LIMIT, MAX_NODES};
use serde_json::{Value, json};

pub fn tools() -> Value {
    let session = json!({"type":"integer", "minimum":1});
    let text = json!({"type":"string", "minLength":1, "maxLength":2048});
    let adapter = json!({"type":"string", "maxLength":38, "description":"GUI adapter GUID"});
    let ip = json!({"type":"string", "description":"Address on that adapter"});
    let limit = json!({"type":"integer", "minimum":0, "maximum":MAX_LIMIT, "default":DEFAULT_LIMIT,
        "description":"Maximum rows, 0 for totals only"});
    let mut tools = Vec::new();
    let mut tool = |name: &str,
                    description: &str,
                    mut properties: Value,
                    required: &[&str],
                    read_only: bool| {
        properties["timeout_ms"] =
            json!({"type":"integer", "minimum":1000, "maximum":60000, "default":15000});
        tools.push(json!({
            "name": name,
            "description": description,
            "inputSchema": {"type":"object", "properties":properties,
                "required":required, "additionalProperties":false},
            "outputSchema": {"type":"object", "properties":{
                "ok":{"type":"boolean"}, "data":{}, "error":{"type":"string"}
            }, "required":["ok"]},
            "annotations": {"readOnlyHint":read_only, "destructiveHint":false}
        }));
    };
    tool("ping", "Check the running GUI.", json!({}), &[], true);
    tool(
        "sessions",
        "List GUI sessions and identifiers.",
        json!({}),
        &[],
        true,
    );
    tool(
        "network",
        "Refresh GUI adapters. Resolve an optional adapter, with IP if ambiguous.",
        json!({"adapter":adapter,"ip":ip}),
        &[],
        false,
    );
    tool(
        "connect",
        "Connect OPC UA in the GUI and optionally watch a folder recursively. Use adapter and ip together, or the GUI selection.",
        json!({"url":text,"adapter":adapter,"ip":ip,"folder":text}),
        &["url"],
        false,
    );
    tool(
        "browse",
        "List children of a GUI session node, or roots.",
        json!({"session":session,"node":text,"limit":limit}),
        &["session"],
        true,
    );
    tool(
        "inspect",
        "Summarize GUI watch values. Set issues to true for exceptions.",
        json!({"session":session,"filter":{"type":"string","maxLength":256},
            "issues":{"type":"boolean"},"limit":limit}),
        &["session"],
        true,
    );
    tool(
        "watch",
        "Add nodes or one recursive folder to the GUI watch list and return first values.",
        json!({"session":session,"nodes":{"type":"array","minItems":1,"maxItems":MAX_NODES,
            "items":text},"folder":text,"limit":limit}),
        &["session"],
        false,
    );
    json!({"tools": tools})
}
