use super::*;
use crate::bff::model::{EndpointSpec, SessionId, Value};
use crate::i18n::Lang;
use rune::{Env, Key, KeyEvent, Runtime};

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
    let (width, height) = (1440u32, 900u32);
    let render = |app: App, file: &str| {
        let mut rt = desktop(app, (width as f32, height as f32));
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
    render(demo(Theme::Dark), "OPCLook-Monitor.png");
    let mut connect = demo(Theme::Light);
    connect.open_connect_dialog();
    connect.dialogs.connect.pane = ConnectPane::Ua;
    connect.dialogs.connect.ua_url = url.to_string();
    render(connect, "OPCLook-Connect.png");
    let mut settings = demo(Theme::Dark);
    settings.open_options_dialog();
    render(settings, "OPCLook-Settings.png");
    render(demo(Theme::Light), "OPCLook-Light.png");
}
