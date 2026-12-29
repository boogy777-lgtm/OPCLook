//! One short-lived local RPC per operation. This executable never starts a GUI,
//! opens an OPC connection, or falls back to a headless client.
mod args;
mod catalog;
mod mcp;

use opclook_control::{MAX_REQUEST, MAX_RESPONSE, Operation, Request, Source, VERSION, transport};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use std::io::{self, Write};
use std::process::ExitCode;
use std::time::Duration;

type Bytes = Result<Vec<u8>, &'static str>;

fn encode(request: &Request) -> Bytes {
    let packet = serde_json::to_vec(request).map_err(|_| "invalid_request")?;
    if packet.len() > MAX_REQUEST {
        return Err("request_too_large");
    }
    Ok(packet)
}

fn call(request: &Request) -> Bytes {
    let packet = encode(request)?;
    let deadline = Duration::from_millis(u64::from(request.timeout_ms) + 1_000);
    transport::call(&packet, deadline).map_err(|err| err.code())
}

// Borrow the (potentially large) data object directly out of the IPC buffer.
// Only the small outer envelope needs decoding for status and exit codes.
#[derive(Deserialize, Serialize)]
struct Response<'a> {
    ok: bool,
    #[serde(borrow, skip_serializing_if = "Option::is_none")]
    data: Option<&'a RawValue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<&'a str>,
}

impl<'a> Response<'a> {
    fn failed(code: &'a str) -> Self {
        Self {
            ok: false,
            data: None,
            error: Some(code),
        }
    }

    fn decode(packet: &'a Bytes) -> Self {
        let bytes = match packet {
            Ok(bytes) => bytes,
            Err(code) => return Self::failed(code),
        };
        // RawValue is re-emitted verbatim. Keep stdio framing one line even
        // if the other process returns malformed or pretty-printed data.
        if bytes.len() <= MAX_RESPONSE
            && !bytes.contains(&b'\n')
            && !bytes.contains(&b'\r')
            && let Ok(result) = serde_json::from_slice::<Self>(bytes)
            && result.ok == result.error.is_none()
        {
            return result;
        }
        Self::failed("invalid_response")
    }

    fn exit_code(&self) -> u8 {
        match self.error {
            None => 0,
            Some("gui_not_running") => 3,
            Some(_) => 1,
        }
    }
}

fn write_json(out: &mut impl Write, value: &impl Serialize) -> io::Result<()> {
    serde_json::to_writer(&mut *out, value)?;
    out.write_all(b"\n")?;
    out.flush()
}

fn probe(source: Source, rpc: &mut impl FnMut(&Request) -> Bytes) -> Bytes {
    rpc(&Request {
        v: VERSION,
        source,
        op: Operation::Ping,
        client: None,
        timeout_ms: opclook_control::MIN_TIMEOUT_MS,
    })
}

fn arguments(args: impl Iterator<Item = std::ffi::OsString>) -> Result<Vec<String>, &'static str> {
    let mut budget = MAX_REQUEST;
    let mut values = Vec::new();
    for arg in args {
        budget = budget.checked_sub(arg.len()).ok_or("request_too_large")?;
        if values.len() >= 160 {
            return Err("too_many_arguments");
        }
        values.push(arg.into_string().map_err(|_| "invalid_encoding")?);
    }
    Ok(values)
}

fn run(
    arguments: Result<Vec<String>, &'static str>,
    input: impl io::BufRead,
    out: &mut impl Write,
    err: &mut impl Write,
    mut rpc: impl FnMut(&Request) -> Bytes,
) -> io::Result<u8> {
    if let Ok([command]) = arguments.as_deref() {
        match command.as_str() {
            "--help" => {
                out.write_all(args::help().as_bytes())?;
                return Ok(0);
            }
            "--version" => {
                writeln!(out, "opclook-cli {}", env!("CARGO_PKG_VERSION"))?;
                return Ok(0);
            }
            "mcp" => {
                let packet = probe(Source::Mcp, &mut rpc);
                let result = Response::decode(&packet);
                if !result.ok {
                    // Stdout of a stdio server is exclusively JSON-RPC.
                    write_json(err, &result)?;
                    return Ok(result.exit_code());
                }
                drop(packet);
                mcp::serve(input, out, rpc)?;
                return Ok(0);
            }
            _ => {}
        }
    }
    let request = arguments.and_then(|args| {
        let client = std::env::var("OPENCODE_SESSION_ID")
            .ok()
            .filter(|id| !id.is_empty());
        args::cli(args.into_iter(), client)
    });
    let packet = match request {
        Ok(request) => rpc(&request),
        Err(code) => return invalid_command(out, &mut rpc, code),
    };
    // Escaping JSON strings can take a valid argv over the wire limit.
    if let Err(code @ ("request_too_large" | "invalid_request")) = packet {
        return invalid_command(out, &mut rpc, code);
    }
    let result = Response::decode(&packet);
    write_json(out, &result)?;
    Ok(result.exit_code())
}

fn invalid_command(
    out: &mut impl Write,
    rpc: &mut impl FnMut(&Request) -> Bytes,
    code: &str,
) -> io::Result<u8> {
    // Even an obsolete command must give a clear absent-GUI error.
    // Never forward malformed arguments to the running GUI.
    let probe = probe(Source::Cli, rpc);
    let result = Response::decode(&probe);
    if !result.ok {
        write_json(out, &result)?;
        return Ok(result.exit_code());
    }
    write_json(out, &Response::failed(code))?;
    Ok(2)
}

fn main() -> ExitCode {
    match run(
        arguments(std::env::args_os().skip(1)),
        io::stdin().lock(),
        &mut io::stdout().lock(),
        &mut io::stderr().lock(),
        call,
    ) {
        Ok(code) => ExitCode::from(code),
        Err(err) if err.kind() == io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

#[cfg(test)]
mod tests;
