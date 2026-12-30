use super::*;
use crate::app::ConnectPane;
use crate::bff::model::{CommandKind, EventKind, Owner, Protocol, ServerEntry};
use crate::settings::{Settings, settings_path};

/// Two views of the same sample station, including the same available history.
/// Leave capabilities to the actual adapter, including on Linux.
pub(super) fn paired_form(pane: ConnectPane, lang: Lang, with_user: bool) -> App {
    use crate::app::{DaHit, UaIdentity};
    use crate::bff::model::{UaSecurityMode, UaSecurityPolicy};
    let mut app = App::new_test();
    app.settings.set_lang(lang);
    app.settings.view.options.theme = Theme::Light;
    let host = "station.invalid";
    let url = "opc.tcp://station.invalid:4840/Line1";
    let name = "Pump Station";
    let prog_id = "Plant.Line1.OPC.1";
    app.settings.remember(&EndpointSpec::da(host, prog_id));
    app.open_connect_dialog();
    show_ua_results(&mut app, url);
    let d = &mut app.dialogs.connect;
    d.ua_search_results_mut_for_test()[0].application_name = name.into();
    d.ua_search_host = host.into();
    d.ua_search_port = "4840".into();
    d.ua_url = url.into();
    d.da_host = host.into();
    d.da_manual = prog_id.into();
    let hit = DaHit {
        host: host.into(),
        server: ServerEntry {
            id: prog_id.into(),
            description: name.into(),
        },
    };
    d.da_servers.push(hit.clone());
    d.da_selected = Some(hit);
    if with_user {
        d.ua_security_policy = UaSecurityPolicy::Basic256Sha256;
        d.ua_security_mode = UaSecurityMode::SignAndEncrypt;
        d.ua_identity = UaIdentity::UserName;
        d.ua_user = "Operator".into();
        d.ua_password = "sample-only".into();
        d.da_explicit = true;
        d.da_account = "PLANT\\Operator".into();
        d.da_password = "sample-only".into();
    }
    app.select_connect_pane(pane);
    app
}

#[test]
fn u38_tabs_align_the_same_fields_with_and_without_credentials() {
    for lang in Lang::ALL {
        for with_user in [false, true] {
            let mut rt = desktop(paired_form(ConnectPane::Ua, lang, with_user), WINDOW);
            let positions = |rt: &Runtime<State>, ua: bool| {
                let key = |ua_key, da_key| rt.find(if ua { ua_key } else { da_key }).unwrap();
                let button_y = |label| {
                    let [_, y, _, h] = rt.find_by_role("button", tr(lang, label)).unwrap().rect;
                    y + h / 2.
                };
                let host = key("ua-host", "da-host");
                let method = key("ua-identity-trigger", "da-identity-trigger");
                let found = key("ua-found-trigger", "da-server-trigger");
                let section = if ua {
                    Tr::UaProtectionSession
                } else {
                    Tr::DaRecentConnections
                };
                let [x, _, w, _] = rt.find_by_role("button", tr(lang, section)).unwrap().rect;
                let arrow = rt.find("protocol-chevron").unwrap().0;
                assert!(arrow > x + w / 2. && arrow + 7. <= x + w);
                assert!((host.1 - method.1).abs() <= 1.);
                assert!((button_y(Tr::Search) - found.1).abs() <= 1.);
                assert_eq!(
                    rt.find(if ua { "ua-password" } else { "da-password" })
                        .is_some(),
                    with_user
                );
                let mut points = vec![
                    host.1,
                    method.0,
                    method.1,
                    found.0,
                    found.1,
                    button_y(Tr::Search),
                    key("ua-url", "da-progid").1,
                    rt.find("protocol-options").unwrap().1,
                    rt.find("profile-mode-trigger").unwrap().1,
                    button_y(Tr::Connect),
                ];
                if with_user {
                    let user = key("ua-user", "da-account");
                    let password = key("ua-password", "da-password");
                    assert!((user.1 - password.1).abs() <= 1.);
                    points.extend([user.0, user.1, password.0, password.1]);
                }
                points
            };
            rt.settle_all();
            rt.frame(0.);
            let ua = positions(&rt, true);
            rt.click_by_role("button", tr(lang, Tr::DaTab));
            rt.settle_all();
            rt.frame(0.);
            let da = positions(&rt, false);
            assert!(
                ua.iter().zip(&da).all(|(a, b)| (a - b).abs() <= 1.),
                "{lang:?}, credentials={with_user}: UA {ua:?}, DA {da:?}"
            );
        }
    }
}

#[test]
fn u38_options_expand_inline_without_replacing_the_manual_url() {
    let mut rt = desktop(paired_form(ConnectPane::Ua, Lang::Ru, false), WINDOW);
    let url = rt.state.app.dialogs.connect.ua_url.clone();
    for open in [true, false] {
        rt.click("protocol-options");
        for key in ["ua-policy-trigger", "ua-mode-trigger", "session-timeout"] {
            assert_eq!(rt.find(key).is_some(), open);
        }
        assert_eq!(rt.state.app.dialogs.connect.ua_url, url);
    }
    assert!(rt.find("ua-lds").is_none());
    rt.click("ua-lds-toggle");
    assert!(rt.find("ua-lds").is_some());
    rt.click("ua-lds-toggle");
    assert!(rt.find("ua-lds").is_none());
    assert_eq!(rt.state.app.dialogs.connect.ua_url, url);
}

#[test]
fn u38_lds_url_without_security_does_not_override_the_selected_pair() {
    use crate::bff::model::{UaNetworkInfo, UaSecurityMode, UaSecurityPolicy};
    let url = "opc.tcp://discovered.invalid:4840/Line1";
    for pair in [
        (UaSecurityPolicy::None, UaSecurityMode::None),
        (UaSecurityPolicy::Auto, UaSecurityMode::Auto),
        (
            UaSecurityPolicy::Basic256Sha256,
            UaSecurityMode::SignAndEncrypt,
        ),
    ] {
        let mut app = App::new_test();
        app.open_connect_dialog();
        let d = &mut app.dialogs.connect;
        (d.ua_security_policy, d.ua_security_mode) = pair;
        d.ua_discovered_endpoints = crate::bff::model::UaServerInfo::from(UaNetworkInfo {
            application_name: "Line 1".into(),
            application_uri: "urn:fixture".into(),
            discovery_urls: vec![url.parse().unwrap()],
        })
        .endpoints;
        let mut rt = desktop(app, WINDOW);
        rt.click("ua-found-trigger");
        rt.click_by_role("option", url);
        let d = &rt.state.app.dialogs.connect;
        assert_eq!(d.ua_url, url);
        assert_eq!((d.ua_security_policy, d.ua_security_mode), pair);
    }
}

#[test]
fn da_explicit_identity_cancels_combined_search_and_never_retargets_a_password() {
    let mut app = App::new_test();
    app.record_dispatches_for_test();
    app.open_connect_dialog();
    app.select_connect_pane(ConnectPane::Da);
    app.dialogs.connect.da_manual = "Plant.Server".into();
    let lang = app.lang();
    let mut rt = desktop(app, WINDOW);
    assert!(rt.state.app.dialogs.connect.da_pending);
    rt.click("da-identity-trigger");
    rt.frame(0.);
    rt.click_by_role("option", tr(lang, Tr::DaOtherAccount));
    rt.frame(0.);
    assert!(!rt.state.app.dialogs.connect.da_pending);
    let disabled =
        |rt: &Runtime<State>, label| rt.find_by_role("button", tr(lang, label)).unwrap().disabled;
    for (field, value) in [
        ("da-host", "station.invalid"),
        ("da-account", "PLANT\\Operator"),
        ("da-password", "transient-marker"),
    ] {
        assert!(disabled(&rt, Tr::Search));
        assert!(disabled(&rt, Tr::Connect));
        rt.click(field);
        rt.key(KeyEvent::from(Key::Text(value.into())));
        rt.frame(0.);
    }
    assert!(!disabled(&rt, Tr::Search));
    assert!(!disabled(&rt, Tr::Connect));
    assert!(!format!("{:?}", rt.accessibility_json()).contains("transient-marker"));
    rt.click("da-host");
    rt.key(KeyEvent::from(Key::Text("x".into())));
    rt.frame(0.);
    assert!(rt.state.app.dialogs.connect.da_password.is_empty());
    assert!(disabled(&rt, Tr::Connect));
    rt.click("da-password");
    rt.key(KeyEvent::from(Key::Text("second-marker".into())));
    rt.frame(0.);
    rt.click_by_role("button", tr(lang, Tr::Cancel));
    rt.frame(0.);
    let d = &rt.state.app.dialogs.connect;
    assert!(!d.open && !d.da_explicit && d.da_account.is_empty() && d.da_password.is_empty());
}

#[test]
fn u35_da_reply_preserves_manual_and_recent_targets() {
    for history in [false, true] {
        let mut app = App::new_test();
        app.record_dispatches_for_test();
        let recent = EndpointSpec::da("127.0.0.1", "B.Server");
        if history {
            app.settings.remember(&recent);
        }
        app.open_connect_dialog();
        app.select_connect_pane(ConnectPane::Da);
        app.cancel_da_discovery();
        app.dialogs.connect.da_host = "localhost".into();
        app.restart_da_discovery("localhost".into());
        let request = app.pending_request_ids_for_test(Owner::Discovery)[0];
        let lang = app.lang();
        let mut rt = desktop(app, WINDOW);
        if history {
            assert!(rt.find("recent-endpoint-trigger").is_none());
            rt.click("protocol-options");
            rt.click("recent-endpoint-trigger");
            rt.frame(0.);
            rt.click_by_role("option", &recent.display_name());
        } else {
            rt.click("da-host");
            rt.key(KeyEvent {
                key: Key::Text("a".into()),
                mods: rune::Mods {
                    ctrl: true,
                    ..rune::Mods::NONE
                },
            });
            rt.key(KeyEvent::from(Key::Text(recent.host.clone().into())));
            rt.click("da-progid");
            rt.key(KeyEvent::from(Key::Text(recent.address.clone().into())));
        }
        rt.frame(0.);
        assert_eq!(rt.state.app.dialogs.connect.da_host, recent.host);
        assert_eq!(rt.state.app.dialogs.connect.da_manual, recent.address);
        rt.state.app.on_event_for_test_with_request(
            Owner::Discovery,
            request,
            EventKind::Servers {
                host: "localhost".into(),
                servers: vec![ServerEntry {
                    id: "A.Server".into(),
                    description: String::new(),
                }],
            },
        );
        rt.invalidate();
        rt.frame(0.);
        let d = &rt.state.app.dialogs.connect;
        assert!(!d.da_pending);
        assert_eq!(d.da_host, recent.host);
        assert_eq!(d.da_manual, recent.address);
        assert!(d.da_selected.is_none());
        rt.click_by_role("button", tr(lang, Tr::Connect));
        // DA queues Connect behind route preparation. Inspect the only
        // pending session before the route can reach a live OPC backend.
        let app = &rt.state.app;
        assert_eq!(app.sessions.len(), 1);
        let session = &app.sessions[0];
        assert_eq!(app.dialogs.connect.connecting, Some(session.id));
        assert_eq!(app.pending_request_ids_for_test(session.id).len(), 1);
        assert_eq!(session.endpoint().host, recent.host);
        assert_eq!(session.endpoint().address, recent.address);
    }
}

#[test]
fn u35_da_progid_has_its_own_accessible_name() {
    for lang in Lang::ALL {
        let mut app = App::new_test();
        app.settings.set_lang(lang);
        app.record_dispatches_for_test();
        app.open_connect_dialog();
        app.select_connect_pane(ConnectPane::Da);
        let rt = desktop(app, (1280., 720.));
        rt.find_by_role_in("da-progid", "textbox", tr(lang, Tr::ProgIdLabel))
            .unwrap();
    }
}

#[test]
fn u35_invalid_search_keeps_results_url_and_credentials() {
    let saved = "opc.tcp://localhost:5000/Plant";
    for (host, port, lds, button) in [
        ("localhost", "0", "", Tr::Search),
        ("localhost", "65536", "", Tr::Search),
        ("localhost", "abc", "", Tr::Search),
        ("", "", "host:0", Tr::SearchLdsMdns),
        ("", "", "host:0", Tr::Search),
    ] {
        let mut app = App::new_test();
        app.open_connect_dialog();
        show_ua_results(&mut app, saved);
        let d = &mut app.dialogs.connect;
        d.ua_url = saved.into();
        d.ua_trust_server_cert = true;
        d.ua_search_host = host.into();
        d.ua_search_port = port.into();
        d.ua_lds_host = lds.into();
        let epoch = d.ua_result_epoch;
        let before = app.dispatched_for_test().len();
        let lang = app.lang();
        let mut rt = desktop(app, (1280., 720.));
        if !lds.is_empty() && rt.find("ua-lds").is_none() {
            rt.click("ua-lds-toggle");
        }
        assert!(
            rt.find_by_role("button", tr(lang, button))
                .unwrap()
                .disabled
        );
        rt.click_by_role("button", tr(lang, button));
        rt.frame(0.);
        let d = &rt.state.app.dialogs.connect;
        assert_eq!(d.ua_url, saved);
        assert!(d.ua_trust_server_cert);
        assert_eq!(d.ua_result_epoch, epoch);
        assert_eq!(d.ua_search_results().len(), 1);
        assert!(!d.ua_search.busy());
        assert_eq!(rt.state.app.dispatched_for_test().len(), before);
        assert!(
            rt.find(if lds.is_empty() {
                "ua-port-error"
            } else {
                "ua-lds-error"
            })
            .is_some()
        );
    }
}

#[test]
fn u35_bad_lds_cannot_erase_results_from_either_search_path() {
    let mut app = App::new_test();
    app.open_connect_dialog();
    show_ua_results(&mut app, "opc.tcp://localhost:5000/Plant");
    app.dialogs.connect.ua_lds_host = "invalid:0".into();
    let before = app.dispatched_for_test().len();
    for search in [App::search_ua_network, App::search_ua_all] {
        search(&mut app);
        let d = &app.dialogs.connect;
        assert_eq!(d.ua_search_results().len(), 1);
        assert_eq!(d.ua_discovered_endpoints.len(), 2);
        assert_eq!(d.error.as_deref(), Some(tr(app.lang(), Tr::LdsHostInvalid)));
        assert_eq!(app.dispatched_for_test().len(), before);
    }
}

#[test]
fn u35_direct_search_rejects_an_invalid_port_before_dispatch() {
    let mut app = App::new_test();
    app.open_connect_dialog();
    app.record_dispatches_for_test();
    app.dialogs.connect.ua_search_host = "localhost".into();
    for invalid in ["0", "65536", "abc"] {
        app.dialogs.connect.ua_search_port = invalid.into();
        app.search_ua_servers();
        assert!(app.dispatched_for_test().is_empty());
    }
    app.dialogs.connect.ua_search_port.clear();
    app.search_ua_servers();
    assert!(matches!(
        app.dispatched_for_test()[0].kind,
        CommandKind::SearchUaServers { port: 4840, .. }
    ));
}

#[test]
fn u35_options_failed_rename_keeps_draft_until_retry_succeeds() {
    let mut app = App::new_test();
    let path = settings_path();
    std::fs::create_dir_all(&path).unwrap();
    app.record_dispatches_for_test();
    app.seed_session(
        SessionId::FIRST,
        EndpointSpec::ua("opc.tcp://localhost:5000"),
    );
    app.open_options_dialog();
    app.dialogs.options.draft.update_interval_secs = 7;
    let lang = app.lang();
    let mut rt = desktop(app, (1280., 720.));
    rt.click_by_role("button", tr(lang, Tr::Save));
    rt.frame(0.);
    let app = &rt.state.app;
    assert!(app.dialogs.options.open);
    assert_eq!(app.settings.view.options.update_interval_secs, 7);
    assert_eq!(app.dialogs.options.draft.update_interval_secs, 7);
    assert!(
        !app.journal
            .entries()
            .iter()
            .any(|e| e.render(lang) == tr(lang, Tr::OptionsSaved))
    );
    assert!(rt.find("settings-save-error").is_some());
    assert!(
        app.settings_save_error
            .as_deref()
            .is_some_and(|error| error.contains("settings.json"))
    );
    std::fs::remove_dir(&path).unwrap();
    rt.click_by_role("button", tr(lang, Tr::UpdateRetry));
    rt.frame(0.);
    assert!(!rt.state.app.dialogs.options.open);
    assert_eq!(
        rt.state
            .app
            .dispatched_for_test()
            .iter()
            .filter(|cmd| matches!(cmd.kind, CommandKind::ConfigureUaSubscription { .. }))
            .count(),
        1
    );
    assert_eq!(
        Settings::load().settings.view.options.update_interval_secs,
        7
    );
    assert_eq!(
        rt.state
            .app
            .journal
            .entries()
            .iter()
            .filter(|e| e.render(lang) == tr(lang, Tr::OptionsSaved))
            .count(),
        1
    );
}

#[test]
fn u35_adapter_and_ip_retry_persists_without_rebinding() {
    use crate::net::{
        AdapterAddress, AdapterId, AdapterSelection, AdapterState, synthetic_loopback,
    };
    let mut app = App::new_test();
    let mut card = synthetic_loopback();
    card.id = AdapterId::from_bytes([7; 16]);
    card.state = AdapterState::Up;
    card.is_loopback = false;
    card.name = "LAN".into();
    card.if_index = std::num::NonZeroU32::new(7);
    card.addresses = ["192.0.2.1", "192.0.2.2"]
        .map(|ip| AdapterAddress {
            ip: ip.parse().unwrap(),
            prefix: 24,
            scope_id: None,
        })
        .to_vec();
    let id = card.id;
    let ip = card.addresses[1].ip;
    let path = settings_path();
    std::fs::create_dir_all(&path).unwrap();
    app.apply_network_inventory(vec![card]);
    app.open_connect_dialog();
    app.select_connect_pane(ConnectPane::Network {
        previous: Protocol::OpcUa,
    });
    app.apply_network_selection(AdapterSelection::Adapter(id), None);
    let lang = app.lang();
    let mut rt = desktop(app, (1280., 720.));
    assert!(rt.find("settings-save-error").is_some());
    rt.state
        .app
        .apply_network_selection(AdapterSelection::Adapter(id), Some(ip));
    rt.invalidate();
    rt.frame(0.);
    assert_eq!(rt.state.app.settings.selected_local_ip(), Some(ip));
    assert_eq!(Settings::load().settings.selected_local_ip(), None);
    let generation = rt.state.app.network.generation;
    std::fs::remove_dir(&path).unwrap();
    rt.click_by_role("button", tr(lang, Tr::UpdateRetry));
    rt.frame(0.);
    assert_eq!(rt.state.app.network.generation, generation);
    assert!(rt.find("settings-save-error").is_none());
    let saved = Settings::load().settings;
    assert_eq!(saved.preferred_adapter_id(), Some(id));
    assert_eq!(saved.selected_local_ip(), Some(ip));
}

#[test]
fn u35_startup_lock_keeps_original_settings_protected() {
    let mut app = App::new_test();
    app.settings.save_blocked = true;
    app.open_options_dialog();
    app.apply_options();
    let lang = app.lang();
    let rt = desktop(app, (1280., 720.));
    assert!(rt.find("settings-save-error").is_some());
    assert!(
        rt.find_by_role("button", tr(lang, Tr::UpdateRetry))
            .is_err()
    );
    assert!(rt.find_by_role("button", tr(lang, Tr::Apply)).is_ok());
    assert!(rt.state.app.settings.save_blocked);
}
