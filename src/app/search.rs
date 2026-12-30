use super::*;
use crate::bff::model::{CommandKind, LdsTarget, Protocol};
use crate::bff::net::NetworkBinding;
use crate::constants::{DEFAULT_UA_HOST, DEFAULT_UA_PORT};
use crate::i18n::{Tr, fmt, tr};
use crate::net::{NetworkLease, SubnetSpec};
use std::num::NonZeroU16;

impl ConnectDialog {
    pub(crate) fn ua_port(&self) -> Option<u16> {
        match self.ua_search_port.trim() {
            "" => Some(DEFAULT_UA_PORT),
            text => text.parse::<NonZeroU16>().ok().map(NonZeroU16::get),
        }
    }

    pub(crate) fn port_error(lang: Lang) -> String {
        fmt(
            lang,
            Tr::PortInvalid,
            &[&DEFAULT_UA_PORT, &NonZeroU16::MIN, &NonZeroU16::MAX],
        )
    }

    pub(crate) fn invalid_direct_port(&self) -> bool {
        !self.ua_search_host.trim().is_empty() && self.ua_port().is_none()
    }

    pub(crate) fn lds_host_valid(&self) -> bool {
        parse_lds_host(&self.ua_lds_host).is_ok()
    }
}

impl App {
    pub fn discover_da(&mut self, host: String) {
        self.dialogs.connect.da_discovery_started = true;
        let da_auth = match self.dialogs.connect.da_credentials() {
            Ok(auth) if auth.is_none() || host == self.dialogs.connect.da_host.trim() => auth,
            invalid => {
                let key = invalid.err().unwrap_or(Tr::DaRemoteHostRequired);
                self.dialogs.connect.error = Some(tr(self.lang(), key).to_owned());
                return;
            }
        };
        self.dialogs.connect.da_pending = true;
        self.dialogs.connect.error = None;
        let host_suffix = if host.is_empty() {
            String::new()
        } else {
            fmt(self.lang(), Tr::ServerHostSuffix, &[&host])
        };
        self.journal.info_l(Tr::ReqServerList, &[&host_suffix]);
        if let Err(error) = self.send_da_prepared(
            Owner::Discovery,
            CommandKind::Discover {
                host: host.clone(),
                da_auth,
            },
            PendingCtx::Host(host),
        ) {
            let message = error.localized(self.lang());
            let d = &mut self.dialogs.connect;
            d.da_auto_pending = d.da_auto_pending.saturating_sub(1);
            if d.da_auto_pending == 0 {
                d.da_pending = false;
            }
            d.show_search_error(ConnectPane::Da, message.clone());
            self.journal.error(message);
        }
    }

    pub fn cancel_da_discovery(&mut self) {
        if self.dialogs.connect.da_pending {
            self.engine.discard_discovery_operation(Operation::Discover);
            self.send(
                Owner::Discovery,
                Protocol::OpcDa,
                CommandKind::CancelDiscovery,
            );
        }
        let d = &mut self.dialogs.connect;
        d.da_pending = false;
        d.da_auto_pending = 0;
    }

    /// Start a direct DA host search, superseding previous DA discovery only.
    pub fn restart_da_discovery(&mut self, host: String) {
        self.cancel_da_discovery();
        let d = &mut self.dialogs.connect;
        d.da_servers.clear();
        d.da_selected = None;
        self.discover_da(host);
    }

    /// Combined DA discovery: this computer (empty host) plus every known remote
    /// DA host from settings/history (best effort). Results are merged as the
    /// per-host `Servers` events arrive.
    pub fn discover_da_all(&mut self) {
        self.cancel_da_discovery();
        // Never fan out a typed password across the recent-host list.
        if self.dialogs.connect.da_explicit {
            self.restart_da_discovery(self.dialogs.connect.da_host.trim().to_owned());
            return;
        }
        // Without an explicitly selected adapter only this computer is
        // discovered; remote search/connect is an explicit error instead of a
        // silent fallback to the default route.
        let has_adapter = self.network.lease.is_some();
        let mut hosts: Vec<String> = if has_adapter {
            self.settings
                .recent_endpoints
                .iter()
                .filter(|e| e.protocol == Protocol::OpcDa && e.user.is_empty())
                .map(|e| e.host.trim().to_string())
                .filter(|h| !h.is_empty() && !h.eq_ignore_ascii_case("localhost") && h != ".")
                .collect()
        } else {
            Vec::new()
        };
        hosts.sort();
        hosts.dedup();
        self.dialogs.connect.da_auto_pending = 1 + hosts.len();
        self.dialogs.connect.da_servers.clear();
        self.dialogs.connect.da_selected = None;
        self.discover_da(String::new());
        for host in hosts {
            self.discover_da(host);
        }
    }

    /// Keep accepted results. Retire request IDs before cancelling the worker
    /// so already queued replies cannot finish a later search.
    pub fn cancel_ua_search(&mut self) {
        let active = std::mem::replace(&mut self.dialogs.connect.ua_search, UaSearch::Idle);
        let command = match active {
            UaSearch::Idle => return,
            UaSearch::ConfirmSubnet { .. } => {
                self.dialogs.connect.ua_scan_error = None;
                return;
            }
            UaSearch::Subnet { scan_id } => {
                merge_ua_scan_servers(&mut self.dialogs.connect);
                CommandKind::CancelUaScan { scan_id }
            }
            UaSearch::SingleHost { .. } | UaSearch::Network { .. } | UaSearch::Auto { .. } => {
                for request in [active.host_request(), active.network_request()]
                    .into_iter()
                    .flatten()
                {
                    self.engine.discard_pending(Owner::Discovery, request);
                }
                CommandKind::CancelDiscovery
            }
        };
        self.send(Owner::Discovery, Protocol::OpcUa, command);
    }

    fn begin_ua_search(&mut self) {
        self.cancel_ua_search();
        // Every source replaces the previous search. The URL and security
        // controls belong to the user, not to the order in which replies arrive.
        let d = &mut self.dialogs.connect;
        d.ua_result_epoch = d.ua_result_epoch.wrapping_add(1);
        d.ua_search_results.clear();
        d.ua_discovered_endpoints.clear();
        d.ua_scan_servers.clear();
        d.ua_scan_error = None;
        d.ua_scan_checked = 0;
        d.ua_scan_total = 0;
        d.ua_scan_found = 0;
        d.error = None;
    }

    /// Search for OPC UA servers on the dialog's host:port fields. An empty
    /// host means "this computer + local network" -> a combined search that
    /// merges mDNS/LDS and the local UA discovery endpoints.
    pub fn search_ua_servers(&mut self) {
        let host = self.dialogs.connect.ua_search_host.trim().to_string();
        if host.is_empty() {
            self.search_ua_all();
            return;
        }
        let Some(port) = self.dialogs.connect.ua_port() else {
            self.dialogs.connect.error = Some(ConnectDialog::port_error(self.lang()));
            return;
        };
        let Some(bind) = self.search_binding(&host) else {
            self.dialogs.connect.error =
                Some(tr(self.lang(), Tr::SelectAdapterRequired).to_string());
            return;
        };
        self.begin_ua_search();
        self.journal
            .info_l(Tr::SearchingUaHost, &[&host, &port.to_string()]);
        match self.send(
            Owner::Discovery,
            Protocol::OpcUa,
            CommandKind::SearchUaServers {
                host,
                port,
                bind: Some(bind),
            },
        ) {
            Some(request) => self.dialogs.connect.ua_search = UaSearch::SingleHost { request },
            None => self.dialogs.connect.error = Some(self.status.clone()),
        }
    }

    /// Combined "empty host" UA search: `FindServersOnNetwork` (mDNS/LDS) plus
    /// ONE `FindServers` on this computer's loopback endpoint (`127.0.0.1` and
    /// `localhost` are the same endpoint, asking both only doubles the wait).
    /// Each reply is merged into the visible list immediately.
    pub fn search_ua_all(&mut self) {
        let Ok(lds) = self.lds_target_from_dialog() else {
            return;
        };
        let bind = self.current_network_binding();
        self.begin_ua_search();
        let mut host = None;
        let mut network = None;
        for kind in ua_all_commands(bind, lds) {
            let is_network = matches!(kind, CommandKind::SearchUaNetwork { .. });
            match self.send(Owner::Discovery, Protocol::OpcUa, kind) {
                Some(request) if is_network => network = Some(request),
                Some(request) => host = Some(request),
                None => self.dialogs.connect.error = Some(self.status.clone()),
            }
        }
        self.dialogs.connect.ua_search = match (host, network) {
            (Some(host), Some(network)) => UaSearch::Auto {
                pending: AutoPending::Both { host, network },
            },
            (Some(id), None) => UaSearch::Auto {
                pending: AutoPending::Host(id),
            },
            (None, Some(id)) => UaSearch::Auto {
                pending: AutoPending::Network(id),
            },
            (None, None) => UaSearch::Idle,
        };
    }

    /// The dialog's optional LDS host as a search target. `Ok(None)` when the
    /// field is empty. An unusable text or a missing adapter (for a non-local
    /// host) leaves a localized error in the dialog and returns `Err`. The
    /// text is remembered in the settings.
    fn lds_target_from_dialog(&mut self) -> Result<Option<LdsTarget>, LdsInputError> {
        let text = self.dialogs.connect.ua_lds_host.trim().to_string();
        let parsed = match parse_lds_host(&text) {
            Ok(parsed) => parsed,
            Err(_) => {
                self.dialogs.connect.error = Some(tr(self.lang(), Tr::LdsHostInvalid).to_string());
                return Err(LdsInputError::InvalidHost);
            }
        };
        let target = if let Some((host, port)) = parsed {
            let Some(bind) = self.search_binding(&host) else {
                self.dialogs.connect.error =
                    Some(tr(self.lang(), Tr::SelectAdapterRequired).to_string());
                return Err(LdsInputError::AdapterRequired);
            };
            Some(LdsTarget { host, port, bind })
        } else {
            None
        };
        // An unchanged LDS host skips the file write and cannot clear a
        // pending error from another change to the same settings file.
        if self.settings.ua.ua_lds_host != text {
            let result = self.settings.set_ua_lds_host(&text);
            self.record_settings_save(result);
        }
        Ok(target)
    }

    /// Consume one reply without waiting for the other discovery source.
    /// The caller merges the batch only if the request belongs to this search.
    pub(super) fn finish_ua_request(&mut self, request: RequestId, operation: Operation) -> bool {
        let d = &mut self.dialogs.connect;
        if !d.open {
            return false;
        }
        let remaining = match operation {
            Operation::SearchServers if d.ua_search.host_request() == Some(request) => {
                d.ua_search.network_request().map(AutoPending::Network)
            }
            Operation::SearchNetwork if d.ua_search.network_request() == Some(request) => {
                d.ua_search.host_request().map(AutoPending::Host)
            }
            _ => return false,
        };
        d.ua_search = remaining.map_or(UaSearch::Idle, |pending| UaSearch::Auto { pending });
        true
    }

    /// Request `GetEndpoints` discovery for the current dialog URL so the
    /// security combos can be populated before connecting. Returns false if the
    /// URL is not a usable opc.tcp:// endpoint.
    pub fn discover_ua_endpoints(&mut self) -> bool {
        let lang = self.lang();
        let url = self.dialogs.connect.ua_url.trim().to_string();
        if url.parse::<crate::bff::model::UaUrl>().is_err() {
            self.dialogs.connect.error = Some(fmt(lang, Tr::HintUaUrl, &[&DEFAULT_UA_PORT]));
            return false;
        }
        self.dialogs.connect.error = None;
        // The worker resolves endpoints during Connect; here we just clear the
        // stale combo list so the dialog reflects that discovery is pending
        // (it is refreshed from the search results / a connect attempt).
        self.dialogs.connect.ua_discovered_endpoints.clear();
        true
    }

    /// Validate the dialog's typed policy/mode selection.
    ///
    /// The pair is checked first (e.g. policy None + Sign is invalid), then —
    /// when the dialog already holds discovered endpoints — resolved against
    /// them so an unadvertised explicit choice is rejected before a connection
    /// is attempted. Returns true when the selection is usable; on failure the
    /// localized error is left in the dialog.
    pub fn validate_ua_security(&mut self) -> bool {
        let lang = self.lang();
        let d = &mut self.dialogs.connect;
        if let Err(err) =
            crate::bff::model::validate_security_pair(d.ua_security_policy, d.ua_security_mode)
        {
            d.error = Some(fmt(
                lang,
                Tr::SecurityInvalidCombination,
                &[&err.to_string()],
            ));
            return false;
        }
        // Search results may contain different servers. Validate only the
        // selected URL, never a different server's security capabilities.
        let selected_url = d.ua_url.parse::<crate::bff::model::UaUrl>().ok();
        let selected: Vec<_> = d
            .ua_discovered_endpoints
            .iter()
            .filter(|endpoint| {
                // An LDS registration is not a GetEndpoints reply.
                // With only a URL, connect will fetch and validate the actual
                // descriptions before CreateSession.
                !endpoint.is_discovery_url()
                    && selected_url
                        .as_ref()
                        .is_some_and(|url| endpoint.url.same_endpoint(url))
            })
            .cloned()
            .collect();
        if !selected.is_empty() {
            if let Err(error) = crate::bff::ua::validate_ua_security(
                d.ua_security_policy,
                d.ua_security_mode,
                &selected,
            ) {
                d.error = Some(crate::i18n::backend_text(lang, &error));
                return false;
            }
        }
        d.error = None;
        true
    }

    /// Validate the identity selector. Anonymous and X509 ignore the
    /// username/password fields; UserName requires a non-empty user name.
    pub fn validate_ua_identity(&mut self) -> bool {
        let lang = self.lang();
        let d = &mut self.dialogs.connect;
        if d.ua_identity == UaIdentity::UserName && d.ua_user.trim().is_empty() {
            d.error = Some(tr(lang, Tr::UaUserNameRequired).to_string());
            false
        } else {
            d.error = None;
            true
        }
    }

    /// Search for OPC UA servers advertized via mDNS/LDS (`FindServersOnNetwork`).
    /// With an "LDS host" in the dialog that host's LDS is asked (and mDNS when
    /// an adapter is chosen); without one, this computer's own LDS and mDNS.
    pub fn search_ua_network(&mut self) {
        let Ok(lds) = self.lds_target_from_dialog() else {
            return;
        };
        let bind = self.current_network_binding();
        if bind.is_none() && lds.is_none() {
            let message = tr(self.lang(), Tr::SelectAdapterRequired).to_string();
            self.dialogs.connect.error = Some(message);
            return;
        }
        self.begin_ua_search();
        match &lds {
            Some(target) => {
                let place = format!("{}:{}", target.host, target.port);
                self.journal.info_l(Tr::SearchingUaLds, &[&place]);
            }
            None => self.journal.info_l(Tr::SearchingUaNetwork, &[]),
        }
        match self.send(
            Owner::Discovery,
            Protocol::OpcUa,
            CommandKind::SearchUaNetwork { bind, lds },
        ) {
            Some(request) => self.dialogs.connect.ua_search = UaSearch::Network { request },
            None => self.dialogs.connect.error = Some(self.status.clone()),
        }
    }

    /// Start the N+1 subnet scan for the current lease. An over-large subnet is
    /// not launched: the dialog shows a confirmation prompt instead.
    pub fn start_ua_subnet_scan(&mut self) {
        let lang = self.lang();
        // A new scan supersedes a running one; its events are ignored once the
        // new scan id replaces the old one.
        self.begin_ua_search();
        let Some(lease) = self.network.lease.clone() else {
            self.dialogs.connect.error = Some(tr(lang, Tr::SelectAdapterRequired).to_string());
            return;
        };
        // A loopback-only lease scans just the loopback addresses; its /8
        // subnet must not turn into millions of targets.
        let subnet = if lease.local_ip().is_loopback() {
            None
        } else {
            Some(lease.subnet)
        };
        if let Some(subnet) = subnet {
            if subnet.needs_confirmation() {
                let count = subnet.usable_count();
                let d = &mut self.dialogs.connect;
                d.ua_search = UaSearch::ConfirmSubnet { count };
                d.ua_scan_error = Some(fmt(
                    lang,
                    Tr::UaScanConfirmText,
                    &[
                        &count.to_string(),
                        &crate::constants::SCAN_CONFIRM_THRESHOLD.to_string(),
                    ],
                ));
                return;
            }
        }
        self.launch_ua_subnet_scan(&lease, subnet);
    }

    /// Confirm an over-large subnet. The backend never scans above the cap, so
    /// confirmation explicitly narrows the run to loopback + the local address
    /// (the prompt says exactly that).
    pub fn confirm_ua_subnet_scan(&mut self) {
        if !matches!(
            self.dialogs.connect.ua_search,
            UaSearch::ConfirmSubnet { .. }
        ) {
            return;
        }
        self.dialogs.connect.ua_search = UaSearch::Idle;
        let lang = self.lang();
        let Some(lease) = self.network.lease.clone() else {
            self.dialogs.connect.error = Some(tr(lang, Tr::SelectAdapterRequired).to_string());
            return;
        };
        self.launch_ua_subnet_scan(&lease, None);
    }

    fn launch_ua_subnet_scan(&mut self, lease: &NetworkLease, subnet: Option<SubnetSpec>) {
        let Some(scan_id) = self.next_scan else {
            let message = tr(self.lang(), Tr::ScanIdsExhausted).to_string();
            self.dialogs.connect.ua_scan_error = Some(message.clone());
            self.journal.error(message);
            return;
        };
        self.next_scan = scan_id.successor();
        let binding = lease.network_binding();
        let local_ip = lease.local_ip();
        let d = &mut self.dialogs.connect;
        d.ua_search = UaSearch::Subnet { scan_id };
        d.ua_scan_error = None;
        self.journal.info_l(Tr::SearchingUaSubnet, &[]);
        if self
            .send(
                Owner::Discovery,
                Protocol::OpcUa,
                CommandKind::ScanUaNetwork {
                    scan_id,
                    bind: binding,
                    subnet,
                    local_ip,
                },
            )
            .is_none()
        {
            self.dialogs.connect.ua_search = UaSearch::Idle;
            self.dialogs.connect.ua_scan_error = Some(self.status.clone());
        }
    }
}

/// Merge the running scan's buffered servers into the dialog result list and
/// rebuild the security combo source.
pub(super) fn merge_ua_scan_servers(dialog: &mut ConnectDialog) {
    let servers = std::mem::take(&mut dialog.ua_scan_servers);
    if !servers.is_empty() {
        merge_ua_servers(dialog, servers);
    }
}

/// Deduplicate one scan result by application URI and, when the URI is missing
/// or distinct, by endpoint URL. Endpoints of a duplicate are unioned.
fn merge_ua_server(dialog: &mut ConnectDialog, server: crate::bff::model::UaServerInfo) {
    let app_uri = server.application_uri.trim();
    let mut existing = if app_uri.is_empty() {
        None
    } else {
        dialog
            .ua_search_results
            .iter()
            .position(|s| s.application_uri.trim().eq_ignore_ascii_case(app_uri))
    };
    if existing.is_none() {
        // URL fallback only when one side has no URI: two servers with
        // different application URIs are different servers even if a stale
        // discovery record points both at the same URL.
        existing = dialog.ua_search_results.iter().position(|s| {
            (app_uri.is_empty() || s.application_uri.trim().is_empty())
                && s.endpoints.iter().any(|existing| {
                    server
                        .endpoints
                        .iter()
                        .any(|incoming| existing.url.same_endpoint(&incoming.url))
                })
        });
    }
    match existing.and_then(|index| dialog.ua_search_results.get_mut(index)) {
        Some(existing) => {
            if existing.application_name.trim().is_empty() {
                existing
                    .application_name
                    .clone_from(&server.application_name);
            }
            if existing.application_uri.trim().is_empty() {
                existing.application_uri.clone_from(&server.application_uri);
            }
            for endpoint in server.endpoints {
                if !existing
                    .endpoints
                    .iter()
                    .any(|owned| same_ua_endpoint(owned, &endpoint))
                {
                    existing.endpoints.push(endpoint);
                }
            }
        }
        None => dialog.ua_search_results.push(server),
    }
}

/// Same URL can advertise several distinct security configurations.
fn same_ua_endpoint(
    left: &crate::bff::model::UaEndpointInfo,
    right: &crate::bff::model::UaEndpointInfo,
) -> bool {
    left.url.same_endpoint(&right.url)
        && left.security_policy == right.security_policy
        && left.security_mode == right.security_mode
}

/// Merge a batch of per-host results into the visible list (dedup by
/// application URI, then by endpoint URL; endpoints are unioned).
pub(super) fn merge_ua_servers(
    dialog: &mut ConnectDialog,
    servers: impl IntoIterator<Item = crate::bff::model::UaServerInfo>,
) {
    for server in servers {
        merge_ua_server(dialog, server);
    }
    refresh_ua_combos(dialog);
}

/// Rebuild the security-combo endpoint list from the current UA search results,
/// deduplicated by (url, policy, mode).
pub(super) fn refresh_ua_combos(dialog: &mut ConnectDialog) {
    let mut seen = std::collections::HashSet::new();
    let mut detailed = std::collections::HashSet::new();
    let mut eps = Vec::new();
    for server in &dialog.ua_search_results {
        for e in &server.endpoints {
            let key = (
                e.url.identity(),
                e.security_policy.clone(),
                e.security_mode.clone(),
            );
            if !e.is_discovery_url() {
                detailed.insert(key.0.clone());
            }
            if seen.insert(key) {
                eps.push(e.clone());
            }
        }
    }
    // A later mDNS/LDS record cannot restore Auto for an address that
    // advertised concrete or unsupported security settings.
    eps.retain(|e| !e.is_discovery_url() || !detailed.contains(&e.url.identity()));
    dialog.ua_discovered_endpoints = eps;
}

/// Parse the LDS host field: empty -> `Ok(None)`; otherwise `host[:port]` (an
/// IPv6 literal in brackets, an optional `opc.tcp://` prefix and trailing `/`
/// are tolerated). The port defaults to 4840.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LdsInputError {
    InvalidHost,
    AdapterRequired,
}

pub(crate) fn parse_lds_host(text: &str) -> Result<Option<(String, u16)>, LdsInputError> {
    let rest = text.trim();
    if rest.is_empty() {
        return Ok(None);
    }
    let candidate = if rest
        .get(..10)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("opc.tcp://"))
    {
        rest.to_owned()
    } else if rest.parse::<std::net::Ipv6Addr>().is_ok() {
        format!("opc.tcp://[{rest}]")
    } else {
        format!("opc.tcp://{rest}")
    };
    let url = candidate
        .parse::<crate::bff::model::UaUrl>()
        .map_err(|_| LdsInputError::InvalidHost)?;
    if !url.is_authority_only()
        || !url
            .host()
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | ':'))
    {
        return Err(LdsInputError::InvalidHost);
    }
    Ok(Some((url.host().to_owned(), url.port())))
}

/// The requests of the combined "empty host" UA search: LDS/mDNS when an
/// adapter is chosen or an LDS host is named, and always exactly ONE
/// `FindServers` on the loopback endpoint (`127.0.0.1`; `localhost` is the same
/// endpoint under another name).
pub(crate) fn ua_all_commands(
    bind: Option<NetworkBinding>,
    lds: Option<LdsTarget>,
) -> Vec<CommandKind> {
    let mut commands = Vec::new();
    if bind.is_some() || lds.is_some() {
        commands.push(CommandKind::SearchUaNetwork { bind, lds });
    }
    commands.push(CommandKind::SearchUaServers {
        host: DEFAULT_UA_HOST.to_string(),
        port: DEFAULT_UA_PORT,
        bind: Some(NetworkBinding::loopback()),
    });
    commands
}

#[cfg(test)]
mod scan_id_tests {
    use super::*;
    use crate::net::{AdapterAddress, AdapterId, AdapterInfo, AdapterSelection, AdapterState};

    #[test]
    fn last_scan_id_is_issued_once_and_exhaustion_is_visible() {
        let mut app = App::new_test();
        let ip = "127.0.0.1".parse().unwrap();
        let address = AdapterAddress {
            ip,
            prefix: 8,
            scope_id: None,
        };
        let lease = NetworkLease {
            generation: 1,
            requested: AdapterSelection::None,
            adapter: AdapterInfo {
                id: AdapterId::UNSPECIFIED,
                name: "test".into(),
                description: String::new(),
                state: AdapterState::Up,
                if_type: 0,
                addresses: vec![address],
                gateways: vec![],
                if_index: None,
                ipv6_if_index: None,
                luid: 0,
                metric: 0,
                is_physical: false,
                is_loopback: true,
            },
            local_address: address,
            subnet: SubnetSpec::new(ip, 8).unwrap(),
        };
        assert!(ScanId::new(0).is_none());
        app.next_scan = ScanId::new(u64::MAX);
        app.launch_ua_subnet_scan(&lease, None);
        assert_eq!(
            app.dialogs.connect.ua_search.scan_id(),
            ScanId::new(u64::MAX)
        );
        assert!(app.next_scan.is_none());
        app.dialogs.connect.ua_search = UaSearch::Idle;
        let before = app.journal.entries().len();
        app.launch_ua_subnet_scan(&lease, None);
        assert!(app.dialogs.connect.ua_search.scan_id().is_none());
        assert!(!app.dialogs.connect.ua_search.subnet_active());
        assert_eq!(
            app.dialogs.connect.ua_scan_error.as_deref(),
            Some(tr(app.lang(), Tr::ScanIdsExhausted))
        );
        assert_eq!(app.journal.entries().len(), before + 1);
    }
}
