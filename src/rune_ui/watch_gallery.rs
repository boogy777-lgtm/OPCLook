//! Exercise the real filtered journal, Watch and validation report in the
//! existing 1440 × 900 desktop gallery, using test-gateway replies only.
use super::*;
use crate::app::{CsvImportState, RowQuality, WatchFilter};
use crate::bff::model::{BackendMsg, BrowseNode, EventKind, NodeKind, Quality};
use crate::journal::{ControlEvent, ControlRequest};
use opclook_control::Source;
use std::rc::Rc;

const SERVER: &str = "Demo.Pump";
const SID: SessionId = SessionId::FIRST;

pub(super) fn scenes(render: impl Fn(App, &str)) {
    for (lang, theme, suffix) in [
        (Lang::Ru, Theme::Light, "RU"),
        (Lang::En, Theme::Light, "EN"),
        (Lang::Zh, Theme::Dark, "ZH"),
    ] {
        let mut app = station(lang, theme);
        app.settings.view.options.show_log = true;
        app.settings.view.options.show_script = false;
        app.set_watch_filter(WatchFilter::Issues);
        for (id, source, client) in [
            (17, Source::Cli, None),
            (18, Source::Mcp, Some("ses_pump")),
            (19, Source::Mcp, Some("ses_line")),
        ] {
            let request = Rc::new(ControlRequest {
                id,
                source,
                client: client.map(str::to_owned),
            });
            app.journal.control(
                request.clone(),
                ControlEvent::Started("inspect 1 --issues --limit 3".into()),
            );
            app.journal.control(request, ControlEvent::Done);
        }
        render(app, &format!("OPCLook-Filters-{suffix}.png"));

        let mut app = station(lang, theme);
        panels::csv::start_csv_import(
            &mut app,
            concat!(
                "server;item_id;name\n",
                "Demo.Pump;Motor.Speed;ST102\n",
                "Demo.Pump;Motor.Start;RUN102\n",
                "Demo.Pump;Motor.Temp;TT102\n",
                "Demo.Line;Motor.Current;IT102\n",
                "Demo.Pump;Motor.Pressure;PT102\n",
            )
            .into(),
        );
        app.start_csv_validation();
        let request = app.pending_request_ids_for_test(SID)[0];
        app.on_event_for_test_with_request(
            SID,
            request,
            EventKind::DaValidated {
                results: vec![
                    (2, Ok((3, 1))),
                    (3, Ok((11, 3))),
                    (4, Err(BackendMsg::raw("OPC_E_UNKNOWNITEMID · 0xC0040007"))),
                    (6, Ok((5, 1))),
                ],
            },
        );
        app.advance_csv_validation();
        let job = app.csv_import.as_ref().unwrap();
        assert_eq!(job.state, CsvImportState::Reviewed);
        assert_eq!(job.validation.valid, 3);
        render(app, &format!("OPCLook-CSV-{suffix}.png"));
    }
}

fn station(lang: Lang, theme: Theme) -> App {
    let mut app = App::new_test();
    app.settings.set_lang(lang);
    app.settings.view.options.theme = theme;
    app.seed_session(SID, EndpointSpec::da("", SERVER));
    app.record_dispatches_for_test();
    app.status = tr(lang, Tr::Connected).to_owned();
    for (tag, value, code) in [
        ("PT101", 1.24, 0x0044),
        ("PT102", 2.67, 0x0010),
        ("TT101", 41.8, 0x00C0),
        ("FT101", 8.5, 0x004C),
        ("IT101", 23.8, 0x0018),
        ("ST101", 1470.0, 0xAB23),
    ] {
        let item = format!("Pump.{tag}");
        app.seed_tree_item(
            SID,
            None,
            0,
            BrowseNode {
                node_id: item.clone(),
                name: tag.into(),
                kind: NodeKind::Item,
                has_children: false,
            },
        );
        app.seed_row(SID, &item, tag, Value::F64(value));
        let row = app.rows_mut_for_test().last_mut().unwrap();
        row.da_access_rights = Some(1);
        row.canonical_vt = Some(crate::bff::model::VarType::R8);
        row.paused = tag == "FT101";
        row.data_type = Some("VT_R8".into());
        row.quality = RowQuality::Server(Quality::from_da(code));
        row.timestamp = Some(chrono::Utc::now());
    }
    app
}

pub(super) fn filter_controls(rt: &mut Runtime<State>) {
    rt.settle_all();
    rt.frame(0.);
    rt.click("journal-Mcp");
    rt.click("journal-client");
    rt.key(KeyEvent::from(Key::Text("ses_pump".into())));
    rt.frame(0.);
    assert_eq!(rt.state.app.journal.visible_len(), 2);
    assert_eq!(rt.state.app.visible_row_count(), 5);
    if rt.state.app.lang() == Lang::En {
        rt.click("watch-quality-trigger");
    } else {
        let key = rt.state.app.row_key(0).unwrap();
        let (x, y) = rt.find(&key.to_string()).unwrap();
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
    }
    assert!(rt.state.app.dispatched_for_test().is_empty());
}
