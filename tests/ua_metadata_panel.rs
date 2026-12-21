//! Requested and SDK-revised facts remain read-only in the acquisition dialog.
use opclook::app::App;
use opclook::bff::model::{
    AcquisitionConfig, EndpointSpec, EventKind, ItemKey, SessionId, UaMonitoredParameters,
    UaRevisedSubscription, UaSubscriptionParameters,
};

fn fixture() -> App {
    let mut app = App::new_test();
    app.settings.set_lang(opclook::i18n::Lang::En);
    app.record_dispatches_for_test();
    let session = SessionId::FIRST;
    let mut endpoint = EndpointSpec::ua("opc.tcp://127.0.0.1:4840");
    endpoint.acquisition = Some(AcquisitionConfig::ua_default());
    app.seed_session(session, endpoint);
    app.on_event_for_test_at(
        session,
        EventKind::UaSubscriptionParameters {
            subscriptions: vec![UaSubscriptionParameters {
                subscription_id: 17,
                requested_publishing_ms: 1000,
                requested_lifetime: 30,
                requested_keepalive: 10,
                revised: Some(UaRevisedSubscription::from_sdk(1250, 10, 10)),
                items: vec![UaMonitoredParameters {
                    key: ItemKey::FIRST,
                    requested_sampling_ms: -1.0,
                    requested_queue_size: 2,
                    revised_sampling_ms: 125.5,
                    revised_queue_size: 3,
                }],
            }],
        },
    );
    app.open_acquisition_editor(session);
    app
}

#[test]
fn opening_the_editor_preserves_requested_and_revised_values_without_dispatch() {
    let app = fixture();
    let facts = &app.sessions[0].ua().unwrap().negotiated;
    assert_eq!(facts.len(), 1);
    let params = &facts[0];
    assert_eq!(params.requested_publishing_ms, 1000);
    assert_eq!(params.requested_lifetime, 30);
    assert_eq!(params.requested_keepalive, 10);
    let revised = params.revised.as_ref().unwrap();
    assert_eq!(revised.publishing_ms, 1250);
    assert_eq!(revised.lifetime, 10);
    assert_eq!(revised.keepalive, 10);
    assert!(!revised.valid);
    let item = &params.items[0];
    assert_eq!(item.key, ItemKey::FIRST);
    assert_eq!(item.requested_sampling_ms, -1.0);
    assert_eq!(item.revised_sampling_ms, 125.5);
    assert_eq!(item.requested_queue_size, 2);
    assert_eq!(item.revised_queue_size, 3);
    assert!(app.dispatched_for_test().is_empty());
}

#[test]
fn missing_revised_counts_replace_the_previous_facts() {
    let mut app = fixture();
    app.on_event_for_test_at(
        SessionId::FIRST,
        EventKind::UaSubscriptionParameters {
            subscriptions: vec![UaSubscriptionParameters {
                subscription_id: 17,
                requested_publishing_ms: 1000,
                requested_lifetime: 30,
                requested_keepalive: 10,
                revised: None,
                items: Vec::new(),
            }],
        },
    );
    let facts = &app.sessions[0].ua().unwrap().negotiated;
    assert_eq!(facts.len(), 1);
    assert!(facts[0].revised.is_none());
    assert!(facts[0].items.is_empty());
    assert!(app.dispatched_for_test().is_empty());
}

#[test]
fn unstamped_metadata_cannot_enable_writes_for_unknown_or_read_only_rows() {
    let mut app = App::new_test();
    app.settings.set_lang(opclook::i18n::Lang::En);
    app.seed_session(
        SessionId::FIRST,
        EndpointSpec::ua("opc.tcp://127.0.0.1:4840"),
    );
    let key = app.seed_writable_row(
        SessionId::FIRST,
        "ns=2;s=tag",
        "tag",
        opclook::bff::model::Value::I64(1),
    );
    app.record_dispatches_for_test();
    for known in [false, true] {
        let row = &mut app.rows_mut_for_test()[0];
        row.ua_access_known = known;
        row.writable = false;
        // A session-only event lacks the UA revision that grants write access.
        // Valid revision transitions are covered by the application unit tests.
        app.on_event_for_test_at(
            SessionId::FIRST,
            EventKind::UaItemMetadata {
                facts: vec![opclook::bff::model::UaItemMetadata {
                    key,
                    data_type: Some("Int64".into()),
                    type_id: None,
                    user_access_level: Some(3),
                    diagnostic: None,
                }],
            },
        );
        assert_eq!(app.rows()[0].ua_access_known, known);
        assert!(!app.rows()[0].writable);
        app.open_write_dialog(vec![key]);
        app.apply_write();
        assert!(app.dialogs.write.error.is_some());
        assert!(app.dialogs.confirm.is_none());
        assert!(app.dispatched_for_test().is_empty());
    }
}
