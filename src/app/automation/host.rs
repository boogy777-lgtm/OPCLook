//! Blocking IO, adapter inventory and serialization stay off Rune's event loop.
//! The application thread alone mutates App. A reply is private to one RPC.
use super::{Outcome, network};
use crate::net::AdapterInfo;
use opclook_control::{MAX_REQUEST, MAX_RESPONSE, Operation, Request, VERSION, transport};
use serde::Serialize;
use serde_json::{Value, json};
use std::io::{self, Write};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::time::{Duration, Instant};

pub(super) struct Incoming {
    pub request: Request,
    pub inventory: Result<Vec<AdapterInfo>, &'static str>,
    pub deadline: Instant,
    pub reply: SyncSender<Outcome>,
}

pub(super) fn listen() -> Result<(Receiver<Incoming>, transport::Server), transport::Error> {
    let (tx, rx) = mpsc::sync_channel(16);
    let server = transport::serve(move |bytes| encode(forward(&tx, bytes)))?;
    Ok((rx, server))
}

pub(super) fn forward(tx: &SyncSender<Incoming>, bytes: &[u8]) -> Outcome {
    let start = Instant::now();
    if bytes.len() > MAX_REQUEST {
        return Err("request_too_large");
    }
    let request: Request = serde_json::from_slice(bytes).map_err(|_| "invalid_request")?;
    request.validate()?;
    if matches!(request.op, Operation::Ping) {
        return Ok(json!({"v":VERSION,"gui":env!("CARGO_PKG_VERSION")}));
    }
    let deadline = start
        .checked_add(Duration::from_millis(u64::from(request.timeout_ms)))
        .ok_or("timeout")?;
    let inventory = network::read(&request.op);
    let (reply, result) = mpsc::sync_channel(1);
    tx.try_send(Incoming {
        request,
        inventory,
        deadline,
        reply,
    })
    .map_err(|error| match error {
        TrySendError::Full(_) => "busy",
        TrySendError::Disconnected(_) => "gui_not_running",
    })?;
    result
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .map_err(|error| match error {
            mpsc::RecvTimeoutError::Disconnected => "gui_not_running",
            mpsc::RecvTimeoutError::Timeout => "timeout",
        })?
}

#[derive(Serialize)]
#[serde(untagged)]
enum Envelope {
    Success { ok: bool, data: Value },
    Failure { ok: bool, error: &'static str },
}

struct Bounded(Vec<u8>);
impl Write for Bounded {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.len() > MAX_RESPONSE.saturating_sub(self.0.len()) {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        self.0.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(super) fn encode(outcome: Outcome) -> Vec<u8> {
    let envelope = match outcome {
        Ok(data) => Envelope::Success { ok: true, data },
        Err(error) => Envelope::Failure { ok: false, error },
    };
    let mut buffer = Bounded(Vec::with_capacity(256));
    if serde_json::to_writer(&mut buffer, &envelope).is_err() {
        return br#"{"ok":false,"error":"response_too_large"}"#.to_vec();
    }
    buffer.0
}
