//! Reconnect and hot topology changes on private, ephemeral UA servers.
use super::App;
use opclook_contract::model::SessionId;
use opclook_contract::model::{AcquisitionConfig, EndpointSpec, QualityKind, UpdateMode, Value};
use opclook_engine::UaRecoveryPhase as Phase;
use opcua::server::address_space::{AccessLevel, VariableBuilder};
use opcua::server::diagnostics::NamespaceMetadata;
use opcua::server::node_manager::memory::{SimpleNodeManager, simple_node_manager};
use opcua::server::{ServerBuilder, ServerHandle};
use opcua::types::{DataTypeId, DataValue, NodeId, ObjectId, ReferenceTypeId, Variant};
use std::net::TcpListener;
use std::sync::atomic::Ordering;
use std::thread::sleep;
use std::time::{Duration, Instant};
use tempfile::TempDir;

const PLANT: &str = "urn:edge:plant";
const OTHER: &str = "urn:edge:unrelated";
struct Lab {
    rt: tokio::runtime::Runtime,
    handle: ServerHandle,
    server: Option<opcua::server::Server>,
    listener: Option<TcpListener>,
    ns: u16,
    port: u16,
    url: String,
    _dir: TempDir,
}
impl Lab {
    fn new(port: u16, kind: &str) -> Self {
        // Keep the OS-assigned endpoint while building the sample server.
        // A replacement with a fixed port must wait for the old Lab to drop.
        let listener = (port == 0).then(|| TcpListener::bind("127.0.0.1:0").unwrap());
        let port = listener
            .as_ref()
            .map_or(port, |socket| socket.local_addr().unwrap().port());
        let url = format!("opc.tcp://127.0.0.1:{port}/");
        let dir = tempfile::tempdir().unwrap();
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let _g = rt.enter();
        let mut b = ServerBuilder::new_sample()
            .host("127.0.0.1")
            .port(port)
            .pki_dir(dir.path())
            .trust_client_certs(true)
            .discovery_urls(vec![url.clone()]);
        if kind == "remap" {
            b = b.with_node_manager(simple_node_manager(
                NamespaceMetadata {
                    namespace_uri: OTHER.into(),
                    ..Default::default()
                },
                "other",
            ));
        }
        let (server, handle) = b
            .with_node_manager(simple_node_manager(
                NamespaceMetadata {
                    namespace_uri: PLANT.into(),
                    ..Default::default()
                },
                "plant",
            ))
            .build()
            .unwrap();
        drop(_g);
        let ns = handle.get_namespace_index(PLANT).unwrap();
        let s = Self {
            rt,
            handle,
            server: Some(server),
            listener,
            ns,
            port,
            url,
            _dir: dir,
        };
        s.insert("plant", ns, kind);
        if kind == "remap" {
            s.insert(
                "other",
                s.handle.get_namespace_index(OTHER).unwrap(),
                "ghost",
            );
        }
        s
    }
    fn insert(&self, which: &str, ns: u16, kind: &str) {
        let nm = self
            .handle
            .node_managers()
            .get_by_name::<SimpleNodeManager>(which)
            .unwrap();
        let sp = nm.address_space();
        let mut sp = sp.write();
        let plant = NodeId::new(ns, "Plant");
        let folder = if kind == "ghost" {
            "Unrelated"
        } else {
            "Plant"
        };
        assert!(sp.add_folder(&plant, folder, folder, &ObjectId::ObjectsFolder.into()));
        let mut vars = vec![];
        for name in ["A", "B", "C"] {
            if kind == "type" && name == "B" {
                continue;
            }
            let rw = if kind == "readonly" {
                AccessLevel::CURRENT_READ
            } else {
                AccessLevel::CURRENT_READ | AccessLevel::CURRENT_WRITE
            };
            let mut v = VariableBuilder::new(&NodeId::new(ns, name), name, name);
            let value = match kind {
                "initial" => 1,
                "ghost" => 999,
                _ => 42,
            };
            if kind == "type" && name == "A" {
                v = v
                    .data_type(DataTypeId::Double)
                    .value(Variant::Double(3.75))
                    .access_level(AccessLevel::CURRENT_READ)
                    .user_access_level(AccessLevel::CURRENT_READ);
            } else {
                v = v
                    .data_type(DataTypeId::Int64)
                    .value(Variant::Int64(value))
                    .access_level(rw)
                    .user_access_level(rw);
            }
            vars.push(v.build());
        }
        assert!(sp.add_variables(vars, &plant).iter().all(|ok| *ok));
    }
    fn run(mut self) -> Self {
        let server = self.server.take().unwrap();
        let running = if let Some(listener) = self.listener.take() {
            listener.set_nonblocking(true).unwrap();
            let _guard = self.rt.enter();
            let listener = tokio::net::TcpListener::from_std(listener).unwrap();
            self.rt.spawn(server.run_with(listener))
        } else {
            self.rt.spawn(server.run())
        };
        // A TCP probe can succeed against a different test's listener.
        // The SDK publishes this instance's bound port after initialization.
        let d = Instant::now() + Duration::from_secs(30);
        while self.handle.info().port.load(Ordering::Relaxed) != self.port {
            assert!(
                !running.is_finished(),
                "UA server exited before binding {}",
                self.url
            );
            assert!(
                Instant::now() < d,
                "UA server did not start at {}",
                self.url
            );
            sleep(Duration::from_millis(10));
        }
        self
    }
    fn change(&self, name: &str, val: i64) {
        let nm = self
            .handle
            .node_managers()
            .get_by_name::<SimpleNodeManager>("plant")
            .unwrap();
        nm.set_value(
            self.handle.subscriptions(),
            &NodeId::new(self.ns, name),
            None,
            DataValue::new_now(Variant::Int64(val)),
        )
        .unwrap();
    }
    fn reorganize(&self) {
        let nm = self
            .handle
            .node_managers()
            .get_by_name::<SimpleNodeManager>("plant")
            .unwrap();
        let sp = nm.address_space();
        let mut sp = sp.write();
        let plant = NodeId::new(self.ns, "Plant");
        let area = NodeId::new(self.ns, "Area");
        let a = NodeId::new(self.ns, "A");
        assert!(sp.add_folder(&area, "Area", "Area", &plant));
        assert!(sp.delete_reference(&plant, &a, ReferenceTypeId::Organizes));
        sp.insert_reference(&area, &a, ReferenceTypeId::Organizes);
    }
}
impl Drop for Lab {
    fn drop(&mut self) {
        self.handle.cancel();
        sleep(Duration::from_millis(75));
    }
}
fn pump(a: &mut App, millis: u64) {
    let end = Instant::now() + Duration::from_millis(millis);
    while Instant::now() < end {
        a.poll();
        sleep(Duration::from_millis(10));
    }
}
fn wait(a: &mut App, stage: &str, f: impl Fn(&App) -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while Instant::now() < end {
        a.poll();
        if f(a) {
            return;
        }
        sleep(Duration::from_millis(5));
    }
    for s in &a.sessions {
        eprintln!(
            "session {} {:?} {:?} {}",
            s.id, s.state, s.reconnect, s.info
        );
    }
    for r in a.rows() {
        eprintln!("{} {} {}", r.session, r.value_text(), r.quality.text());
    }
    panic!("timeout {stage}");
}
fn good(a: &App, sid: SessionId, target: i64) -> bool {
    a.rows().iter().any(|r| {
        r.session == sid
            && r.value == Value::I64(target)
            && r.quality.kind() == QualityKind::Good
            && !r.pending
    })
}
fn add(a: &mut App, l: &Lab, mode: UpdateMode) -> SessionId {
    let mut ep = EndpointSpec::ua(&l.url);
    let mut cfg = AcquisitionConfig::ua_default();
    cfg.update_mode = mode;
    cfg.interval_ms = 1000;
    ep.acquisition = Some(cfg);
    assert!(a.connect_from_dialog(ep), "{}", a.status);
    let id = a.active_session.unwrap();
    wait(a, "root", |a| a.session(id).is_some_and(|s| s.root_loaded));
    assert!(a.add_items(id, vec![(format!("ns={};s=A", l.ns), "A".into())]));
    id
}
fn round(a: &mut App, labs: &[Lab], ids: &[SessionId], base: i64) {
    let t = Instant::now();
    for (i, l) in labs.iter().enumerate() {
        l.change("A", base + i as i64);
    }
    wait(a, "healthy", |a| {
        ids.iter()
            .enumerate()
            .all(|(i, id)| good(a, *id, base + i as i64))
    });
    eprintln!(
        "NPLUS all healthy rows = {base}..{} after {} ms",
        base + ids.len() as i64 - 1,
        t.elapsed().as_millis()
    );
}
#[test]
#[ignore = "live loopback research, no field servers"]
fn lifecycle_4_plus_1() {
    let labs: Vec<_> = (0..4)
        .map(|i| {
            let server = Lab::new(0, "readonly").run();
            server.change("A", 100 + i);
            server
        })
        .collect();
    let fifth = Lab::new(0, "readonly").run();
    fifth.change("A", 500);
    let restart = Lab::new(fifth.port, "readonly");
    restart.change("A", 555);
    let mut a = App::new_test();
    a.settings.view.options.auto_reconnect = true;
    let ids: Vec<_> = labs
        .iter()
        .enumerate()
        .map(|(i, l)| {
            add(
                &mut a,
                l,
                if i % 2 == 0 {
                    UpdateMode::Subscription
                } else {
                    UpdateMode::Poll
                },
            )
        })
        .collect();
    wait(&mut a, "first 4", |a| {
        ids.iter()
            .enumerate()
            .all(|(i, id)| good(a, *id, 100 + i as i64))
    });
    let epochs: Vec<_> = ids
        .iter()
        .map(|id| a.engine.connection_id(*id).unwrap())
        .collect();
    a.close_tab(ids[0]);
    let extra = add(&mut a, &fifth, UpdateMode::Subscription);
    wait(&mut a, "plus one", |a| good(a, extra, 500));
    assert_eq!(a.rows().len(), 5);
    eprintln!("NPLUS 5 servers live, 2 Poll, 3 Subscription, 1 hidden");
    round(&mut a, &labs, &ids, 200);
    let old_id = a.engine.connection_id(extra).unwrap();
    drop(fifth);
    wait(&mut a, "loss", |a| {
        a.engine.session(extra).unwrap().ua_recovery_phase == Phase::Lost
    });
    assert!(!good(&a, extra, 500));
    round(&mut a, &labs, &ids, 300);
    wait(&mut a, "stopped", |a| {
        a.engine.session(extra).unwrap().ua_recovery_phase == Phase::Stopped
    });

    let _fifth = restart.run();
    let restart_at = Instant::now();
    wait(&mut a, "engine backoff", |a| {
        let v = a.engine.session(extra).unwrap();
        v.state == opclook_engine::SessionState::Disconnected
            && matches!(
                v.reconnect,
                opclook_engine::ReconnectState::Waiting { attempt: 1, .. }
            )
    });
    assert!(!good(&a, extra, 500));
    eprintln!("HANDOFF stopped -> disconnected, retry=1, stale value no longer Good");
    round(&mut a, &labs, &ids, 400);
    wait(&mut a, "automatic reconnect", |a| good(a, extra, 555));
    assert_ne!(a.engine.connection_id(extra).unwrap(), old_id);
    eprintln!(
        "HANDOFF automatic recovery after {} ms with a new connection ID",
        restart_at.elapsed().as_millis()
    );
    pump(&mut a, 1000);
    let x = a.engine.session(extra).unwrap();
    eprintln!(
        "HANDOFF after recovery: state={:?}, sdk={:?}, retry={:?}, old_good={}, new_good={}",
        x.state,
        x.ua_recovery_phase,
        x.reconnect,
        good(&a, extra, 500),
        good(&a, extra, 555)
    );
    assert!(good(&a, extra, 555));
    a.remove_session(extra);
    pump(&mut a, 500);
    assert!(a.engine.session(extra).is_none());
    assert_eq!(a.rows().len(), 4);
    round(&mut a, &labs, &ids, 600);
    for (id, epoch) in ids.iter().zip(&epochs) {
        assert_eq!(a.engine.connection_id(*id), Some(*epoch));
    }
    eprintln!("NPLUS 4 original connection IDs stable, fifth removed");
    let shutdown = a.shutdown();
    eprintln!("NPLUS shutdown messages: {shutdown:?}");
    assert!(shutdown.is_empty());
}
fn browse(a: &mut App, name: &str) -> u64 {
    let sid = a.active_session.unwrap();
    let t = a.sessions[0]
        .tree()
        .iter()
        .find(|t| t.node.name == name)
        .unwrap();
    let id = t.id;
    if !t.expanded {
        a.sessions[0].toggle_tree(id);
    }
    assert!(a.browse_item(sid, id).is_some());
    wait(a, "browse", |a| {
        a.tree_item(sid, id).is_some_and(|t| t.loaded && !t.loading)
    });
    id
}
fn start(url: &str, mode: UpdateMode, names: &[&str]) -> App {
    let mut a = App::new_test();
    a.settings.view.options.auto_reconnect = true;
    let mut e = EndpointSpec::ua(url);
    let mut profile = AcquisitionConfig::ua_default();
    profile.update_mode = mode;
    e.acquisition = Some(profile);
    assert!(a.connect_from_dialog(e), "{}", a.status);
    wait(&mut a, "connect", |a| a.sessions[0].root_loaded);
    browse(&mut a, "Objects");
    browse(&mut a, "Plant");
    let sid = a.active_session.unwrap();
    let items = names
        .iter()
        .map(|name| {
            let t = a.sessions[0]
                .tree()
                .iter()
                .find(|t| &t.node.name == name)
                .unwrap();
            (t.node.node_id.clone(), t.node.name.clone())
        })
        .collect();
    assert!(a.add_items(sid, items));
    wait(&mut a, "initial", |a| {
        a.rows().len() == names.len()
            && a.rows()
                .iter()
                .all(|r| r.value == Value::I64(1) && r.quality.kind() == QualityKind::Good)
    });

    a
}
fn server_a(server: &Lab, manager: &str, uri: &str) -> Variant {
    use opcua::server::address_space::NodeType;
    use opcua::types::{DataEncoding, NumericRange, TimestampsToReturn};
    let nm = server
        .handle
        .node_managers()
        .get_by_name::<SimpleNodeManager>(manager)
        .unwrap();
    let sp = nm.address_space();
    let space = sp.read();
    let id = NodeId::new(server.handle.get_namespace_index(uri).unwrap(), "A");
    let NodeType::Variable(node) = space.find(&id).unwrap() else {
        panic!("expected a variable")
    };
    node.value(
        TimestampsToReturn::Both,
        &NumericRange::None,
        &DataEncoding::Binary,
        0.0,
    )
    .value
    .unwrap()
}

// Local synthetic tags only, on a fresh auto-allocated loopback listener.
#[test]
fn namespace_index_reuse_blocks_foreign_values_and_writes() {
    let old = Lab::new(0, "initial").run();
    let new = Lab::new(old.port, "remap");
    assert_ne!(old.ns, new.ns);
    assert_eq!(old.ns, new.handle.get_namespace_index(OTHER).unwrap());
    assert_eq!(old.url, format!("opc.tcp://127.0.0.1:{}/", old.port));
    let mut a = start(&old.url, UpdateMode::Subscription, &["A"]);
    let sid = a.active_session.unwrap();
    a.disconnect_session(sid);
    pump(&mut a, 600);
    drop(old);
    let new = new.run();
    a.reconnect_session(sid);
    wait(&mut a, "full reconnect", |a| {
        a.sessions[0].root_loaded && !a.rows()[0].pending
    });
    pump(&mut a, 2000);

    let control = server_a(&new, "plant", PLANT);
    let unrelated = server_a(&new, "other", OTHER);
    assert_eq!(control, Variant::Int64(42));
    assert_eq!(unrelated, Variant::Int64(999));
    eprintln!("LAB server before: original={control:?} unrelated={unrelated:?}");
    let key = a.rows()[0].key;
    a.settings.view.options.confirm_write = true;
    a.open_write_dialog(vec![key]);
    if a.dialogs.write.open {
        a.dialogs.write.text = "123".into();
        a.apply_write();
        if a.dialogs.confirm.is_some() {
            a.confirm_yes();
        }
        pump(&mut a, 2000);
    }

    eprintln!(
        "LAB server after: original={:?} unrelated={:?}",
        server_a(&new, "plant", PLANT),
        server_a(&new, "other", OTHER)
    );
    assert!(!a.rows()[0].writable);
    assert_eq!(a.rows()[0].quality.kind(), QualityKind::Bad);
    assert_ne!(a.rows()[0].value, Value::I64(999));
    assert_eq!(server_a(&new, "plant", PLANT), control);
    let other_after = server_a(&new, "other", OTHER);
    let _ = a.shutdown();
    assert_eq!(
        other_after, unrelated,
        "An unrelated tag was overwritten after a namespace index changed"
    );
}

#[test]
fn changed_type_and_missing_item_do_not_block_unchanged_sibling() {
    let old = Lab::new(0, "initial").run();
    let replacement = Lab::new(old.port, "type");
    let mut a = start(&old.url, UpdateMode::Poll, &["A", "B", "C"]);
    let sid = a.active_session.unwrap();
    a.disconnect_session(sid);
    pump(&mut a, 500);
    drop(old);
    let _server = replacement.run();
    a.reconnect_session(sid);
    wait(&mut a, "unchanged sibling", |a| {
        good(a, sid, 42) && a.rows().iter().all(|row| !row.pending)
    });
    let row = |name| a.rows().iter().find(|r| r.display_name == name).unwrap();
    assert!(!row("A").writable);
    assert!(!row("B").writable);
    assert_ne!(row("B").quality.kind(), QualityKind::Good);
    assert_eq!(row("C").value, Value::I64(42));
    assert!(row("C").writable);
    let _ = a.shutdown();
}

#[test]
fn moving_a_live_folder_refreshes_navigation_without_reconnecting() {
    let lab = Lab::new(0, "initial").run();
    let mut a = start(&lab.url, UpdateMode::Subscription, &["A"]);
    let sid = a.active_session.unwrap();
    let connection = a.engine.connection_id(sid);
    let key = a.rows()[0].key;
    lab.reorganize();
    lab.change("A", 52);
    // Expire only the browse policy without a wall-clock sleep.
    for offset in 31..40 {
        a.pump_ua_schema(Instant::now() + Duration::from_secs(offset));
        pump(&mut a, 120);
        if a.sessions[0].tree().iter().any(|t| t.node.name == "Area") {
            break;
        }
    }
    wait(&mut a, "new folder", |a| {
        a.sessions[0].tree().iter().any(|t| t.node.name == "Area")
    });
    assert!(!a.sessions[0].tree().iter().any(|t| t.node.name == "A"));
    browse(&mut a, "Area");
    assert!(a.sessions[0].tree().iter().any(|t| t.node.name == "A"));
    wait(&mut a, "same signal", |a| good(a, sid, 52));
    assert_eq!(a.engine.connection_id(sid), connection);
    assert_eq!(a.rows()[0].key, key);
    let _ = a.shutdown();
}

#[test]
fn add_children_live_ua_reads_unopened_folder_and_variable_components() {
    let lab = Lab::new(0, "initial").run();
    lab.reorganize();
    // Plant contains Area/A and B/C. B is itself a readable variable.
    {
        let nm = lab
            .handle
            .node_managers()
            .get_by_name::<SimpleNodeManager>("plant")
            .unwrap();
        let sp = nm.address_space();
        let mut sp = sp.write();
        let plant = NodeId::new(lab.ns, "Plant");
        let b = NodeId::new(lab.ns, "B");
        let c = NodeId::new(lab.ns, "C");
        assert!(sp.delete_reference(&plant, &c, ReferenceTypeId::Organizes));
        sp.insert_reference(&b, &c, ReferenceTypeId::HasComponent);
    }
    let mut app = App::new_test();
    assert!(
        app.connect_from_dialog(EndpointSpec::ua(&lab.url)),
        "{}",
        app.status
    );
    wait(&mut app, "connect", |app| app.sessions[0].root_loaded);
    let session = app.active_session.unwrap();
    let objects = browse(&mut app, "Objects");
    let plant = app.sessions[0]
        .tree()
        .iter()
        .find(|t| t.node.name == "Plant")
        .unwrap();
    assert!(!plant.loaded && !plant.expanded);
    let id = plant.id;
    app.set_tree_focus(session, id);
    app.add_selected_tree();
    // The operator keeps navigating while the job runs.
    app.set_tree_focus(session, objects);
    wait(&mut app, "all recursive items", |app| {
        app.add_children.is_empty()
            && app.rows().len() == 3
            && app.rows().iter().all(|r| {
                !r.pending && r.value == Value::I64(1) && r.quality.kind() == QualityKind::Good
            })
    });
    let mut names: Vec<_> = app.rows().iter().map(|r| r.display_name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["A", "B", "C"]);
    assert_eq!(app.tree_focus, Some((session, objects)));
    assert!(app.tree_focused);
    assert!(!app.tree_item(session, id).unwrap().expanded);
    let _ = app.shutdown();
}

#[test]
fn lab_reserves_the_automation_endpoint_until_the_sdk_takes_over() {
    let lab = Lab::new(0, "initial");
    let endpoint = ("127.0.0.1", lab.port);
    assert!(
        TcpListener::bind(endpoint).is_err(),
        "port released during setup"
    );
    let lab = lab.run();
    assert_eq!(lab.handle.info().port.load(Ordering::Relaxed), endpoint.1);
    assert!(
        TcpListener::bind(endpoint).is_err(),
        "port released after startup"
    );
}

#[test]
fn automation_connect_folder_and_inspect_share_live_gui_watch() {
    use super::automation::invoke_for_test;
    use opclook_control::Operation;

    let lab = Lab::new(0, "initial").run();
    lab.reorganize(); // A now lives below Plant/Area, B and C directly below Plant.
    let mut app = App::new_test();
    let connect = || Operation::Connect {
        url: lab.url.clone(),
        adapter: None,
        ip: None,
        folder: Some(NodeId::new(lab.ns, "Plant").to_string()),
    };
    let added = invoke_for_test(&mut app, connect()).unwrap();
    let sid = app.active_session.unwrap();
    let epoch = app.engine.connection_id(sid).unwrap();
    assert_eq!(added["session"], sid.get());
    assert_eq!(added["added"], 3);
    assert_eq!(added["total"], 3);
    assert_eq!(added["browse_errors"], 0);
    // The operation has a short first-sample budget. Wait on the real GUI
    // model rather than assuming a particular server publishing interval.
    wait(&mut app, "automation initial values", |app| {
        app.rows().len() == 3
            && app.rows().iter().all(|row| {
                row.session == sid
                    && !row.pending
                    && row.value == Value::I64(1)
                    && row.quality.kind() == QualityKind::Good
            })
    });
    lab.change("A", 73);
    wait(&mut app, "automation live value", |app| good(app, sid, 73));
    let node = NodeId::new(lab.ns, "A").to_string();
    let snapshot = invoke_for_test(
        &mut app,
        Operation::Inspect {
            session: sid.get(),
            filter: Some(node.clone()),
            issues: false,
            limit: 1,
        },
    )
    .unwrap();
    assert_eq!(snapshot["source"], "watch");
    assert_eq!(snapshot["total"], 1);
    assert_eq!(snapshot["good"], 1);
    assert_eq!(snapshot["rows"][0][1], node);
    assert_eq!(snapshot["rows"][0][4], "73");
    let repeated = invoke_for_test(&mut app, connect()).unwrap();
    assert_eq!(repeated["added"], 0);
    assert_eq!(repeated["good"], 3);
    assert_eq!(app.rows().len(), 3);
    assert_eq!(app.sessions.len(), 1);
    assert_eq!(app.engine.connection_id(sid), Some(epoch));
    let _ = app.shutdown();
}
