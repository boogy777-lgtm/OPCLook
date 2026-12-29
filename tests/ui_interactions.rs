//! Integration tests for the desktop model using public entry points.
use opclook::app::{App, ConfirmAction, ReconnectState, SessionState};
use opclook::bff::model::{
    BrowseNode, Command, CommandKind, EndpointSpec, EventKind, ItemKey, NodeKind, Protocol, ScanId,
    SubscriptionState, Value,
};
use opclook::settings::Settings;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static SETTINGS_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

/// Run `f` against a private temporary settings directory of THIS thread.
///
/// Tests that save settings must never overwrite the developer's real
/// `settings.json`, nor another test's file. The directory is redirected per
/// thread (`settings::thread_dir`), not through the process-wide `APPDATA`
/// variable: parallel tests cannot see each other's files and nothing needs a
/// lock or `set_var` (which races with every other thread reading the
/// environment).
fn with_settings_lock<R>(f: impl FnOnce() -> R) -> R {
    let seq = SETTINGS_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("opclook-ui-settings-{}-{seq}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create isolated settings directory");
    let _redirect = opclook::settings::thread_dir::redirect(&dir);
    let _cleanup = RemoveDir(dir);
    f()
}

struct RemoveDir(PathBuf);

impl Drop for RemoveDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn set_ru(app: &mut App) {
    app.settings.set_lang(opclook::i18n::Lang::Ru);
}

fn seed_table(app: &mut App, names: &[(&str, &str, i64)]) -> Vec<ItemKey> {
    app.seed_session(sid(1), EndpointSpec::da("", "Srv.Test"));
    names
        .iter()
        .map(|(id, name, value)| app.seed_row(sid(1), id, name, Value::I64(*value)))
        .collect()
}

fn seed_tree(app: &mut App) -> (u64, u64) {
    app.seed_session(sid(1), EndpointSpec::da("", "Srv.Test"));
    let a = app.seed_tree_item(
        sid(1),
        None,
        0,
        BrowseNode {
            node_id: "ns=1;s=a".to_string(),
            name: "SigA".to_string(),
            kind: NodeKind::Item,
            has_children: false,
        },
    );
    let b = app.seed_tree_item(
        sid(1),
        None,
        0,
        BrowseNode {
            node_id: "ns=1;s=b".to_string(),
            name: "SigB".to_string(),
            kind: NodeKind::Item,
            has_children: false,
        },
    );
    (a, b)
}

fn seed_writable_table(app: &mut App, names: &[(&str, &str, i64)]) -> Vec<ItemKey> {
    app.seed_session(sid(1), EndpointSpec::da("", "Srv.Test"));
    names
        .iter()
        .map(|(id, name, value)| app.seed_writable_row(sid(1), id, name, Value::I64(*value)))
        .collect()
}

#[test]
fn stale_reply_with_unknown_request_id_is_ignored() {
    let mut app = App::new_test();
    app.seed_session(sid(1), EndpointSpec::da("", "Srv.Test"));
    let info_before = app.sessions[0].info.clone();

    app.on_event_for_test_with_request(
        sid(1),
        opclook::bff::model::RequestId::new(9_999).unwrap(),
        EventKind::Connected {
            endpoint: EndpointSpec::da("", "Srv.Stale"),
            info: opclook::bff::model::BackendMsg::raw("stale"),
        },
    );
    assert_eq!(app.sessions[0].state, SessionState::Connected);
    assert_eq!(
        app.sessions[0].info, info_before,
        "stale Connected must be ignored"
    );

    app.on_event_for_test_with_request(
        sid(1),
        opclook::bff::model::RequestId::new(9_999).unwrap(),
        EventKind::Browse {
            node_id: String::new(),
            children: vec![BrowseNode {
                node_id: "ghost".to_string(),
                name: "Ghost".to_string(),
                kind: NodeKind::Item,
                has_children: false,
            }],
        },
    );
    assert!(
        app.sessions[0].tree().is_empty(),
        "stale Browse must be ignored"
    );
}

#[test]
fn matching_request_id_reply_is_accepted() {
    with_settings_lock(|| {
        let mut app = App::new_test();
        app.open_tab_for_endpoint(EndpointSpec::da("", "Srv.Match"));
        let ids = app.pending_request_ids_for_test(sid(1));
        assert_eq!(ids.len(), 1, "one Connect outstanding, got {ids:?}");
        let connect_id = ids[0];
        app.on_event_for_test_with_request(
            sid(1),
            connect_id,
            EventKind::Connected {
                endpoint: EndpointSpec::da("", "Srv.Match"),
                info: opclook::bff::model::BackendMsg::raw("ok"),
            },
        );
        assert_eq!(app.sessions[0].state, SessionState::Connected);
        assert_eq!(app.sessions[0].info, "ok");

        // Replaying the same id after it was consumed is now stale.
        app.on_event_for_test_with_request(
            sid(1),
            connect_id,
            EventKind::Connected {
                endpoint: EndpointSpec::da("", "Srv.Match"),
                info: opclook::bff::model::BackendMsg::raw("replayed"),
            },
        );
        assert_eq!(
            app.sessions[0].info, "ok",
            "a reply id is accepted only once"
        );
    });
}

#[test]
fn push_event_with_zero_request_id_is_accepted() {
    let mut app = App::new_test();
    app.seed_session(sid(1), EndpointSpec::ua("opc.tcp://127.0.0.1:4840"));
    app.on_event_for_test_at(
        sid(1),
        EventKind::SubscriptionState {
            state: SubscriptionState::Active,
        },
    );
    assert_eq!(
        app.sessions[0].ua().unwrap().subscription,
        SubscriptionState::Active,
        "request-id 0 push must be accepted"
    );
}

#[test]
fn disconnect_connect_does_not_let_old_connected_mutate_new_state() {
    with_settings_lock(|| {
        let mut app = App::new_test();
        app.open_tab_for_endpoint(EndpointSpec::da("", "Srv.Old"));
        let old_connect = app.pending_request_ids_for_test(sid(1))[0];

        app.disconnect_session(sid(1));
        app.reconnect_session(sid(1));
        assert_eq!(app.sessions[0].state, SessionState::Connecting);

        app.on_event_for_test_with_request(
            sid(1),
            old_connect,
            EventKind::Connected {
                endpoint: EndpointSpec::da("", "Srv.Old"),
                info: opclook::bff::model::BackendMsg::raw("old"),
            },
        );
        assert_eq!(
            app.sessions[0].state,
            SessionState::Connecting,
            "superseded Connected must not flip the new session"
        );
        assert_ne!(app.sessions[0].info, "old");

        let new_connect = *app
            .pending_request_ids_for_test(sid(1))
            .iter()
            .max()
            .expect("new Disconnect+Connect outstanding");
        app.on_event_for_test_with_request(
            sid(1),
            new_connect,
            EventKind::Connected {
                endpoint: EndpointSpec::da("", "Srv.Old"),
                info: opclook::bff::model::BackendMsg::raw("new"),
            },
        );
        assert_eq!(app.sessions[0].state, SessionState::Connected);
        assert_eq!(app.sessions[0].info, "new");
    });
}

#[test]
fn column_reorder_persists_in_settings() {
    with_settings_lock(|| {
        use opclook::columns::ColumnId;
        let mut app = App::new_test();
        seed_table(&mut app, &[("a", "SigA", 1)]);

        // Simulate the header context-menu "Влево"/"Вправо" path: move Value left.
        let resolved = app.settings.resolved_order();
        let idx = resolved.iter().position(|c| *c == ColumnId::Value).unwrap();
        let mut order = resolved;
        order.swap(idx, idx - 1); // Value moves one position left
        app.settings.persist_column_order(&order);
        app.settings.save().unwrap();

        // Persisted for save/load via BOTH the legacy columns.order and the new
        // column_order snapshot.
        assert!(app.settings.view.column_order.is_some());
        assert_eq!(app.settings.view.columns.order[idx - 1], ColumnId::Value);
        let resolved = app.settings.resolved_order();
        assert_eq!(resolved[idx - 1], ColumnId::Value);
        // Re-listing the canonical set keeps every column exactly once.
        assert_eq!(resolved.len(), ColumnId::ALL.len());

        // A fresh Settings built from the persisted layout resolves the same order
        // (as it would after a save/load roundtrip).
        let reloaded = Settings {
            view: app.settings.view.clone(),
            ..Settings::default()
        };
        assert_eq!(reloaded.resolved_order()[idx - 1], ColumnId::Value);
    });
}

fn lease_with_subnet(ip: &str, prefix: u8) -> opclook::net::NetworkLease {
    use opclook::net::{
        AdapterAddress, AdapterId, AdapterInfo, AdapterSelection, AdapterState, NetworkLease,
        SubnetSpec,
    };
    let ip: std::net::IpAddr = ip.parse().unwrap();
    let address = AdapterAddress {
        ip,
        prefix,
        scope_id: None,
    };
    NetworkLease {
        generation: 1,
        requested: AdapterSelection::None,
        adapter: AdapterInfo {
            id: AdapterId::UNSPECIFIED,
            name: "test".to_string(),
            description: String::new(),
            state: AdapterState::Up,
            if_type: 0,
            addresses: vec![address],
            gateways: Vec::new(),
            if_index: std::num::NonZeroU32::new(7),
            ipv6_if_index: std::num::NonZeroU32::new(8),
            luid: 0,
            metric: 10,
            is_physical: false,
            is_loopback: false,
        },
        local_address: address,
        subnet: SubnetSpec::new(ip, prefix).unwrap(),
    }
}

fn net_adapter(
    guid: &str,
    name: &str,
    physical: bool,
    up: bool,
    addresses: &[(&str, u8)],
) -> opclook::net::AdapterInfo {
    use opclook::net::{AdapterAddress, AdapterId, AdapterInfo, AdapterState};
    AdapterInfo {
        id: AdapterId::parse(guid).unwrap(),
        name: name.to_string(),
        description: format!("{name} description"),
        state: if up {
            AdapterState::Up
        } else {
            AdapterState::Down
        },
        if_type: if physical { 6 } else { 71 },
        addresses: addresses
            .iter()
            .map(|(ip, prefix)| AdapterAddress {
                ip: ip.parse().unwrap(),
                prefix: *prefix,
                scope_id: None,
            })
            .collect(),
        gateways: Vec::new(),
        if_index: std::num::NonZeroU32::new(9),
        ipv6_if_index: std::num::NonZeroU32::new(9),
        luid: 42,
        metric: 10,
        is_physical: physical,
        is_loopback: false,
    }
}

fn scan_server() -> opclook::bff::model::UaServerInfo {
    opclook::bff::model::UaServerInfo {
        application_name: "SCAN".to_string(),
        application_uri: "urn:scan".to_string(),
        endpoints: vec![opclook::bff::model::UaEndpointInfo {
            url: "opc.tcp://10.0.0.9:4840".parse().unwrap(),
            security_policy: opclook::bff::model::AdvertisedPolicy::from_wire("None"),
            security_mode: opclook::bff::model::AdvertisedMode::from_wire("None"),
        }],
    }
}

#[test]
fn ua_scan_events_ignore_stale_scan_ids() {
    let mut app = App::new_test();
    set_ru(&mut app);
    app.open_connect_dialog();
    {
        let d = &mut app.dialogs.connect;
        d.ua_search = opclook::app::UaSearch::Subnet {
            scan_id: ScanId::new(2).unwrap(),
        };
        d.ua_scan_total = 10;
    }
    app.on_event_for_test(EventKind::UaScanProgress {
        scan_id: ScanId::new(1).unwrap(),
        total: 5,
        checked: 5,
        found: 3,
    });
    app.on_event_for_test(EventKind::UaScanFound {
        scan_id: ScanId::new(1).unwrap(),
        servers: vec![scan_server()],
    });
    app.on_event_for_test(EventKind::UaScanFinished {
        scan_id: ScanId::new(1).unwrap(),
        found: 3,
        end: opclook::bff::model::ScanEnd::Completed,
    });
    let d = &app.dialogs.connect;
    assert_eq!(d.ua_search.scan_id(), ScanId::new(2));
    assert!(d.ua_search.scan_id().is_some());
    assert_eq!(d.ua_scan_checked, 0);
    assert_eq!(d.ua_scan_total, 10);
    assert!(d.ua_scan_servers.is_empty());
    assert!(d.ua_search_results().is_empty());

    app.on_event_for_test(EventKind::UaScanProgress {
        scan_id: ScanId::new(2).unwrap(),
        total: 10,
        checked: 4,
        found: 1,
    });
    app.on_event_for_test(EventKind::UaScanFound {
        scan_id: ScanId::new(2).unwrap(),
        servers: vec![scan_server()],
    });
    app.on_event_for_test(EventKind::UaScanFinished {
        scan_id: ScanId::new(2).unwrap(),
        found: 1,
        end: opclook::bff::model::ScanEnd::Completed,
    });
    let d = &app.dialogs.connect;
    assert_eq!(d.ua_search.scan_id(), None);
    assert!(!d.ua_search.scan_id().is_some());
    assert_eq!(d.ua_scan_checked, 10);
    assert_eq!(d.ua_scan_found, 1);
    assert_eq!(d.ua_search_results().len(), 1);
    assert_eq!(d.ua_search_results()[0].application_uri, "urn:scan");
}

#[test]
fn ua_subnet_scan_requires_confirmation_for_large_subnet() {
    let mut app = App::new_test();
    set_ru(&mut app);
    app.open_connect_dialog();
    app.network.loaded = true;
    app.network.lease = Some(lease_with_subnet("10.0.0.5", 19));
    app.start_ua_subnet_scan();
    {
        let d = &app.dialogs.connect;
        assert!(!d.ua_search.scan_id().is_some());
        assert_eq!(d.ua_search.scan_id(), None);
        assert_eq!(d.ua_search.confirmation_count(), Some(8190));
        assert!(
            d.ua_scan_error.as_deref().unwrap_or("").contains("Подсеть"),
            "localized confirmation prompt expected"
        );
    }
    app.confirm_ua_subnet_scan();
    {
        let d = &app.dialogs.connect;
        assert!(d.ua_search.scan_id().is_some());
        assert!(d.ua_search.scan_id().is_some());
        assert_eq!(d.ua_search.confirmation_count(), None);
        assert_eq!(d.ua_search_results().len(), 0);
    }
    app.cancel_ua_search();
    assert!(!app.dialogs.connect.ua_search.scan_id().is_some());
    assert_eq!(app.dialogs.connect.ua_search.scan_id(), None);
}

#[test]
fn ua_subnet_scan_commands_are_not_pending_requests() {
    let mut app = App::new_test();
    app.open_connect_dialog();
    app.network.loaded = true;
    app.network.lease = Some(lease_with_subnet("10.0.0.5", 30));
    let before = app.pending_request_ids_for_test(opclook::bff::model::Owner::Discovery);
    app.start_ua_subnet_scan();
    assert!(app.dialogs.connect.ua_search.scan_id().is_some());
    assert_eq!(
        app.pending_request_ids_for_test(opclook::bff::model::Owner::Discovery),
        before
    );
    app.cancel_ua_search();
    assert_eq!(
        app.pending_request_ids_for_test(opclook::bff::model::Owner::Discovery),
        before
    );
}

fn start_recorded_ua_host(app: &mut App) -> opclook::bff::model::RequestId {
    app.record_dispatches_for_test();
    app.dialogs.connect.ua_search_host = "127.0.0.1".into();
    app.search_ua_servers();
    let opclook::app::UaSearch::SingleHost { request } = app.dialogs.connect.ua_search else {
        panic!("host search")
    };
    request
}

#[test]
fn ua_servers_found_populates_results_state() {
    let mut app = App::new_test();
    app.open_connect_dialog();
    let request = start_recorded_ua_host(&mut app);
    let servers = vec![opclook::bff::model::UaServerInfo {
        application_name: "CODESYS".to_string(),
        application_uri: "urn:test".to_string(),
        endpoints: vec![opclook::bff::model::UaEndpointInfo {
            url: "opc.tcp://127.0.0.1:4840".parse().unwrap(),
            security_policy: opclook::bff::model::AdvertisedPolicy::from_wire("None"),
            security_mode: opclook::bff::model::AdvertisedMode::from_wire("None"),
        }],
    }];
    app.on_event_for_test_with_request(
        opclook::bff::model::Owner::Discovery,
        request,
        opclook::bff::model::EventKind::UaServersFound {
            host: "127.0.0.1".to_string(),
            port: 4840,
            servers,
        },
    );
    assert_eq!(app.dialogs.connect.ua_search_results().len(), 1);
    assert!(!app.dialogs.connect.ua_search.host_searching());
    assert_eq!(
        app.dialogs.connect.ua_search_results()[0]
            .endpoints
            .first()
            .unwrap()
            .url
            .as_str(),
        "opc.tcp://127.0.0.1:4840"
    );
}

#[test]
fn connect_dialog_reopen_keeps_discovered_servers() {
    use opclook::bff::model::{ServerEntry, UaEndpointInfo, UaServerInfo};
    let mut app = App::new_test();
    app.open_connect_dialog();

    // The first visit to DA starts the combined search. Deliver its local result.
    app.select_connect_pane(opclook::app::ConnectPane::Da);
    assert!(app.dialogs.connect.da_auto_pending > 0);
    app.on_event_for_test(EventKind::Servers {
        host: String::new(),
        servers: vec![ServerEntry {
            id: "Matrikon.OPC.Simulation".to_string(),
            description: "Simulation".to_string(),
        }],
    });
    assert_eq!(app.dialogs.connect.da_servers.len(), 1);

    // A completed single-host UA search populates the result list as well as the
    // security-combo endpoint source.
    let request = start_recorded_ua_host(&mut app);
    app.on_event_for_test_with_request(
        opclook::bff::model::Owner::Discovery,
        request,
        EventKind::UaServersFound {
            host: "127.0.0.1".to_string(),
            port: 4840,
            servers: vec![UaServerInfo {
                application_name: "CODESYS".to_string(),
                application_uri: "urn:test".to_string(),
                endpoints: vec![UaEndpointInfo {
                    url: "opc.tcp://127.0.0.1:4840".parse().unwrap(),
                    security_policy: opclook::bff::model::AdvertisedPolicy::from_wire("None"),
                    security_mode: opclook::bff::model::AdvertisedMode::from_wire("None"),
                }],
            }],
        },
    );
    assert_eq!(app.dialogs.connect.ua_search_results().len(), 1);
    assert_eq!(app.dialogs.connect.ua_discovered_endpoints.len(), 1);

    // Close cancels in-flight searches (keeping the found servers), then reopen.
    app.close_connect_dialog();
    app.open_connect_dialog();

    assert_eq!(
        app.dialogs.connect.da_servers.len(),
        1,
        "DA servers must survive a close/reopen"
    );
    assert_eq!(
        app.dialogs.connect.ua_search_results().len(),
        1,
        "UA search results must survive a close/reopen"
    );
    assert_eq!(
        app.dialogs.connect.ua_discovered_endpoints.len(),
        1,
        "the security-combo endpoints must survive a close/reopen"
    );
    // The DA list is already populated: reopening must not start a new
    // discovery (no fresh pending request on session 0).
    assert_eq!(app.dialogs.connect.da_auto_pending, 0);
    assert!(
        app.pending_request_ids_for_test(opclook::bff::model::Owner::Discovery)
            .is_empty(),
        "reopening with a populated DA list must not restart discovery"
    );
}

#[test]
fn connect_dialog_reopen_keeps_merged_subnet_scan_results() {
    let mut app = App::new_test();
    app.open_connect_dialog();
    app.network.loaded = true;
    app.network.lease = Some(lease_with_subnet("10.0.0.5", 30));
    app.start_ua_subnet_scan();
    let scan_id = app
        .dialogs
        .connect
        .ua_search
        .scan_id()
        .expect("subnet scan id");
    app.on_event_for_test(EventKind::UaScanFound {
        scan_id,
        servers: vec![scan_server()],
    });
    // Scan results appear immediately instead of waiting for completion.
    assert_eq!(app.dialogs.connect.ua_search_results().len(), 1);

    app.close_connect_dialog();
    assert_eq!(
        app.dialogs.connect.ua_search_results().len(),
        1,
        "closing must cancel the scan and merge its buffer"
    );

    app.open_connect_dialog();
    assert_eq!(
        app.dialogs.connect.ua_search_results().len(),
        1,
        "merged subnet-scan results must survive a reopen"
    );
    assert_eq!(app.dialogs.connect.ua_discovered_endpoints.len(), 1);
    assert!(!app.dialogs.connect.ua_search.scan_id().is_some());
}

#[test]
fn remote_ua_search_without_adapter_is_blocked() {
    let mut app = App::new_test();
    set_ru(&mut app);
    app.open_connect_dialog();
    app.dialogs.connect.pane = opclook::app::ConnectPane::Ua;
    app.dialogs.connect.ua_search_host = "192.0.2.10".to_string();
    app.dialogs.connect.ua_search_port = "4840".to_string();
    app.search_ua_servers();
    assert!(!app.dialogs.connect.ua_search.host_searching());
    assert!(
        app.dialogs
            .connect
            .error
            .as_deref()
            .is_some_and(|error| error.contains("Выберите сетевой адаптер")),
        "expected the localized adapter error, got {:?}",
        app.dialogs.connect.error
    );
}

#[test]
fn remote_ua_connect_without_adapter_is_blocked_but_loopback_is_allowed() {
    with_settings_lock(|| {
        let mut app = App::new_test();
        set_ru(&mut app);

        app.open_tab_for_endpoint(EndpointSpec::ua("opc.tcp://192.0.2.10:4840"));
        assert!(app.sessions.is_empty(), "remote connect must be blocked");
        assert!(
            app.status.contains("Выберите сетевой адаптер"),
            "expected the localized adapter error, got {:?}",
            app.status
        );

        app.open_tab_for_endpoint(EndpointSpec::ua("opc.tcp://127.0.0.1:4840"));
        assert_eq!(app.sessions.len(), 1, "loopback connect is always allowed");
        assert!(
            app.sessions[0]
                .endpoint()
                .ua_bind
                .as_ref()
                .is_some_and(|binding| binding.is_loopback()),
            "loopback UA sessions use a loopback binding"
        );
    });
}

#[test]
fn network_refresh_replaces_cache_and_filters_down_adapters() {
    with_settings_lock(|| {
        let a = "34000000-0000-0000-0000-000000000001";
        let down = "34000000-0000-0000-0000-000000000002";
        let b = "34000000-0000-0000-0000-000000000003";
        let mut app = App::new_test();
        app.apply_network_inventory(vec![
            net_adapter(a, "Ethernet", true, true, &[("192.168.1.20", 24)]),
            net_adapter(down, "Ethernet Down", true, false, &[("192.168.1.30", 24)]),
        ]);
        assert_eq!(app.settings.network.cached_adapters.adapters.len(), 1);
        assert_eq!(app.network.adapters.len(), 1);
        assert_eq!(app.network.adapters[0].id.to_string(), a);

        app.apply_network_inventory(vec![net_adapter(
            b,
            "Wi-Fi",
            false,
            true,
            &[("10.0.0.5", 24)],
        )]);
        assert_eq!(app.settings.network.cached_adapters.adapters.len(), 1);
        assert_eq!(app.network.adapters.len(), 1);
        assert_eq!(app.network.adapters[0].id.to_string(), b);
        assert!(
            app.settings
                .network
                .cached_adapters
                .adapters
                .iter()
                .all(|adapter| adapter.id.to_string() != a),
            "refresh must replace, not merge, the old cache"
        );
    });
}

#[test]
fn changing_adapter_does_not_rebind_active_sessions() {
    with_settings_lock(|| {
        let a = "35000000-0000-0000-0000-000000000001";
        let b = "35000000-0000-0000-0000-000000000002";
        let mut app = App::new_test();
        app.apply_network_inventory(vec![
            net_adapter(a, "Ethernet", true, true, &[("192.168.1.20", 24)]),
            net_adapter(b, "Wi-Fi", false, true, &[("10.0.0.5", 24)]),
        ]);
        app.apply_network_selection(
            opclook::net::AdapterSelection::Adapter(opclook::net::AdapterId::parse(a).unwrap()),
            None,
        );
        app.open_tab_for_endpoint(EndpointSpec::ua("opc.tcp://192.0.2.50:4840"));
        assert_eq!(app.sessions.len(), 1);
        let old_binding = app.sessions[0].endpoint().ua_bind.clone();
        assert_eq!(
            old_binding.as_ref().map(|binding| binding.local_ip),
            Some("192.168.1.20".parse().unwrap())
        );

        app.apply_network_selection(
            opclook::net::AdapterSelection::Adapter(opclook::net::AdapterId::parse(b).unwrap()),
            None,
        );
        assert_eq!(
            app.sessions[0].endpoint().ua_bind,
            old_binding,
            "an active session keeps its captured binding"
        );
        assert_eq!(
            app.network.lease.as_ref().map(|lease| lease.local_ip()),
            Some("10.0.0.5".parse().unwrap()),
            "future operations use the new adapter"
        );
        assert_eq!(
            app.settings.network.selected_local_ip,
            Some("10.0.0.5".parse().unwrap())
        );
    });
}

#[test]
fn disconnect_event_keeps_rows_and_marks_them_stale() {
    let mut app = App::new_test();
    set_ru(&mut app);
    app.settings.view.options.auto_reconnect = true;
    app.seed_session(sid(1), EndpointSpec::da("", "Srv.Test"));
    app.seed_tree_item(
        sid(1),
        None,
        0,
        BrowseNode {
            node_id: "ns=1;s=keep".to_string(),
            name: "Keep".to_string(),
            kind: NodeKind::Item,
            has_children: false,
        },
    );
    app.seed_row(sid(1), "ns=1;s=keep", "Keep", Value::I64(5));

    app.on_event_for_test_at(
        sid(1),
        opclook::bff::model::EventKind::Disconnected {
            reason: opclook::bff::model::BackendMsg::raw("связь потеряна"),
        },
    );

    // Rows and tree remain; the value is kept.
    assert_eq!(app.rows().len(), 1, "rows must survive a disconnect");
    assert_eq!(
        app.rows()[0].value,
        Value::I64(5),
        "last value must be kept"
    );
    assert_eq!(
        app.rows()[0].quality.text(),
        "устаревшие данные",
        "row quality must be marked stale"
    );
    assert_eq!(app.sessions[0].state, SessionState::Disconnected);
    assert_eq!(
        app.sessions[0].tree().len(),
        1,
        "tree must survive a disconnect"
    );
}

#[test]
fn reconnect_connected_resubscribes_rows_requests_browse_and_read() {
    let mut app = App::new_test();
    app.seed_session(sid(1), EndpointSpec::da("", "Srv.Test"));
    app.seed_row(sid(1), "ns=1;s=a", "SigA", Value::I64(1));
    app.seed_row(sid(1), "ns=1;s=b", "SigB", Value::I64(2));

    // Drop the connection.
    app.on_event_for_test_at(
        sid(1),
        opclook::bff::model::EventKind::Disconnected {
            reason: opclook::bff::model::BackendMsg::raw("связь потеряна"),
        },
    );
    assert_eq!(app.rows().len(), 2);

    // Server comes back in response to a real reconnect request.
    app.record_dispatches_for_test();
    app.reconnect_session(sid(1));
    let request = *app.pending_request_ids_for_test(sid(1)).last().unwrap();
    app.on_event_for_test_with_request(
        sid(1),
        request,
        opclook::bff::model::EventKind::Connected {
            endpoint: EndpointSpec::da("", "Srv.Test"),
            info: opclook::bff::model::BackendMsg::raw("подключено"),
        },
    );

    // Rows offered for re-add (pending=true is set by register_rows).
    assert!(
        app.rows().iter().all(|r| r.pending),
        "rows must be re-registered"
    );
    // Fresh root browse in flight.
    let view = app.sessions.iter().find(|s| s.id == sid(1)).unwrap();
    assert!(view.root_loading, "root must be re-browsed after reconnect");
    assert!(view.root_loaded == false);
    assert!(view.tree().is_empty());
    // Immediate re-read armed: last_poll is in the past.
    assert!(view.read_in_flight == false);
}

#[test]
fn read_tick_is_suppressed_while_root_loading() {
    let mut app = App::new_test();
    app.seed_session(sid(1), EndpointSpec::da("", "Srv.Test"));
    app.seed_row(sid(1), "ns=1;s=a", "SigA", Value::I64(1));
    // Record the actual dispatch without allowing the DA stub to race its reply.
    app.record_dispatches_for_test();
    // A real outstanding browse is the protocol-level gate for polling.
    app.browse(sid(1), String::new());
    {
        let view = app.sessions.iter_mut().find(|s| s.id == sid(1)).unwrap();
        // Force a due read while the browse remains in flight.
        view.last_poll = std::time::Instant::now()
            .checked_sub(std::time::Duration::from_secs(60))
            .unwrap_or(std::time::Instant::now());
        view.read_in_flight = false;
    }
    app.tick_for_test();
    // No read was dispatched: read_in_flight stays false and last_poll unchanged.
    let view = app.sessions.iter().find(|s| s.id == sid(1)).unwrap();
    assert!(
        !view.read_in_flight,
        "read must not be sent while root_loading"
    );
    let commands = app.dispatched_for_test();
    assert_eq!(commands.len(), 1);
    assert!(matches!(commands[0].kind, CommandKind::Browse { .. }));
}

#[test]
fn ua_subscription_active_stops_periodic_read() {
    let mut app = App::new_test();
    app.seed_session(sid(1), EndpointSpec::ua("opc.tcp://127.0.0.1:4840"));
    app.seed_row(sid(1), "i=2258", "CurrentTime", Value::Empty);
    {
        let view = app.sessions.iter_mut().find(|s| s.id == sid(1)).unwrap();
        // A periodic read is due and permitted (no browse/tree load in flight).
        view.root_loading = false;
        view.read_in_flight = false;
        view.last_poll = std::time::Instant::now()
            .checked_sub(std::time::Duration::from_secs(60))
            .unwrap_or(std::time::Instant::now());
        view.ua_mut().unwrap().subscription = SubscriptionState::Inactive;
    }

    // Without an active subscription a due Read is dispatched.
    app.tick_for_test();
    {
        let view = app.sessions.iter().find(|s| s.id == sid(1)).unwrap();
        assert!(
            view.read_in_flight,
            "poll driven Read must be sent while inactive"
        );
    }

    // Mark the subscription active: the same due read is now suppressed.
    app.on_event_for_test_at(
        sid(1),
        EventKind::SubscriptionState {
            state: SubscriptionState::Active,
        },
    );
    {
        let view = app.sessions.iter_mut().find(|s| s.id == sid(1)).unwrap();
        view.read_in_flight = false;
        view.last_poll = std::time::Instant::now()
            .checked_sub(std::time::Duration::from_secs(60))
            .unwrap_or(std::time::Instant::now());
        view.root_loading = false;
    }
    app.tick_for_test();
    let view = app.sessions.iter().find(|s| s.id == sid(1)).unwrap();
    assert!(
        !view.read_in_flight,
        "UA read must not be sent while subscription is active"
    );
    assert_eq!(
        view.ua().unwrap().subscription,
        SubscriptionState::Active,
        "active state must survive the tick"
    );
}

#[test]
fn da_keeps_polling_unaffected_by_subscription_flag() {
    let mut app = App::new_test();
    app.seed_session(sid(1), EndpointSpec::da("", "Srv.Test"));
    app.seed_row(sid(1), "ns=1;s=a", "SigA", Value::I64(1));
    {
        let view = app.sessions.iter_mut().find(|s| s.id == sid(1)).unwrap();
        view.root_loading = false;
        view.read_in_flight = false;
        assert!(view.ua().is_none());
        view.last_poll = std::time::Instant::now()
            .checked_sub(std::time::Duration::from_secs(60))
            .unwrap_or(std::time::Instant::now());
    }
    app.tick_for_test();
    let view = app.sessions.iter().find(|s| s.id == sid(1)).unwrap();
    assert!(
        view.read_in_flight,
        "DA must keep polling (subscription flag ignored)"
    );
}

#[test]
fn ua_reconnect_resubscribes_rows_and_resets_subscription_flag() {
    let mut app = App::new_test();
    app.seed_session(sid(1), EndpointSpec::ua("opc.tcp://127.0.0.1:4840"));
    app.seed_row(sid(1), "i=2258", "CurrentTime", Value::I64(0));
    app.seed_row(sid(1), "i=2256", "ServerStatus", Value::I64(0));
    {
        let view = app.sessions.iter_mut().find(|s| s.id == sid(1)).unwrap();
        let ua = view.ua_mut().unwrap();
        ua.subscription = SubscriptionState::Active;
        ua.ua_view_id = Some("ns=1;s=view".into());
        ua.ua_browse_filter = opclook::bff::model::NodeClassFilter::Variables;
    }
    app.on_event_for_test_at(
        sid(1),
        EventKind::Disconnected {
            reason: opclook::bff::model::BackendMsg::raw("связь потеряна"),
        },
    );
    // While disconnected the subscription is gone.
    let view = app.sessions.iter().find(|s| s.id == sid(1)).unwrap();
    assert_eq!(view.state, SessionState::Disconnected);

    // Server returns: a fresh subscription must be re-established.
    let mut endpoint = EndpointSpec::ua("opc.tcp://127.0.0.1:4840");
    endpoint.ua_session_timeout = Some(123_000);
    app.record_dispatches_for_test();
    app.reconnect_session(sid(1));
    let request = *app.pending_request_ids_for_test(sid(1)).last().unwrap();
    app.on_event_for_test_with_request(
        sid(1),
        request,
        EventKind::Connected {
            endpoint,
            info: opclook::bff::model::BackendMsg::raw("подключено"),
        },
    );
    let view = app.sessions.iter().find(|s| s.id == sid(1)).unwrap();
    assert_eq!(view.state, SessionState::Connected);
    assert!(view.root_loading, "root must be re-browsed after reconnect");
    assert_eq!(
        view.ua().unwrap().subscription,
        SubscriptionState::Inactive,
        "state must reset so a new subscription is created on re-add"
    );
    // A numeric namespace index can refer to a different View in the new session.
    assert!(view.ua().unwrap().ua_view_id.is_none());
    assert!(app.dispatched_for_test().iter().any(|cmd| matches!(
        &cmd.kind,
        opclook::bff::model::CommandKind::Browse {
            node_id,
            filter: opclook::bff::model::NodeClassFilter::Variables,
            view_id: None,
        } if node_id.is_empty()
    )));
    assert_eq!(
        view.ua().unwrap().ua_browse_filter,
        opclook::bff::model::NodeClassFilter::Variables
    );
    assert_eq!(view.ua().unwrap().ua_session_timeout_ms, 123_000);
    // Rows offered for re-add (AddItems dispatched via register_rows).
    let rows: Vec<&opclook::app::Row> = app.rows().iter().filter(|r| r.session == sid(1)).collect();
    assert_eq!(rows.len(), 2);
    assert!(
        rows.iter().all(|r| r.pending),
        "rows must be re-registered after reconnect"
    );
}

#[test]
fn ua_failed_subscription_falls_back_to_polling() {
    let mut app = App::new_test();
    app.seed_session(sid(1), EndpointSpec::ua("opc.tcp://127.0.0.1:4840"));
    app.seed_row(sid(1), "i=2258", "CurrentTime", Value::Empty);
    {
        let view = app.sessions.iter_mut().find(|s| s.id == sid(1)).unwrap();
        view.ua_mut().unwrap().subscription = SubscriptionState::Active;
        view.root_loading = false;
        view.read_in_flight = false;
        view.last_poll = std::time::Instant::now()
            .checked_sub(std::time::Duration::from_secs(60))
            .unwrap_or(std::time::Instant::now());
    }
    app.on_event_for_test_at(
        sid(1),
        EventKind::SubscriptionState {
            state: SubscriptionState::Failed,
        },
    );
    assert_eq!(
        app.sessions[0].ua().unwrap().subscription,
        SubscriptionState::Failed
    );
    app.tick_for_test();
    assert!(
        app.sessions[0].read_in_flight,
        "Failed subscription must re-enable periodic Read"
    );
}

#[test]
fn reconnect_attempts_cap_stops_the_loop_and_shows_exhausted() {
    let mut app = App::new_test();
    set_ru(&mut app);
    app.settings.view.options.auto_reconnect = true;
    app.seed_session(sid(1), EndpointSpec::da("", "Srv.Test"));
    app.activate_session(sid(1));
    app.record_dispatches_for_test();
    app.reconnect_session(sid(1));
    let connect = *app.pending_request_ids_for_test(sid(1)).last().unwrap();
    // The twentieth automatic Connect is in flight; its failure exhausts the cap.
    {
        let view = app.sessions.iter_mut().find(|s| s.id == sid(1)).unwrap();
        view.state = SessionState::Connecting;
        view.reconnect = ReconnectState::Waiting {
            at: std::time::Instant::now(),
            attempt: 20,
        };
    }
    app.on_event_for_test_with_request(
        sid(1),
        connect,
        EventKind::Error {
            operation: opclook::bff::model::Operation::Connect,
            message: opclook::bff::model::BackendMsg::raw("опять"),
        },
    );
    // Re-scheduling must refuse: the state becomes Exhausted, no new timer.
    let view = app.sessions.iter().find(|s| s.id == sid(1)).unwrap();
    assert_eq!(view.reconnect, ReconnectState::Exhausted);
    let hint = app.reconnect_hint().unwrap_or_default();
    assert!(hint.contains("Попытки исчерпаны (20)"), "got: {hint}");
}

#[test]
fn connect_dialog_da_auto_search_uses_combined_flag() {
    let mut app = App::new_test();
    // A selected adapter + a known remote DA host contribute an extra
    // sub-search; without an adapter only the local search would run.
    app.network.loaded = true;
    app.network.lease = Some(lease_with_subnet("10.0.0.5", 24));
    use opclook::bff::model::Protocol;
    app.settings
        .recent_endpoints
        .push(EndpointSpec::da("127.0.0.1", "Alpha.Server"));
    app.dialogs.connect.pane = opclook::app::ConnectPane::Da;
    app.open_connect_dialog();
    assert_eq!(
        app.dialogs.connect.da_pending, true,
        "DA discovery must be running on open"
    );
    assert!(
        app.dialogs.connect.da_auto_pending >= 2,
        "combined DA auto-search must include local (1) + known remote host(s)"
    );
    assert_eq!(
        app.dialogs.connect.da_host, "",
        "DA host field must not be pre-filled from settings"
    );
    let _ = Protocol::OpcDa;
}

#[test]
fn connect_dialog_ua_empty_host_without_adapter_searches_loopback_only() {
    let mut app = App::new_test();
    app.open_connect_dialog();
    app.dialogs.connect.pane = opclook::app::ConnectPane::Ua;
    app.record_dispatches_for_test();
    app.search_ua_all();
    let opclook::app::UaSearch::Auto {
        pending: opclook::app::AutoPending::Host(request),
    } = app.dialogs.connect.ua_search
    else {
        panic!("host auto search")
    };
    let d = &app.dialogs.connect;
    assert_eq!(
        d.ua_search.host_searching(),
        true,
        "combined UA search must be running"
    );
    assert!(
        !d.ua_search.network_searching(),
        "LDS/mDNS must not run without a selected adapter"
    );
    assert_eq!(d.ua_search.auto_pending_count(), 1, "one loopback request");
    let hosts = [("127.0.0.1".to_string(), 4840)];
    for (h_name, p) in hosts {
        app.on_event_for_test_with_request(
            opclook::bff::model::Owner::Discovery,
            request,
            EventKind::UaServersFound {
                host: h_name.clone(),
                port: p,
                servers: vec![opclook::bff::model::UaServerInfo {
                    application_name: "SRV".to_string(),
                    application_uri: format!("urn:srv-{h_name}"),
                    endpoints: vec![opclook::bff::model::UaEndpointInfo {
                        url: format!("opc.tcp://{h_name}:{p}").parse().unwrap(),
                        security_policy: opclook::bff::model::AdvertisedPolicy::from_wire("None"),
                        security_mode: opclook::bff::model::AdvertisedMode::from_wire("None"),
                    }],
                }],
            },
        );
    }
    assert!(!app.dialogs.connect.ua_search.host_searching());
    assert!(!app.dialogs.connect.ua_search.network_searching());
    assert_eq!(app.dialogs.connect.ua_search.auto_pending_count(), 0);
    assert!(
        app.dialogs.connect.ua_search_results().len() == 1,
        "the loopback result must be in the list"
    );
}

#[test]
fn language_switch_persists_in_settings() {
    with_settings_lock(|| {
        use opclook::i18n::Lang;

        let mut app = App::new_test();
        // A brand-new app has no persisted language: it inherits the Russian
        // default.
        assert_eq!(app.lang(), opclook::i18n::Lang::Ru);

        // Persisting Russian must survive a restart (the persisted value wins
        // over the Russian default — here it equals it).
        app.set_lang(Lang::Ru);
        assert_eq!(app.lang(), Lang::Ru);
        let reloaded = opclook::settings::Settings::load().settings;
        assert_eq!(reloaded.lang(), Lang::Ru);

        // And switching to Chinese persists through Settings::save() to
        // settings.json; a persisted non-default language is never overridden.
        app.set_lang(Lang::Zh);
        assert_eq!(app.lang(), Lang::Zh);
        let reloaded2 = opclook::settings::Settings::load().settings;
        assert_eq!(reloaded2.lang(), Lang::Zh);
    });
}

fn seed_branch_with_items(app: &mut App) -> (u64, u64, u64) {
    app.seed_session(sid(1), EndpointSpec::da("", "Srv.Test"));
    let branch = app.seed_tree_item(
        sid(1),
        None,
        0,
        BrowseNode {
            node_id: "branch".to_string(),
            name: "Branch".to_string(),
            kind: NodeKind::Branch,
            has_children: true,
        },
    );
    let c1 = app.seed_tree_item(
        sid(1),
        Some(branch),
        1,
        BrowseNode {
            node_id: "c1".to_string(),
            name: "C1".to_string(),
            kind: NodeKind::Item,
            has_children: false,
        },
    );
    let c2 = app.seed_tree_item(
        sid(1),
        Some(branch),
        1,
        BrowseNode {
            node_id: "c2".to_string(),
            name: "C2".to_string(),
            kind: NodeKind::Item,
            has_children: false,
        },
    );
    (branch, c1, c2)
}

fn feed_job_browse(
    app: &mut App,
    session: opclook::bff::model::SessionId,
    node_id: &str,
    children: Vec<BrowseNode>,
) {
    let request_id = app
        .add_children
        .get(&session)
        .and_then(|job| job.in_flight.as_ref())
        .and_then(|(rid, node, _)| (node == node_id).then_some(*rid))
        .unwrap_or_else(|| panic!("no in-flight add-children browse for {node_id}"));
    app.on_event_for_test_with_request(
        session,
        request_id,
        EventKind::Browse {
            node_id: node_id.to_string(),
            children,
        },
    );
}

#[test]
fn add_dropped_tree_branch_with_loaded_children_adds_items() {
    let mut app = App::new_test();
    let (branch, _, _) = seed_branch_with_items(&mut app);
    assert_eq!(app.rows().len(), 0);

    app.add_dropped_tree(sid(1), vec![branch]);

    // No rows yet: the browse for the branch is in flight.
    assert_eq!(app.rows().len(), 0);

    // Feed the browse response for the branch; its Item children are collected.
    feed_job_browse(
        &mut app,
        sid(1),
        "branch",
        vec![
            BrowseNode {
                node_id: "c1".to_string(),
                name: "C1".to_string(),
                kind: NodeKind::Item,
                has_children: false,
            },
            BrowseNode {
                node_id: "c2".to_string(),
                name: "C2".to_string(),
                kind: NodeKind::Item,
                has_children: false,
            },
        ],
    );

    assert_eq!(
        app.rows().len(),
        2,
        "both Item children of the branch must be added"
    );
    let ids: Vec<&str> = app.rows().iter().map(|r| r.item_id.as_str()).collect();
    assert!(ids.contains(&"c1"));
    assert!(ids.contains(&"c2"));
}

#[test]
fn add_dropped_tree_unloaded_branch_browses_then_adds() {
    let mut app = App::new_test();
    app.seed_session(sid(1), EndpointSpec::da("", "Srv.Test"));
    let branch = app.seed_tree_item(
        sid(1),
        None,
        0,
        BrowseNode {
            node_id: "branch".to_string(),
            name: "Branch".to_string(),
            kind: NodeKind::Branch,
            has_children: true,
        },
    );
    // Simulate a branch the client has not browsed into yet.
    {
        let view = app.sessions.iter_mut().find(|s| s.id == sid(1)).unwrap();
        view.tree_mut_for_test()
            .iter_mut()
            .find(|t| t.id == branch)
            .unwrap()
            .loaded = false;
    }

    app.add_dropped_tree(sid(1), vec![branch]);

    // No rows yet; the browse is in flight (branch marked loading).
    assert_eq!(app.rows().len(), 0);
    let view = app.sessions.iter().find(|s| s.id == sid(1)).unwrap();
    let item = view.tree().iter().find(|t| t.id == branch).unwrap();
    assert!(
        item.loading,
        "drop must trigger a browse of the unloaded branch"
    );
    assert!(!item.loaded);

    // The browse completes with two Item children.
    feed_job_browse(
        &mut app,
        sid(1),
        "branch",
        vec![
            BrowseNode {
                node_id: "c1".to_string(),
                name: "C1".to_string(),
                kind: NodeKind::Item,
                has_children: false,
            },
            BrowseNode {
                node_id: "c2".to_string(),
                name: "C2".to_string(),
                kind: NodeKind::Item,
                has_children: false,
            },
        ],
    );

    assert_eq!(
        app.rows().len(),
        2,
        "pending children must be added on browse completion"
    );
}

#[test]
fn add_dropped_tree_item_adds_row() {
    let mut app = App::new_test();
    let (a, _b) = seed_tree(&mut app);
    assert_eq!(app.rows().len(), 0);

    app.add_dropped_tree(sid(1), vec![a]);

    assert_eq!(app.rows().len(), 1);
    assert_eq!(app.rows()[0].item_id, "ns=1;s=a");
}

#[test]
fn add_dropped_tree_deduplicates_existing_rows() {
    let mut app = App::new_test();
    let (a, _b) = seed_tree(&mut app);
    app.add_items(sid(1), vec![("ns=1;s=a".to_string(), "SigA".to_string())]);
    assert_eq!(app.rows().len(), 1);

    app.add_dropped_tree(sid(1), vec![a]);

    assert_eq!(app.rows().len(), 1, "duplicate drop must be skipped");
}

#[test]
fn add_dropped_tree_cross_session_warns_and_skips() {
    let mut app = App::new_test();
    app.seed_session(sid(1), EndpointSpec::da("", "Srv.Test"));
    let other = app.seed_tree_item(
        sid(1),
        None,
        0,
        BrowseNode {
            node_id: "ns=1;s=other".to_string(),
            name: "Other".to_string(),
            kind: NodeKind::Item,
            has_children: false,
        },
    );
    // Seed a second session and make it the active one.
    app.seed_session(sid(2), EndpointSpec::da("", "Srv.Other"));
    assert_eq!(app.active_session, Some(sid(2)));

    app.add_dropped_tree(sid(1), vec![other]);

    assert_eq!(app.rows().len(), 0, "cross-session drop must be skipped");
    let warned = app.journal.entries().iter().any(|e| {
        e.render(opclook::i18n::Lang::Ru)
            .contains("активного сервера")
    });
    assert!(warned, "cross-session drop must journal a warning");
}

#[test]
fn open_tab_for_endpoint_creates_visible_active_session() {
    // open_tab_for_endpoint persists the recent endpoint via Settings::save(),
    // so it must hold the process-global settings lock.
    with_settings_lock(|| {
        let mut app = App::new_test();
        let ep = EndpointSpec::da("", "Alpha.Server");
        app.open_tab_for_endpoint(ep);

        assert_eq!(app.sessions.len(), 1);
        assert!(app.sessions[0].visible, "new session tab must be visible");
        assert_eq!(app.active_session, Some(app.sessions[0].id));
        assert_eq!(app.sessions[0].endpoint().address, "Alpha.Server");
    });
}

#[test]
fn reopen_tab_for_same_endpoint_does_not_duplicate() {
    with_settings_lock(|| {
        let mut app = App::new_test();
        app.open_tab_for_endpoint(EndpointSpec::da("", "Alpha.Server"));
        app.seed_row(app.sessions[0].id, "ns=1;s=a", "SigA", Value::I64(7));
        let id = app.sessions[0].id;
        let rows_before = app.rows().len();
        let counts_before = app.sessions.len();

        // Simulate closing the tab, then double-clicking the server again.
        app.close_tab(id);
        assert_eq!(app.sessions.len(), counts_before);
        app.open_tab_for_endpoint(EndpointSpec::da("", "Alpha.Server"));

        assert_eq!(
            app.sessions.len(),
            counts_before,
            "must NOT create a duplicate container"
        );
        assert_eq!(app.sessions[0].id, id, "same session must be reactivated");
        assert!(
            app.sessions[0].visible,
            "restored tab must be visible again"
        );
        assert_eq!(app.active_session, Some(id));
        assert_eq!(
            app.rows().len(),
            rows_before,
            "rows stay with the same container"
        );
    });
}

#[test]
fn close_tab_hides_view_keeps_rows_and_keeps_connection() {
    let mut app = App::new_test();
    app.seed_session(sid(1), EndpointSpec::da("", "Alpha.Server"));
    app.seed_row(sid(1), "ns=1;s=a", "SigA", Value::I64(1));
    app.activate_session(sid(1));
    assert_eq!(app.sessions[0].state, SessionState::Connected);

    app.close_tab(sid(1));

    assert!(!app.sessions[0].visible, "closed tab must be hidden");
    assert_eq!(
        app.sessions[0].state,
        SessionState::Connected,
        "closing a tab must NOT disconnect a connected session"
    );
    assert_eq!(app.rows().len(), 1, "rows must survive closing the tab");
    assert_eq!(app.sessions[0].tree().len(), 0);
    assert!(
        app.active_session.is_none(),
        "no visible tab remains -> no active session"
    );
    assert_eq!(app.sessions[0].endpoint().address, "Alpha.Server");
}

#[test]
fn close_active_tab_activates_nearest_visible() {
    let mut app = App::new_test();
    app.seed_session(sid(1), EndpointSpec::da("", "Srv.One"));
    app.seed_session(sid(2), EndpointSpec::da("", "Srv.Two"));
    app.seed_session(sid(3), EndpointSpec::da("", "Srv.Three"));
    app.activate_session(sid(2));

    app.close_tab(sid(2));

    // Nearest remaining visible to the right is session 3.
    assert_eq!(app.active_session, Some(sid(3)));
    assert!(!app.sessions[1].visible);
    assert_eq!(
        app.sessions.iter().filter(|s| s.visible).count(),
        2,
        "other tabs stay visible"
    );
}

#[test]
fn remove_session_drops_container_and_rows() {
    let mut app = App::new_test();
    app.seed_session(sid(1), EndpointSpec::da("", "Alpha.Server"));
    app.seed_row(sid(1), "ns=1;s=a", "SigA", Value::I64(1));
    app.seed_row(sid(1), "ns=1;s=b", "SigB", Value::I64(2));
    app.activate_session(sid(1));

    // The destructive path is gated behind the confirm dialog.
    app.request_confirm(
        "t".to_string(),
        "remove?".to_string(),
        ConfirmAction::RemoveSession(sid(1)),
    );
    assert!(app.dialogs.confirm.is_some());
    app.confirm_yes();

    assert!(app.sessions.is_empty(), "container must be dropped");
    assert!(app.rows().is_empty(), "its rows must be dropped");
    assert!(app.active_session.is_none());
}

fn seed_ua_sessions(app: &mut App, count: usize) {
    for index in 0..count {
        app.seed_session(
            sid(1000 + index as u64),
            EndpointSpec::ua(format!("opc.tcp://127.0.0.1:{}", 20000 + index)),
        );
    }
}

#[test]
fn ua_session_cap_allows_100_and_rejects_the_101st() {
    with_settings_lock(|| {
        let mut app = App::new_test();
        set_ru(&mut app);
        seed_ua_sessions(&mut app, 99);
        assert_eq!(app.ua_session_count(), 99);

        app.open_tab_for_endpoint(EndpointSpec::ua("opc.tcp://127.0.0.1:4840"));
        assert_eq!(app.ua_session_count(), 100, "100th UA session is allowed");

        app.open_tab_for_endpoint(EndpointSpec::ua("opc.tcp://127.0.0.1:4841"));
        assert_eq!(
            app.ua_session_count(),
            100,
            "the 101st UA session must not be added"
        );
        assert!(
            app.status.contains("предел UA-сессий"),
            "expected a localized limit message, got {:?}",
            app.status
        );
    });
}

#[test]
fn ua_session_cap_allows_reconnect_at_the_limit() {
    with_settings_lock(|| {
        let mut app = App::new_test();
        set_ru(&mut app);
        seed_ua_sessions(&mut app, 100);
        assert_eq!(app.ua_session_count(), 100);

        app.reconnect_session(sid(1000));
        assert_eq!(
            app.ua_session_count(),
            100,
            "reconnect must not create a new session"
        );
        assert_eq!(app.sessions[0].state, SessionState::Connecting);
    });
}

#[test]
fn ua_session_cap_does_not_block_da_sessions() {
    with_settings_lock(|| {
        let mut app = App::new_test();
        set_ru(&mut app);
        seed_ua_sessions(&mut app, 100);

        app.open_tab_for_endpoint(EndpointSpec::da("", "Alpha.Server"));
        assert_eq!(app.ua_session_count(), 100);
        assert_eq!(app.sessions.len(), 101);
        assert_eq!(
            app.sessions.last().unwrap().endpoint().protocol,
            Protocol::OpcDa
        );
    });
}

#[test]
fn ua_session_cap_counts_hidden_disconnected_and_frees_on_remove() {
    with_settings_lock(|| {
        let mut app = App::new_test();
        set_ru(&mut app);
        seed_ua_sessions(&mut app, 99);
        app.sessions[0].visible = false;
        app.sessions[1].state = SessionState::Disconnected;

        app.open_tab_for_endpoint(EndpointSpec::ua("opc.tcp://127.0.0.1:4840"));
        assert_eq!(
            app.ua_session_count(),
            100,
            "hidden/disconnected UA sessions count"
        );

        app.remove_session(sid(1000));
        assert_eq!(app.ua_session_count(), 99);
        app.open_tab_for_endpoint(EndpointSpec::ua("opc.tcp://127.0.0.1:4841"));
        assert_eq!(app.ua_session_count(), 100, "removal frees a slot");
    });
}

#[test]
fn disconnect_keeps_container_and_does_not_arm_reconnect() {
    let mut app = App::new_test();
    set_ru(&mut app);
    app.settings.view.options.auto_reconnect = true;
    app.seed_session(sid(1), EndpointSpec::da("", "Alpha.Server"));
    app.seed_row(sid(1), "ns=1;s=a", "SigA", Value::I64(5));
    app.activate_session(sid(1));

    // User disconnects manually (menu → «Отключиться» → confirm).
    app.disconnect_session(sid(1));

    // Container survives: session + row still present, row marked stale.
    assert_eq!(app.sessions.len(), 1);
    assert!(
        app.sessions[0].visible,
        "tab stays visible after manual disconnect"
    );
    assert_eq!(app.rows().len(), 1, "rows must survive a manual disconnect");
    assert_eq!(app.rows()[0].quality.text(), "устаревшие данные");

    // The backend reports the link closed; because this was a manual disconnect
    // it must NOT re-arm the auto-reconnect loop.
    app.on_event_for_test_at(
        sid(1),
        EventKind::Disconnected {
            reason: opclook::bff::model::BackendMsg::raw("отключено"),
        },
    );
    assert_eq!(
        app.sessions[0].reconnect,
        ReconnectState::Stopped,
        "manual disconnect must not arm auto-reconnect"
    );
}

#[test]
fn v1_signal_count_is_per_tab() {
    let mut app = App::new_test();
    app.seed_session(sid(1), EndpointSpec::ua("opc.tcp://127.0.0.1:4840"));
    app.seed_session(sid(2), EndpointSpec::ua("opc.tcp://127.0.0.1:4841"));
    app.activate_session(sid(2));
    app.seed_row(sid(1), "a", "SigA", Value::I64(1));
    app.seed_row(sid(1), "c", "SigC", Value::I64(3));
    app.seed_row(sid(2), "b", "SigB", Value::I64(2));
    assert_eq!(app.visible_row_count(), 1);
    app.activate_session(sid(1));
    assert_eq!(app.visible_row_count(), 2);
    assert_eq!(app.visible_row_positions().as_slice(), &[0, 1]);
}

#[test]
fn fresh_app_defaults_to_russian() {
    let app = App::new_test();
    assert_eq!(app.lang(), opclook::i18n::Lang::Ru);
}

fn u9_start_attempt(
    app: &mut App,
    url: &str,
) -> (
    opclook::bff::model::SessionId,
    opclook::bff::model::RequestId,
) {
    app.open_connect_dialog();
    app.dialogs.connect.pane = opclook::app::ConnectPane::Ua;
    app.dialogs.connect.ua_url = url.to_string();
    assert!(app.connect_from_dialog(EndpointSpec::ua(url)));
    let session = app.active_session.expect("session created by the attempt");
    let request = *app
        .pending_request_ids_for_test(session)
        .last()
        .expect("connect request is outstanding");
    (session, request)
}

#[test]
fn u9_dialog_stays_open_until_connected_then_closes() {
    with_settings_lock(|| {
        let mut app = App::new_test();
        let (session, request) = u9_start_attempt(&mut app, "opc.tcp://127.0.0.1:1");
        assert!(app.dialogs.connect.open, "dialog must stay open");
        assert_eq!(app.dialogs.connect.connecting, Some(session));
        assert_eq!(app.sessions[0].state, SessionState::Connecting);

        app.on_event_for_test_with_request(
            session,
            request,
            EventKind::Connected {
                endpoint: EndpointSpec::ua("opc.tcp://127.0.0.1:1"),
                info: opclook::bff::model::BackendMsg::raw("ok"),
            },
        );
        assert!(!app.dialogs.connect.open, "Connected closes the dialog");
        assert_eq!(app.dialogs.connect.connecting, None);
        assert_eq!(app.sessions[0].state, SessionState::Connected);
    });
}

#[test]
fn u9_connect_error_stays_in_the_dialog_and_stops_the_retry_loop() {
    with_settings_lock(|| {
        let mut app = App::new_test();
        let (session, request) = u9_start_attempt(&mut app, "opc.tcp://127.0.0.1:1");
        app.on_event_for_test_with_request(
            session,
            request,
            EventKind::Error {
                operation: opclook::bff::model::Operation::Connect,
                message: opclook::bff::model::BackendMsg::raw("certificate rejected"),
            },
        );
        assert!(
            app.dialogs.connect.open,
            "the error must stay in the dialog"
        );
        assert_eq!(
            app.dialogs.connect.error.as_deref(),
            Some("certificate rejected")
        );
        assert_eq!(app.dialogs.connect.connecting, None);
        assert_eq!(app.sessions[0].state, SessionState::Disconnected);
        assert_eq!(
            app.sessions[0].reconnect,
            ReconnectState::Stopped,
            "a failed dialog attempt must not loop in the background"
        );
    });
}

#[test]
fn u9_cancel_aborts_the_wait_and_ignores_the_late_reply() {
    with_settings_lock(|| {
        let mut app = App::new_test();
        let (session, request) = u9_start_attempt(&mut app, "opc.tcp://127.0.0.1:1");
        app.close_connect_dialog();
        assert!(!app.dialogs.connect.open);
        assert_eq!(app.dialogs.connect.connecting, None);
        assert_eq!(app.sessions[0].state, SessionState::Disconnected);
        assert_eq!(app.sessions[0].reconnect, ReconnectState::Stopped);
        // The abandoned attempt's reply must not resurrect the session.
        app.on_event_for_test_with_request(
            session,
            request,
            EventKind::Connected {
                endpoint: EndpointSpec::ua("opc.tcp://127.0.0.1:1"),
                info: opclook::bff::model::BackendMsg::raw("late"),
            },
        );
        assert_eq!(app.sessions[0].state, SessionState::Disconnected);
        // The half-open session can still be removed.
        app.remove_session(session);
        assert!(app.sessions.is_empty());
    });
}

#[test]
fn u9_other_session_connecting_does_not_close_the_dialog() {
    with_settings_lock(|| {
        let mut app = App::new_test();
        app.seed_session(sid(7), EndpointSpec::ua("opc.tcp://127.0.0.1:2"));
        app.open_connect_dialog();
        app.on_event_for_test_at(
            sid(7),
            EventKind::Connected {
                endpoint: EndpointSpec::ua("opc.tcp://127.0.0.1:2"),
                info: opclook::bff::model::BackendMsg::raw("background"),
            },
        );
        assert!(
            app.dialogs.connect.open,
            "a background reconnect must not close an unrelated dialog"
        );
    });
}

fn journal_text(app: &App) -> String {
    app.journal
        .entries()
        .iter()
        .map(|e| e.render(opclook::i18n::Lang::Ru))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn a2_damaged_settings_file_is_backed_up_and_reported_in_the_journal() {
    with_settings_lock(|| {
        let dir = opclook::settings::app_dir();
        std::fs::create_dir_all(&dir).expect("settings dir");
        std::fs::write(dir.join("settings.json"), "{ broken").expect("write damaged file");
        let loaded = Settings::load();
        let app = App::new_test_with_loaded(loaded);
        let text = journal_text(&app);
        assert!(text.contains("повреждён"), "journal: {text}");
        assert!(text.contains("settings.json.bad-"), "journal: {text}");
        let backups = std::fs::read_dir(&dir)
            .expect("read dir")
            .filter_map(Result::ok)
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .contains("settings.json.bad-")
            })
            .count();
        assert_eq!(backups, 1);
    });
}

#[test]
fn a2_failed_settings_save_is_reported_in_the_journal() {
    with_settings_lock(|| {
        let dir = opclook::settings::app_dir();
        // A directory in place of settings.json makes the final rename fail.
        std::fs::create_dir_all(dir.join("settings.json")).expect("squatting dir");
        let mut app = App::new_test();
        app.persist_settings();
        let text = journal_text(&app);
        assert!(
            text.contains("Не удалось сохранить настройки"),
            "journal: {text}"
        );
    });
}

#[test]
fn a3_failed_connectivity_test_marks_rows_stale_like_disconnected() {
    let mut app = App::new_test();
    seed_table(&mut app, &[("tag.a", "A", 1), ("tag.b", "B", 2)]);
    assert!(
        app.rows()
            .iter()
            .all(|r| r.quality.kind() == opclook::bff::model::QualityKind::Good)
    );
    app.on_event_for_test_at(
        sid(1),
        EventKind::Error {
            operation: opclook::bff::model::Operation::Test,
            message: opclook::bff::model::BackendMsg::raw("link down"),
        },
    );
    assert_eq!(app.sessions[0].state, SessionState::Disconnected);
    let stale = opclook::i18n::tr(opclook::i18n::Lang::Ru, opclook::i18n::Tr::StaleData);
    for row in app.rows() {
        assert_eq!(row.quality.kind(), opclook::bff::model::QualityKind::Bad);
        assert_eq!(row.quality.text(), stale);
    }
}

fn sid(raw: u64) -> opclook::bff::model::SessionId {
    opclook::bff::model::SessionId::new(raw).unwrap()
}

#[test]
fn scan_terminal_outcomes_keep_partial_results_and_progress() {
    use opclook::app::UaSearch;
    use opclook::bff::model::{BackendMsg, ScanEnd};
    for end in [
        ScanEnd::Cancelled,
        ScanEnd::Failed(BackendMsg::raw("scan failed")),
    ] {
        let mut app = App::new_test();
        app.open_connect_dialog();
        let scan_id = ScanId::new(42).unwrap();
        app.dialogs.connect.ua_search = UaSearch::Subnet { scan_id };
        app.on_event_for_test(EventKind::UaScanProgress {
            scan_id,
            total: 10,
            checked: 3,
            found: 1,
        });
        app.on_event_for_test(EventKind::UaScanFound {
            scan_id,
            servers: vec![scan_server()],
        });
        let failed = matches!(end, ScanEnd::Failed(_));
        app.on_event_for_test(EventKind::UaScanFinished {
            scan_id,
            found: 1,
            end,
        });
        let d = &app.dialogs.connect;
        assert_eq!(d.ua_search, UaSearch::Idle);
        assert_eq!(d.ua_scan_checked, 3);
        assert_eq!(d.ua_scan_found, 1);
        assert_eq!(d.ua_search_results().len(), 1);
        assert_eq!(d.ua_scan_error.is_some(), failed);
    }
}

#[test]
fn p2_write_pending_confirmation_does_not_survive_reconnect() {
    let mut app = App::new_test();
    app.record_dispatches_for_test();
    app.settings.view.options.confirm_write = true;
    let endpoint = EndpointSpec::ua("opc.tcp://127.0.0.1:4840");
    app.seed_session(sid(1), endpoint.clone());
    app.seed_writable_row(sid(1), "ns=2;s=x", "x", Value::I64(42));
    app.select_only(0);
    app.open_write_dialog(Vec::new());
    app.apply_write();
    assert!(app.dialogs.confirm.is_some());
    app.reconnect_session(sid(1));
    assert!(app.dialogs.confirm.is_none());
    assert!(journal_text(&app).contains(opclook::i18n::tr(
        opclook::i18n::Lang::Ru,
        opclook::i18n::Tr::ActionWriteConnectionChanged
    )));
    let request = app
        .dispatched_for_test()
        .iter()
        .rev()
        .find_map(|command| {
            if matches!(command.kind, CommandKind::Connect { .. }) {
                command.request_id
            } else {
                None
            }
        })
        .expect("reconnect dispatched");
    app.on_event_for_test_with_request(
        sid(1),
        request,
        EventKind::Connected {
            endpoint,
            info: opclook::bff::model::BackendMsg::raw("reconnected"),
        },
    );
    assert_eq!(app.sessions[0].state, SessionState::Connected);
    app.confirm_yes();
    assert!(
        !app.dispatched_for_test()
            .iter()
            .any(|c| matches!(c.kind, CommandKind::Write { .. }))
    );
}

#[test]
fn p2_gui_rejected_write_diagnostic_does_not_expose_value() {
    let mut app = App::new_test();
    app.record_dispatches_for_test();
    app.settings.view.options.confirm_write = false;
    seed_writable_table(&mut app, &[("a", "SigA", 42)]);
    app.select_only(0);
    app.open_write_dialog(Vec::new());
    app.dialogs.write.type_index = 6;
    app.dialogs.write.text = "write-secret-canary".into();
    app.on_event_for_test_at(
        sid(1),
        EventKind::Disconnected {
            reason: opclook::bff::model::BackendMsg::raw("test disconnect"),
        },
    );
    app.apply_write();
    assert_eq!(
        app.status,
        opclook::i18n::tr(
            opclook::i18n::Lang::Ru,
            opclook::i18n::Tr::ActionSessionNotConnected
        )
    );
    assert!(
        !app.dispatched_for_test()
            .iter()
            .any(|c| matches!(c.kind, CommandKind::Write { .. }))
    );
    assert!(!app.status.contains("write-secret-canary"));
    assert!(!journal_text(&app).contains("write-secret-canary"));
}

#[test]
fn p2_session_diagnostic_redacts_known_credentials() {
    let mut app = App::new_test();
    let mut endpoint = EndpointSpec::ua("opc.tcp://127.0.0.1:4840");
    endpoint.user = "p2-username".into();
    endpoint.password = "p2-password-secret".into();
    app.seed_session(sid(1), endpoint);
    app.on_event_for_test_at(
        sid(1),
        EventKind::Log {
            message: opclook::bff::model::BackendMsg::raw(
                "p2-username p2-password-secret server failure",
            ),
        },
    );
    let log = journal_text(&app);
    assert!(log.contains("server failure"));
    assert!(!log.contains("p2-username"));
    assert!(!log.contains("p2-password-secret"));
}

#[test]
fn p2_oversized_write_input_is_visible_and_never_dispatched() {
    let mut app = App::new_test();
    set_ru(&mut app);
    app.record_dispatches_for_test();
    app.settings.view.options.confirm_write = false;
    seed_writable_table(&mut app, &[("a", "SigA", 42)]);
    app.select_only(0);
    app.open_write_dialog(Vec::new());
    app.dialogs.write.text = "я".repeat(524_289);
    app.apply_write();
    assert!(app.dialogs.write.open);
    assert!(
        app.dialogs
            .write
            .error
            .as_deref()
            .is_some_and(|text| text.contains("1 МиБ"))
    );
    assert!(
        !app.dispatched_for_test()
            .iter()
            .any(|command| matches!(command.kind, CommandKind::Write { .. }))
    );
}

#[test]
fn p2_oversized_input_precedes_session_availability_in_apply_write() {
    let mut app = App::new_test();
    set_ru(&mut app);
    app.record_dispatches_for_test();
    seed_writable_table(&mut app, &[("a", "SigA", 42)]);
    app.select_only(0);
    app.open_write_dialog(Vec::new());
    app.on_event_for_test_at(
        sid(1),
        EventKind::Disconnected {
            reason: opclook::bff::model::BackendMsg::raw("test disconnect"),
        },
    );
    app.dialogs.write.text = "x".repeat(1024 * 1024 + 1);
    app.apply_write();
    assert!(
        app.dialogs
            .write
            .error
            .as_deref()
            .is_some_and(|text| text.contains("1 МиБ"))
    );
    assert!(
        !app.dispatched_for_test()
            .iter()
            .any(|command| matches!(command.kind, CommandKind::Write { .. }))
    );
}

#[test]
fn shutdown_shuts_down_the_gateway() {
    with_settings_lock(|| {
        let mut app = App::new_test();
        app.seed_session(sid(1), EndpointSpec::da("", "Srv.Test"));

        let started = std::time::Instant::now();
        let _ = app.shutdown();
        assert!(
            started.elapsed() < std::time::Duration::from_secs(6),
            "shutdown waited too long: {:?}",
            started.elapsed()
        );

        let error = app
            .gateway_for_test()
            .send(Command {
                request_id: opclook::bff::model::RequestId::new(1),
                owner: sid(1).into(),
                protocol: Protocol::OpcDa,
                kind: CommandKind::Test,
            })
            .unwrap_err();
        assert_eq!(error, opclook::bff::SendError::GatewayClosed);
    });
}

#[test]
fn csv_save_load_roundtrip_preserves_rows() {
    let mut app = App::new_test();
    seed_table(
        &mut app,
        &[("ns=1;s=a", "SigA", 1), ("ns=1;s=b", "SigB", 2)],
    );

    let tmp = std::env::temp_dir().join(format!("opclook-roundtrip-{}.csv", std::process::id()));
    opclook::rune_ui::export_tree_csv_to_path(&app, &tmp).expect("export");
    let text = std::fs::read_to_string(&tmp).expect("read csv");
    assert!(text.contains("SigA"));
    assert!(text.contains("SigB"));

    let mut loaded = App::new_test();
    loaded.seed_session(sid(1), EndpointSpec::da("", "Srv.Test"));
    let count = opclook::rune_ui::import_tree_csv_from_path(&mut loaded, &tmp).expect("import");
    let _ = std::fs::remove_file(&tmp);

    assert_eq!(count, 2);
    let ids: Vec<&str> = loaded.rows().iter().map(|r| r.item_id.as_str()).collect();
    assert!(ids.contains(&"ns=1;s=a"));
    assert!(ids.contains(&"ns=1;s=b"));
}

#[test]
fn active_tab_limits_copy_selection_and_removal_to_its_own_rows() {
    let mut app = App::new_test();
    app.record_dispatches_for_test();
    let keys = seed_table(&mut app, &[("a", "Alpha", 11), ("b", "Beta", 22)]);
    app.seed_session(sid(2), EndpointSpec::da("", "Other.Server"));
    let other = app.seed_row(sid(2), "c", "Gamma", Value::I64(33));
    app.sync_table_view();
    app.select_all_rows();
    assert_eq!(app.selected_rows, [other].into());
    app.cycle_session(true);
    app.poll();
    assert_eq!(app.active_session, Some(sid(1)));
    assert!(app.selected_rows.is_empty());
    assert_eq!(app.visible_row_count(), keys.len());
    app.select_all_rows();
    assert_eq!(app.selected_rows.len(), keys.len());
    let copy = app.copy_selected_rows().unwrap();
    assert!(copy.contains("Alpha") && copy.contains("Beta"));
    assert!(!copy.contains("Gamma"));
    app.remove_selected_rows();
    assert_eq!(app.rows().len(), 1);
    assert_eq!(app.rows()[0].key, other);
}

#[test]
fn additive_range_shrinks_without_discarding_the_preexisting_selection() {
    let mut app = App::new_test();
    let keys = seed_table(
        &mut app,
        &[("a", "A", 1), ("b", "B", 2), ("c", "C", 3), ("d", "D", 4)],
    );
    app.select_only(0);
    app.select_toggle(2);
    app.select_extend_to_with_mode(3, true);
    assert_eq!(app.selected_rows, [keys[0], keys[2], keys[3]].into());
    app.select_extend_to_with_mode(2, true);
    assert_eq!(app.selected_rows, [keys[0], keys[2]].into());
    app.clear_selection();
    app.select_extend_to_with_mode(1, true);
    assert!(!app.selected_rows.contains(&keys[0]));
    assert!(!app.selected_rows.contains(&keys[3]));
}

#[test]
fn cancellation_keeps_the_write_editor_and_acceptance_sends_once_to_the_original_tag() {
    let mut app = App::new_test();
    app.record_dispatches_for_test();
    app.settings.view.options.confirm_write = true;
    let keys = seed_writable_table(&mut app, &[("a", "A", 1), ("b", "B", 2)]);
    app.select_all_rows();
    app.open_write_dialog(vec![keys[1]]);
    app.dialogs.write.text = "31".into();
    app.apply_write();
    assert!(app.dialogs.confirm.is_some());
    app.confirm_no();
    assert!(app.dialogs.confirm.is_none());
    assert!(app.dialogs.write.open);
    assert!(app.dialogs.write.focus_pending);
    assert!(app.dispatched_for_test().is_empty());
    app.apply_write();
    app.select_only(0);
    app.confirm_yes();
    app.confirm_yes();
    let writes: Vec<_> = app
        .dispatched_for_test()
        .iter()
        .filter_map(|command| match &command.kind {
            CommandKind::Write { request } => Some(request.key),
            _ => None,
        })
        .collect();
    assert_eq!(writes, vec![keys[1]]);
    assert!(!app.dialogs.write.open);
}

#[test]
fn no_confirmation_dispatches_a_write_to_each_explicitly_selected_tag() {
    let mut app = App::new_test();
    app.record_dispatches_for_test();
    app.settings.view.options.confirm_write = false;
    let keys = seed_writable_table(&mut app, &[("a", "A", 1), ("b", "B", 2)]);
    app.select_all_rows();
    app.open_write_dialog(Vec::new());
    app.apply_write();
    assert!(app.dialogs.write.open);
    assert!(app.dispatched_for_test().is_empty());
    app.dialogs.write.text = "37".into();
    app.apply_write();
    assert!(app.dialogs.confirm.is_none());
    assert!(!app.dialogs.write.open);
    let writes: Vec<_> = app
        .dispatched_for_test()
        .iter()
        .filter_map(|command| match &command.kind {
            CommandKind::Write { request } => Some(request.key),
            _ => None,
        })
        .collect();
    assert_eq!(writes.len(), keys.len());
    assert!(keys.iter().all(|key| writes.contains(key)));
}
