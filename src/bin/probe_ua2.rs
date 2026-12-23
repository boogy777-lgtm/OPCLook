mod probe_support;
use opclook::bff::model::{
    Command, CommandKind, EndpointSpec, Event, EventKind, ItemSpec, Protocol,
};
use probe_support::Probe;
use std::time::{Duration, Instant};

fn main() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let url = args
        .next()
        .filter(|v| !v.trim().is_empty())
        .ok_or("missing endpoint URL")?;
    let item_id = args
        .next()
        .filter(|v| !v.trim().is_empty())
        .ok_or("missing NodeId")?;
    let other_id = args
        .next()
        .filter(|v| !v.trim().is_empty())
        .ok_or("missing second NodeId")?;
    let session = opclook::bff::model::SessionId::FIRST;
    let probe = Probe::new();
    let mut request = opclook::bff::model::RequestId::FIRST;
    probe.send(Command {
        request_id: Some(request),
        owner: session.into(),
        protocol: Protocol::OpcUa,
        kind: CommandKind::Connect {
            endpoint: EndpointSpec::ua(url),
        },
    })?;
    request = request.successor().ok_or("request identifiers exhausted")?;

    if wait(&probe, Duration::from_secs(40), |e| {
        matches!(
            e.kind,
            EventKind::Connected { .. } | EventKind::Error { .. }
        )
    })
    .map(|e| matches!(e.kind, EventKind::Connected { .. }))
        != Some(true)
    {
        println!("connect failed");
        return Ok(());
    }

    probe.send(Command {
        request_id: Some(request),
        owner: session.into(),
        protocol: Protocol::OpcUa,
        kind: CommandKind::AddItems {
            items: vec![
                ItemSpec {
                    ua_revision: 0,
                    ua_expected: None,
                    key: opclook::bff::model::ItemKey::FIRST,
                    item_id: item_id.clone(),
                },
                ItemSpec {
                    ua_revision: 0,
                    ua_expected: None,
                    key: opclook::bff::model::ItemKey::new(2).ok_or("invalid item key")?,
                    item_id: other_id,
                },
            ],
        },
    })?;
    request = request.successor().ok_or("request identifiers exhausted")?;
    let _ = wait(&probe, Duration::from_secs(20), |e| {
        matches!(e.kind, EventKind::AddItems { .. } | EventKind::Error { .. })
    });

    probe.send(Command {
        request_id: Some(request),
        owner: session.into(),
        protocol: Protocol::OpcUa,
        kind: CommandKind::Read {
            keys: vec![
                opclook::bff::model::ItemKey::FIRST,
                opclook::bff::model::ItemKey::new(2).ok_or("invalid item key")?,
            ],
        },
    })?;
    request = request.successor().ok_or("request identifiers exhausted")?;
    let _ = wait(&probe, Duration::from_secs(20), |e| {
        matches!(e.kind, EventKind::Values { .. } | EventKind::Error { .. })
    });

    probe.send(Command {
        request_id: Some(request),
        owner: session.into(),
        protocol: Protocol::OpcUa,
        kind: CommandKind::Disconnect,
    })?;
    let _ = wait(&probe, Duration::from_secs(5), |_| false);
    Ok(())
}

fn wait(probe: &Probe, timeout: Duration, predicate: impl Fn(&Event) -> bool) -> Option<Event> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        while let Some(event) = probe.try_recv() {
            println!("EVENT: {:?}", event.kind);
            if predicate(&event) {
                return Some(event);
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    None
}
