use super::*;
use crate::bff::model::{UaEndpointInfo, validate_security_pair};
use crate::constants::{DEFAULT_UA_PORT, SCAN_CONFIRM_THRESHOLD};

impl Form<'_> {
    pub(in super::super) fn da_discovery(&mut self) -> El {
        let d = &self.s.app.dialogs.connect;
        let mut body = stack()
            .child(self.input(
                "da-host",
                Tr::NetworkAddr,
                Some(Tr::HintLocalAddr),
                |app| &app.dialogs.connect.da_host,
                |app, v| set_da_host(&mut app.dialogs.connect, v),
            ))
            .child(self.action(
                if d.da_pending {
                    Tr::PollingServers
                } else {
                    Tr::SearchLan
                },
                !d.da_pending,
                |app| {
                    let host = app.dialogs.connect.da_host.trim();
                    if host.is_empty() {
                        app.discover_da_all();
                    } else {
                        app.restart_da_discovery(host.to_owned());
                    }
                },
            ));
        if !d.da_servers.is_empty() {
            let hits = d
                .da_servers
                .iter()
                .filter_map(|hit| {
                    let mut name = da_advertised_name(&hit.server)?;
                    if !hit.host.is_empty() {
                        name = format!("{} · {name}", hit.host);
                    }
                    Some(((hit.host.clone(), hit.server.id.clone()), name))
                })
                .collect();
            body = body.child(self.select(
                "da-server",
                Tr::DaServersList,
                Some(&da_connect_target(d)),
                hits,
                |app, (host, id)| {
                    let d = &mut app.dialogs.connect;
                    d.da_selected = d
                        .da_servers
                        .iter()
                        .find(|h| h.host == host && h.server.id == id)
                        .cloned();
                    d.da_host = host;
                    d.da_manual = id;
                    d.error = None;
                },
            ));
        } else if !d.da_pending {
            body = body.child(self.note(tr(self.lang, Tr::ListEmptyManual)));
        }
        body.child(self.input(
            "da-progid",
            Tr::UrlLabel,
            Some(Tr::HintProgId),
            |app| &app.dialogs.connect.da_manual,
            |app, v| {
                let d = &mut app.dialogs.connect;
                d.da_manual = v;
                d.da_selected = None;
            },
        ))
    }

    pub(in super::super) fn ua_discovery(&mut self) -> El {
        let d = &self.s.app.dialogs.connect;
        let lang = self.lang;
        let busy = d.ua_search.busy();
        let host = self.input(
            "ua-host",
            Tr::AddressLabel,
            Some(Tr::UaHostHint),
            |app| &app.dialogs.connect.ua_search_host,
            |app, v| app.dialogs.connect.ua_search_host = v,
        );
        let port = self.input(
            "ua-port",
            Tr::PortLabel,
            Some(Tr::UaPortHint),
            |app| &app.dialogs.connect.ua_search_port,
            |app, v| app.dialogs.connect.ua_search_port = v,
        );
        let lds = self
            .input(
                "ua-lds",
                Tr::LdsHostLabel,
                Some(Tr::LdsHostHint),
                |app| &app.dialogs.connect.ua_lds_host,
                |app, v| app.dialogs.connect.ua_lds_host = v,
            )
            .help(tr(lang, Tr::LdsHostTip));
        let mut body = stack()
            .child(line().child(host.shrink()).child(port.shrink()))
            .child(self.action(Tr::SearchUaSubnet, !busy, search))
            .child(line().child(lds.shrink()).child(self.action(
                Tr::SearchLdsMdns,
                !busy,
                App::search_ua_network,
            )));
        if let Some(count) = d.ua_search.confirmation_count() {
            body = body
                .child(self.note(fmt(
                    lang,
                    Tr::UaScanConfirmText,
                    &[&count, &SCAN_CONFIRM_THRESHOLD],
                )))
                .child(
                    line()
                        .child(self.action(Tr::Cancel, true, App::cancel_ua_subnet_scan))
                        .child(self.action(Tr::Yes, true, App::confirm_ua_subnet_scan)),
                );
        } else if d.ua_search.scan_id().is_some() {
            let progress = if d.ua_scan_total == 0 {
                tr(lang, Tr::SearchingUaSubnet).to_owned()
            } else {
                fmt(
                    lang,
                    Tr::UaScanProgress,
                    &[&d.ua_scan_checked, &d.ua_scan_total, &d.ua_scan_found],
                )
            };
            body = body.child(
                line()
                    .child(self.note(progress).shrink())
                    .child(self.action(Tr::UaScanStop, true, App::cancel_ua_subnet_scan)),
            );
        } else if busy {
            body = body.child(self.note(tr(lang, Tr::SearchingUa)));
        } else if let Some(error) = &d.ua_scan_error {
            body = body.child(self.error(error));
        }
        if !d.ua_search_results().is_empty() {
            body = body.child(self.endpoints());
        }
        body.child(self.input(
            "ua-url",
            Tr::UrlLabel,
            Some(Tr::HintUaUrl),
            |app| &app.dialogs.connect.ua_url,
            |app, v| set_ua_url(&mut app.dialogs.connect, v),
        ))
    }

    fn endpoints(&mut self) -> El {
        let lang = self.lang;
        let d = &self.s.app.dialogs.connect;
        // Use the same deduplicated (URL, policy, mode) values as validation.
        // Application names are metadata, not address prefixes.
        let mut unsupported = Vec::new();
        for server in d
            .ua_search_results()
            .iter()
            .filter(|s| s.endpoints.is_empty())
        {
            let title = if server.application_name.is_empty() {
                &server.application_uri
            } else {
                &server.application_name
            };
            unsupported.push(format!("{title} · {}", tr(lang, Tr::UaTreeNoEndpoints)));
        }
        let mut variants = HashMap::new();
        let mut choices = Vec::new();
        for endpoint in &d.ua_discovered_endpoints {
            let url = endpoint.url.as_str();
            let Some((policy, mode)) = security(endpoint) else {
                unsupported.push(format!(
                    "{url} · {} · {} — {}",
                    endpoint.security_policy,
                    endpoint.security_mode,
                    tr(lang, Tr::UaTreeUnsupported)
                ));
                continue;
            };
            *variants.entry(endpoint.url.identity()).or_insert(0usize) += 1;
            choices.push((endpoint, policy, mode));
        }
        // Only disambiguate security in the open list. The closed field shows
        // the URL alone, beside the separate security selectors.
        let choices = choices
            .into_iter()
            .map(|(endpoint, policy, mode)| {
                let url = endpoint.url.as_str();
                let label = if variants
                    .get(&endpoint.url.identity())
                    .is_some_and(|n| *n > 1)
                {
                    format!(
                        "{url} · {} · {}",
                        security_policy_label(lang, policy),
                        security_mode_label(lang, mode)
                    )
                } else {
                    url.to_owned()
                };
                ((url.to_owned(), policy, mode), label)
            })
            .collect();
        let current = (d.ua_url.clone(), d.ua_security_policy, d.ua_security_mode);
        stack()
            .child(self.select_in(
                "ua-found",
                Tr::FoundServers,
                Some(&current),
                Some(&d.ua_url),
                choices,
                |s, (url, policy, mode)| {
                    let app = &mut s.app;
                    let d = &mut app.dialogs.connect;
                    set_ua_url(d, url);
                    d.ua_security_policy = policy;
                    d.ua_security_mode = mode;
                    app.validate_ua_security();
                },
            ))
            .children(unsupported.into_iter().map(|message| self.note(message)))
    }
}

fn set_da_host(d: &mut ConnectDialog, host: String) {
    // A selected server belongs to one host. Preserve manually typed ProgIDs.
    if d.da_selected
        .as_ref()
        .is_some_and(|hit| hit.server.id == d.da_manual)
    {
        d.da_manual.clear();
    }
    d.da_selected = None;
    d.da_host = host;
}

fn set_ua_url(d: &mut ConnectDialog, url: String) {
    if url != d.ua_url {
        // Do not carry approval of a server certificate, or a password, to
        // a different endpoint selected from the network.
        d.ua_trust_server_cert = crate::settings::default_trust_server_cert();
        d.ua_password.clear();
        d.ua_url = url;
    }
}

fn security(endpoint: &UaEndpointInfo) -> Option<(UaSecurityPolicy, UaSecurityMode)> {
    let policy = &endpoint.security_policy;
    let mode = &endpoint.security_mode;
    if endpoint.is_discovery_url() {
        // DiscoveryUrls provides only the URL. Resolve security at connect.
        return Some((UaSecurityPolicy::Auto, UaSecurityMode::Auto));
    }
    // Never downgrade an advertised but unsupported pair to Auto or None.
    policy.known().zip(mode.known()).filter(|(p, m)| {
        *p != UaSecurityPolicy::Auto
            && *m != UaSecurityMode::Auto
            && validate_security_pair(*p, *m).is_ok()
    })
}

fn search(app: &mut App) {
    let d = &mut app.dialogs.connect;
    if !d.ua_search_host.trim().is_empty() {
        let url = ua_search_url(&d.ua_search_host, &d.ua_search_port);
        set_ua_url(d, url);
        app.search_ua_servers();
    } else if app.network.lease.is_some() {
        app.start_ua_subnet_scan();
    } else {
        app.search_ua_all();
    }
}
/// Build a valid OPC UA URL from the search fields. An empty/invalid port
/// falls back to 4840 (the same value the search command uses), and a bare
/// IPv6 literal is bracketed.
pub(super) fn ua_search_url(host: &str, port_text: &str) -> String {
    let port = port_text
        .trim()
        .parse::<u16>()
        .ok()
        .filter(|port| *port > 0)
        .unwrap_or(DEFAULT_UA_PORT);
    let host = host.trim();
    let host = if host.starts_with('[') || !host.contains(':') {
        host.to_string()
    } else {
        format!("[{host}]")
    };
    format!("opc.tcp://{host}:{port}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::DaHit;
    use crate::bff::model::{AdvertisedMode, AdvertisedPolicy, ServerEntry};

    #[test]
    fn changing_hosts_drops_auto_selection_but_keeps_manual_prog_id() {
        let mut d = ConnectDialog::default();
        let hit = DaHit {
            host: "source".into(),
            server: ServerEntry {
                id: "Plant.Server".into(),
                description: String::new(),
            },
        };
        d.da_manual = hit.server.id.clone();
        d.da_selected = Some(hit.clone());
        set_da_host(&mut d, "another".into());
        assert!(d.da_selected.is_none());
        assert!(d.da_manual.is_empty());
        d.da_selected = Some(hit);
        d.da_manual = "Manual.Server".to_owned();
        set_da_host(&mut d, "other".into());
        assert_eq!(
            da_connect_target(&d),
            ("other".to_owned(), "Manual.Server".to_owned())
        );
    }

    #[test]
    fn switching_ua_endpoint_drops_certificate_trust_and_password() {
        let mut d = ConnectDialog::default();
        d.ua_url = "opc.tcp://first".to_owned();
        d.ua_trust_server_cert = true;
        d.ua_password = "transient".to_owned();
        set_ua_url(&mut d, "opc.tcp://second".into());
        assert!(!d.ua_trust_server_cert);
        assert!(d.ua_password.is_empty());
    }

    #[test]
    fn discovery_never_converts_unsupported_security_to_automatic()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut ep = UaEndpointInfo {
            url: "opc.tcp://localhost:4840".parse()?,
            security_policy: AdvertisedPolicy::Unspecified,
            security_mode: AdvertisedMode::Unspecified,
        };
        assert_eq!(
            security(&ep),
            Some((UaSecurityPolicy::Auto, UaSecurityMode::Auto))
        );
        ep.security_mode = AdvertisedMode::Known(UaSecurityMode::None);
        assert!(security(&ep).is_none());
        ep.security_policy = AdvertisedPolicy::from_wire("urn:other#None");
        assert!(security(&ep).is_none());
        ep.security_mode = AdvertisedMode::Known(UaSecurityMode::SignAndEncrypt);
        ep.security_policy = AdvertisedPolicy::Known(UaSecurityPolicy::None);
        assert!(security(&ep).is_none());
        ep.security_policy = AdvertisedPolicy::Known(UaSecurityPolicy::Basic256Sha256);
        assert_eq!(
            security(&ep),
            Some((
                UaSecurityPolicy::Basic256Sha256,
                UaSecurityMode::SignAndEncrypt
            ))
        );
        Ok(())
    }

    #[test]
    fn username_credentials_are_never_sent_for_other_identities() {
        let mut d = ConnectDialog::default();
        d.pane = ConnectPane::Ua;
        d.ua_url = "opc.tcp://localhost:4840".into();
        d.ua_user = "operator".into();
        d.ua_password = "transient".into();
        for identity in [
            UaIdentity::Anonymous,
            UaIdentity::Certificate,
            UaIdentity::UserName,
        ] {
            d.ua_identity = identity;
            assert!(endpoint_from_dialog(&d).is_some_and(|ep| {
                ep.ua_use_certificate == (identity == UaIdentity::Certificate)
                    && if identity == UaIdentity::UserName {
                        ep.user == d.ua_user && ep.password == d.ua_password
                    } else {
                        ep.user.is_empty() && ep.password.is_empty()
                    }
            }));
        }
        let mut recent = EndpointSpec::ua(d.ua_url.clone());
        recent.user = d.ua_user.clone();
        restore_recent(&mut d, &recent);
        assert_eq!(d.ua_identity, UaIdentity::UserName);
        assert!(d.ua_password.is_empty());
    }
}
