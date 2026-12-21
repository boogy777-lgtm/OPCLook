//! Desktop navigation and command palette behavior independent of window events.
use opclook::app::{App, ConnectPane, DaHit, UaIdentity, actions::UiAction};
use opclook::bff::model::{
    BrowseNode, CommandKind, EndpointSpec, EventKind, NodeKind, Protocol, ServerEntry, SessionId,
    Value,
};
use opclook::i18n::{Lang, Tr, tr};
use opclook_contract::actions::ActionId;

fn session() -> App {
    let mut app = App::new_test();
    app.record_dispatches_for_test();
    app.seed_session(
        SessionId::FIRST,
        EndpointSpec::ua("opc.tcp://127.0.0.1:4840"),
    );
    app
}

#[test]
fn connect_action_rechecks_modal_ownership_before_changing_drafts() {
    let mut app = App::new_test();
    app.record_dispatches_for_test();
    let action = UiAction::OpenConnectDialog;
    app.dialogs.connect.da_host = "unsaved".into();
    assert_eq!(app.ui_action_unavailable(action), None);
    app.dialogs.about.open = true;
    assert_eq!(app.execute_ui_action(action), Err(Tr::ActionModalOpen));
    assert!(!app.dialogs.connect.open);
    assert_eq!(app.dialogs.connect.da_host, "unsaved");
    assert!(app.dispatched_for_test().is_empty());
}

#[test]
fn reopening_restores_the_protocol_and_timeout_without_reusing_identity_or_trust() {
    let mut app = App::new_test();
    app.record_dispatches_for_test();
    app.settings.ua.ua_session_timeout_ms = 24_000;
    let dialog = &mut app.dialogs.connect;
    dialog.da_servers.push(DaHit {
        server: ServerEntry {
            id: "Cached.Server".into(),
            description: "Cached".into(),
        },
        host: "localhost".into(),
    });
    dialog.pane = ConnectPane::Network {
        previous: Protocol::OpcUa,
    };
    dialog.ua_identity = UaIdentity::UserName;
    dialog.ua_user = "test".into();
    dialog.ua_password = "transient".into();
    dialog.ua_trust_server_cert = true;
    dialog.ua_url = "opc.tcp://localhost:4840".into();
    dialog.ua_search_host = "localhost".into();
    dialog.ua_search_port = "4840".into();
    app.open_connect_dialog();
    let dialog = &app.dialogs.connect;
    assert_eq!(dialog.pane, ConnectPane::Ua);
    assert_eq!(
        dialog.ua_session_timeout,
        app.settings.ua.ua_session_timeout_ms
    );
    assert_eq!(dialog.ua_identity, UaIdentity::Anonymous);
    assert!(dialog.ua_user.is_empty() && dialog.ua_password.is_empty());
    assert!(!dialog.ua_trust_server_cert);
    assert!(dialog.ua_url.is_empty());
    assert!(dialog.ua_search_host.is_empty() && dialog.ua_search_port.is_empty());
    assert_eq!(dialog.da_servers.len(), 1);
    assert!(app.dispatched_for_test().is_empty());
}

#[test]
fn palette_browses_an_unloaded_branch_by_node_id_and_projects_its_reply() {
    let mut app = session();
    let session = SessionId::FIRST;
    let branch = "ns=2;s=Parent";
    let leaf = "ns=2;s=Child";
    app.open_command_palette();
    app.dialogs.palette.browse_node = branch.into();
    assert_eq!(app.palette_unavailable(ActionId::Browse), None);
    assert!(app.dispatched_for_test().is_empty());
    app.execute_palette_action(ActionId::Browse).unwrap();
    let sent = app.dispatched_for_test();
    assert_eq!(sent.len(), 1);
    assert!(matches!(&sent[0].kind, CommandKind::Browse {node_id,..} if node_id == branch));
    app.on_event_for_test_with_request(
        session,
        sent[0].request_id.unwrap(),
        EventKind::Browse {
            node_id: branch.into(),
            children: vec![BrowseNode {
                node_id: leaf.into(),
                name: "Child".into(),
                kind: NodeKind::Item,
                has_children: false,
            }],
        },
    );
    let items = app.sessions[0].tree();
    let parent = items
        .iter()
        .find(|item| item.node.node_id == branch)
        .unwrap();
    assert!(parent.loaded);
    assert!(
        items
            .iter()
            .any(|item| item.node.node_id == leaf && item.parent == Some(parent.id))
    );
}

#[test]
fn palette_write_opens_the_editor_only_for_one_writable_selection() {
    let mut app = session();
    let key = app.seed_writable_row(SessionId::FIRST, "ns=2;s=A", "A", Value::I64(12));
    app.seed_writable_row(SessionId::FIRST, "ns=2;s=B", "B", Value::I64(18));
    app.select_all_rows();
    app.open_command_palette();
    assert_eq!(
        app.execute_palette_action(ActionId::Write),
        Err(Tr::PaletteSelectOne)
    );
    assert!(app.dialogs.palette.open);
    assert!(!app.dialogs.write.open);
    app.select_only(0);
    app.execute_palette_action(ActionId::Write).unwrap();
    assert!(!app.dialogs.palette.open);
    assert!(app.dialogs.write.open);
    assert_eq!(app.dialogs.write.keys, vec![key]);
    assert!(app.dispatched_for_test().is_empty());
}

#[test]
fn palette_unavailable_reason_is_localized_and_cannot_dispatch() {
    let mut app = App::new_test();
    app.record_dispatches_for_test();
    app.open_command_palette();
    for action in [ActionId::Browse, ActionId::Write] {
        let reason = app.palette_unavailable(action).unwrap();
        for language in [Lang::Ru, Lang::En, Lang::Zh] {
            assert!(!tr(language, reason).is_empty());
        }
        assert_eq!(app.execute_palette_action(action), Err(reason));
    }
    assert!(app.dispatched_for_test().is_empty());
}

#[test]
fn tree_and_table_focus_follow_the_active_session() {
    let mut app = session();
    let session = SessionId::FIRST;
    assert!(!app.focus_tree());
    assert!(!app.focus_table());
    let id = app.seed_tree_item(
        session,
        None,
        0,
        BrowseNode {
            node_id: "ns=2;s=A".into(),
            name: "A".into(),
            kind: NodeKind::Item,
            has_children: false,
        },
    );
    app.seed_row(session, "ns=2;s=A", "A", Value::I64(21));
    assert!(app.focus_tree());
    assert_eq!(app.selected_tree, Some((session, id)));
    assert!(app.focus_table());
    assert!(!app.tree_focused);
    assert_eq!(app.table_focus, Some(0));
    app.close_tab(session);
    assert!(!app.focus_tree());
    app.activate_container(session);
    assert!(app.focus_tree());
    assert_eq!(app.tree_focus, Some((session, id)));
}
