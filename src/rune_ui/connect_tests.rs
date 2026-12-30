use super::*;
use crate::app::ConnectPane;
use crate::bff::model::{CommandKind, EventKind, Owner, Protocol, ServerEntry};
use crate::settings::{Settings, settings_path};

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
        assert!(disabled(&rt, Tr::SearchLan));
        assert!(disabled(&rt, Tr::Connect));
        rt.click(field);
        rt.key(KeyEvent::from(Key::Text(value.into())));
        rt.frame(0.);
    }
    assert!(!disabled(&rt, Tr::SearchLan));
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
        ("localhost", "0", "", Tr::SearchUaSubnet),
        ("localhost", "65536", "", Tr::SearchUaSubnet),
        ("localhost", "abc", "", Tr::SearchUaSubnet),
        ("", "", "host:0", Tr::SearchLdsMdns),
        ("", "", "host:0", Tr::SearchUaSubnet),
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
