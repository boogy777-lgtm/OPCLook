use super::server::{WORKERS, serve_in};
use super::*;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc,
};

const LIMIT: Duration = Duration::from_secs(5);

fn profile() -> (tempfile::TempDir, PathBuf) {
    // macOS may choose a long per-user temp directory for a short sockaddr_un.
    #[cfg(unix)]
    let profile = tempfile::tempdir_in("/tmp").unwrap();
    #[cfg(windows)]
    let profile = tempfile::tempdir().unwrap();
    let dir = profile.path().join(".opclook-control");
    (profile, dir)
}

#[test]
fn local_listener_single_owner_restarts_and_does_not_redirect_clients() {
    let (_profile, dir) = profile();
    assert_eq!(
        call_in(&dir, b"", LIMIT).unwrap_err().code(),
        "gui_not_running"
    );
    let server = serve_in(dir.clone(), |bytes| bytes.to_vec()).unwrap();
    let ticket = Ticket::load(&dir).unwrap();
    let conflict = serve_in(dir.clone(), |_| b"wrong".to_vec()).err().unwrap();
    assert_eq!(conflict.code(), "gui_already_running");
    assert_eq!(call_in(&dir, b"hello", LIMIT).unwrap(), b"hello");
    drop(server);
    assert_eq!(
        call_in(&dir, b"", LIMIT).unwrap_err().code(),
        "gui_not_running"
    );

    // Simulate crash residue. The next lock holder may replace it.
    fs::write(dir.join(TICKET), b"stale").unwrap();
    #[cfg(unix)]
    drop(std::os::unix::net::UnixListener::bind(dir.join("gui.sock")).unwrap());
    let _next = serve_in(dir.clone(), |_| b"new".to_vec()).unwrap();
    assert_ne!(Ticket::load(&dir).unwrap().token, ticket.token);
    assert_eq!(call_in(&dir, b"hello", LIMIT).unwrap(), b"new");
}

#[test]
fn local_listener_bounded_frames_and_unauthenticated_requests() {
    let (_profile, dir) = profile();
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let _server = serve_in(dir.clone(), move |request| {
        count.fetch_add(1, Ordering::Relaxed);
        vec![0x5a; MAX_RESPONSE + usize::from(request.len() != MAX_REQUEST)]
    })
    .unwrap();
    assert_eq!(
        call_in(&dir, &vec![0; MAX_REQUEST + 1], LIMIT)
            .unwrap_err()
            .code(),
        "request_too_large"
    );
    let ticket = Ticket::load(&dir).unwrap();
    for (token, len) in [([0; 32], 0u32), (ticket.token, u32::MAX)] {
        let until = Instant::now() + LIMIT;
        let mut peer = ticket.connect(&dir, LIMIT).unwrap();
        let mut status = [0];
        peer.receive(&mut status, until).unwrap();
        assert_eq!(status, [READY]);
        let mut frame = token.to_vec();
        frame.extend(len.to_le_bytes());
        peer.send(&frame, until).unwrap();
        assert!(peer.receive(&mut status, until).is_err());
    }
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    assert_eq!(
        call_in(&dir, &vec![1; MAX_REQUEST], LIMIT).unwrap(),
        vec![0x5a; MAX_RESPONSE]
    );
    assert_eq!(
        call_in(&dir, b"small", LIMIT).unwrap(),
        br#"{"ok":false,"error":"response_too_large"}"#
    );
    assert_eq!(calls.load(Ordering::Relaxed), 2);
}

#[test]
fn local_listener_all_workers_can_run_concurrently_and_excess_calls_are_rejected() {
    let (_profile, dir) = profile();
    let release = Arc::new(AtomicBool::new(false));
    let gate = release.clone();
    let (tx, rx) = mpsc::channel();
    let _server = serve_in(dir.clone(), move |message| {
        let _ = tx.send(());
        let start = Instant::now();
        while !gate.load(Ordering::Acquire) && start.elapsed() < LIMIT {
            thread::sleep(Duration::from_millis(2));
        }
        message.to_vec()
    })
    .unwrap();
    let clients: Vec<_> = (0..WORKERS)
        .map(|id| {
            let path = dir.clone();
            thread::spawn(move || call_in(&path, &id.to_le_bytes(), LIMIT))
        })
        .collect();
    for _ in 0..WORKERS {
        rx.recv_timeout(LIMIT).unwrap();
    }
    let busy = call_in(&dir, b"n+1", Duration::from_secs(1));
    release.store(true, Ordering::Release);
    assert_eq!(busy.unwrap_err().code(), "busy");
    for (id, client) in clients.into_iter().enumerate() {
        assert_eq!(client.join().unwrap().unwrap(), id.to_le_bytes());
    }
    assert!(rx.try_recv().is_err());
}

#[test]
fn local_listener_handler_waiting_on_gui_cannot_block_client_timeout_or_shutdown() {
    let (_profile, dir) = profile();
    let (tx, rx) = mpsc::channel();
    let release = Arc::new(AtomicBool::new(false));
    let gate = release.clone();
    let server = serve_in(dir.clone(), move |_| {
        let _ = tx.send(());
        let start = Instant::now();
        while !gate.load(Ordering::Acquire) && start.elapsed() < LIMIT {
            thread::sleep(Duration::from_millis(2));
        }
        vec![]
    })
    .unwrap();
    let result = call_in(&dir, b"slow", Duration::from_millis(300));
    assert_eq!(result.unwrap_err().code(), "timeout");
    rx.recv_timeout(LIMIT).unwrap();
    let before = Instant::now();
    drop(server);
    release.store(true, Ordering::Release);
    assert!(before.elapsed() < Duration::from_secs(1));
    assert_eq!(
        call_in(&dir, b"", LIMIT).unwrap_err().code(),
        "gui_not_running"
    );
}

#[cfg(unix)]
#[test]
fn refuses_non_private_control_directory() {
    use std::os::unix::fs::PermissionsExt;
    let (_profile, dir) = profile();
    fs::create_dir(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    let error = serve_in(dir.clone(), |_| vec![]).err().unwrap();
    assert_eq!(error.code(), "ipc_access_denied");
    assert!(!dir.join(TICKET).exists());
}

#[cfg(unix)]
fn pair() -> (Stream, Socket) {
    let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
    a.set_nonblocking(true).unwrap();
    b.set_nonblocking(true).unwrap();
    (
        Stream::UdSocket(a.into()),
        Socket::new(Stream::UdSocket(b.into())).unwrap(),
    )
}

#[cfg(unix)]
#[test]
fn unix_socketpair_checks_authentication_and_frame_limits() {
    let token = [0x33; 32];
    let mut dispatch = server::pool(token, Arc::new(AtomicBool::new(false)), |request| {
        assert_eq!(request.len(), MAX_REQUEST);
        vec![0x5a; MAX_RESPONSE]
    });
    let (server, client) = pair();
    dispatch(server);
    let response = exchange(
        client,
        &token,
        &vec![7; MAX_REQUEST],
        Instant::now() + LIMIT,
    )
    .unwrap();
    assert_eq!(response, vec![0x5a; MAX_RESPONSE]);
    let (server, client) = pair();
    dispatch(server);
    assert!(exchange(client, &[0; 32], b"invalid", Instant::now() + LIMIT).is_err());
    let (server, mut client) = pair();
    dispatch(server);
    let until = Instant::now() + LIMIT;
    client.receive(&mut [0], until).unwrap();
    client.send(&token, until).unwrap();
    client.send(&u32::MAX.to_le_bytes(), until).unwrap();
    assert!(client.receive(&mut [0], until).is_err());
}

#[cfg(unix)]
#[test]
fn unix_socketpair_bounded_pool_and_deadline() {
    let token = [0x11; 32];
    let release = Arc::new(AtomicBool::new(false));
    let gate = release.clone();
    let mut dispatch = server::pool(token, Arc::new(AtomicBool::new(false)), move |message| {
        let start = Instant::now();
        while !gate.load(Ordering::Acquire) && start.elapsed() < LIMIT {
            thread::sleep(Duration::from_millis(2));
        }
        message.to_vec()
    });
    let mut calls = Vec::new();
    for id in 0..WORKERS {
        let (server, client) = pair();
        dispatch(server);
        calls.push(thread::spawn(move || {
            let time = if id == 0 {
                Duration::from_millis(120)
            } else {
                LIMIT
            };
            exchange(client, &token, &id.to_le_bytes(), Instant::now() + time)
        }));
    }
    let (server, client) = pair();
    dispatch(server);
    let busy = exchange(client, &token, b"extra", Instant::now() + LIMIT).unwrap_err();
    assert_eq!(busy.code(), "busy");
    let first = calls.remove(0).join().unwrap().unwrap_err();
    release.store(true, Ordering::Release);
    assert_eq!(first.code(), "timeout");
    for (index, call) in calls.into_iter().enumerate() {
        assert_eq!(call.join().unwrap().unwrap(), (index + 1).to_le_bytes());
    }
}

#[cfg(unix)]
#[test]
fn unix_child_process_receives_own_reply() {
    use std::os::{
        fd::{AsFd, OwnedFd},
        unix::net::UnixStream,
    };
    const CHILD: &str = "OPCLOOK_TEST_IPC_CHILD";
    const TOKEN: [u8; 32] = [17; 32];
    // Pass one side as stdin to avoid a second listener or a process-wide
    // environment change in the parent test suite.
    if std::env::var_os(CHILD).is_some() {
        let input = io::stdin().as_fd().try_clone_to_owned().unwrap();
        let client = UnixStream::from(input);
        client.set_nonblocking(true).unwrap();
        let socket = Socket::new(Stream::UdSocket(client.into())).unwrap();
        let reply = exchange(socket, &TOKEN, b"ping", Instant::now() + LIMIT).unwrap();
        assert_eq!(reply, b"pong");
        return;
    }
    let (a, b) = UnixStream::pair().unwrap();
    a.set_nonblocking(true).unwrap();
    let (tx, rx) = mpsc::channel();
    let mut dispatch = server::pool(TOKEN, Arc::new(AtomicBool::new(false)), move |request| {
        tx.send(request.to_vec()).unwrap();
        b"pong".to_vec()
    });
    let mut process = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "transport::tests::unix_child_process_receives_own_reply",
        ])
        .env(CHILD, "1")
        .stdin(OwnedFd::from(b))
        .spawn()
        .unwrap();
    dispatch(Stream::UdSocket(a.into()));
    assert!(process.wait().unwrap().success());
    assert_eq!(rx.recv_timeout(LIMIT).unwrap(), b"ping");
}
