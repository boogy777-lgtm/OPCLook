//! Validation and identity of OPC UA TCP endpoint URLs.
use std::net::{IpAddr, Ipv6Addr};
use std::str::FromStr;

// Keep the numeric parser default and both static LDS URLs identical without
// allocating or formatting a URL for each discovery request.
macro_rules! local_discovery {
    ($host:literal, $port:literal) => {
        pub const DEFAULT_UA_HOST: &str = $host;
        pub const DEFAULT_UA_PORT: u16 = $port;
        /// Try the numeric loopback before the hostname to avoid DNS delays.
        pub const DISCOVERY_URLS: [&str; 2] = [
            concat!("opc.tcp://", $host, ":", $port),
            concat!("opc.tcp://localhost:", $port),
        ];
    };
}
local_discovery!("127.0.0.1", 4840);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UaUrl {
    original: String,
    host: String,
    port: u16,
    explicit_port: bool,
    path: String,
    query_fragment: String,
    host_identity: HostIdentity,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum HostIdentity {
    Ip(IpAddr),
    Dns(String),
}

/// Canonical identity for discovery and scanner maps.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct UaUrlIdentity {
    host: HostIdentity,
    port: u16,
    path: String,
    query_fragment: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidUaUrl;

impl std::fmt::Display for InvalidUaUrl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("invalid OPC UA endpoint URL")
    }
}
impl std::error::Error for InvalidUaUrl {}

impl FromStr for UaUrl {
    type Err = InvalidUaUrl;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        if input.chars().any(char::is_control) {
            return Err(InvalidUaUrl);
        }
        let input = input.trim();
        let (scheme, rest) = input.split_once("://").ok_or(InvalidUaUrl)?;
        if !scheme.eq_ignore_ascii_case("opc.tcp") {
            return Err(InvalidUaUrl);
        }
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (authority, suffix) = rest.split_at(end);
        if authority.is_empty()
            || authority.contains('@')
            || authority.chars().any(char::is_whitespace)
        {
            return Err(InvalidUaUrl);
        }
        let (host, port) = if let Some(inner) = authority.strip_prefix('[') {
            let (host, tail) = inner.split_once(']').ok_or(InvalidUaUrl)?;
            host.parse::<Ipv6Addr>().map_err(|_| InvalidUaUrl)?;
            let port = if tail.is_empty() {
                None
            } else {
                Some(tail.strip_prefix(':').ok_or(InvalidUaUrl)?)
            };
            (host, port)
        } else {
            let (host, port) = authority
                .split_once(':')
                .map_or((authority, None), |(h, p)| (h, Some(p)));
            // The SDK treats `opc.tcp` hosts as opaque URL hosts. Reject its
            // forbidden authority characters here, before any caller can log
            // or dispatch an address the SDK itself cannot parse.
            if host.is_empty() || host.contains(['[', ']', '\\', '<', '>', '^', '|']) {
                return Err(InvalidUaUrl);
            }
            (host, port)
        };
        let explicit_port = port.is_some();
        let port = match port {
            Some(value) if !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()) => {
                value.parse::<u16>().map_err(|_| InvalidUaUrl)?
            }
            Some(_) => return Err(InvalidUaUrl),
            None => DEFAULT_UA_PORT,
        };
        if port == 0 {
            return Err(InvalidUaUrl);
        }
        let path_end = suffix.find(['?', '#']).unwrap_or(suffix.len());
        let (path, query_fragment) = suffix.split_at(path_end);
        Ok(Self {
            original: input.to_owned(),
            host: host.to_owned(),
            port,
            explicit_port,
            path: path.to_owned(),
            query_fragment: query_fragment.to_owned(),
            host_identity: host
                .parse::<IpAddr>()
                .map(HostIdentity::Ip)
                .unwrap_or_else(|_| HostIdentity::Dns(host.to_ascii_lowercase())),
        })
    }
}

impl UaUrl {
    pub fn host(&self) -> &str {
        &self.host
    }
    pub fn port(&self) -> u16 {
        self.port
    }
    pub fn explicit_port(&self) -> bool {
        self.explicit_port
    }
    pub fn as_str(&self) -> &str {
        &self.original
    }
    pub fn is_loopback(&self) -> bool {
        match &self.host_identity {
            HostIdentity::Ip(ip) => ip.is_loopback(),
            HostIdentity::Dns(name) => name == "localhost",
        }
    }
    pub fn is_authority_only(&self) -> bool {
        (self.path.is_empty() || self.path == "/") && self.query_fragment.is_empty()
    }

    /// The same resource through an IP that answered on this port. Never
    /// replace another literal IP or copy the discovery URL's path.
    pub fn direct_ip_alias(&self, peer: &Self) -> Option<Self> {
        let (HostIdentity::Dns(_), HostIdentity::Ip(ip)) =
            (&self.host_identity, &peer.host_identity)
        else {
            return None;
        };
        if self.port != peer.port {
            return None;
        }
        let address = std::net::SocketAddr::new(*ip, self.port);
        Some(Self {
            original: format!("opc.tcp://{address}{}{}", self.path, self.query_fragment),
            host: ip.to_string(),
            host_identity: HostIdentity::Ip(*ip),
            port: self.port,
            explicit_port: true,
            path: self.path.clone(),
            query_fragment: self.query_fragment.clone(),
        })
    }

    /// Return a stable, hashable identity for maps; parsing happens once.
    pub fn identity(&self) -> UaUrlIdentity {
        UaUrlIdentity {
            host: self.host_identity.clone(),
            port: self.port,
            path: self.path.trim_end_matches('/').to_owned(),
            query_fragment: self.query_fragment.clone(),
        }
    }

    /// Hostnames compare without allocation, IP literals by address, and paths
    /// retain case. A trailing path slash remains compatible with older files.
    pub fn same_endpoint(&self, other: &Self) -> bool {
        self.host_identity == other.host_identity
            && self.port == other.port
            && self.path.trim_end_matches('/') == other.path.trim_end_matches('/')
            && self.query_fragment == other.query_fragment
    }
}

impl std::ops::Deref for UaUrl {
    type Target = str;
    fn deref(&self) -> &str {
        self.as_str()
    }
}
impl std::fmt::Display for UaUrl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validation_and_identity_preserve_resources() {
        let a: UaUrl = "opc.tcp://[::1]/A?x=/".parse().unwrap();
        assert_eq!(
            (a.host(), a.port(), a.explicit_port()),
            ("::1", 4840, false)
        );
        let equivalent: UaUrl = "OPC.TCP://[0:0:0:0:0:0:0:1]:4840/A/?x=/".parse().unwrap();
        assert!(a.same_endpoint(&equivalent));
        assert_eq!(a.identity(), equivalent.identity());
        assert!(!a.same_endpoint(&"opc.tcp://[::1]:4840/a?x=/".parse().unwrap()));
        assert!(!a.same_endpoint(&"opc.tcp://[::1]:4840/A?x=".parse().unwrap()));
        assert!(
            "opc.tcp://HOST:4850/X"
                .parse::<UaUrl>()
                .unwrap()
                .same_endpoint(&"opc.tcp://host:4850/X".parse().unwrap())
        );
        for bad in [
            "opc.tcp://user:secret@host:4840",
            "http://host",
            "opc.tcp://:4840",
            "opc.tcp://[::1",
            "opc.tcp://host:bad",
            "opc.tcp://host:",
            "opc.tcp://host:0",
            "opc.tcp://host:+12",
            "opc.tcp://host/\npath",
            "opc.tcp://bad^host:4840",
            "opc.tcp://bad|host:4840",
            "opc.tcp://bad\\host:4840",
            // The underlying SDK URL parser rejects IPv6 zone identifiers.
            "opc.tcp://[fe80::1%25eth0]:4840",
        ] {
            assert!(bad.parse::<UaUrl>().is_err(), "{bad}");
        }
    }
}
