use super::*;
use crate::bff::model::{BrowseNode, CommandKind, EventKind, NodeKind};

const SID: SessionId = SessionId::FIRST;

fn node(name: &str, kind: NodeKind, has_children: bool) -> BrowseNode {
    BrowseNode {
        node_id: format!("ns=2;s={name}"),
        name: name.into(),
        kind,
        has_children,
    }
}

fn browser() -> Runtime<State> {
    let mut app = App::new_test();
    app.seed_session(SID, EndpointSpec::ua("opc.tcp://fixture.invalid"));
    let folder = app.seed_tree_item(SID, None, 0, node("Plant", NodeKind::Branch, true));
    app.seed_tree_item(SID, Some(folder), 1, node("Run", NodeKind::Item, false));
    app.seed_tree_item(SID, None, 0, node("Speed", NodeKind::Item, true));
    app.seed_tree_item(SID, None, 0, node("Pressure", NodeKind::Item, false));
    // The UA backend reports a potential branch before the first Browse.
    app.sessions[0].tree_mut_for_test()[2].loaded = false;
    app.record_dispatches_for_test();
    desktop(app, WINDOW)
}

fn press(rt: &mut Runtime<State>, key: Key) {
    rt.key(KeyEvent::from(key));
    rt.frame(0.);
}

fn selected(rt: &Runtime<State>) -> &str {
    let (session, id) = rt.state.app.selected_tree.unwrap();
    &rt.state.app.tree_item(session, id).unwrap().node.name
}

fn reply(rt: &mut Runtime<State>, parent: &str, children: Vec<BrowseNode>) {
    let request = rt.state.app.add_children[&SID]
        .in_flight
        .as_ref()
        .unwrap_or_else(|| {
            panic!(
                "no Browse for {parent}: {:?}",
                rt.state.app.dispatched_for_test()
            )
        });
    let node_id = format!("ns=2;s={parent}");
    assert_eq!(request.1, node_id);
    rt.state.app.on_event_for_test_with_request(
        SID,
        request.0,
        EventKind::Browse { node_id, children },
    );
    rt.state.app.tick_for_test();
    // A real frame can take long enough to make polling due. This fixture has
    // no worker, so acknowledge the read to let the next Browse run.
    if rt.state.app.sessions[0].read_in_flight {
        let read = rt
            .state
            .app
            .dispatched_for_test()
            .into_iter()
            .rev()
            .find_map(|command| match command.kind {
                CommandKind::Read { .. } => command.request_id,
                _ => None,
            })
            .expect("read before the next Browse");
        rt.state.app.on_event_for_test_with_request(
            SID,
            read,
            EventKind::Values { values: vec![] },
        );
    }
    rt.state.sync();
    rt.invalidate();
    rt.frame(0.);
}

#[test]
fn tree_enter_queues_a_closed_folder_and_keeps_navigation_during_replies() {
    let mut rt = browser();
    let name = rt.state.active().unwrap().display_name.clone();
    rt.focus_by_role("tree", &name);
    press(&mut rt, Key::Down);
    assert_eq!(selected(&rt), "Plant");
    press(&mut rt, Key::Enter);
    assert!(rt.state.app.add_children.contains_key(&SID));
    assert!(!rt.state.active().unwrap().tree()[0].expanded);
    press(&mut rt, Key::Down);
    assert_eq!(selected(&rt), "Speed");
    press(&mut rt, Key::Enter);
    assert_eq!(rt.state.app.rows()[0].item_id, "ns=2;s=Speed");
    reply(&mut rt, "Plant", vec![node("Area", NodeKind::Branch, true)]);
    reply(&mut rt, "Area", vec![node("Level", NodeKind::Item, false)]);
    assert!(rt.state.app.add_children.is_empty());
    assert_eq!(rt.presented_focus_key(), Some("address-space"));
    assert_eq!(selected(&rt), "Speed");
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Enter);
    assert_eq!(selected(&rt), "Pressure");
    assert_eq!(rt.state.app.rows().len(), 3);
    assert!(rt.state.app.tree_focused);
    assert!(!rt.state.modal());

    // Only the explicit click in Watch changes the meaning of Enter.
    let first = rt.state.app.rows()[0].key;
    let second = rt.state.app.rows()[1].key;
    rt.click(&first.to_string());
    press(&mut rt, Key::Down);
    assert!(!rt.state.app.tree_focused);
    press(&mut rt, Key::Enter);
    assert_eq!(rt.state.app.dialogs.write.keys, vec![second]);
}

#[test]
fn right_opens_the_folder_and_enter_adds_the_child_without_the_mouse() {
    let mut rt = browser();
    assert_eq!(rt.presented_focus_key(), Some("address-space"));
    for key in [Key::Down, Key::Right, Key::Right] {
        press(&mut rt, key);
    }
    assert_eq!(selected(&rt), "Run");
    assert!(rt.state.app.rows().is_empty());
    press(&mut rt, Key::Enter);
    assert_eq!(rt.state.app.rows()[0].item_id, "ns=2;s=Run");
    press(&mut rt, Key::Left);
    assert_eq!(selected(&rt), "Plant");
    assert_eq!(rt.presented_focus_key(), Some("address-space"));
}

#[test]
fn double_click_adds_leaf_lazy_variable_and_folder_once_without_disclosure() {
    for name in ["Pressure", "Speed", "Plant"] {
        let mut rt = browser();
        rt.click_by_role("treeitem", "Pressure");
        rt.frame(0.7);
        rt.click_by_role("treeitem", name);
        assert_eq!(selected(&rt), name);
        assert!(rt.state.app.dispatched_for_test().is_empty());
        rt.state.sync();
        rt.click_by_role("treeitem", name);
        let commands = rt.state.app.dispatched_for_test();
        assert_eq!(commands.len(), 1, "{name}");
        if name == "Plant" {
            assert!(
                matches!(&commands[0].kind, CommandKind::Browse { node_id, .. } if node_id == "ns=2;s=Plant")
            );
            assert!(rt.state.app.add_children.contains_key(&SID));
        } else {
            assert!(matches!(&commands[0].kind, CommandKind::AddItems { .. }));
            assert_eq!(rt.state.app.rows()[0].display_name, name);
        }
        assert!(!rt.state.active().unwrap().tree().iter().any(|t| t.expanded));
        assert_eq!(rt.presented_focus_key(), Some("address-space"));
    }
}

#[test]
fn chevron_is_a_separate_target_and_disconnected_tree_cannot_add() {
    let mut rt = browser();
    let row = rt.find_by_role("treeitem", "Plant").unwrap();
    rt.click(&format!("{}/chevron", row.path));
    assert!(rt.state.active().unwrap().tree()[0].expanded);
    assert!(rt.state.app.rows().is_empty());
    assert!(rt.state.app.add_children.is_empty());
    rt.state.app.sessions[0].state = SessionState::Disconnected;
    rt.invalidate();
    rt.frame(0.);
    rt.click_by_role("treeitem", "Speed");
    rt.click_by_role("treeitem", "Speed");
    press(&mut rt, Key::Enter);
    assert!(rt.state.app.rows().is_empty());
    assert!(rt.state.app.add_children.is_empty());
}

#[test]
fn tree_enter_snapshots_visible_range_and_keeps_cursor_on_repeat() {
    let mut rt = browser();
    press(&mut rt, Key::Down);
    for _ in 0..2 {
        rt.key(KeyEvent {
            key: Key::Down,
            mods: rune::Mods {
                shift: true,
                ..rune::Mods::NONE
            },
        });
        rt.frame(0.);
    }
    assert_eq!(selected(&rt), "Pressure");
    for _ in 0..2 {
        press(&mut rt, Key::Enter);
        assert!(rt.state.app.add_children.contains_key(&SID));
        assert_eq!(
            rt.state
                .app
                .rows()
                .iter()
                .map(|r| r.display_name.as_str())
                .collect::<Vec<_>>(),
            ["Speed", "Pressure"]
        );
        assert_eq!(rt.presented_focus_key(), Some("address-space"));
    }
    let commands = rt.state.app.dispatched_for_test();
    assert_eq!(
        commands
            .iter()
            .filter(|cmd| matches!(cmd.kind, CommandKind::AddItems { .. }))
            .count(),
        1
    );
    reply(
        &mut rt,
        "Plant",
        vec![
            node("Pressure", NodeKind::Item, false),
            node("Run", NodeKind::Item, false),
        ],
    );
    assert_eq!(rt.state.app.rows().len(), 3);
    assert_eq!(selected(&rt), "Pressure");
}

#[test]
fn u35_toolbar_tree_enter_and_context_share_the_visible_selection() {
    for action in ["action-Add", "action-AddChildren", "ctx-add", "enter"] {
        let mut rt = browser();
        let backward = action == "action-AddChildren";
        press(&mut rt, if backward { Key::End } else { Key::Down });
        for _ in 0..2 {
            rt.key(KeyEvent {
                key: if backward { Key::Up } else { Key::Down },
                mods: rune::Mods {
                    shift: true,
                    ..rune::Mods::NONE
                },
            });
            rt.frame(0.);
        }
        assert_eq!(selected(&rt), if backward { "Plant" } else { "Pressure" });
        match action {
            "enter" => press(&mut rt, Key::Enter),
            "ctx-add" => {
                press(&mut rt, Key::ContextMenu);
                rt.settle_all();
                rt.frame(0.);
                rt.click(action);
            }
            _ => rt.click(action),
        }
        assert!(rt.state.app.add_children.contains_key(&SID), "{action}");
        assert_eq!(rt.state.app.rows().len(), 2, "{action}");
        reply(
            &mut rt,
            "Plant",
            vec![
                node("Pressure", NodeKind::Item, false),
                node("Run", NodeKind::Item, false),
            ],
        );
        let names = rt
            .state
            .app
            .rows()
            .iter()
            .map(|r| r.display_name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names, ["Speed", "Pressure", "Run"], "{action}");
    }
}
