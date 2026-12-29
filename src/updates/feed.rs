//! OPCLook publishes Windows x64 packages as GitHub release assets.
//! Use Rune's transport and verified stream for these existing packages.
use rune_update::model::Checksum;
use rune_update::transport::{
    HttpRequest, HttpResponse, Transport, VerifiedBodyReader, copy_verified,
};
use semver::Version;
use serde::Deserialize;
use std::io::{self, Read, Write};
use std::time::Duration;

use super::PROJECT;

const CHECK_TIMEOUT: Duration = Duration::from_secs(15);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_METADATA: u64 = 1024 * 1024;
const MAX_PACKAGE: u64 = 256 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Package {
    Setup,
    Portable,
    Standalone,
}

impl Package {
    // Keep in sync with scripts/build-windows-release.ps1.
    fn filename(self, version: &str) -> String {
        let suffix = match self {
            Self::Setup => "Setup-x64.exe",
            Self::Portable => "Portable-x64.zip",
            Self::Standalone => "x64.exe",
        };
        format!("OPCLook-{version}-{suffix}")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Release {
    pub version: String,
    pub package: Package,
    pub size: u64,
    checksum: Checksum,
}

impl Release {
    pub fn filename(&self) -> String {
        self.package.filename(&self.version)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    Network,
    Http(u16),
    Invalid,
    Missing,
    Integrity,
    File,
    Worker,
}

#[derive(Deserialize)]
struct Metadata {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    state: String,
    size: u64,
    digest: Option<String>,
}

fn get(
    http: &dyn Transport,
    url: String,
    accept: &str,
    timeout: Duration,
) -> Result<HttpResponse, Failure> {
    let response = http
        .get(&HttpRequest {
            url,
            headers: vec![
                (
                    "User-Agent".into(),
                    concat!("OPCLook/", env!("CARGO_PKG_VERSION")).into(),
                ),
                ("Accept".into(), accept.into()),
            ],
            timeout: Some(timeout),
        })
        .map_err(|_| Failure::Network)?;
    if response.status != 200 {
        return Err(Failure::Http(response.status));
    }
    Ok(response)
}

pub(crate) fn check(
    http: &dyn Transport,
    current: &str,
    package: Package,
) -> Result<Option<Release>, Failure> {
    let slug = PROJECT
        .strip_prefix("https://github.com/")
        .ok_or(Failure::Invalid)?;
    let url = format!("https://api.github.com/repos/{slug}/releases/latest");
    let response = get(http, url, "application/vnd.github+json", CHECK_TIMEOUT)?;
    let mut bytes = Vec::new();
    response
        .body
        .take(MAX_METADATA + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Failure::Network)?;
    if bytes.len() as u64 > MAX_METADATA {
        return Err(Failure::Invalid);
    }
    let metadata: Metadata = serde_json::from_slice(&bytes).map_err(|_| Failure::Invalid)?;
    let version = metadata
        .tag_name
        .strip_prefix('v')
        .ok_or(Failure::Invalid)?;
    let candidate = Version::parse(version).map_err(|_| Failure::Invalid)?;
    if metadata.draft
        || metadata.prerelease
        || !candidate.pre.is_empty()
        || !candidate.build.is_empty()
    {
        return Err(Failure::Invalid);
    }
    if candidate <= Version::parse(current).map_err(|_| Failure::Invalid)? {
        return Ok(None);
    }

    let filename = package.filename(version);
    let mut matches = metadata
        .assets
        .iter()
        .filter(|asset| asset.name == filename);
    let asset = matches.next().ok_or(Failure::Missing)?;
    if matches.next().is_some()
        || asset.state != "uploaded"
        || !(1..=MAX_PACKAGE).contains(&asset.size)
    {
        return Err(Failure::Invalid);
    }
    let hex = asset
        .digest
        .as_deref()
        .and_then(|d| d.strip_prefix("sha256:"))
        .ok_or(Failure::Invalid)?;
    let checksum = Checksum::from_hex_sha256(hex).map_err(|_| Failure::Invalid)?;
    Ok(Some(Release {
        version: version.to_owned(),
        package,
        size: asset.size,
        checksum,
    }))
}

/// Write to a staging file only. The last progress event can precede digest
/// verification, so only a successful return permits publishing the file.
pub(crate) fn download(
    http: &dyn Transport,
    release: &Release,
    output: &mut dyn Write,
    progress: impl FnMut(u64, u64),
) -> Result<(), Failure> {
    // Never use a URL supplied in JSON, even for an exact filename match.
    let url = format!(
        "{PROJECT}/releases/download/v{}/{}",
        release.version,
        release.filename()
    );
    let response = get(http, url, "application/octet-stream", DOWNLOAD_TIMEOUT)?;
    let mut stream =
        VerifiedBodyReader::with_progress(response.body, release.size, release.checksum, progress);
    // Keep transport, verification, and local-disk errors distinct for the GUI.
    let mut buf = [0; 64 * 1024];
    loop {
        let n = stream.read(&mut buf).map_err(|e| match e.kind() {
            io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof => Failure::Integrity,
            _ => Failure::Network,
        })?;
        if n == 0 {
            return Ok(());
        }
        output
            .write_all(buf.get(..n).ok_or(Failure::Integrity)?)
            .map_err(|_| Failure::File)?;
    }
}

pub(crate) fn verify(release: &Release, input: impl Read) -> Result<(), Failure> {
    copy_verified(
        input,
        &mut io::sink(),
        release.size,
        release.checksum,
        |_, _| {},
    )
    .map(|_| ())
    .map_err(|_| Failure::Integrity)
}

#[cfg(test)]
const ABC_SHA256: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

#[cfg(test)]
pub(crate) fn fixture(package: Package) -> Release {
    Release {
        version: "0.2.0".into(),
        package,
        size: 3,
        checksum: Checksum::from_hex_sha256(ABC_SHA256).unwrap(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune_update::transport::TransportError;
    use serde_json::{Value, json};

    const LATEST: &str = "https://api.github.com/repos/boogy777-lgtm/OPCLook/releases/latest";
    const DOWNLOAD: &str = "https://github.com/boogy777-lgtm/OPCLook/releases/download/v0.2.0/OPCLook-0.2.0-Setup-x64.exe";

    struct Mock(&'static str, u16, Vec<u8>);

    impl Transport for Mock {
        fn get(&self, req: &HttpRequest) -> Result<HttpResponse, TransportError> {
            assert_eq!(req.url, self.0);
            let accept = if self.0 == LATEST {
                "application/vnd.github+json"
            } else {
                "application/octet-stream"
            };
            assert!(
                req.headers
                    .iter()
                    .any(|(k, v)| k == "Accept" && v == accept)
            );
            assert!(
                req.headers
                    .iter()
                    .any(|(k, v)| k == "User-Agent" && v.starts_with("OPCLook/"))
            );
            let timeout = if self.0 == LATEST {
                CHECK_TIMEOUT
            } else {
                DOWNLOAD_TIMEOUT
            };
            assert_eq!(req.timeout, Some(timeout));
            if self.1 == 0 {
                return Err(TransportError::Network("offline".into()));
            }
            Ok(HttpResponse {
                status: self.1,
                headers: Vec::new(),
                body: Box::new(io::Cursor::new(self.2.clone())),
            })
        }
    }

    fn release() -> Value {
        let asset = |name| {
            json!({
                "name": name, "size": 3, "state": "uploaded",
                "digest": format!("sha256:{ABC_SHA256}"),
                "browser_download_url": "https://wrong.invalid/file"
            })
        };
        json!({
            "tag_name":"v0.2.0", "draft":false, "prerelease":false,
            "assets":[
                asset("OPCLook-0.2.0-x64.exe"),
                asset("OPCLook-0.2.0-Setup-x64.exe"),
                asset("OPCLook-0.2.0-Portable-x64.zip")
            ]
        })
    }

    fn metadata(value: Value) -> Mock {
        Mock(LATEST, 200, serde_json::to_vec(&value).unwrap())
    }

    #[test]
    fn checks_stable_versions_numerically_and_selects_exact_build() {
        let mock = metadata(release());
        for package in [Package::Setup, Package::Portable, Package::Standalone] {
            assert_eq!(check(&mock, "0.1.99", package), Ok(Some(fixture(package))));
            for current in ["0.2.0", "0.10.0"] {
                assert_eq!(check(&mock, current, package), Ok(None));
            }
        }
        let mut missing = release();
        missing["assets"][1]["name"] = json!("OPCLook-0.2.0-Setup-x64.exe.bak");
        assert_eq!(
            check(&metadata(missing), "0.1.0", Package::Setup),
            Err(Failure::Missing)
        );
    }

    #[test]
    fn rejects_unstable_tags_and_ambiguous_or_unverifiable_assets() {
        let invalid = |v| {
            assert_eq!(
                check(&metadata(v), "0.1.0", Package::Setup),
                Err(Failure::Invalid)
            )
        };
        for tag in ["v0.2", "0.2.0", "v0.2.0-dev", "v0.2.0+build", "v0.2.0/../x"] {
            let mut r = release();
            r["tag_name"] = json!(tag);
            invalid(r);
        }
        for flag in ["draft", "prerelease"] {
            let mut r = release();
            r[flag] = json!(true);
            invalid(r);
        }
        for (field, value) in [
            ("size", json!(0)),
            ("size", json!(MAX_PACKAGE + 1)),
            ("state", json!("open")),
            ("digest", Value::Null),
            ("digest", json!("sha256:abc")),
            ("digest", json!(format!("md5:{ABC_SHA256}"))),
        ] {
            let mut r = release();
            r["assets"][1][field] = value;
            invalid(r);
        }
        let mut duplicated = release();
        duplicated["assets"][0] = duplicated["assets"][1].clone();
        invalid(duplicated);
    }

    #[test]
    fn transport_and_bounded_metadata_errors_are_not_reported_as_up_to_date() {
        let lookup = |status, bytes| check(&Mock(LATEST, status, bytes), "0.1.0", Package::Setup);
        assert_eq!(lookup(0, vec![]), Err(Failure::Network));
        assert_eq!(lookup(403, vec![]), Err(Failure::Http(403)));
        let mut padded = serde_json::to_vec(&release()).unwrap();
        padded.resize(MAX_METADATA as usize + 1, b' ');
        assert_eq!(lookup(200, padded), Err(Failure::Invalid));
    }

    #[test]
    fn fixed_download_address_progress_and_reverification() {
        let release = check(&metadata(release()), "0.1.0", Package::Setup)
            .unwrap()
            .unwrap();
        let http = Mock(DOWNLOAD, 200, b"abc".to_vec());
        let mut file = Vec::new();
        let mut progress = None;
        download(&http, &release, &mut file, |n, total| {
            progress = Some((n, total))
        })
        .unwrap();
        assert_eq!(progress, Some((3, 3)));
        assert_eq!(file, b"abc");
        assert_eq!(verify(&release, file.as_slice()), Ok(()));
        for invalid in [b"ab".as_slice(), b"abcd", b"xyz"] {
            assert_eq!(verify(&release, invalid), Err(Failure::Integrity));
            assert_eq!(
                download(
                    &Mock(DOWNLOAD, 200, invalid.to_vec()),
                    &release,
                    &mut io::sink(),
                    |_, _| {}
                ),
                Err(Failure::Integrity)
            );
        }
        assert_eq!(
            download(&http, &release, &mut &mut [0u8; 2][..], |_, _| {}),
            Err(Failure::File)
        );
        assert_eq!(
            download(
                &Mock(DOWNLOAD, 206, b"abc".to_vec()),
                &release,
                &mut io::sink(),
                |_, _| {}
            ),
            Err(Failure::Http(206))
        );
    }
}
