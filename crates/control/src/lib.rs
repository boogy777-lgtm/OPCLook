//! Versioned, bounded commands. No GUI, OPC, runtime or settings dependencies.
#![forbid(unsafe_code)]
use serde::{Deserialize, Serialize};
use std::net::IpAddr;

pub mod transport;

pub const MAX_REQUEST: usize = 64 * 1024;
pub const MAX_RESPONSE: usize = 256 * 1024;
pub const VERSION: u8 = 1;
pub const MIN_TIMEOUT_MS: u32 = 1_000;
pub const DEFAULT_TIMEOUT_MS: u32 = 15_000;
pub const MAX_TIMEOUT_MS: u32 = 60_000;
// Text budgets are UTF-8 bytes on the wire, including for non-ASCII identifiers.
pub const MAX_NODE_BYTES: usize = 2048;
pub const MAX_URL_BYTES: usize = 2048;
pub const MAX_FILTER_BYTES: usize = 256;
pub const MAX_ADAPTER_BYTES: usize = 38;
pub const MAX_LISTED_SESSIONS: usize = 100;
pub const DEFAULT_LIMIT: u16 = 20;
pub const MAX_LIMIT: u16 = 100;
pub const MAX_NODES: usize = 128;
pub const MAX_SELECTION: usize = 12;
pub const MAX_UI_SESSION: u64 = (1 << 53) - 1;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Cli,
    Mcp,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub v: u8,
    pub source: Source,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client: Option<String>,
    pub timeout_ms: u32,
    pub op: Operation,
}

fn default_limit() -> u16 {
    DEFAULT_LIMIT
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Operation {
    // Separate wire variants keep legacy tools strict. All app operations on
    // a specific session must bind to a generation returned by UiSessions.
    UiSessions,
    UiBrowse {
        session: u64,
        epoch: String,
        node: Option<String>,
        #[serde(default)]
        offset: u32,
        #[serde(default = "default_limit")]
        limit: u16,
    },
    UiWatch {
        session: u64,
        epoch: String,
        #[serde(default)]
        nodes: Vec<String>,
        folder: Option<String>,
        #[serde(default)]
        limit: u16,
    },
    UiSnapshot {
        session: u64,
        epoch: String,
        #[serde(default)]
        offset: u32,
        #[serde(default = "default_limit")]
        limit: u16,
        #[serde(default)]
        keys: Vec<u64>,
        filter: Option<String>,
        quality: Option<String>,
        sort: Option<String>,
        #[serde(default)]
        desc: bool,
    },
    Ping,
    Sessions,
    Network {
        adapter: Option<String>,
        ip: Option<IpAddr>,
    },
    Connect {
        url: String,
        adapter: Option<String>,
        ip: Option<IpAddr>,
        folder: Option<String>,
    },
    Browse {
        session: u64,
        node: Option<String>,
        #[serde(default = "default_limit")]
        limit: u16,
    },
    Inspect {
        session: u64,
        filter: Option<String>,
        #[serde(default)]
        issues: bool,
        #[serde(default = "default_limit")]
        limit: u16,
    },
    Watch {
        session: u64,
        #[serde(default)]
        nodes: Vec<String>,
        folder: Option<String>,
        #[serde(default = "default_limit")]
        limit: u16,
    },
}

fn text(s: &str, max: usize) -> bool {
    !s.trim().is_empty() && s.len() <= max && !s.chars().any(char::is_control)
}
// OPC DA encodes nested paths with U+001F. Keep it on the wire and
// escape it in the journal, while rejecting newlines and other controls.
fn node_id(s: &str) -> bool {
    !s.trim().is_empty()
        && s.len() <= MAX_NODE_BYTES
        && !s.chars().any(|c| c.is_control() && c != '\u{1f}')
}
fn optional(s: &Option<String>, max: usize) -> bool {
    s.as_ref().is_none_or(|s| text(s, max))
}

pub fn valid_client(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.:".contains(&b))
}

fn valid_ui_session(session: u64, epoch: &str) -> bool {
    (1..=MAX_UI_SESSION).contains(&session)
        && epoch.len() == 16
        && epoch.bytes().all(|c| c.is_ascii_hexdigit())
}

impl Request {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.v != VERSION {
            return Err("version_mismatch");
        }
        if !(MIN_TIMEOUT_MS..=MAX_TIMEOUT_MS).contains(&self.timeout_ms) {
            return Err("invalid_timeout");
        }
        if self.client.as_deref().is_some_and(|id| !valid_client(id)) {
            return Err("invalid_client");
        }
        match &self.op {
            Operation::UiBrowse { session, epoch, .. }
            | Operation::UiWatch { session, epoch, .. }
            | Operation::UiSnapshot { session, epoch, .. }
                if !valid_ui_session(*session, epoch) =>
            {
                return Err("invalid_session");
            }
            _ => {}
        }
        let valid = match &self.op {
            Operation::UiSessions => true,
            Operation::UiSnapshot {
                offset,
                limit,
                keys,
                filter,
                quality,
                sort,
                desc,
                ..
            } => {
                *limit <= MAX_LIMIT
                    && optional(filter, MAX_FILTER_BYTES)
                    && matches!(
                        quality.as_deref(),
                        None | Some("issues" | "good" | "bad" | "uncertain" | "waiting" | "stale")
                    )
                    && matches!(
                        sort.as_deref(),
                        None | Some(
                            "key"
                                | "name"
                                | "node"
                                | "quality"
                                | "timestamp"
                                | "received_at"
                                | "value"
                                | "type"
                        )
                    )
                    && (keys.is_empty()
                        || (keys.len() <= MAX_SELECTION
                            && keys.len() <= usize::from(*limit)
                            && *offset == 0
                            && filter.is_none()
                            && quality.is_none()
                            && sort.is_none()
                            && !*desc
                            && keys.iter().enumerate().all(|(i, k)| {
                                *k > 0
                                    && u32::try_from(*k).is_ok()
                                    && !keys.iter().take(i).any(|prev| prev == k)
                            })))
            }
            Operation::Ping | Operation::Sessions => true,
            Operation::Network { adapter, ip } => {
                optional(adapter, MAX_ADAPTER_BYTES) && (ip.is_none() || adapter.is_some())
            }
            Operation::Connect {
                url,
                adapter,
                ip,
                folder,
            } => {
                text(url, MAX_URL_BYTES)
                    && !url.contains(['@', '?', '#'])
                    && optional(adapter, MAX_ADAPTER_BYTES)
                    && adapter.is_some() == ip.is_some()
                    && folder.as_deref().is_none_or(node_id)
            }
            Operation::UiBrowse {
                session,
                node,
                limit,
                ..
            }
            | Operation::Browse {
                session,
                node,
                limit,
            } => *session > 0 && *limit <= MAX_LIMIT && node.as_deref().is_none_or(node_id),
            Operation::Inspect {
                session,
                filter,
                limit,
                ..
            } => *session > 0 && *limit <= MAX_LIMIT && optional(filter, MAX_FILTER_BYTES),
            Operation::UiWatch {
                session,
                nodes,
                folder,
                limit,
                ..
            }
            | Operation::Watch {
                session,
                nodes,
                folder,
                limit,
            } => {
                *session > 0
                    && *limit <= MAX_LIMIT
                    && nodes.len() <= MAX_NODES
                    && nodes.is_empty() == folder.is_some()
                    && folder.as_deref().is_none_or(node_id)
                    && nodes.iter().all(|s| node_id(s))
            }
        };
        valid.then_some(()).ok_or("invalid_arguments")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn snapshot_selection_is_explicit_bounded_and_unambiguous() {
        let valid = |patch: serde_json::Value| {
            let mut op =
                json!({"op":"ui_snapshot","session":1,"epoch":"00000000000000ff","keys":[1,2]});
            op.as_object_mut()
                .unwrap()
                .extend(patch.as_object().unwrap().clone());
            serde_json::from_value::<Request>(
                json!({"v":1,"source":"mcp","timeout_ms":1000,"op":op}),
            )
            .is_ok_and(|r| r.validate().is_ok())
        };
        assert!(valid(json!({})));
        assert!(valid(
            json!({"keys":[],"offset":10000,"quality":"bad","sort":"name","desc":true})
        ));
        for patch in [
            json!({"epoch":""}),
            json!({"epoch":null}),
            json!({"session":MAX_UI_SESSION+1}),
            json!({"offset":1}),
            json!({"keys":[2,2]}),
            json!({"keys":[0]}),
            json!({"keys":[u64::MAX]}),
            json!({"keys":(1..=MAX_SELECTION+1).collect::<Vec<_>>()}),
            json!({"filter":"x"}),
            json!({"quality":"bad"}),
            json!({"limit":1}),
            json!({"limit":101}),
            json!({"keys":[],"quality":"all"}),
            json!({"keys":[],"sort":"sql"}),
        ] {
            assert!(!valid(patch));
        }
    }

    #[test]
    fn rejects_unknown_commands_and_ambiguous_or_unbounded_input() {
        let request = |op| {
            serde_json::from_value::<Request>(json!({
                "v":1,"source":"mcp","timeout_ms":1000,"op":op
            }))
        };
        for op in [
            json!({"op":"write","session":1}),
            json!({"op":"watch","session":1,"nodes":["a"],"folder":"b"}),
            json!({"op":"watch","session":1}),
            json!({"op":"watch","session":1,"nodes":vec!["x";MAX_NODES+1]}),
            json!({"op":"inspect","session":1,"limit":101}),
            json!({"op":"inspect","session":0}),
            json!({"op":"connect","url":"opc.tcp://u:p@localhost"}),
            json!({"op":"connect","url":"opc.tcp://localhost","trust":true}),
            json!({"op":"network","ip":"192.0.2.1"}),
        ] {
            assert!(!request(op).is_ok_and(|r| r.validate().is_ok()));
        }
        let mut r = request(json!({"op":"watch","session":1,"folder":"ns=2;s=A"})).unwrap();
        assert_eq!(r.validate(), Ok(()));
        assert!(matches!(r.op, Operation::Watch { limit: 20, .. }));
        r.v = 99;
        assert_eq!(r.validate(), Err("version_mismatch"));
    }
}
