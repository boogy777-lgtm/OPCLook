//! An outbound Windows identity is private to one DA session or one direct OPCEnum request.
//! No serialization: history retains only the account name on EndpointSpec.
use std::{fmt, net::IpAddr, sync::Arc};
use zeroize::Zeroizing;

#[derive(Clone, PartialEq, Eq)]
pub struct DaCredentials {
    account: String,
    // Copying a command or reconnecting must not duplicate the secret buffer.
    password: Arc<Zeroizing<String>>,
}

impl fmt::Debug for DaCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DaCredentials(<redacted>)")
    }
}

impl DaCredentials {
    /// Accept down-level logon names (including a remote computer name) or a UPN.
    /// Do not trim the password. Embedded NULs would truncate the Win32 arguments.
    pub fn valid(account: &str, password: &str) -> bool {
        let account = account.trim();
        let component = |s: &str| !s.is_empty() && s.trim() == s;
        if account.chars().any(char::is_control)
            || account.contains('/')
            || password.is_empty()
            || password.contains('\0')
        {
            return false;
        }
        if let Some((domain, user)) = account.split_once('\\') {
            component(domain)
                && domain != "."
                && component(user)
                && !user.contains('\\')
                && !account.contains('@')
        } else {
            account.split_once('@').is_some_and(|(user, domain)| {
                component(user) && component(domain) && !domain.contains('@')
            })
        }
    }

    pub fn remote_host(host: &str) -> bool {
        let host = host.trim().trim_end_matches('.');
        if host.is_empty()
            || host.eq_ignore_ascii_case("localhost")
            || host.contains(['\\', '/', '@', '\0'])
            || host.chars().any(char::is_whitespace)
        {
            return false;
        }
        let addr = host
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .unwrap_or(host);
        match addr.parse::<IpAddr>() {
            Ok(ip) => !ip.to_canonical().is_loopback() && !ip.to_canonical().is_unspecified(),
            Err(_) => !host.contains([':', '[', ']']),
        }
    }

    pub fn new(account: &str, password: &str) -> Option<Self> {
        Self::valid(account, password).then(|| Self {
            account: account.trim().to_owned(),
            password: Arc::new(Zeroizing::new(password.to_owned())),
        })
    }

    pub fn account(&self) -> &str {
        &self.account
    }

    pub fn password(&self) -> &str {
        self.password.as_str()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{CommandKind, EndpointSpec};

    #[test]
    fn only_unambiguous_windows_names_and_nonempty_secrets() {
        for name in [r"SCADA-PC\Operator", r"PLANT\Иванов", "user@plant.example"] {
            assert!(DaCredentials::valid(name, " a "));
        }
        for name in [
            "", "bob", r".\bob", r"a\b\c", "a@", "@test", "a@@test", "d\\\0b", "a\\", r"\bob",
        ] {
            assert!(!DaCredentials::valid(name, "test"));
        }
        assert!(!DaCredentials::valid("a@b", ""));
        assert!(!DaCredentials::valid("a@b", "a\0b"));
        assert_eq!(
            DaCredentials::new(" a@b ", " a ").unwrap().password(),
            " a "
        );
    }

    #[test]
    fn no_explicit_identity_on_loopback_or_untargeted_searches() {
        for host in [
            "",
            "  ",
            ".",
            "LOCALHOST.",
            "127.0.0.2",
            "::1",
            "[::1]",
            "::ffff:127.0.0.1",
            "0.0.0.0",
            "host/other",
            "host\0x",
        ] {
            assert!(!DaCredentials::remote_host(host), "{host}");
        }
        for host in ["plant", "scada.local", "192.0.2.1", "2001:db8::1"] {
            assert!(DaCredentials::remote_host(host));
        }
    }

    #[test]
    fn password_never_appears_in_commands_or_history_and_cannot_downgrade_on_reload() {
        let mut endpoint = EndpointSpec::da("plant", "Vendor.Server");
        assert!(endpoint.da_auth_valid());
        let secret = "sample:do-not-print";
        let auth = DaCredentials::new(r"PLANT\reader", secret).unwrap();
        endpoint.set_da_auth(Some(auth.clone()));
        assert!(endpoint.da_auth_valid());
        let search = CommandKind::Discover {
            host: "plant".into(),
            da_auth: Some(auth),
        };
        let connect = CommandKind::Connect {
            endpoint: endpoint.clone(),
        };
        assert!(!format!("{search:?} {connect:?}").contains(secret));
        let json = serde_json::to_string(&endpoint).unwrap();
        assert!(!json.contains(secret));
        let mut back: EndpointSpec = serde_json::from_str(&json).unwrap();
        assert_eq!(back.user, endpoint.user);
        assert!(back.da_auth.is_none());
        assert!(!back.da_auth_valid());
        back.set_da_auth(None);
        assert!(back.da_auth_valid());
        endpoint.host.clear();
        assert!(!endpoint.da_auth_valid());
    }
}
