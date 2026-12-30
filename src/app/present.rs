use crate::bff::model::{EndpointSpec, Operation, Protocol};
use crate::i18n::{Lang, Tr, fmt, tr};

/// Compose the human-readable server name shown in the servers list / tab strip.
///
/// Name source per protocol:
/// - If the server advertised a name (set when the user picks a discovered
///   server: UA application name, DA description + ProgID), that name is used.
/// - OPC UA fallback: the `host:port` of the endpoint URL.
/// - OPC DA fallback: the ProgID (the address).
///
/// A remote host (not 127.0.0.1 / localhost / empty-local) appends
/// « — <host>» so two servers on different PCs are distinguishable. For UA the
/// suffix is only appended when an advertised name is used (the host:port
/// fallback already contains the host).
pub fn compose_server_name(endpoint: &EndpointSpec) -> String {
    let advertised = endpoint.display_name.as_deref();
    let base = match advertised {
        Some(name) => name.to_string(),
        None => match endpoint.protocol {
            Protocol::OpcUa => ua_host_port(&endpoint.address),
            Protocol::OpcDa => {
                if endpoint.address.is_empty() {
                    "?".to_string()
                } else {
                    endpoint.address.clone()
                }
            }
        },
    };
    let remote_host = match endpoint.protocol {
        Protocol::OpcDa => remote_host_opt(&endpoint.host),
        Protocol::OpcUa => {
            if advertised.is_some() {
                ua_url_host(&endpoint.address).filter(|h| is_remote_host(h))
            } else {
                None
            }
        }
    };
    let name = match remote_host {
        Some(host) => format!("{base} — {host}"),
        None => base,
    };
    if endpoint.protocol == Protocol::OpcDa && !endpoint.user.is_empty() {
        format!("{name} · {}", endpoint.user)
    } else {
        name
    }
}

/// The trim-able `host` for the DA suffix, `None` for local/empty hosts.
fn remote_host_opt(host: &str) -> Option<String> {
    let h = host.trim();
    if is_remote_host(h) {
        Some(h.to_string())
    } else {
        None
    }
}

/// True when `host` refers to a machine other than this one (not a loopback
/// address / localhost / empty local DA host).
fn is_remote_host(host: &str) -> bool {
    let h = host.trim();
    !h.is_empty() && !is_loopback_host(h)
}

/// The `host:port` portion of an `opc.tcp://host:port` URL (or the host when no
/// port is present). IPv6 literals are bracketed again: `[::1]:4840`.
fn ua_host_port(url: &str) -> String {
    match ua_url_host(url) {
        Some(host) if !host.is_empty() => {
            let shown = if host.contains(':') {
                format!("[{host}]")
            } else {
                host
            };
            match ua_url_port(url) {
                Some(port) => format!("{shown}:{port}"),
                None => shown,
            }
        }
        _ => url.to_string(),
    }
}

/// Host of a validated OPC UA URL; IPv6 brackets are removed.
pub(super) fn ua_url_host(url: &str) -> Option<String> {
    url.parse::<crate::bff::model::UaUrl>()
        .ok()
        .map(|url| url.host().to_owned())
}

fn ua_url_port(url: &str) -> Option<String> {
    let parsed = url.parse::<crate::bff::model::UaUrl>().ok()?;
    parsed.explicit_port().then(|| parsed.port().to_string())
}

pub(super) fn operation_label(lang: Lang, operation: Operation) -> String {
    use Tr::*;
    let key = match operation {
        Operation::Connect => OpConnect,
        Operation::Disconnect => OpDisconnect,
        Operation::Browse => OpBrowse,
        Operation::BrowseViews => OpBrowseViews,
        Operation::ResolveBrowsePath => OpResolvePath,
        Operation::AddItems | Operation::Add => OpAdd,
        Operation::RemoveItems | Operation::Remove => OpRemove,
        Operation::Read => OpRead,
        Operation::Write => OpWrite,
        Operation::DaProperties => OpDaProperties,
        Operation::DaValidate => OpDaValidate,
        Operation::DaActive => OpDaActive,
        Operation::Test => OpTest,
        Operation::Discover => OpDiscover,
        Operation::SearchServers => OpSearchServers,
        Operation::SearchNetwork => OpSearchNetwork,
        Operation::Subscription => OpSubscription,
        Operation::UaRuntime => OpUaRuntime,
    };
    tr(lang, key).to_string()
}

/// Map a scanner error token to a localized message. Unknown details keep the
/// technical text wrapped in the localized "scan failed" template.
pub(super) fn localize_scan_error(lang: Lang, detail: &str) -> String {
    if let Some(count) = detail
        .strip_prefix(crate::bff::ua::SCAN_SUBNET_TOO_LARGE)
        .and_then(|rest| rest.strip_prefix(':'))
    {
        return fmt(lang, Tr::UaScanTooLarge, &[&count]);
    }
    fmt(lang, Tr::UaScanFailed, &[&detail])
}

/// Hosts that must be discovered through loopback, never through the selected
/// physical adapter's local address: `localhost`, the whole `127.0.0.0/8`
/// block and `::1` (also in brackets or as an IPv4-mapped address).
pub(super) fn is_loopback_host(host: &str) -> bool {
    let host = host.trim();
    let host = host
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(host);
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    host.parse::<std::net::IpAddr>()
        .is_ok_and(|ip| ip.to_canonical().is_loopback())
}
