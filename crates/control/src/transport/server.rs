use super::*;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc::{self, Receiver},
};

pub(super) const WORKERS: usize = 8;
const IO_TIMEOUT: Duration = Duration::from_secs(3);

impl Ticket {
    fn issue() -> Result<Self, Error> {
        let mut token = [0; 32];
        getrandom::fill(&mut token).map_err(|_| Error("ipc_random"))?;
        Ok(Self {
            #[cfg(windows)]
            pid: std::process::id(),
            #[cfg(windows)]
            nonce: getrandom::u64().map_err(|_| Error("ipc_random"))?,
            token,
        })
    }

    fn publish(&self, dir: &Path) -> Result<(), Error> {
        let path = dir.join(TICKET);
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        let mut options = File::options();
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.write(true).create_new(true).open(path)?;
        #[cfg(windows)]
        {
            file.write_all(&self.pid.to_le_bytes())?;
            file.write_all(&self.nonce.to_le_bytes())?;
        }
        file.write_all(&self.token)?;
        Ok(())
    }
}

fn lock(dir: &Path) -> Result<File, Error> {
    #[cfg(unix)]
    let mut builder = fs::DirBuilder::new();
    #[cfg(windows)]
    let builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.create(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e.into()),
    }
    check_directory(dir)?;
    // The persistent file is never unlinked. The OS releases its lock on
    // process exit, including a crash. Only its holder may replace stale state.
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("gui.lock"))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(fs::TryLockError::WouldBlock) => Err(Error("gui_already_running")),
        Err(fs::TryLockError::Error(e)) => Err(e.into()),
    }
}

#[cfg(unix)]
fn listen(dir: &Path, _ticket: &Ticket) -> Result<interprocess::local_socket::Listener, Error> {
    use interprocess::local_socket::{
        GenericFilePath, ListenerNonblockingMode, ListenerOptions, ToFsName,
    };
    use std::os::unix::fs::FileTypeExt;
    let path = dir.join("gui.sock");
    if let Ok(meta) = fs::symlink_metadata(&path)
        && meta.file_type().is_socket()
    {
        fs::remove_file(&path)?;
    }
    Ok(ListenerOptions::new()
        .name(path.to_fs_name::<GenericFilePath>()?)
        .nonblocking(ListenerNonblockingMode::Both)
        .create_sync()?)
}

#[cfg(windows)]
fn listen(
    _dir: &Path,
    ticket: &Ticket,
) -> Result<interprocess::os::windows::named_pipe::PipeListener<Bytes, Bytes>, Error> {
    use interprocess::os::windows::named_pipe::{PipeListenerOptions, PipeMode};
    Ok(PipeListenerOptions::new()
        .path(ticket.name())
        .mode(PipeMode::Messages)
        .nonblocking(true)
        .accept_remote(false)
        .input_buffer_size_hint((MAX_REQUEST + 36) as u32)
        .output_buffer_size_hint((MAX_RESPONSE + 5) as u32)
        .create_duplex::<Bytes>()?)
}

/// The GUI must keep this guard alive. Dropping it stops new requests without
/// waiting for handlers (which can themselves be awaiting the GUI thread).
pub struct Server {
    stopping: Arc<AtomicBool>,
    listener: thread::Thread,
    stopped: Receiver<()>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Release);
        self.listener.unpark();
        let _ = self.stopped.recv_timeout(Duration::from_millis(100));
    }
}

/// The handler executes on a fixed-size pool and must bound its own wait for
/// an application reply. There is no queue of submitted commands in transport.
pub fn serve(handler: impl Fn(&[u8]) -> Vec<u8> + Send + Sync + 'static) -> Result<Server, Error> {
    serve_in(directory()?, handler)
}

pub(super) fn serve_in(
    dir: PathBuf,
    handler: impl Fn(&[u8]) -> Vec<u8> + Send + Sync + 'static,
) -> Result<Server, Error> {
    #[cfg(unix)]
    use interprocess::local_socket::traits::Listener as _;
    let lock = lock(&dir)?;
    let ticket = Ticket::issue()?;
    let listener = listen(&dir, &ticket)?;
    let stopping = Arc::new(AtomicBool::new(false));
    let mut dispatch = pool(ticket.token, stopping.clone(), handler);
    ticket.publish(&dir)?;
    let stop = stopping.clone();
    let (done, stopped) = mpsc::sync_channel(1);
    let worker = thread::Builder::new()
        .name("opclook-listen".into())
        .stack_size(256 * 1024)
        .spawn(move || {
            while !stop.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok(stream) => dispatch(stream),
                    Err(_) => thread::park_timeout(Duration::from_millis(12)),
                }
            }
            drop(dispatch);
            drop(listener);
            let _ = fs::remove_file(dir.join(TICKET));
            drop(lock);
            let _ = done.send(());
        })?;
    Ok(Server {
        stopping,
        listener: worker.thread().clone(),
        stopped,
    })
}

// Grow only under load. A thread is parked on the bounded channel between
// calls. Keep the platform's normal stack for untrusted request decoding.
pub(super) fn pool(
    token: [u8; 32],
    stopping: Arc<AtomicBool>,
    handler: impl Fn(&[u8]) -> Vec<u8> + Send + Sync + 'static,
) -> impl FnMut(Stream) {
    let handler = Arc::new(handler);
    let active = Arc::new(AtomicUsize::new(0));
    let (dispatch, connections) = mpsc::sync_channel::<Stream>(WORKERS);
    let connections = Arc::new(Mutex::new(connections));
    let mut workers = 0;
    move |stream| {
        // Closing before READY is an unambiguous rejection. No payload
        // has been sent yet, so clients can report busy without guessing.
        let occupied = active.load(Ordering::Acquire);
        if occupied >= WORKERS {
            return;
        }
        if occupied >= workers {
            let (queue, count, stop, handle) = (
                connections.clone(),
                active.clone(),
                stopping.clone(),
                handler.clone(),
            );
            let worker = thread::Builder::new()
                .name("opclook-ipc".into())
                .spawn(move || {
                    loop {
                        let next = queue
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .recv();
                        let Ok(stream) = next else { break };
                        if let Ok(socket) = Socket::new(stream) {
                            let _ = respond(socket, &token, &stop, &*handle);
                        }
                        count.fetch_sub(1, Ordering::Release);
                    }
                });
            if worker.is_err() {
                return;
            }
            workers += 1;
        }
        active.fetch_add(1, Ordering::Relaxed);
        if dispatch.try_send(stream).is_err() {
            active.fetch_sub(1, Ordering::Release);
        }
    }
}

fn respond(
    mut socket: Socket,
    token: &[u8; 32],
    stop: &AtomicBool,
    handler: &impl Fn(&[u8]) -> Vec<u8>,
) -> Result<(), Error> {
    let until = Instant::now() + IO_TIMEOUT;
    socket.send(&[READY], until)?;
    let mut provided = [0; 32];
    socket.receive(&mut provided, until)?;
    if provided != *token {
        return Err(Error("ipc_access_denied"));
    }
    let request = socket.read_frame(MAX_REQUEST, until)?;
    if stop.load(Ordering::Acquire) {
        return Err(Error("ipc_closed"));
    }
    let response = handler(&request);
    let until = Instant::now() + IO_TIMEOUT;
    let bytes = if response.len() <= MAX_RESPONSE {
        response.as_slice()
    } else {
        br#"{"ok":false,"error":"response_too_large"}"#
    };
    socket.write_frame(bytes, until)?;
    // Pipe close discards unread bytes on Windows. Observe the client's
    // close (or abandon the connection at the deadline) instead of flushing.
    #[cfg(windows)]
    let _ = socket.receive(&mut [0], until);
    Ok(())
}
