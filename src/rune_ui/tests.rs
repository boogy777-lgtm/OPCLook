use super::*;
use crate::bff::model::{EndpointSpec, SessionId, Value};
use crate::i18n::Lang;
use rune::{Env, Key, KeyEvent, Runtime};

#[path = "browse_tests.rs"]
mod browse_tests;
#[path = "watch_gallery.rs"]
mod watch_gallery;
#[path = "write_tests.rs"]
mod write_tests;

fn desktop(app: App, size: (f32, f32)) -> Runtime<State> {
    let mut rt = Runtime::new(State::new(app), view, size, Env::new(false, 1.0));
    rt.frame(0.);
    rt.frame(0.);
    rt
}

#[test]
fn disconnected_desktop_blocks_writes_and_opens_localized_connection() {
    for lang in [Lang::Ru, Lang::En, Lang::Zh] {
        let mut app = App::new_test();
        app.settings.set_lang(lang);
        let mut rt = desktop(app, MIN_WINDOW);
        let button = rt
            .find_by_role("button", tr(lang, Tr::ChangeValue))
            .unwrap();
        assert!(button.disabled);
        rt.click("action-Connect");
        assert!(rt.state.app.dialogs.connect.open);
        assert!(rt.state.modal());
        rt.key(KeyEvent::from(Key::Escape));
        rt.frame(0.);
        assert!(!rt.state.modal());
    }
}

#[test]
fn hiding_a_session_never_disconnects_it_or_retargets_a_write() {
    let mut app = App::new_test();
    let first = SessionId::FIRST;
    let second = first.successor().unwrap();
    app.seed_session(first, EndpointSpec::da("", "Fixture.Test"));
    app.seed_session(second, EndpointSpec::ua("opc.tcp://fixture.invalid"));
    let key = app.seed_writable_row(second, "ns=2;s=A", "A", Value::I64(12));
    let mut rt = desktop(app, WINDOW);
    rt.state.app.select_only(0);
    rt.state.sync();
    assert!(rt.state.app.selected_rows.contains(&key));
    rt.click("close-tab");
    assert_eq!(rt.state.app.active_session, Some(first));
    assert!(rt.state.app.selected_rows.is_empty());
    assert!(!rt.state.app.dialogs.write.open);
    rt.click(&format!("session-{}", second.get()));
    assert_eq!(rt.state.app.active_session, Some(second));
    assert_eq!(rt.state.active().unwrap().state, SessionState::Connected);
    assert_eq!(rt.state.app.visible_row_count(), 1);
}

#[test]
fn disconnect_requires_confirmation_and_cancelling_preserves_the_session() {
    let mut app = App::new_test();
    app.seed_session(
        SessionId::FIRST,
        EndpointSpec::ua("opc.tcp://fixture.invalid"),
    );
    let mut rt = desktop(app, WINDOW);
    rt.click("action-Disconnect");
    assert!(rt.state.app.dialogs.confirm.is_some());
    rt.key(KeyEvent::from(Key::Escape));
    rt.frame(0.);
    assert!(rt.state.app.dialogs.confirm.is_none());
    assert_eq!(rt.state.active().unwrap().state, SessionState::Connected);
}

#[path = "connect_tests.rs"]
mod connect_tests;

fn show_ua_results(app: &mut App, url: &str) {
    use crate::app::UaSearch;
    use crate::bff::model::{
        AdvertisedMode, AdvertisedPolicy, EventKind, Owner, UaEndpointInfo, UaSecurityMode,
        UaSecurityPolicy, UaServerInfo,
    };
    app.record_dispatches_for_test();
    app.dialogs.connect.ua_search_host = "localhost".to_owned();
    app.search_ua_servers();
    let UaSearch::SingleHost { request } = app.dialogs.connect.ua_search else {
        panic!("host discovery");
    };
    let endpoint = |policy, mode| UaEndpointInfo {
        url: url.parse().unwrap(),
        security_policy: AdvertisedPolicy::Known(policy),
        security_mode: AdvertisedMode::Known(mode),
    };
    app.on_event_for_test_with_request(
        Owner::Discovery,
        request,
        EventKind::UaServersFound {
            host: "localhost".into(),
            port: 4840,
            servers: vec![UaServerInfo {
                application_name: "Long application name for the discovery fixture".into(),
                application_uri: "urn:fixture".into(),
                endpoints: vec![
                    endpoint(UaSecurityPolicy::None, UaSecurityMode::None),
                    endpoint(
                        UaSecurityPolicy::Basic256Sha256,
                        UaSecurityMode::SignAndEncrypt,
                    ),
                ],
            }],
        },
    );
    app.dialogs.connect.ua_search_host.clear();
}

#[test]
fn discovery_keeps_the_exact_url_and_identifies_the_selected_security_variant() {
    use crate::bff::model::{UaSecurityMode, UaSecurityPolicy};
    use rune::rune_json::Value as Node;
    fn find<'a>(node: &'a Node, key: &str) -> Option<&'a Node> {
        if node["key"] == key {
            return Some(node);
        }
        node["children"]
            .as_array()?
            .iter()
            .find_map(|child| find(child, key))
    }

    let url = "opc.tcp://server.invalid:4840/plant";
    let mut app = App::new_test();
    app.open_connect_dialog();
    show_ua_results(&mut app, url);
    let mut rt = desktop(app, WINDOW);
    rt.click("ua-found-trigger");
    rt.frame(0.);
    let menu = rt.accessibility_json();
    let options = rt.find_all_by_role("option", url);
    assert_eq!(options.len(), 2);
    let first = find(&menu, options[0].key.as_deref().unwrap()).unwrap();
    let second = find(&menu, options[1].key.as_deref().unwrap()).unwrap();
    assert_eq!(first["name"].as_str(), Some(url));
    assert_ne!(
        first["description"], second["description"],
        "{first:?} {second:?}"
    );
    rt.click(options[1].key.as_deref().unwrap());
    rt.frame(0.);
    let tree = rt.accessibility_json();
    let field = find(&tree, "ua-found-trigger").unwrap();
    let title = field["value"].as_str().unwrap();
    assert!(title.contains("Long application name"), "{title}");
    assert!(title.contains("Basic256Sha256"), "{title}");
    let input = rt
        .find_by_role_in("ua-url", "textbox", tr(rt.state.app.lang(), Tr::UrlLabel))
        .unwrap();
    assert_eq!(input.text.as_deref(), Some(url));
    let d = &rt.state.app.dialogs.connect;
    assert_eq!(d.ua_url, url);
    assert_eq!(d.ua_security_policy, UaSecurityPolicy::Basic256Sha256);
    assert_eq!(d.ua_security_mode, UaSecurityMode::SignAndEncrypt);
    assert_eq!(d.error, None);
}

#[test]
fn ua_search_button_stops_its_own_search_and_can_restart() {
    use crate::bff::model::Owner;
    for (host, start, other) in [
        ("localhost", Tr::Search, Tr::SearchLdsMdns),
        ("", Tr::Search, Tr::SearchLdsMdns),
        ("", Tr::SearchLdsMdns, Tr::Search),
    ] {
        let mut app = App::new_test();
        app.settings.set_lang(Lang::Ru);
        app.record_dispatches_for_test();
        app.open_connect_dialog();
        app.dialogs.connect.ua_search_host = host.into();
        app.dialogs.connect.ua_lds_host = "localhost".into();
        let mut rt = desktop(app, WINDOW);
        assert!(rt.find("ua-lds").is_none());
        rt.click("ua-lds-toggle");
        assert!(rt.find("ua-lds").is_some());
        for attempt in 0..2 {
            rt.click_by_role("button", tr(Lang::Ru, start));
            if attempt == 1
                && let crate::app::UaSearch::Auto {
                    pending: crate::app::AutoPending::Both { host, .. },
                } = rt.state.app.dialogs.connect.ua_search
            {
                rt.state.app.on_event_for_test_with_request(
                    Owner::Discovery,
                    host,
                    crate::bff::model::EventKind::UaServersFound {
                        host: "localhost".into(),
                        port: 4840,
                        servers: vec![],
                    },
                );
                rt.invalidate();
            }
            rt.frame(0.);
            assert!(rt.state.app.dialogs.connect.ua_search.busy());
            assert!(
                rt.find_by_role("button", tr(Lang::Ru, other))
                    .unwrap()
                    .disabled
            );
            rt.click_by_role("button", tr(Lang::Ru, Tr::StopSearch));
            rt.frame(0.);
            assert!(!rt.state.app.dialogs.connect.ua_search.busy());
            assert!(
                rt.state
                    .app
                    .pending_request_ids_for_test(Owner::Discovery)
                    .is_empty()
            );
            assert!(
                !rt.find_by_role("button", tr(Lang::Ru, other))
                    .unwrap()
                    .disabled
            );
        }
    }
}

#[test]
fn subnet_search_button_keeps_accepted_servers_when_stopped() {
    let mut app = App::new_test();
    app.settings.set_lang(Lang::Ru);
    app.open_connect_dialog();
    begin_scan(&mut app);
    show_scan_hit(&mut app, "opc.tcp://127.0.0.1:4840/Plant", "Controller");
    let mut rt = desktop(app, WINDOW);
    rt.click_by_role("button", tr(Lang::Ru, Tr::StopSearch));
    let d = &rt.state.app.dialogs.connect;
    assert!(!d.ua_search.busy());
    assert_eq!(d.ua_search_results().len(), 1);
    assert!(
        !rt.find_by_role("button", tr(Lang::Ru, Tr::Search))
            .unwrap()
            .disabled
    );
}

#[test]
fn da_search_button_stops_automatic_and_manual_search() {
    use crate::bff::model::{EventKind, Owner, ServerEntry};
    let mut app = App::new_test();
    app.settings.set_lang(Lang::Ru);
    app.record_dispatches_for_test();
    app.open_connect_dialog();
    app.select_connect_pane(crate::app::ConnectPane::Da);
    let mut rt = desktop(app, WINDOW);
    let old = rt.state.app.pending_request_ids_for_test(Owner::Discovery)[0];
    rt.click_by_role("button", tr(Lang::Ru, Tr::StopSearch));
    rt.frame(0.);
    assert!(!rt.state.app.dialogs.connect.da_pending);
    assert!(
        rt.find_by_role("combobox", tr(Lang::Ru, Tr::FoundServers))
            .unwrap()
            .disabled
    );
    rt.state.app.dialogs.connect.da_host = "localhost".into();
    rt.click_by_role("button", tr(Lang::Ru, Tr::Search));
    rt.frame(0.);
    rt.state.app.on_event_for_test_with_request(
        Owner::Discovery,
        old,
        EventKind::Servers {
            host: "old".into(),
            servers: vec![ServerEntry {
                id: "Old.Server".into(),
                description: String::new(),
            }],
        },
    );
    assert!(rt.state.app.dialogs.connect.da_pending);
    assert!(rt.state.app.dialogs.connect.da_servers.is_empty());
    rt.click_by_role("button", tr(Lang::Ru, Tr::StopSearch));
    assert!(!rt.state.app.dialogs.connect.da_pending);
    assert!(
        rt.state
            .app
            .pending_request_ids_for_test(Owner::Discovery)
            .is_empty()
    );
}

fn begin_scan(app: &mut App) {
    use crate::app::UaSearch;
    use crate::bff::model::ScanId;
    app.record_dispatches_for_test();
    let d = &mut app.dialogs.connect;
    d.ua_search = UaSearch::Subnet {
        scan_id: ScanId::new(1).unwrap(),
    };
    d.ua_scan_total = 254;
    d.ua_scan_checked = 12;
}

fn show_scan_hit(app: &mut App, url: &str, name: &str) {
    use crate::bff::model::{
        AdvertisedMode, AdvertisedPolicy, EventKind, UaEndpointInfo, UaSecurityMode,
        UaSecurityPolicy, UaServerInfo,
    };
    let scan_id = app.dialogs.connect.ua_search.scan_id().unwrap();
    app.on_event_for_test(EventKind::UaScanFound {
        scan_id,
        servers: vec![UaServerInfo {
            application_name: name.into(),
            application_uri: format!("urn:fixture:{name}"),
            endpoints: vec![UaEndpointInfo {
                url: url.parse().unwrap(),
                security_policy: AdvertisedPolicy::Known(UaSecurityPolicy::None),
                security_mode: AdvertisedMode::Known(UaSecurityMode::None),
            }],
        }],
    });
    app.dialogs.connect.ua_scan_found = app.dialogs.connect.ua_search_results().len();
}

#[test]
fn ua_results_start_empty_and_a_partial_hit_can_connect_before_scan_finishes() {
    use crate::bff::model::{CommandKind, UaSecurityMode, UaSecurityPolicy};
    let mut app = App::new_test();
    app.settings.set_lang(Lang::Ru);
    let stale = "opc.tcp://previous.invalid:4840";
    app.settings.recent_endpoints.push(EndpointSpec::ua(stale));
    app.open_connect_dialog();
    let mut rt = desktop(app, MIN_WINDOW);
    assert!(rt.find("recent-endpoint-trigger").is_none());
    assert!(
        rt.find_by_role("combobox", tr(Lang::Ru, Tr::FoundServers))
            .unwrap()
            .disabled
    );
    assert!(
        rt.find_by_role("button", tr(Lang::Ru, Tr::Connect))
            .unwrap()
            .disabled
    );
    assert!(rt.state.app.dialogs.connect.ua_url.is_empty());
    assert!(!format!("{:?}", rt.accessibility_json()).contains(stale));

    begin_scan(&mut rt.state.app);
    rt.invalidate();
    rt.frame(0.);
    assert!(rt.find("ua-found-loading").is_some());
    assert!(rt.find("ua-found-trigger").is_none());
    let loading_y = rt.find("ua-url").unwrap().1;
    let url = "opc.tcp://127.0.0.1:4840/Plant";
    show_scan_hit(&mut rt.state.app, url, "Controller");
    rt.invalidate();
    rt.frame(0.);
    assert!(rt.find("ua-found-loading").is_none());
    assert!((rt.find("ua-url").unwrap().1 - loading_y).abs() <= 1.);
    assert!(rt.state.app.dialogs.connect.ua_url.is_empty());
    rt.click("ua-found-trigger");
    show_scan_hit(
        &mut rt.state.app,
        "opc.tcp://127.0.0.1:4850/Other",
        "Second",
    );
    rt.invalidate();
    rt.frame(0.);
    assert!(
        rt.find_by_role("option", "opc.tcp://127.0.0.1:4850/Other")
            .is_ok()
    );
    rt.click_by_role("option", url);
    let d = &rt.state.app.dialogs.connect;
    assert_eq!(d.ua_url, url);
    assert_eq!(d.ua_security_policy, UaSecurityPolicy::None);
    assert_eq!(d.ua_security_mode, UaSecurityMode::None);
    assert!(d.ua_search.busy());
    rt.click_by_role("button", tr(Lang::Ru, Tr::Connect));
    let commands = rt.state.app.dispatched_for_test();
    let mut iter = commands.iter().map(|cmd| &cmd.kind);
    assert!(iter.any(|cmd| matches!(cmd, CommandKind::CancelUaScan { .. })));
    assert!(
        iter.any(|cmd| matches!(cmd, CommandKind::Connect { endpoint }
        if endpoint.address == url && endpoint.ua_security_mode == UaSecurityMode::None
        && endpoint.ua_security_policy == UaSecurityPolicy::None))
    );
}

#[test]
fn long_ua_rows_wrap_without_losing_the_distinguishing_suffix() {
    let url = format!(
        "opc.tcp://controller.invalid:4840/{}/A",
        "ProcessLine".repeat(12)
    );
    let other = format!("{url}B");
    let mut app = App::new_test();
    app.open_connect_dialog();
    begin_scan(&mut app);
    show_scan_hit(&mut app, &url, &"Длинное имя контроллера ".repeat(6));
    show_scan_hit(&mut app, &other, "Other");
    let mut rt = desktop(app, MIN_WINDOW);
    rt.click("ua-found-trigger");
    let first = rt.find_by_role("option", &url).unwrap();
    let second = rt.find_by_role("option", &other).unwrap();
    assert!(
        first.rect[3] > 60.0 && first.rect[2] > 500.0,
        "{:?}",
        first.rect
    );
    assert!(second.rect[1] >= first.rect[1] + first.rect[3] - 1.0);
    rt.click_by_role("option", &other);
    assert_eq!(rt.state.app.dialogs.connect.ua_url, other);
    rt.click("ua-found-trigger");
    rt.key(KeyEvent::from(Key::Escape));
    rt.frame(0.);
    assert!(rt.state.app.dialogs.connect.open);
    assert!(rt.find("ua-found-content").is_none());
}

#[test]
fn initial_ua_tab_does_not_dispatch_da_until_the_user_opens_da() {
    let mut app = App::new_test();
    app.settings.set_lang(Lang::Ru);
    app.record_dispatches_for_test();
    let mut rt = desktop(app, WINDOW);
    rt.click("action-Connect");
    rt.frame(0.);
    assert!(!rt.state.app.dialogs.connect.da_pending);
    rt.click_by_role("button", tr(Lang::Ru, Tr::DaTab));
    rt.frame(0.);
    assert!(rt.state.app.dialogs.connect.da_pending);
    rt.click_by_role("button", tr(Lang::Ru, Tr::UaTab));
    assert_eq!(
        rt.state.app.dialogs.connect.pane,
        crate::app::ConnectPane::Ua
    );
}

#[path = "watch_tests.rs"]
mod watch_tests;

/// Export the actual Rune views against an isolated, in-memory test session.
/// The .invalid endpoint is only a display label. No network request is made.
#[test]
#[ignore = "set OPCLOOK_SCREENSHOTS to an output directory for the Rune gallery"]
fn render_desktop_gallery() {
    use crate::app::ConnectPane;
    use crate::bff::model::{BrowseNode, NodeKind};
    use crate::columns::ColumnId;
    use rune::render::cpu_boot::{self, Scene, Target};

    let output = std::path::PathBuf::from(
        std::env::var_os("OPCLOOK_SCREENSHOTS").expect("output directory"),
    );
    std::fs::create_dir_all(&output).unwrap();
    let (width, height) = if std::env::var_os("OPCLOOK_SMALL_WINDOW").is_some() {
        (1280u32, 720u32)
    } else {
        (1440, 900)
    };
    let render = |app: App, file: &str| {
        let mut rt = desktop(app, (width as f32, height as f32));
        if file == "OPCLook-Invalid-Port.png" {
            rt.click_by_role("button", tr(rt.state.app.lang(), Tr::Search));
        } else if matches!(
            file,
            "OPCLook-Invalid-LDS.png" | "OPCLook-Searching-LDS.png"
        ) {
            if rt.find("ua-lds").is_none() {
                rt.click("ua-lds-toggle");
            }
            if file == "OPCLook-Invalid-LDS.png" {
                rt.click_by_role("button", tr(rt.state.app.lang(), Tr::SearchLdsMdns));
            }
        } else if file == "OPCLook-Connect.png" {
            rt.click("protocol-options");
        } else if file.starts_with("OPCLook-Diagnostics-") {
            watch_tests::diagnostic_scene(&mut rt, file.ends_with("Properties.png"));
        } else if file == "OPCLook-Discovery.png" {
            rt.click("ua-found-trigger");
        } else if file == "OPCLook-Watch-Columns.png" {
            let (x, y) = rt.find("FullName").unwrap();
            rt.secondary_down(x, y);
            rt.secondary_up(x, y);
            rt.frame(0.);
            rt.click("watch-pin-name");
        } else if file == "OPCLook-Inspector.png" {
            let key = rt.state.app.row_key(0).unwrap();
            rt.click(&key.to_string());
            inspector::show_value(&mut rt.state, key);
            rt.invalidate();
        } else if file == "OPCLook-MCP.png" {
            rt.click("tab-Journal");
        } else if file.starts_with("OPCLook-Filters-") {
            watch_gallery::filter_controls(&mut rt);
        }
        for _ in 0..30 {
            rt.frame(1. / 60.);
        }
        let mut pixels = vec![0; (width * height * 4) as usize];
        let scene = Scene::new(
            &rt.instances,
            &rt.text.atlas,
            &rt.images,
            (width, height),
            [0., 0., 0., 1.],
        )
        .srgb_blend(true)
        .spatial_nodes(rt.spatial_nodes());
        cpu_boot::paint(&scene, &mut Target::new(&mut pixels, width, height), 1).unwrap();
        for p in pixels.chunks_exact_mut(4) {
            p.swap(0, 2);
        }
        std::fs::write(
            output.join(file),
            rune::encode_png_rgba8(width, height, &pixels).unwrap(),
        )
        .unwrap();
    };

    render(
        watch_tests::station(Lang::En, Theme::Light),
        "OPCLook-Diagnostics-Session.png",
    );
    render(
        watch_tests::station(Lang::Zh, Theme::Dark),
        "OPCLook-Diagnostics-Properties.png",
    );

    let url = "opc.tcp://demo.invalid:4840";
    let demo = |theme: Theme| {
        let mut app = App::new_test();
        app.settings.set_lang(Lang::Ru);
        app.settings.view.options.theme = theme;
        for id in ColumnId::ALL {
            app.settings
                .view
                .columns
                .set_visible(id, !matches!(id, ColumnId::WriteType | ColumnId::Server));
        }
        let sid = SessionId::FIRST;
        app.seed_session(sid, EndpointSpec::ua(url));
        let root = app.seed_tree_item(
            sid,
            None,
            0,
            BrowseNode {
                node_id: "i=85".into(),
                name: "Objects".into(),
                kind: NodeKind::Branch,
                has_children: true,
            },
        );
        app.sessions[0].toggle_tree(root);
        let samples = [
            (
                "Насос Н-101",
                vec![
                    ("PT101", "Давление на входе", "МПа", Value::F64(0.42)),
                    ("PT102", "Давление на выходе", "МПа", Value::F64(3.84)),
                    ("FT101", "Расход", "м³/ч", Value::F64(86.7)),
                    ("ST101", "Частота вращения", "об/мин", Value::I64(1480)),
                    ("TT101", "Температура подшипника", "°C", Value::F64(46.2)),
                    ("RUN101", "Работа", "", Value::Bool(true)),
                ],
            ),
            (
                "Электропривод",
                vec![
                    ("FR101", "Частота ПЧ", "Гц", Value::F64(49.8)),
                    ("IT101", "Ток двигателя", "А", Value::F64(27.3)),
                    ("ET101", "Напряжение", "В", Value::F64(381.5)),
                    ("WT101", "Активная мощность", "кВт", Value::F64(15.7)),
                    ("TT102", "Температура обмотки", "°C", Value::F64(61.5)),
                ],
            ),
            (
                "Резервуар Е-101",
                vec![
                    ("LT101", "Уровень", "%", Value::F64(72.8)),
                    ("TT103", "Температура воды", "°C", Value::F64(19.6)),
                    ("LSL101", "Нижний предел", "", Value::Bool(false)),
                ],
            ),
        ];
        let now = chrono::Utc::now();
        for (index, (name, tags)) in samples.into_iter().enumerate() {
            let branch = app.seed_tree_item(
                sid,
                Some(root),
                1,
                BrowseNode {
                    node_id: format!("ns=2;i={index}"),
                    name: name.into(),
                    kind: NodeKind::Branch,
                    has_children: true,
                },
            );
            app.sessions[0].toggle_tree(branch);
            for (tag, description, unit, value) in tags {
                let item = format!("ns=2;s={tag}");
                let title = if unit.is_empty() {
                    description.to_owned()
                } else {
                    format!("{description}, {unit}")
                };
                app.seed_tree_item(
                    sid,
                    Some(branch),
                    2,
                    BrowseNode {
                        node_id: item.clone(),
                        name: format!("{tag} · {description}"),
                        kind: NodeKind::Item,
                        has_children: false,
                    },
                );
                let ty = match value {
                    Value::F64(_) => "Double",
                    Value::I64(_) => "Int64",
                    _ => "Boolean",
                };
                app.seed_row(sid, &item, tag, value);
                let row = app.rows_mut_for_test().last_mut().unwrap();
                row.data_type = Some(ty.to_owned());
                row.description = title;
                row.timestamp = Some(now);
            }
        }
        app.status = "Демонстрационная сессия OPC UA".to_owned();
        app.journal.info(app.status.clone());
        app.select_only(1);
        app
    };
    {
        let mut app = demo(Theme::Dark);
        app.settings.view.options.show_log = true;
        app.journal.info_l(
            Tr::ControlRequest,
            &[&1, &"MCP", &"ses_demo", &"inspect 1 --issues --limit 3"],
        );
        app.journal.info_l(Tr::ControlDone, &[&1]);
        app.journal.info_l(
            Tr::ControlRequest,
            &[&2, &"CLI", &"-", &"watch 1 ns=2;s=PT101 --limit 1"],
        );
        app.journal.info_l(Tr::ControlDone, &[&2]);
        render(app, "OPCLook-MCP.png");
    }
    render(demo(Theme::Light), "OPCLook-Watch-Columns.png");
    {
        use crate::bff::model::{Quality, ValueOrigin, ValueTimes, VarType};
        let mut app = App::new_test();
        app.settings.view.options.theme = Theme::Dark;
        let sid = SessionId::FIRST;
        app.seed_session(sid, EndpointSpec::da("", "Demo.Simulation"));
        let now = chrono::Utc::now();
        for (i, (tag, value)) in [
            ("PT101", 1.24),
            ("PT102", 2.67),
            ("TT101", 41.8),
            ("FT101", 8.5),
        ]
        .into_iter()
        .enumerate()
        {
            app.seed_row(sid, &format!("Plant.Pump.{tag}"), tag, Value::F64(value));
            let row = app.rows_mut_for_test().last_mut().unwrap();
            row.da_access_rights = Some(1);
            row.canonical_vt = Some(VarType::R8);
            row.data_type = Some("VT_R8".into());
            row.timestamp = Some(now);
            row.times = ValueTimes::da(Some(now), now, ValueOrigin::Subscription);
            row.quality = crate::app::RowQuality::Server(Quality::from_da(if i == 0 {
                0x0044
            } else {
                0x00C0
            }));
        }
        app.status = "Демонстрационные данные OPC DA".into();
        render(app, "OPCLook-Inspector.png");
    }
    for (name, theme) in [
        ("OPCLook-About.png", Theme::Light),
        ("OPCLook-Update.png", Theme::Dark),
    ] {
        use crate::updates::{Package, Status, fixture};
        let mut app = demo(theme);
        app.dialogs.about.open = true;
        let mut release = fixture(Package::Setup);
        // Keep the gallery's offer newer than the running build on every release.
        let mut next = semver::Version::parse(crate::updates::VERSION).unwrap();
        next.patch = next.patch.checked_add(1).unwrap();
        release.version = next.to_string();
        release.size = 15_744_530;
        app.dialogs.about.updates.status = if theme == Theme::Light {
            Status::Available(release)
        } else {
            app.settings.check_updates_on_start = true;
            Status::Downloading {
                release,
                done: 9_750_000,
            }
        };
        render(app, name);
    }
    {
        use crate::updates::{Package, ready_for_test};
        let mut app = demo(Theme::Light);
        app.dialogs.about.open = true;
        let mut next = semver::Version::parse(crate::updates::VERSION).unwrap();
        next.patch = next.patch.checked_add(1).unwrap();
        let path = format!(r"C:\OPCLook\updates\OPCLook-{next}-Setup-x64.exe");
        let mut ready = ready_for_test(Package::Setup, tempfile::tempfile().unwrap(), path.into());
        if let crate::updates::Status::Ready(file) = &mut ready {
            file.release.version = next.to_string();
        }
        app.dialogs.about.updates.status = ready;
        render(app, "OPCLook-Restart.png");
    }
    render(demo(Theme::Dark), "OPCLook-Monitor.png");
    for (name, confirm) in [("OPCLook-Write.png", false), ("OPCLook-Confirm.png", true)] {
        let mut app = demo(Theme::Light);
        app.record_dispatches_for_test();
        app.settings.view.options.confirm_write = true;
        let target = app.seed_writable_row(
            SessionId::FIRST,
            "ns=2;s=Pump1/SpeedSP",
            "SpeedSP",
            Value::I64(1480),
        );
        app.rows_mut_for_test().last_mut().unwrap().data_type = Some("Int32".into());
        app.select_only(app.rows().len() - 1);
        app.open_write_dialog(vec![target]);
        if confirm {
            app.dialogs.write.text = "1400".into();
            app.apply_write();
            assert!(app.dialogs.confirm.is_some());
        }
        assert!(app.dispatched_for_test().is_empty());
        render(app, name);
    }
    for (name, confirm) in [
        ("OPCLook-Mixed.png", false),
        ("OPCLook-Mixed-Confirm.png", true),
    ] {
        let mut app = demo(Theme::Light);
        app.record_dispatches_for_test();
        app.settings.view.options.confirm_write = true;
        let sid = SessionId::FIRST;
        let a = app.seed_writable_row(sid, "ns=2;s=A/SpeedSP", "SpeedSP", Value::I64(10));
        let b = app.seed_writable_row(sid, "ns=2;s=B/SpeedSP", "SpeedSP", Value::I64(90));
        app.select_only(app.rows().len() - 2);
        app.select_toggle(app.rows().len() - 1);
        app.open_write_dialog(vec![a, b]);
        if confirm {
            app.dialogs.write.text = "25".into();
            app.apply_write();
            assert!(app.dialogs.confirm.is_some());
        }
        assert!(app.dispatched_for_test().is_empty());
        render(app, name);
    }
    let mut paused = watch_tests::minimal_watch(Lang::Ru, Theme::Light);
    watch_tests::set_active(&mut paused, 1, false);
    watch_tests::set_active(&mut paused, 2, false);
    watch_tests::set_active(&mut paused, 2, true);
    render(paused, "OPCLook-DA-Freshness.png");
    for name in [
        "OPCLook-Invalid-Port.png",
        "OPCLook-Invalid-LDS.png",
        "OPCLook-Subnet.png",
    ] {
        let mut app = App::new_test();
        app.settings.set_lang(Lang::Ru);
        app.settings.view.options.theme = Theme::Light;
        app.open_connect_dialog();
        show_ua_results(&mut app, url);
        let d = &mut app.dialogs.connect;
        d.ua_url = url.to_owned();
        if name.contains("Port") {
            d.ua_search_host = "localhost".into();
            d.ua_search_port = "65536".into();
        } else if name.contains("LDS") {
            d.ua_lds_host = "localhost:0".into();
        } else {
            d.ua_search = crate::app::UaSearch::ConfirmSubnet { count: 8190 };
        }
        render(app, name);
    }
    let mut failed = demo(Theme::Dark);
    failed.record_dispatches_for_test();
    // Fail an actual rename in this isolated test directory, just as
    // in the keyboard retry test. A startup lock instead requires a restart.
    let isolated = crate::settings::test_isolation::ScopedDir::temp("save-error");
    let path = crate::settings::settings_path();
    std::fs::create_dir_all(&path).unwrap();
    failed.open_options_dialog();
    failed.apply_options();
    drop(isolated);
    render(failed, "OPCLook-Save-Error.png");
    let mut connect = demo(Theme::Light);
    connect.open_connect_dialog();
    connect.dialogs.connect.pane = ConnectPane::Ua;
    show_ua_results(&mut connect, url);
    connect.dialogs.connect.ua_url = url.to_string();
    connect.dialogs.connect.ua_security_policy =
        crate::bff::model::UaSecurityPolicy::Basic256Sha256;
    connect.dialogs.connect.ua_security_mode = crate::bff::model::UaSecurityMode::SignAndEncrypt;
    render(connect, "OPCLook-Connect.png");
    for (pane, name) in [
        (ConnectPane::Ua, "OPCLook-UA-User.png"),
        (ConnectPane::Da, "OPCLook-DA-Windows.png"),
    ] {
        render(connect_tests::paired_form(pane, Lang::Ru, true), name);
    }
    for (pane, file, theme) in [
        (ConnectPane::Ua, "OPCLook-Searching-LDS.png", Theme::Light),
        (ConnectPane::Da, "OPCLook-Searching-DA.png", Theme::Light),
        (
            ConnectPane::Da,
            "OPCLook-Searching-DA-Dark.png",
            Theme::Dark,
        ),
    ] {
        let mut app = App::new_test();
        app.settings.set_lang(Lang::Ru);
        app.settings.view.options.theme = theme;
        app.record_dispatches_for_test();
        app.open_connect_dialog();
        app.select_connect_pane(pane);
        if pane == ConnectPane::Ua {
            app.dialogs.connect.ua_lds_host = "localhost".into();
            app.search_ua_network();
        }
        render(app, file);
    }
    for (file, theme) in [
        ("OPCLook-Searching.png", Theme::Dark),
        ("OPCLook-Discovery.png", Theme::Light),
    ] {
        let mut app = App::new_test();
        app.settings.set_lang(Lang::Ru);
        app.settings.view.options.theme = theme;
        app.open_connect_dialog();
        begin_scan(&mut app);
        if theme == Theme::Light {
            show_scan_hit(
                &mut app,
                "opc.tcp://192.0.2.14:4840/UA/Line-01/WaterTreatment/Controllers/PumpStation/ControlRoom/OPC-UA",
                "Насосная станция · Контроллер основного технологического оборудования первой линии водоподготовки",
            );
            show_scan_hit(
                &mut app,
                "opc.tcp://192.0.2.21:4840/UA/Line-02",
                "Насосная станция · Линия 2",
            );
        }
        render(app, file);
    }
    let mut settings = demo(Theme::Dark);
    settings.open_options_dialog();
    render(settings, "OPCLook-Settings.png");
    render(demo(Theme::Light), "OPCLook-Light.png");
    watch_gallery::scenes(render);
}

#[test]
fn about_defaults_to_offline_and_persists_opt_in_without_starting_a_download() {
    use crate::updates::{PROJECT, RELEASES, Status};
    let mut app = App::new_test();
    app.settings.set_lang(Lang::Ru);
    let mut rt = desktop(app, MIN_WINDOW);
    rt.click("action-About");
    rt.frame(0.);
    assert!(rt.state.app.dialogs.about.open);
    assert!(!rt.state.app.settings.check_updates_on_start);
    assert!(matches!(
        rt.state.app.dialogs.about.updates.status,
        Status::Idle
    ));
    rt.click("update-auto");
    rt.frame(0.);
    assert!(rt.state.app.settings.check_updates_on_start);
    assert!(
        crate::settings::Settings::load()
            .settings
            .check_updates_on_start
    );
    assert!(matches!(
        rt.state.app.dialogs.about.updates.status,
        Status::Idle
    ));
    rt.click("about-project");
    rt.frame(0.);
    rt.click("about-releases");
    rt.frame(0.);
    assert_eq!(rt.take_url_requests(), vec![PROJECT, RELEASES]);
    rt.click("about-details");
    rt.state.sync();
    rt.frame(0.);
    assert!(rt.state.app.dialogs.about.diagnostics);
    assert!(rt.state.app.dialogs.about.certificate_subject.is_some());
    rt.key(KeyEvent::from(Key::Escape));
    rt.frame(0.);
    assert!(!rt.state.app.dialogs.about.open);
}

#[test]
fn about_keeps_progress_on_reopen_and_never_offers_a_second_download() {
    use crate::updates::{Failure, Package, Status, fixture};
    for lang in [Lang::Ru, Lang::En, Lang::Zh] {
        let mut app = App::new_test();
        app.settings.set_lang(lang);
        let release = fixture(Package::Setup);
        app.dialogs.about.updates.status = Status::Available(release.clone());
        let mut rt = desktop(app, MIN_WINDOW);
        rt.click("update-notice");
        rt.frame(0.);
        assert!(
            !rt.find_by_role("button", tr(lang, Tr::UpdateDownload))
                .unwrap()
                .disabled
        );
        rt.state.app.dialogs.about.updates.status = Status::Downloading { release, done: 2 };
        rt.invalidate();
        rt.frame(0.);
        rt.click("about-close");
        rt.frame(0.);
        rt.click("action-About");
        rt.frame(0.);
        assert!(
            rt.find_by_role("button", tr(lang, Tr::UpdateDownload))
                .unwrap()
                .disabled
        );
        rt.state.app.dialogs.about.updates.status = Status::Failed(Failure::Integrity);
        rt.invalidate();
        rt.frame(0.);
        assert!(
            !rt.find_by_role("button", tr(lang, Tr::UpdateRetry))
                .unwrap()
                .disabled
        );
        assert!(
            rt.find_all_by_role("button", tr(lang, Tr::UpdateInstall))
                .is_empty()
        );
    }
}

#[test]
fn about_dismisses_one_version_and_retains_manual_access() {
    use crate::updates::{Package, Status, fixture};
    let mut app = App::new_test();
    app.settings.set_lang(Lang::En);
    let mut release = fixture(Package::Portable);
    app.dialogs.about.updates.status = Status::Available(release.clone());
    let mut rt = desktop(app, MIN_WINDOW);
    rt.click("update-dismiss");
    rt.frame(0.);
    assert_eq!(
        crate::settings::Settings::load()
            .settings
            .dismissed_update
            .as_deref(),
        Some("0.2.0")
    );
    assert!(panels::about::notice(&rt.state, &Kit::neutral(false)).is_none());
    rt.click("action-About");
    rt.frame(0.);
    assert!(
        rt.find_by_role("button", tr(Lang::En, Tr::UpdateDownload))
            .is_ok()
    );
    rt.click("about-close");
    rt.frame(0.);
    release.version = "0.3.0".to_owned();
    rt.state.app.dialogs.about.updates.status = Status::Available(release);
    assert!(panels::about::notice(&rt.state, &Kit::neutral(false)).is_some());
}

#[test]
fn about_reveals_a_portable_package_without_installing_or_dropping_the_session() {
    use crate::updates::{Package, ready_for_test};
    let mut app = App::new_test();
    app.seed_session(SessionId::FIRST, EndpointSpec::ua("opc.tcp://demo.invalid"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("OPCLook-0.2.0-Portable-x64.zip");
    let file = std::fs::File::create(&path).unwrap();
    app.dialogs.about.open = true;
    app.dialogs.about.updates.status = ready_for_test(Package::Portable, file, path.clone());
    let mut rt = desktop(app, MIN_WINDOW);
    assert!(
        rt.find_all_by_role("button", tr(rt.state.app.lang(), Tr::UpdateInstall))
            .is_empty()
    );
    assert!(rt.take_path_requests().is_empty());
    rt.click("update-action");
    rt.frame(0.);
    let paths = rt.take_path_requests();
    assert_eq!(paths.len(), 1);
    assert_eq!(paths[0].path, path);
    assert_eq!(paths[0].action, rune::PathAction::Reveal);
    assert_eq!(rt.state.active().unwrap().state, SessionState::Connected);
}

#[test]
fn update_and_restart_is_disabled_for_hidden_sessions_in_every_language() {
    use crate::updates::{Package, ready_for_test};
    for lang in [Lang::Ru, Lang::En, Lang::Zh] {
        let mut app = App::new_test();
        app.settings.set_lang(lang);
        app.seed_session(SessionId::FIRST, EndpointSpec::ua("opc.tcp://demo.invalid"));
        app.close_tab(SessionId::FIRST);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing-setup.exe");
        app.dialogs.about.open = true;
        app.dialogs.about.updates.status =
            ready_for_test(Package::Setup, tempfile::tempfile().unwrap(), path);
        let mut rt = desktop(app, WINDOW);
        let label = tr(lang, Tr::UpdateInstall);
        assert!(rt.find_by_role("button", label).unwrap().disabled);
        assert!(rt.state.app.dialogs.about.error.is_none());
        rt.state.app.sessions[0].state = SessionState::Disconnected;
        rt.invalidate();
        rt.frame(0.);
        assert!(!rt.find_by_role("button", label).unwrap().disabled);
        rt.click("update-install");
        rt.frame(0.);
        assert_eq!(
            rt.state.app.dialogs.about.error.as_deref(),
            Some(tr(lang, Tr::UpdateLaunchError))
        );
        assert!(rt.state.app.dialogs.about.open);
    }
}
