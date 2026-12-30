use super::*;
use crate::app::UaSearch;
use crate::bff::model::{UaEndpointInfo, validate_security_pair};
use crate::constants::SCAN_CONFIRM_THRESHOLD;
use rune_kit_core::{DialogMetrics, Skeleton, Spinner, headless, popover};

impl Form<'_> {
    pub(in super::super) fn da_discovery(&mut self, identity: Result<(), Tr>) -> El {
        let d = &self.s.app.dialogs.connect;
        let host = self.input(
            "da-host",
            Tr::NetworkAddr,
            Some(if d.da_explicit {
                Tr::UaHostHint
            } else {
                Tr::HintLocalAddr
            }),
            |app| &app.dialogs.connect.da_host,
            |app, v| {
                app.cancel_da_discovery();
                set_da_host(&mut app.dialogs.connect, v);
            },
        );
        let account = self.select(
            "da-identity",
            Tr::DaWindowsAccount,
            Some(&d.da_explicit),
            vec![
                (false, tr(self.lang, Tr::DaCurrentAccount).into()),
                (true, tr(self.lang, Tr::DaOtherAccount).into()),
            ],
            |app, explicit| {
                if app.dialogs.connect.da_explicit != explicit {
                    let d = invalidate_da_results(app);
                    d.clear_da_identity();
                    d.da_explicit = explicit;
                }
            },
        );
        let mut body = stack().child(line().child(host.shrink()).child(account.shrink()));
        if d.da_explicit {
            let user = self.input(
                "da-account",
                Tr::UserLabel,
                Some(Tr::DaAccountHint),
                |app| &app.dialogs.connect.da_account,
                |app, value| {
                    let d = invalidate_da_results(app);
                    zeroize::Zeroize::zeroize(&mut d.da_password);
                    d.da_account = value;
                },
            );
            let password = self.input(
                DA_PASSWORD,
                Tr::PasswordLabel,
                None,
                |app| &app.dialogs.connect.da_password,
                |app, value| {
                    let password = &mut invalidate_da_results(app).da_password;
                    zeroize::Zeroize::zeroize(password);
                    *password = value;
                },
            );
            let help = identity.err().unwrap_or(Tr::DaSessionPassword);
            body = body
                .child(line().child(user.shrink()).child(password.shrink()))
                .child(self.note(tr(self.lang, help)).key("da-auth-hint"));
        }
        body = body.child(if d.da_pending {
            self.action(Tr::StopSearch, true, App::cancel_da_discovery)
        } else {
            self.action(Tr::SearchLan, identity.is_ok(), |app| {
                let host = app.dialogs.connect.da_host.trim();
                if host.is_empty() {
                    app.discover_da_all();
                } else {
                    app.restart_da_discovery(host.to_owned());
                }
            })
        });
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
            let servers = self.select(
                "da-server",
                Tr::DaServersList,
                Some(&da_connect_target(d)),
                hits,
                |app, (host, id)| {
                    let d = &mut app.dialogs.connect;
                    let Some(hit) = d
                        .da_servers
                        .iter()
                        .find(|h| h.host == host && h.server.id == id)
                        .cloned()
                    else {
                        return;
                    };
                    if d.da_explicit && host != d.da_host.trim() {
                        return;
                    }
                    d.da_selected = Some(hit);
                    d.da_host = host;
                    d.da_manual = id;
                    d.error = None;
                },
            );
            body = body.child(servers.key("da-results"));
        } else if !d.da_pending {
            body = body.child(
                self.note(tr(self.lang, Tr::ListEmptyManual))
                    .key("da-empty"),
            );
        }
        body.child(self.input(
            "da-progid",
            Tr::ProgIdLabel,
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
            .help(fmt(lang, Tr::LdsHostTip, &[&DEFAULT_UA_PORT]));
        // A combined search stays on the first button even when only LDS is pending.
        let direct = !d.ua_search_host.trim().is_empty();
        let invalid_port = d.invalid_direct_port();
        let invalid_lds = !d.lds_host_valid();
        let combined = !direct && self.s.app.network.lease.is_none();
        let search_button = |label, start: fn(&mut App), running, valid: bool| {
            let button = if running {
                self.action(Tr::StopSearch, true, App::cancel_ua_search)
            } else {
                self.action(label, !busy && valid, start)
            };
            button.w(200.0).h(self.k.text_size(28.0))
        };
        let scan = search_button(
            Tr::SearchUaSubnet,
            search,
            matches!(
                d.ua_search,
                UaSearch::SingleHost { .. } | UaSearch::Auto { .. } | UaSearch::Subnet { .. }
            ),
            !(invalid_port || combined && invalid_lds),
        );
        let network = search_button(
            Tr::SearchLdsMdns,
            App::search_ua_network,
            matches!(d.ua_search, UaSearch::Network { .. }),
            !invalid_lds,
        );
        let mut body = stack().child(
            line()
                .items_end()
                .child(host.shrink().help(tr(lang, Tr::EmptySearchHint)))
                .child(port.w(92.0))
                .child(scan),
        );
        if invalid_port {
            body = body.child(
                self.error(&ConnectDialog::port_error(lang))
                    .key("ua-port-error")
                    .role("alert"),
            );
        }
        body = body.child(line().items_end().child(lds.shrink()).child(network));
        if invalid_lds {
            body = body.child(
                self.error(tr(lang, Tr::LdsHostInvalid))
                    .key("ua-lds-error")
                    .role("alert"),
            );
        }
        if let Some(count) = d.ua_search.confirmation_count() {
            body = body
                .child(self.note(fmt(
                    lang,
                    Tr::UaScanConfirmText,
                    &[&count, &SCAN_CONFIRM_THRESHOLD],
                )))
                .child(
                    line()
                        .child(self.action(Tr::Cancel, true, App::cancel_ua_search))
                        .child(self.action_variant(
                            Tr::StartSearch,
                            ButtonVariant::Submit,
                            true,
                            App::confirm_ua_subnet_scan,
                        )),
                );
        } else if let Some(error) = &d.ua_scan_error {
            body = body.child(self.error(error));
        }
        body.child(self.endpoints()).child(self.input(
            "ua-url",
            Tr::UrlLabel,
            Some(Tr::UaManualUrl),
            |app| &app.dialogs.connect.ua_url,
            |app, v| set_ua_url(&mut app.dialogs.connect, v),
        ))
    }

    fn endpoints(&mut self) -> El {
        let lang = self.lang;
        let d = &self.s.app.dialogs.connect;
        let k = self.k;
        let busy = d.ua_search.busy() && d.ua_search.confirmation_count().is_none();
        let mut header = line().child(
            text(tr(lang, Tr::FoundServers))
                .font(k.ty.small_medium)
                .color(k.c.text_muted),
        );
        if busy {
            let progress = if d.ua_search.scan_id().is_none() {
                tr(lang, Tr::SearchingUa).to_owned()
            } else if d.ua_scan_total == 0 {
                tr(lang, Tr::SearchingUaSubnet).to_owned()
            } else {
                fmt(
                    lang,
                    Tr::UaScanProgress,
                    &[&d.ua_scan_checked, &d.ua_scan_total, &d.ua_scan_found],
                )
            };
            header = header
                .child(rune::el().grow(1.0))
                .child(Spinner::new().size(14.0).build(k).label(progress.clone()))
                .child(
                    text(progress)
                        .font(k.ty.small)
                        .color(k.c.text_muted)
                        .shrink(),
                );
        }
        let body = col().w_full().gap(ITEM_SPACING.1).child(header);
        if busy && d.ua_discovered_endpoints.is_empty() {
            // Reserve exactly one field, without mounting fake select options.
            return body.child(
                col()
                    .key("ua-found-loading")
                    .w_full()
                    .h(k.text_size(28.0))
                    .justify_center()
                    .fill(k.c.bg_base)
                    .radius(k.radius.md)
                    .px(10.0)
                    .child(
                        Skeleton::new()
                            .height(7.0)
                            .lines(2)
                            .color(k.c.border_base)
                            .build(k)
                            .w_frac(0.7),
                    ),
            );
        }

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
        let mut available = false;
        let mut selected = None;
        let mut current_url = None;
        for endpoint in &d.ua_discovered_endpoints {
            if let Some(pair) = security(endpoint) {
                available = true;
                if endpoint.url.as_str() == d.ua_url {
                    // A more detailed reply can replace the selected bare
                    // address. Keep its URL visible even if Auto is still set.
                    current_url = Some(d.ua_url.as_str());
                    if pair == (d.ua_security_policy, d.ua_security_mode) {
                        selected = Some(option_id(endpoint));
                    }
                }
            } else {
                unsupported.push(format!(
                    "{} · {} · {} — {}",
                    endpoint.url,
                    endpoint.security_policy,
                    endpoint.security_mode,
                    tr(lang, Tr::UaTreeUnsupported)
                ));
            }
        }
        let placeholder = if available {
            Tr::UaChooseServer
        } else if d.ua_result_epoch == 0 {
            Tr::UaStartSearch
        } else {
            Tr::ListEmptyUrl
        };
        let open = available && self.s.dialogs.popup == Some(FOUND);
        // Keep Rune's field and use its headless listbox for variable-height
        // rows. The stock one-line menu truncates long URLs at 368 points.
        let mut field = Select::options(FOUND, std::iter::empty::<SelectOption>())
            .appearance(SelectAppearance::Field)
            .fill()
            .label(tr(lang, Tr::FoundServers))
            .placeholder(tr(lang, placeholder))
            .disabled(!available)
            .current(selected.as_deref())
            .current_label(current_url)
            .open(open)
            .on_toggle(|s: &mut State| {
                s.dialogs.popup = (s.dialogs.popup != Some(FOUND)).then_some(FOUND);
            });
        if let Some(url) = current_url {
            field = field.help(url);
        }
        if open {
            self.endpoint_menu(selected.as_deref());
        }
        body.child(field.build_trigger(k))
            .children(unsupported.into_iter().map(|message| self.note(message)))
    }

    fn endpoint_menu(&mut self, selected: Option<&str>) {
        let d = &self.s.app.dialogs.connect;
        let lang = self.lang;
        let k = self.k;
        let mut names = HashMap::new();
        for server in d.ua_search_results() {
            let name = server.application_name.trim();
            if !name.is_empty() {
                for ep in &server.endpoints {
                    names.entry(ep.url.identity()).or_insert(name);
                }
            }
        }
        let options = d.ua_discovered_endpoints.iter().filter_map(|ep| {
            let (policy, mode) = security(ep)?;
            let mut detail = match (policy, mode) {
                (UaSecurityPolicy::Auto, UaSecurityMode::Auto) => {
                    tr(lang, Tr::AutoLabel).to_owned()
                }
                (UaSecurityPolicy::None, UaSecurityMode::None) => {
                    tr(lang, Tr::SecModeNone).to_owned()
                }
                _ => format!(
                    "{} · {}",
                    security_policy_label(lang, policy),
                    security_mode_label(lang, mode)
                ),
            };
            if let Some(name) = names.get(&ep.url.identity()) {
                detail.push_str("  ·  ");
                detail.push_str(name);
            }
            Some(SelectOption::new(option_id(ep), ep.url.as_str()).detail(detail))
        });
        let (font, small) = (k.ty.ui_medium, k.ty.small);
        let (ink, muted, hover, pressed) = (k.c.text_base, k.c.text_muted, k.c.hover, k.c.pressed);
        let radius = k.radius.md;
        let padding = k
            .metrics
            .dialog
            .unwrap_or_else(|| DialogMetrics::kit(k))
            .padding;
        let surface = col()
            .w(CONNECT_WIDTH - 2.0 * padding)
            .max_h(288.0)
            .min_h(0.0)
            .shrink()
            .radius(radius)
            .fill(k.c.layer_01);
        headless::Select::new(FOUND)
            .open(true)
            .label(tr(lang, Tr::FoundServers))
            .options(options)
            .current(selected)
            .surface(k.elevate(surface, &k.elevation.floating))
            .rows_container(col().key("rows").w_full().padding(4.0).gap(2.0))
            .render_option(move |opt| {
                let mut row = col()
                    .w_full()
                    .px(10.0)
                    .py(6.0)
                    .gap(2.0)
                    .radius(radius)
                    .hover(hover)
                    .focus_highlight(hover)
                    .press(pressed)
                    .child(
                        text(opt.label)
                            .font(font)
                            .color(ink)
                            .wrap_anywhere()
                            .a11y_hidden(),
                    )
                    .child(
                        text(opt.detail.unwrap_or_default())
                            .font(small)
                            .color(muted)
                            .wrap_anywhere()
                            .a11y_hidden(),
                    );
                if opt.selected {
                    row = row.fill(pressed);
                }
                row
            })
            .on_close(|s: &mut State| s.dialogs.popup = None)
            .on_choose(|s: &mut State, id, _| {
                s.dialogs.popup = None;
                let d = &mut s.app.dialogs.connect;
                // New discoveries can replace a URL-only entry with detailed
                // variants. Never interpret a stale row index as another server.
                if let Some(ep) = d
                    .ua_discovered_endpoints
                    .iter()
                    .find(|ep| option_id(ep) == id)
                    && let Some((policy, mode)) = security(ep)
                {
                    set_ua_url(d, ep.url.as_str().to_owned());
                    d.ua_security_policy = policy;
                    d.ua_security_mode = mode;
                    s.app.validate_ua_security();
                    sync(s);
                }
            })
            .build_overlay_with(&mut self.popups, |rows| {
                rune_kit_core::scroll_bar(k, "ua-found-scroll", "scroll", popover::fit_scroll(rows))
                    .w_full()
                    .shrink()
                    .min_h(0.0)
            });
    }
}

const FOUND: &str = "ua-found";

fn option_id(ep: &UaEndpointInfo) -> String {
    format!("{}:{}:{}", ep.security_policy, ep.security_mode, ep.url)
}

fn invalidate_da_results(app: &mut App) -> &mut ConnectDialog {
    app.cancel_da_discovery();
    let d = &mut app.dialogs.connect;
    d.da_servers.clear();
    d.da_selected = None;
    d.error = None;
    d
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
    if d.da_host.trim() != host.trim() {
        zeroize::Zeroize::zeroize(&mut d.da_password);
        d.da_servers.clear();
    }
    d.error = None;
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
        let Some(port) = d.ua_port() else {
            return;
        };
        let url = ua_search_url(&d.ua_search_host, port);
        set_ua_url(d, url);
        app.search_ua_servers();
    } else if app.network.lease.is_some() {
        app.start_ua_subnet_scan();
    } else {
        app.search_ua_all();
    }
}

/// Only a validated port can reach URL construction. Bracket bare IPv6 literals.
pub(super) fn ua_search_url(host: &str, port: u16) -> String {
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
    fn da_auth_requires_the_selected_host_and_a_fresh_password_from_history() {
        let mut d = ConnectDialog::default();
        d.pane = ConnectPane::Da;
        d.da_explicit = true;
        d.da_account = "PLANT\\Operator".into();
        d.da_password = "transient".into();
        d.da_selected = Some(DaHit {
            host: "station".into(),
            server: ServerEntry {
                id: "Plant.Server".into(),
                description: String::new(),
            },
        });
        for invalid in ["", ".", "localhost", "other"] {
            d.da_host = invalid.into();
            assert!(endpoint_from_dialog(&d).is_none());
        }
        d.da_host = "station".into();
        let endpoint = endpoint_from_dialog(&d).unwrap();
        assert_eq!(endpoint.da_auth.as_ref().unwrap().account(), d.da_account);
        restore_recent(&mut d, &endpoint);
        assert!(d.da_explicit);
        assert_eq!(d.da_account, "PLANT\\Operator");
        assert!(d.da_password.is_empty());
        assert!(endpoint_from_dialog(&d).is_none());
        restore_recent(&mut d, &EndpointSpec::da("other", "Other.OPC"));
        assert!(!d.da_explicit && d.da_account.is_empty());
        assert!(endpoint_from_dialog(&d).unwrap().da_auth.is_none());
    }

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
