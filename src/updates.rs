//! Desktop release checks are independent of the OPC engine and its network binding.
//! Only the user's download action can persist a package. Startup can only check.
#![forbid(unsafe_code)]

mod feed;
#[cfg(test)]
pub(crate) use feed::fixture;
pub(crate) use feed::{Failure, Package, Release};

use crate::i18n::{Lang, Tr, fmt, tr};
use rune_update::transport::{Transport, UreqTransport};
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};

pub(crate) const VERSION: &str = env!("CARGO_PKG_VERSION");
pub(crate) const PROJECT: &str = env!("CARGO_PKG_REPOSITORY");
pub(crate) const RELEASES: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/releases");

impl Failure {
    pub fn message(self, lang: Lang) -> String {
        let key = match self {
            Self::Network => Tr::UpdateNetworkError,
            Self::Http(code) => return fmt(lang, Tr::UpdateHttpError, &[&code]),
            Self::Invalid | Self::Missing => Tr::UpdateMetadataError,
            Self::Integrity => Tr::UpdateIntegrityError,
            Self::File => Tr::UpdateFileError,
            Self::Worker => Tr::UpdateTaskError,
        };
        tr(lang, key).to_owned()
    }
}

// Setup and the portable archive contain the same GUI. Inno adds its own
// uninstaller pair. Do not convert a single executable into an installation.
fn package_at(dir: &Path) -> Package {
    if dir.join("unins000.exe").is_file() && dir.join("unins000.dat").is_file() {
        Package::Setup
    } else if dir.join("opclook-nethelper.exe").is_file() && dir.join("opclook-cli.exe").is_file() {
        Package::Portable
    } else {
        Package::Standalone
    }
}

pub(crate) struct Download {
    pub release: Release,
    pub path: PathBuf,
    // Keep the rechecked file open without write/delete sharing on Windows
    // through the explicit handoff. No paths from a previous run are executed.
    _lock: File,
}

#[cfg(any(windows, test))]
impl Download {
    fn setup_command(&self) -> std::io::Result<std::process::Command> {
        if self.release.package != Package::Setup {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
        // Only a verified, user-requested update can restart the client. Let
        // Inno restore scope, directory, components and tasks from the install.
        // Leave errors visible and never ask Windows to close other clients.
        let mut command = std::process::Command::new(&self.path);
        command
            .args([
                "/SILENT",
                "/SP-",
                "/NORESTART",
                "/NOCLOSEAPPLICATIONS",
                "/LOG",
                "/RESTART=1",
            ])
            .arg(format!("/OPCLOOKPID={}", std::process::id()));
        Ok(command)
    }

    pub fn launch_setup(&self) -> std::io::Result<()> {
        self.setup_command()?.spawn().map(|_| ())
    }
}

pub(crate) enum Status {
    Idle,
    Checking,
    Latest,
    Available(Release),
    Downloading { release: Release, done: u64 },
    Ready(Download),
    Failed(Failure),
}

impl Status {
    pub fn offer(&self) -> Option<&Release> {
        match self {
            Self::Available(release) | Self::Downloading { release, .. } => Some(release),
            Self::Ready(file) => Some(&file.release),
            _ => None,
        }
    }
}

#[derive(Default)]
struct Transfer {
    bytes: AtomicU64,
    cancelled: AtomicBool,
    partial: Mutex<Option<tempfile::TempPath>>,
}

impl Transfer {
    fn stage(&self, dir: &Path) -> Result<File, Failure> {
        let (file, path) = tempfile::NamedTempFile::new_in(dir)
            .map_err(|_| Failure::File)?
            .into_parts();
        let mut partial = self
            .partial
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.cancelled.load(Ordering::Acquire) {
            return Err(Failure::File);
        }
        *partial = Some(path);
        Ok(file)
    }

    fn take_path(&self) -> Option<tempfile::TempPath> {
        self.partial
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    }
}

struct Pending {
    result: Receiver<Result<Status, Failure>>,
    transfer: Arc<Transfer>,
}

impl Drop for Pending {
    fn drop(&mut self) {
        // Shutdown must not wait for HTTP or rely on detached thread destructors.
        self.transfer.cancelled.store(true, Ordering::Release);
        drop(self.transfer.take_path());
    }
}

pub(crate) struct Updater {
    pub status: Status,
    pub package: Package,
    pending: Option<Pending>,
}

impl Default for Updater {
    fn default() -> Self {
        Self {
            status: Status::Idle,
            package: std::env::current_exe()
                .ok()
                .as_deref()
                .and_then(Path::parent)
                .map(package_at)
                .unwrap_or(Package::Standalone),
            pending: None,
        }
    }
}

impl Updater {
    pub fn shutdown(&mut self) {
        self.pending = None;
    }

    pub fn check(&mut self) {
        let package = self.package;
        self.start(Status::Checking, move |_| {
            let release = feed::check(&UreqTransport::new(), VERSION, package)?;
            Ok(release.map_or(Status::Latest, Status::Available))
        });
    }

    pub fn download(&mut self) {
        let Status::Available(release) = &self.status else {
            return;
        };
        let release = release.clone();
        let dir = crate::settings::app_dir().join("updates");
        self.start(
            Status::Downloading {
                release: release.clone(),
                done: 0,
            },
            move |transfer| save(&UreqTransport::new(), release, &dir, transfer).map(Status::Ready),
        );
    }

    fn start(
        &mut self,
        status: Status,
        run: impl FnOnce(&Transfer) -> Result<Status, Failure> + Send + 'static,
    ) {
        if self.pending.is_some() {
            return;
        }
        let transfer = Arc::new(Transfer::default());
        let progress = Arc::clone(&transfer);
        let (send, result) = mpsc::sync_channel(1);
        let worker = std::thread::Builder::new()
            .name("opclook-update".into())
            .spawn(move || {
                // The receiver may have been dropped by the regular window shutdown.
                let _ = send.send(run(&progress));
            });
        if worker.is_err() {
            self.status = Status::Failed(Failure::Worker);
            return;
        }
        self.status = status;
        self.pending = Some(Pending { result, transfer });
    }

    // One result per operation. Coalesce progress regardless of the chunk rate.
    pub fn poll(&mut self) -> bool {
        let Some(pending) = &self.pending else {
            return false;
        };
        match pending.result.try_recv() {
            Ok(reply) => self.status = reply.unwrap_or_else(Status::Failed),
            Err(TryRecvError::Disconnected) => self.status = Status::Failed(Failure::Worker),
            Err(TryRecvError::Empty) => {
                if let Status::Downloading { done, .. } = &mut self.status {
                    let bytes = pending.transfer.bytes.load(Ordering::Relaxed);
                    if *done != bytes {
                        *done = bytes;
                        return true;
                    }
                }
                return false;
            }
        }
        self.pending = None;
        true
    }
}

fn save(
    http: &dyn Transport,
    release: Release,
    dir: &Path,
    transfer: &Transfer,
) -> Result<Download, Failure> {
    if !dir.is_absolute() {
        return Err(Failure::File);
    }
    std::fs::create_dir_all(dir).map_err(|_| Failure::File)?;
    let mut temp = transfer.stage(dir)?;
    let received = feed::download(http, &release, &mut temp, |done, _| {
        transfer.bytes.store(done, Ordering::Relaxed);
    })
    .and_then(|_| temp.sync_all().map_err(|_| Failure::File));
    drop(temp);
    let staged = transfer.take_path().ok_or(Failure::File)?;
    received?;
    let path = dir.join(release.filename());
    // A broken stream never replaces a complete download.
    staged.persist(&path).map_err(|_| Failure::File)?;
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        options.share_mode(FILE_SHARE_READ);
    }
    let file = options.open(&path).map_err(|_| Failure::File)?;
    feed::verify(&release, &file)?;
    Ok(Download {
        release,
        path,
        _lock: file,
    })
}

#[cfg(test)]
pub(crate) fn ready_for_test(package: Package, file: File, path: PathBuf) -> Status {
    Status::Ready(Download {
        release: fixture(package),
        path,
        _lock: file,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune_update::transport::{HttpRequest, HttpResponse, TransportError};
    use std::time::{Duration, Instant};

    struct Payload(&'static [u8]);
    impl Transport for Payload {
        fn get(&self, _: &HttpRequest) -> Result<HttpResponse, TransportError> {
            Ok(HttpResponse {
                status: 200,
                headers: vec![],
                body: Box::new(self.0),
            })
        }
    }

    #[test]
    fn current_layout_selects_the_matching_release_payload() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert_eq!(package_at(root), Package::Standalone);
        for file in ["opclook-nethelper.exe", "opclook-cli.exe", "unins000.exe"] {
            File::create(root.join(file)).unwrap();
        }
        assert_eq!(package_at(root), Package::Portable);
        File::create(root.join("unins000.dat")).unwrap();
        assert_eq!(package_at(root), Package::Setup);
    }

    #[test]
    fn minimal_setup_uses_the_installer_and_keeps_the_existing_selection() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["opclook.exe", "unins000.exe", "unins000.dat"] {
            File::create(dir.path().join(name)).unwrap();
        }
        assert_eq!(package_at(dir.path()), Package::Setup);

        let release = fixture(Package::Setup);
        let mut download =
            save(&Payload(b"abc"), release, dir.path(), &Transfer::default()).unwrap();
        let command = download.setup_command().unwrap();
        assert_eq!(command.get_program(), download.path.as_os_str());
        let args: Vec<_> = command.get_args().map(|a| a.to_string_lossy()).collect();
        for flag in [
            "/SILENT",
            "/NOCLOSEAPPLICATIONS",
            "/NORESTART",
            "/RESTART=1",
        ] {
            assert!(args.iter().any(|a| a == flag));
        }
        let pid = format!("/OPCLOOKPID={}", std::process::id());
        assert!(args.iter().any(|a| a == &pid));
        for option in [
            "/ALLUSERS",
            "/CURRENTUSER",
            "/DIR=",
            "/TYPE=",
            "/COMPONENTS=",
            "/TASKS=",
            "/CLOSEAPPLICATIONS",
        ] {
            assert!(!args.iter().any(|a| a.starts_with(option)));
        }
        for kind in [Package::Portable, Package::Standalone] {
            download.release.package = kind;
            assert!(download.setup_command().is_err());
        }
    }

    #[test]
    fn failed_verification_never_replaces_a_previous_download_or_leaves_a_partial_file() {
        let dir = tempfile::tempdir().unwrap();
        let release = fixture(Package::Portable);
        let transfer = Transfer::default();
        let good = save(&Payload(b"abc"), release.clone(), dir.path(), &transfer).unwrap();
        assert_eq!(transfer.bytes.load(Ordering::Relaxed), 3);
        let dest = good.path.clone();
        drop(good);
        assert!(matches!(
            save(&Payload(b"xyz"), release, dir.path(), &transfer),
            Err(Failure::Integrity)
        ));
        assert_eq!(std::fs::read(dest).unwrap(), b"abc");
        assert_eq!(dir.path().read_dir().unwrap().count(), 1);
    }

    #[test]
    fn shutdown_removes_the_partial_file_while_the_worker_is_still_alive() {
        let dir = tempfile::tempdir().unwrap();
        let destination = dir.path().to_path_buf();
        let (started, ready) = mpsc::channel();
        let (finish, pending) = mpsc::channel();
        let (report, completed) = mpsc::channel();
        let mut updates = Updater::default();
        updates.start(Status::Checking, move |transfer| {
            let _file = transfer.stage(&destination)?;
            started.send(()).unwrap();
            pending.recv_timeout(Duration::from_secs(5)).unwrap();
            let cancelled = transfer.take_path().is_none() && transfer.stage(&destination).is_err();
            drop(_file);
            report.send(cancelled).unwrap();
            Ok(Status::Latest)
        });
        ready.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(dir.path().read_dir().unwrap().count(), 1);
        updates.shutdown();
        finish.send(()).unwrap();
        assert!(completed.recv_timeout(Duration::from_secs(5)).unwrap());
        let deadline = Instant::now() + Duration::from_secs(5);
        // Windows may defer deletion until the worker's file handle closes.
        while dir.path().read_dir().unwrap().next().is_some() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn pending_job_rejects_repeated_clicks_and_reports_completion() {
        let mut updates = Updater::default();
        let (tx, rx) = mpsc::channel();
        updates.start(Status::Checking, move |_| {
            rx.recv().map_err(|_| Failure::Network)
        });
        updates.check();
        assert!(!updates.poll());
        assert!(tx.send(Status::Latest).is_ok());
        let deadline = Instant::now() + Duration::from_secs(5);
        while !updates.poll() {
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert!(matches!(updates.status, Status::Latest));
        assert!(!updates.poll());
    }

    #[test]
    #[ignore = "manual GitHub release probe, downloads to a private temporary directory and never executes the installer"]
    fn check_public_release_and_verify_installer() {
        let http = UreqTransport::new();
        let release = feed::check(&http, "0.0.0", Package::Setup)
            .unwrap()
            .unwrap();
        assert!(
            feed::check(&http, &release.version, Package::Setup)
                .unwrap()
                .is_none()
        );
        let dir = tempfile::tempdir().unwrap();
        let file = save(&http, release, dir.path(), &Transfer::default()).unwrap();
        eprintln!(
            "Verified {} ({} bytes)",
            file.release.filename(),
            file.release.size
        );
    }
}
