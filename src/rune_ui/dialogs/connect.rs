use super::settings::Profile;
use super::*;
use crate::app::{ConnectDialog, ConnectPane};
use crate::bff::model::{EndpointSpec, Protocol, UaSecurityMode, UaSecurityPolicy};
use crate::constants::{MAX_UA_SESSIONS, SESSION_TIMEOUT_MAX_MS, SESSION_TIMEOUT_MIN_MS};
use crate::net::{AdapterInfo, AdapterSelection, selectable_adapters};

use rune::icon;
use rune_kit_core::glyphs;
use rune_theme_opencode::icons as ic;

mod discovery;

// Leave space for endpoint paths and security choices. Rune clamps the dialog
// to the viewport and keeps the footer outside the scrollable body.
const CONNECT_WIDTH: f32 = 640.0;

fn pair(left: El, right: El) -> El {
    line()
        .items_end()
        .child(left.shrink())
        .child(right.shrink())
}

impl Form<'_> {
    pub(super) fn connect(&mut self) -> Dialog {
        let d = &self.s.app.dialogs.connect;
        let lang = self.lang;
        let dialog = self
            .dialog(
                "connect",
                tr(lang, Tr::ConnectToServer),
                App::close_connect_dialog,
            )
            .width(CONNECT_WIDTH);
        let mut actions = footer().child(self.action(Tr::Cancel, true, App::close_connect_dialog));
        if d.connecting.is_some() {
            return dialog
                .child(self.note(tr(lang, Tr::ConnectInProgress)))
                .footer(actions);
        }
        let mut tabs = line();
        let protocol = d.pane.protocol();
        for (pane, label) in [
            (ConnectPane::Ua, Tr::UaTab),
            (ConnectPane::Da, Tr::DaTab),
            (ConnectPane::Network { previous: protocol }, Tr::NetworkTab),
        ] {
            tabs = tabs.child(
                Button::new(tr(lang, label))
                    .pressed(pane == d.pane)
                    .variant(if pane == d.pane {
                        ButtonVariant::Contrast
                    } else {
                        ButtonVariant::Ghost
                    })
                    .on_press(move |s: &mut State| {
                        let app = &mut s.app;
                        if pane != app.dialogs.connect.pane {
                            app.select_connect_pane(pane);
                            s.dialogs.connect_options = false;
                            s.dialogs.popup = None;
                        }
                    })
                    .build(self.k),
            );
        }
        if d.pane == ConnectPane::Ua {
            tabs = tabs.child(rune::el().grow(1.0)).child(
                text(fmt(
                    lang,
                    Tr::UaSessionCounter,
                    &[&self.s.app.ua_session_count(), &MAX_UA_SESSIONS],
                ))
                .font(self.k.ty.small)
                .color(self.k.c.text_muted),
            );
        }
        let mut body = stack().child(tabs);
        if matches!(d.pane, ConnectPane::Network { .. }) {
            body = body.child(self.network());
            if self.s.app.settings_save_error.is_some() {
                if !self.s.app.settings.save_blocked {
                    actions = actions.child(self.action(Tr::UpdateRetry, true, |app| {
                        app.persist_settings();
                    }));
                }
                actions = self.settings_footer(actions);
            }
        } else {
            let (fields, valid) = self.connection_fields(protocol);
            body = body.child(fields);
            actions = actions.child(self.action(Tr::Connect, valid, connect));
        }
        let actions = if let Some(error) = &d.error {
            col()
                .w_full()
                .child(self.error(error).px(f32::from(WINDOW_MARGIN)))
                .child(actions)
        } else {
            actions
        };
        dialog.child(body).footer(actions)
    }

    // One layout owns row order and column sizes. Only the data and actions
    // of a row depend on the protocol. Keep edit keys stable across discovery.
    fn connection_fields(&mut self, protocol: Protocol) -> (El, bool) {
        let d = &self.s.app.dialogs.connect;
        let (address, identity, credentials, hint, valid) = match protocol {
            Protocol::OpcUa => {
                let hint = match d.ua_identity {
                    UaIdentity::Anonymous => Tr::UaAnonymousHint,
                    UaIdentity::Certificate => Tr::UaCertificateHint,
                    UaIdentity::UserName if d.ua_security_mode == UaSecurityMode::None => {
                        Tr::UaUserUnencrypted
                    }
                    UaIdentity::UserName => Tr::UaPasswordHint,
                };
                (
                    self.ua_address(),
                    self.ua_identity(),
                    (d.ua_identity == UaIdentity::UserName).then(|| self.ua_credentials()),
                    Ok(hint),
                    ua_can_connect(d),
                )
            }
            Protocol::OpcDa => {
                let check = d.validate_da_identity();
                let hint = if d.da_explicit {
                    Tr::DaTargetHint
                } else {
                    Tr::DaLocalAccountHint
                };
                (
                    self.da_address(),
                    self.da_identity(),
                    d.da_explicit.then(|| self.da_credentials()),
                    check.map(|()| hint),
                    check.is_ok() && (!d.da_manual.trim().is_empty() || d.da_selected.is_some()),
                )
            }
        };
        let mut body = stack()
            .key(match protocol {
                Protocol::OpcUa => "ua-form",
                Protocol::OpcDa => "da-form",
            })
            .child(pair(address, identity).key("connection-address"));
        if let Some((user, password)) = credentials {
            body = body.child(pair(user, password).key("connection-credentials"));
        }
        let (message, color) = match hint {
            Ok(msg) => (msg, self.k.c.text_muted),
            Err(msg) => (msg, self.k.c.danger.fg),
        };
        let mut note = line()
            .key("connection-hint")
            .child(
                icon(&ic::LOCK, self.k.text_size(14.))
                    .color(color)
                    .a11y_hidden(),
            )
            .child(
                text(tr(self.lang, message))
                    .font(self.k.ty.small)
                    .color(color)
                    .shrink()
                    .wrap_anywhere(),
            );
        if hint.is_err() {
            note = note.role("alert");
        }
        let target = match protocol {
            Protocol::OpcUa => self.ua_target(),
            Protocol::OpcDa => self.da_target(),
        };
        body = body
            .child(note)
            .child(self.server_search(protocol).key("connection-search"))
            .child(target.key("connection-target"))
            .child(self.protocol_options(protocol).key("connection-options"))
            .child(super::super::line(self.k).key("profile-divider"))
            .child(
                self.profile(Profile::Connection(protocol), protocol)
                    .key("connection-profile"),
            );
        (body, valid)
    }

    fn ua_identity(&mut self) -> El {
        let d = &self.s.app.dialogs.connect;
        let lang = self.lang;
        let identities = [
            (UaIdentity::Anonymous, Tr::IdentityAnonymous),
            (UaIdentity::UserName, Tr::IdentityUserName),
            (UaIdentity::Certificate, Tr::IdentityCertificate),
        ]
        .into_iter()
        .map(|(i, l)| (i, tr(lang, l).into()))
        .collect();
        self.select(
            "ua-identity",
            Tr::IdentityLabel,
            Some(&d.ua_identity),
            identities,
            |app, identity| app.dialogs.connect.ua_identity = identity,
        )
    }

    fn ua_credentials(&self) -> (El, El) {
        (
            self.input(
                "ua-user",
                Tr::UserLabel,
                None,
                |app| &app.dialogs.connect.ua_user,
                |app, v| app.dialogs.connect.ua_user = v,
            ),
            self.input(
                PASSWORD,
                Tr::PasswordLabel,
                None,
                |app| &app.dialogs.connect.ua_password,
                |app, v| app.dialogs.connect.ua_password = v,
            ),
        )
    }

    fn protocol_options(&mut self, protocol: Protocol) -> El {
        let lang = self.lang;
        let d = &self.s.app.dialogs.connect;
        let (title, pictogram, summary, available) = match protocol {
            Protocol::OpcUa => {
                let mut summary = format!(
                    "{} · {}",
                    security_policy_label(lang, d.ua_security_policy),
                    security_mode_label(lang, d.ua_security_mode)
                );
                if d.ua_trust_server_cert {
                    summary = format!("{} · {summary}", tr(lang, Tr::UaTrustEnabled));
                }
                (Tr::UaProtectionSession, &ic::SHIELD, summary, true)
            }
            Protocol::OpcDa => {
                // Saved hosts are not live OPCEnum results.
                let count = self
                    .s
                    .app
                    .settings
                    .recent_endpoints
                    .iter()
                    .filter(|e| e.protocol == protocol)
                    .count();
                let summary = if count == 0 {
                    tr(lang, Tr::DaNoRecentConnections).to_owned()
                } else {
                    fmt(lang, Tr::DaHistoryCount, &[&count])
                };
                (Tr::DaRecentConnections, &glyphs::CLOCK, summary, count > 0)
            }
        };
        let expanded = available && self.s.dialogs.connect_options;
        let label = tr(lang, title);
        let muted = self.k.c.text_muted;
        let small = self.k.ty.small;
        let button = Button::new(label)
            .icon(pictogram)
            .expanded(expanded)
            .disabled(!available)
            .help(summary.clone())
            .label_with(move |font, ink| {
                row()
                    .center_y()
                    .gap(ITEM_SPACING.0)
                    .grow(1.)
                    .shrink()
                    .min_w(0.)
                    .child(text(label).font(font).color(ink))
                    .child(rune::el().grow(1.))
                    .child(text(summary).font(small).color(muted).shrink().truncate())
            })
            .trailing(
                icon(&ic::CHEVRON_DOWN, self.k.text_size(14.))
                    .key("protocol-chevron")
                    .color(muted)
                    .rotate(if expanded { std::f32::consts::PI } else { 0. }),
            )
            .on_press(|s: &mut State| {
                s.dialogs.popup = None;
                s.dialogs.connect_options = !s.dialogs.connect_options;
            })
            .build(self.k)
            .key("protocol-options")
            .w_full()
            .h(self.k.text_size(32.));
        let mut body = stack().child(button);
        if expanded {
            match protocol {
                Protocol::OpcUa => body = body.child(self.ua_security().key("ua-security")),
                Protocol::OpcDa => {
                    if let Some(recent) = self.recent(protocol) {
                        body = body.child(recent.key("da-history")).child(
                            self.note(tr(lang, Tr::DaHistoryHint))
                                .font(small)
                                .color(muted)
                                .key("da-history-hint"),
                        );
                    }
                }
            }
        }
        body
    }

    fn ua_security(&mut self) -> El {
        let d = &self.s.app.dialogs.connect;
        let lang = self.lang;
        let policies = UaSecurityPolicy::ALL
            .into_iter()
            .map(|p| (p, security_policy_label(lang, p).to_owned()))
            .collect();
        let modes = UaSecurityMode::ALL
            .into_iter()
            .map(|m| (m, security_mode_label(lang, m).to_owned()))
            .collect();
        let policy = self.select(
            "ua-policy",
            Tr::SecPolicyLabel,
            Some(&d.ua_security_policy),
            policies,
            |app, p| {
                app.dialogs.connect.ua_security_policy = p;
                app.validate_ua_security();
            },
        );
        let mode = self.select(
            "ua-mode",
            Tr::SecModeLabel,
            Some(&d.ua_security_mode),
            modes,
            |app, m| {
                app.dialogs.connect.ua_security_mode = m;
                app.validate_ua_security();
            },
        );
        let timeout = self
            .number(
                "session-timeout",
                Tr::SessionTimeoutLabel,
                f64::from(d.ua_session_timeout),
                f64::from(SESSION_TIMEOUT_MIN_MS)..=f64::from(SESSION_TIMEOUT_MAX_MS),
                |app, v| app.dialogs.connect.ua_session_timeout = v as u32,
            )
            .help(fmt(
                lang,
                Tr::SessionTimeoutInfo,
                &[&SESSION_TIMEOUT_MIN_MS, &SESSION_TIMEOUT_MAX_MS],
            ));
        let trust = self
            .check(
                Tr::TrustServerCertCheck,
                d.ua_trust_server_cert,
                true,
                |app| {
                    let d = &mut app.dialogs.connect;
                    d.ua_trust_server_cert = !d.ua_trust_server_cert;
                },
            )
            .help(tr(lang, Tr::TrustServerCertTip));
        stack()
            .child(pair(policy, mode))
            .child(pair(timeout, col().w_full().child(trust)))
    }

    fn recent(&mut self, protocol: Protocol) -> Option<El> {
        let recent: Vec<_> = self
            .s
            .app
            .settings
            .recent_endpoints
            .iter()
            .filter(|e| e.protocol == protocol)
            .cloned()
            .collect();
        if recent.is_empty() {
            return None;
        }
        let choices = recent
            .iter()
            .enumerate()
            .map(|(i, e)| (i, e.session_label()))
            .collect();
        Some(self.select(
            "recent-endpoint",
            Tr::Recent,
            None,
            choices,
            move |app, i| {
                if let Some(endpoint) = recent.get(i) {
                    if endpoint.protocol == Protocol::OpcDa {
                        app.cancel_da_discovery();
                    }
                    restore_recent(&mut app.dialogs.connect, endpoint);
                }
            },
        ))
    }

    fn network(&mut self) -> El {
        let lang = self.lang;
        let app = &self.s.app;
        let rows = selectable_adapters(&app.network.adapters);
        let selection = app.settings.adapter_selection();
        let selected = rows
            .iter()
            .copied()
            .find(|a| Some(a.id) == selection.adapter_id());
        let mut choices = vec![(
            AdapterSelection::None,
            tr(lang, Tr::NetworkNotSelected).to_owned(),
        )];
        choices.extend(rows.iter().map(|a| {
            (
                AdapterSelection::Adapter(a.id),
                format!(
                    "{} ({})",
                    adapter_display_name(lang, a),
                    adapter_type_label(lang, a)
                ),
            )
        }));
        let mut body = stack()
            .child(self.select(
                "network-adapter",
                Tr::NetworkAdapterCombo,
                Some(&selection),
                choices,
                |app, adapter| {
                    if adapter != app.settings.adapter_selection() {
                        app.apply_network_selection(adapter, None);
                    }
                },
            ))
            .child(self.action(Tr::NetworkRefresh, true, App::refresh_network));
        if app.network.refresh_failed {
            body = body.child(self.error(tr(lang, Tr::NetworkRefreshFailed)));
        }
        if let Some(adapter) = selected {
            let id = adapter.id;
            let current = adapter
                .select_address(app.settings.selected_local_ip())
                .map(|a| a.ip);
            if current.is_none() {
                body = body.child(self.error(tr(lang, Tr::NetworkNoIp)));
            }
            if !adapter.addresses.is_empty() {
                let choices = adapter
                    .addresses
                    .iter()
                    .map(|a| (a.ip, a.display_with_prefix()))
                    .collect();
                body = body.child(self.select(
                    "network-ip",
                    Tr::NetworkAddressChoice,
                    current.as_ref(),
                    choices,
                    move |app, ip| {
                        app.apply_network_selection(AdapterSelection::Adapter(id), Some(ip))
                    },
                ));
            }
        } else if !selection.is_none() {
            body = body
                .child(self.error(tr(lang, Tr::NetworkStaleAdapter)))
                .child(self.action(Tr::NetworkForget, true, |app| {
                    app.apply_network_selection(AdapterSelection::None, None)
                }));
        } else {
            body = body.child(self.note(tr(
                lang,
                if rows.is_empty() {
                    Tr::NetworkEmptyList
                } else {
                    Tr::NetworkSelectAdapterHint
                },
            )));
        }
        if app.settings_save_error.is_some() {
            body
        } else {
            body.child(self.note(tr(lang, Tr::NetworkApplyHint)))
        }
    }
}

fn restore_recent(dialog: &mut ConnectDialog, endpoint: &EndpointSpec) {
    dialog.error = None;
    match endpoint.protocol {
        Protocol::OpcDa => {
            dialog.clear_da_identity();
            dialog.da_explicit = !endpoint.user.is_empty();
            dialog.da_account.clone_from(&endpoint.user);
            dialog.da_servers.clear();
            dialog.da_acquisition = endpoint.acquisition.clone();
            dialog.da_host = endpoint.host.clone();
            dialog.da_manual = endpoint.address.clone();
            dialog.da_selected = None;
        }
        Protocol::OpcUa => {
            dialog.ua_acquisition = endpoint.acquisition.clone();
            dialog.ua_url = endpoint.address.clone();
            dialog.ua_security_policy = endpoint.ua_security_policy;
            dialog.ua_security_mode = endpoint.ua_security_mode;
            dialog.ua_trust_server_cert = endpoint.ua_trust_server_cert;
            dialog.ua_session_timeout = endpoint
                .ua_session_timeout
                .unwrap_or(dialog.ua_session_timeout);
            dialog.ua_identity = if endpoint.ua_use_certificate {
                UaIdentity::Certificate
            } else if !endpoint.user.is_empty() {
                UaIdentity::UserName
            } else {
                UaIdentity::Anonymous
            };
            dialog.ua_user = endpoint.user.clone();
            // Passwords are deliberately not persisted.
            dialog.ua_password.clear();
        }
    }
}
fn adapter_type_label(lang: Lang, adapter: &AdapterInfo) -> &'static str {
    if adapter.is_loopback {
        tr(lang, Tr::NetworkTypeLoopback)
    } else if adapter.is_physical {
        tr(lang, Tr::NetworkTypePhysical)
    } else {
        tr(lang, Tr::NetworkTypeVirtual)
    }
}

fn adapter_display_name(lang: Lang, adapter: &AdapterInfo) -> String {
    if adapter.name.trim().is_empty() {
        if adapter.is_loopback {
            tr(lang, Tr::NetworkLoopbackName).to_string()
        } else {
            adapter.id.to_string()
        }
    } else {
        adapter.name.clone()
    }
}

/// Localized label for a typed security policy. Exhaustive: a new enum variant
/// cannot be added without a UI label.
pub(super) fn security_policy_label(lang: Lang, policy: UaSecurityPolicy) -> &'static str {
    match policy {
        UaSecurityPolicy::Auto => tr(lang, Tr::AutoLabel),
        UaSecurityPolicy::None => tr(lang, Tr::SecPolicyNone),
        UaSecurityPolicy::Basic128Rsa15 => tr(lang, Tr::SecPolicyBasic128Rsa15),
        UaSecurityPolicy::Basic256 => tr(lang, Tr::SecPolicyBasic256),
        UaSecurityPolicy::Basic256Sha256 => tr(lang, Tr::SecPolicyBasic256Sha256),
        UaSecurityPolicy::Aes128Sha256RsaOaep => tr(lang, Tr::SecPolicyAes128Sha256RsaOaep),
        UaSecurityPolicy::Aes256Sha256RsaPss => tr(lang, Tr::SecPolicyAes256Sha256RsaPss),
    }
}

/// Localized label for a typed security mode. Exhaustive like the policy one.
pub(super) fn security_mode_label(lang: Lang, mode: UaSecurityMode) -> &'static str {
    match mode {
        UaSecurityMode::Auto => tr(lang, Tr::AutoLabel),
        UaSecurityMode::None => tr(lang, Tr::SecModeNone),
        UaSecurityMode::Sign => tr(lang, Tr::SecModeSign),
        UaSecurityMode::SignAndEncrypt => tr(lang, Tr::SecModeSignAndEncrypt),
    }
}
fn ua_can_connect(dialog: &ConnectDialog) -> bool {
    !dialog.ua_url.trim().is_empty()
        && dialog.ua_search.confirmation_count().is_none()
        && (dialog.ua_search.scan_id().is_none()
            || dialog
                .ua_discovered_endpoints
                .iter()
                .any(|ep| ep.url.as_str() == dialog.ua_url.trim()))
}

fn connect(app: &mut App) {
    let lang = app.lang();
    if !app.dialogs.connect.open || app.dialogs.connect.connecting.is_some() {
        return;
    }
    let protocol = app.dialogs.connect.pane.protocol();
    if protocol == Protocol::OpcDa
        && let Err(key) = app.dialogs.connect.validate_da_identity()
    {
        app.dialogs.connect.error = Some(tr(lang, key).to_owned());
        return;
    }
    if protocol == Protocol::OpcUa && (!app.validate_ua_security() || !app.validate_ua_identity()) {
        // Invalid security or a UserName identity without a user name:
        // keep the dialog open with the localized error instead of silently
        // connecting with different credentials.
        return;
    }
    let Some(endpoint) = endpoint_from_dialog(&app.dialogs.connect) else {
        app.dialogs.connect.error = Some(tr(lang, Tr::ValueNotServer).to_owned());
        return;
    };
    if protocol == Protocol::OpcUa {
        // A selected result can be used immediately. Validate it first so an
        // invalid identity or security setting never interrupts discovery.
        app.cancel_ua_search();
        // Certificate trust is scoped to one endpoint, never a global setting.
        app.settings.ua.ua_security_policy = endpoint.ua_security_policy;
        app.settings.ua.ua_security_mode = endpoint.ua_security_mode;
        app.settings.ua.ua_session_timeout_ms = app.dialogs.connect.ua_session_timeout;
        app.persist_settings();
    }
    app.connect_from_dialog(endpoint);
}

fn endpoint_from_dialog(dialog: &ConnectDialog) -> Option<EndpointSpec> {
    match dialog.pane {
        ConnectPane::Network { .. } => None,
        ConnectPane::Da => {
            let (host, address) = da_connect_target(dialog);
            if address.trim().is_empty() || (dialog.da_explicit && host != dialog.da_host.trim()) {
                return None;
            }
            let advertised = dialog
                .da_servers
                .iter()
                .find(|hit| hit.server.id == address && hit.host == host)
                .and_then(|hit| da_advertised_name(&hit.server));
            let mut endpoint = EndpointSpec::da(host, address).with_advertised_name(advertised);
            endpoint.set_da_auth(dialog.da_credentials().ok()?);
            endpoint.acquisition = dialog.da_acquisition.clone();
            Some(endpoint)
        }
        ConnectPane::Ua => {
            if !ua_can_connect(dialog) {
                return None;
            }
            let mut endpoint = EndpointSpec::ua(dialog.ua_url.trim().to_owned());
            endpoint.acquisition = dialog.ua_acquisition.clone();
            let url = endpoint.address.parse::<crate::bff::model::UaUrl>().ok();
            let advertised = dialog
                .ua_search_results()
                .iter()
                .find(|server| {
                    server
                        .endpoints
                        .iter()
                        .any(|e| url.as_ref().is_some_and(|u| e.url.same_endpoint(u)))
                })
                .filter(|server| !server.application_name.trim().is_empty())
                .map(|server| server.application_name.clone());
            endpoint = endpoint.with_advertised_name(advertised);
            endpoint.ua_security_policy = dialog.ua_security_policy;
            endpoint.ua_security_mode = dialog.ua_security_mode;
            endpoint.ua_trust_server_cert = dialog.ua_trust_server_cert;
            endpoint.ua_session_timeout = Some(dialog.ua_session_timeout);
            match dialog.ua_identity {
                UaIdentity::Anonymous => {}
                UaIdentity::Certificate => endpoint.ua_use_certificate = true,
                UaIdentity::UserName => {
                    endpoint.user = dialog.ua_user.trim().to_owned();
                    endpoint.password.clone_from(&dialog.ua_password);
                }
            }
            Some(endpoint)
        }
    }
}

/// Resolve the source computer for Connect, including the automatically
/// selected first search result (which has not yet been clicked).
fn da_connect_target(dialog: &crate::app::ConnectDialog) -> (String, String) {
    if !dialog.da_manual.trim().is_empty() {
        (
            dialog.da_host.trim().to_string(),
            dialog.da_manual.trim().to_string(),
        )
    } else {
        dialog
            .da_selected
            .as_ref()
            .map(|hit| (hit.host.trim().to_string(), hit.server.id.clone()))
            .unwrap_or_else(|| (dialog.da_host.trim().to_string(), String::new()))
    }
}

/// Compose the advertised display name for a discovered OPC DA server:
/// the ProgID with a description suffix (when the server provides one).
fn da_advertised_name(server: &crate::bff::model::ServerEntry) -> Option<String> {
    if server.id.trim().is_empty() {
        return None;
    }
    if server.description.trim().is_empty() {
        Some(server.id.clone())
    } else {
        Some(format!("{} — {}", server.id, server.description))
    }
}

#[cfg(test)]
mod tests {
    use super::{da_connect_target, discovery::ua_search_url};

    #[test]
    fn automatically_selected_da_server_uses_its_source_host() {
        let mut dialog = crate::app::ConnectDialog::default();
        dialog.da_selected = Some(crate::app::DaHit {
            server: crate::bff::model::ServerEntry {
                id: "Vendor.OPC".into(),
                description: String::new(),
            },
            host: "plant-b".into(),
        });
        assert_eq!(
            da_connect_target(&dialog),
            ("plant-b".to_string(), "Vendor.OPC".to_string())
        );

        dialog.da_host = "manual-pc".to_string();
        dialog.da_manual = "Other.OPC".to_string();
        assert_eq!(
            da_connect_target(&dialog),
            ("manual-pc".to_string(), "Other.OPC".to_string())
        );
    }

    #[test]
    fn only_a_blank_port_uses_the_default() {
        let mut d = crate::app::ConnectDialog::default();
        for (port, number) in [
            ("", Some(4840)),
            ("0", None),
            ("65536", None),
            ("abc", None),
            ("5000", Some(5000)),
        ] {
            d.ua_search_port = port.into();
            assert_eq!(d.ua_port(), number);
        }
        assert_eq!(ua_search_url("127.0.0.1", 5000), "opc.tcp://127.0.0.1:5000");
    }

    #[test]
    fn search_url_brackets_bare_ipv6() {
        assert_eq!(ua_search_url("::1", 4840), "opc.tcp://[::1]:4840");
        assert_eq!(ua_search_url("[::1]", 4840), "opc.tcp://[::1]:4840");
    }
}
