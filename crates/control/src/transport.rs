//! One bounded request/reply per local connection. Only the server creates state.
//! The private per-user rendezvous file contains a fresh capability for each run.
//! No commands, credentials or control tokens are placed in endpoint names.
use crate::{MAX_REQUEST, MAX_RESPONSE};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

#[cfg(feature = "server")]
mod server;
#[cfg(feature = "server")]
pub use server::{Server, serve};
#[cfg(all(test, feature = "server"))]
mod tests;

#[derive(Debug)]
pub struct Error(&'static str);

impl Error {
    pub fn code(&self) -> &'static str {
        self.0
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self(match error.kind() {
            io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused => "gui_not_running",
            io::ErrorKind::PermissionDenied => "ipc_access_denied",
            io::ErrorKind::TimedOut => "timeout",
            io::ErrorKind::WouldBlock => "busy",
            _ => "ipc_io",
        })
    }
}

const READY: u8 = 1;
const TICKET: &str = "gui.v1";
const TIMEOUT: Error = Error("timeout");

fn directory() -> Result<PathBuf, Error> {
    let variable = if cfg!(windows) {
        "LOCALAPPDATA"
    } else {
        "HOME"
    };
    std::env::var_os(variable)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .map(|home| home.join(".opclook-control"))
        .ok_or(Error("ipc_profile_unavailable"))
}

fn check_directory(dir: &Path) -> Result<(), Error> {
    let metadata = fs::symlink_metadata(dir)?;
    if !metadata.is_dir() {
        return Err(Error("ipc_profile_unavailable"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.mode() & 0o077 != 0 {
            return Err(Error("ipc_access_denied"));
        }
    }
    Ok(())
}

struct Ticket {
    #[cfg(windows)]
    pid: u32,
    #[cfg(windows)]
    nonce: u64,
    token: [u8; 32],
}

impl Ticket {
    fn load(dir: &Path) -> Result<Self, Error> {
        check_directory(dir)?;
        let mut file = File::open(dir.join(TICKET))?;
        let mut read =
            |bytes: &mut [u8]| file.read_exact(bytes).map_err(|_| Error("gui_not_running"));
        #[cfg(windows)]
        let (pid, nonce) = {
            let mut pid = [0; 4];
            let mut nonce = [0; 8];
            read(&mut pid)?;
            read(&mut nonce)?;
            (u32::from_le_bytes(pid), u64::from_le_bytes(nonce))
        };
        let mut token = [0; 32];
        read(&mut token)?;
        Ok(Self {
            #[cfg(windows)]
            pid,
            #[cfg(windows)]
            nonce,
            token,
        })
    }

    #[cfg(windows)]
    fn name(&self) -> String {
        format!(r"\\.\pipe\OPCLook.v1.{}.{:016x}", self.pid, self.nonce)
    }

    #[cfg(windows)]
    fn connect(&self, _dir: &Path, timeout: Duration) -> Result<Socket, Error> {
        // The generic local socket connector currently ignores wait_mode on
        // Windows. Use the same crate's named pipe connector with a deadline.
        let stream = Stream::connect_by_path_with_wait_mode(
            self.name(),
            interprocess::ConnectWaitMode::Timeout(timeout),
        )?;
        if stream.server_process_id()? != self.pid {
            return Err(Error("gui_not_running"));
        }
        stream.set_nonblocking(true)?;
        Socket::new(stream)
    }

    #[cfg(unix)]
    fn connect(&self, dir: &Path, timeout: Duration) -> Result<Socket, Error> {
        use interprocess::local_socket::{ConnectOptions, GenericFilePath, ToFsName};
        let stream = ConnectOptions::new()
            .name(dir.join("gui.sock").to_fs_name::<GenericFilePath>()?)
            .wait_mode(interprocess::ConnectWaitMode::Timeout(timeout))
            .nonblocking_stream(true)
            .connect_sync()?;
        Socket::new(stream)
    }
}

#[cfg(windows)]
use interprocess::os::windows::named_pipe::{
    DuplexPipeStream, PipeStream,
    pipe_mode::{Bytes, Messages},
};
#[cfg(windows)]
type Stream = DuplexPipeStream<Bytes>;
#[cfg(unix)]
use interprocess::local_socket::Stream;

struct Socket(Stream, #[cfg(windows)] PipeStream<Messages, Bytes>);

#[cfg(windows)]
impl Drop for Socket {
    fn drop(&mut self) {
        // We explicitly observe the client's close after sending a reply.
        // Never allow an unresponsive peer to occupy a background flush thread.
        self.0.assume_flushed();
        self.1.assume_flushed();
    }
}

fn remaining(until: Instant) -> Result<Duration, Error> {
    until.checked_duration_since(Instant::now()).ok_or(TIMEOUT)
}

// One absolute deadline across all partial reads/writes. Named pipes have
// nonblocking I/O but do not support socket-style per-operation timeouts.
fn retry(until: Instant, mut op: impl FnMut() -> io::Result<usize>) -> Result<usize, Error> {
    loop {
        let left = remaining(until)?;
        match op() {
            Ok(n) => return Ok(n),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(left.min(Duration::from_millis(2)));
            }
            Err(e) => return Err(e.into()),
        }
    }
}

impl Socket {
    fn new(stream: Stream) -> Result<Self, Error> {
        // interprocess maps both ERROR_NO_DATA and broken pipes to a
        // zero-byte read. PeekNamedPipe distinguishes idle from disconnected
        // peers. Its safe wrapper needs a message-type view of the same pipe.
        #[cfg(windows)]
        let probe = {
            use std::os::windows::io::AsHandle;
            let handle = stream.as_handle().try_clone_to_owned()?;
            PipeStream::try_from(handle).map_err(|_| Error("ipc_io"))?
        };
        Ok(Self(
            stream,
            #[cfg(windows)]
            probe,
        ))
    }

    fn send(&mut self, mut buf: &[u8], until: Instant) -> Result<(), Error> {
        while !buf.is_empty() {
            let n = retry(until, || {
                // A message-type pipe accepts a write in full or not at all.
                let chunk = buf.get(..16_384).unwrap_or(buf);
                match self.0.write(chunk) {
                    Ok(0) if cfg!(windows) => Err(io::ErrorKind::WouldBlock.into()),
                    other => other,
                }
            })?;
            if n == 0 {
                return Err(Error("ipc_closed"));
            }
            buf = buf.get(n..).ok_or(Error("ipc_io"))?;
        }
        Ok(())
    }

    fn receive(&mut self, mut buf: &mut [u8], until: Instant) -> Result<(), Error> {
        while !buf.is_empty() {
            let n = retry(until, || {
                #[cfg(windows)]
                if self.1.peek_msg_len()? == 0 {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                self.0.read(buf)
            })?;
            if n == 0 {
                return Err(Error("ipc_closed"));
            }
            buf = buf.get_mut(n..).ok_or(Error("ipc_io"))?;
        }
        Ok(())
    }

    fn write_frame(&mut self, bytes: &[u8], until: Instant) -> Result<(), Error> {
        let size = u32::try_from(bytes.len()).map_err(|_| Error("frame_too_large"))?;
        self.send(&size.to_le_bytes(), until)?;
        self.send(bytes, until)
    }

    fn read_frame(&mut self, limit: usize, until: Instant) -> Result<Vec<u8>, Error> {
        let mut size = [0; 4];
        self.receive(&mut size, until)?;
        let size = u32::from_le_bytes(size) as usize;
        if size > limit {
            return Err(Error("frame_too_large"));
        }
        let mut bytes = vec![0; size];
        self.receive(&mut bytes, until)?;
        Ok(bytes)
    }
}

/// Contact the existing GUI only. Never retry a submitted operation or open
/// a standalone OPC connection after a timeout.
pub fn call(request: &[u8], timeout: Duration) -> Result<Vec<u8>, Error> {
    call_in(&directory()?, request, timeout)
}

fn call_in(dir: &Path, request: &[u8], timeout: Duration) -> Result<Vec<u8>, Error> {
    if request.len() > MAX_REQUEST {
        return Err(Error("request_too_large"));
    }
    let until = Instant::now().checked_add(timeout).ok_or(TIMEOUT)?;
    let ticket = Ticket::load(dir)?;
    let socket = ticket.connect(dir, remaining(until)?)?;
    exchange(socket, &ticket.token, request, until)
}

fn exchange(
    mut socket: Socket,
    token: &[u8; 32],
    request: &[u8],
    until: Instant,
) -> Result<Vec<u8>, Error> {
    // A worker must be available before we submit any data to this endpoint.
    let mut status = [0];
    match socket.receive(&mut status, until) {
        Ok(()) if status == [READY] => {}
        Err(Error("timeout")) => return Err(TIMEOUT),
        _ => return Err(Error("busy")),
    }
    socket.send(token, until)?;
    socket.write_frame(request, until)?;
    socket.read_frame(MAX_RESPONSE, until)
}
