//! Both front ends construct the same restricted set of GUI requests.
use opclook_control::{
    DEFAULT_LIMIT, DEFAULT_TIMEOUT_MS, MAX_LIMIT, MAX_TIMEOUT_MS, MIN_TIMEOUT_MS, Operation,
    Request, Source, VERSION,
};
use serde::Deserialize;
use std::net::IpAddr;

pub fn help() -> String {
    format!(
        "\
opclook-cli — read-only local client for a running OPCLook GUI

Usage: opclook-cli [--timeout-ms N] COMMAND
  ping
  sessions
  network [--adapter GUID [--ip IP]]
  connect URL [--adapter GUID --ip IP] [--folder NODE]
  browse SESSION [NODE] [--limit N]
  inspect SESSION [--filter TEXT] [--issues] [--limit N]
  watch SESSION (NODE... | --folder NODE) [--limit N]
  read SESSION NODE... [--limit N]
  mcp                        Serve MCP over stdio
  --help | --version

network refreshes the GUI adapter list. connect opens an OPC UA session.
watch and read add items to the GUI and return their first values.
Default timeout {DEFAULT_TIMEOUT_MS} ms ({MIN_TIMEOUT_MS}..{MAX_TIMEOUT_MS}). Limit 0..{MAX_LIMIT} (default {DEFAULT_LIMIT}, 0 for totals).
Output is JSON. Exit 3 means the GUI is not running. No automatic startup.
"
    )
}

type Parsed<T> = Result<T, &'static str>;

// Consume only the fields supported by this operation. Reject stray arguments
// instead of silently turning an explicit binding or filter into a default.
#[derive(Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Args {
    timeout_ms: Option<u32>,
    session: Option<u64>,
    adapter: Option<String>,
    ip: Option<IpAddr>,
    url: Option<String>,
    folder: Option<String>,
    node: Option<String>,
    nodes: Option<Vec<String>>,
    limit: Option<u16>,
    filter: Option<String>,
    issues: Option<bool>,
}

impl Args {
    pub fn request(
        mut self,
        name: &str,
        source: Source,
        client: Option<String>,
    ) -> Parsed<Request> {
        let timeout_ms = self.timeout_ms.take().unwrap_or(DEFAULT_TIMEOUT_MS);
        let op = match name {
            "ping" => Operation::Ping,
            "sessions" => Operation::Sessions,
            "network" => Operation::Network {
                adapter: self.adapter.take(),
                ip: self.ip.take(),
            },
            "connect" => Operation::Connect {
                url: self.url.take().ok_or("missing_url")?,
                adapter: self.adapter.take(),
                ip: self.ip.take(),
                folder: self.folder.take(),
            },
            "browse" => Operation::Browse {
                session: self.session.take().ok_or("missing_session")?,
                node: self.node.take(),
                limit: self.limit.take().unwrap_or(DEFAULT_LIMIT),
            },
            "inspect" => Operation::Inspect {
                session: self.session.take().ok_or("missing_session")?,
                filter: self.filter.take(),
                issues: self.issues.take().unwrap_or(false),
                limit: self.limit.take().unwrap_or(DEFAULT_LIMIT),
            },
            "watch" => Operation::Watch {
                session: self.session.take().ok_or("missing_session")?,
                nodes: self.nodes.take().unwrap_or_default(),
                folder: self.folder.take(),
                limit: self.limit.take().unwrap_or(DEFAULT_LIMIT),
            },
            _ => return Err("unknown_command"),
        };
        if self != Self::default() {
            return Err("unexpected_argument");
        }
        let request = Request {
            v: VERSION,
            source,
            client,
            timeout_ms,
            op,
        };
        request.validate()?;
        Ok(request)
    }
}

pub fn cli(mut args: impl Iterator<Item = String>, client: Option<String>) -> Parsed<Request> {
    let mut fields = Args::default();
    let mut name = args.next().ok_or("missing_command")?;
    if name == "--timeout-ms" {
        fields.timeout_ms = Some(parse_value(args.next())?);
        name = args.next().ok_or("missing_command")?;
    }
    let name = match name.as_str() {
        "connect" => {
            fields.url = Some(value(args.next())?);
            "connect"
        }
        command @ ("browse" | "inspect" | "watch" | "read") => {
            fields.session = Some(parse_value(args.next())?);
            command
        }
        command => command,
    };
    let mut options = true;
    while let Some(arg) = args.next() {
        if options && arg.starts_with("--") {
            match arg.as_str() {
                "--" => options = false,
                "--adapter" if fields.adapter.is_none() => {
                    fields.adapter = Some(value(args.next())?)
                }
                "--ip" if fields.ip.is_none() => fields.ip = Some(parse_value(args.next())?),
                "--limit" if fields.limit.is_none() => {
                    fields.limit = Some(parse_value(args.next())?)
                }
                "--filter" if fields.filter.is_none() => fields.filter = Some(value(args.next())?),
                "--folder" if fields.folder.is_none() && name != "read" => {
                    fields.folder = Some(value(args.next())?)
                }
                "--issues" if fields.issues.is_none() => fields.issues = Some(true),
                _ => return Err("unexpected_argument"),
            }
        } else {
            match name {
                "browse" if fields.node.is_none() => fields.node = Some(arg),
                "watch" | "read" => fields.nodes.get_or_insert_default().push(arg),
                _ => return Err("unexpected_argument"),
            }
        }
    }
    fields.request(
        if name == "read" { "watch" } else { name },
        Source::Cli,
        client,
    )
}

fn value(arg: Option<String>) -> Parsed<String> {
    arg.filter(|value| !value.starts_with("--"))
        .ok_or("missing_value")
}

fn parse_value<T: std::str::FromStr>(arg: Option<String>) -> Parsed<T> {
    value(arg)?.parse().map_err(|_| "invalid_value")
}
