//! U28.4 measures the App / Engine path with injected replies, in a fresh
//! process per size and scenario. No COM, server throughput or paint timing.
//! Linux VmHWM is process peak RSS including fixtures and test infrastructure.
//! StatsAlloc counts allocator requests during each stage, not peak memory.
//! Reply stages include the test helper's synchronization of fixture sessions.
//!
//! Run the current version with bash scripts/measure-watch-da.sh and the
//! original pre-U28 checkout with bash scripts/measure-watch-da.sh --baseline.
use opclook::app::App;
use opclook::bff::model::{BackendMsg, CommandKind, EndpointSpec, EventKind, SessionId};
use stats_alloc::{INSTRUMENTED_SYSTEM, Region, StatsAlloc};
use std::alloc::System;
use std::time::Instant;

#[path = "support/watch_da_reply.rs"]
mod reply;

#[global_allocator]
static GLOBAL: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

fn memory_kib(field: &str) -> Option<usize> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    status
        .lines()
        .find_map(|line| line.strip_prefix(field))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

struct Case {
    count: usize,
    partial: bool,
}

impl Case {
    fn measure(&self, phase: &str, action: impl FnOnce()) {
        let region = Region::new(GLOBAL);
        let start = Instant::now();
        action();
        let elapsed = start.elapsed();
        let changes = region.change();
        println!(
            "watch_da tags={} partial={} phase={} elapsed_us={} alloc={} realloc={} dealloc={} alloc_bytes={} dealloc_bytes={} realloc_delta_bytes={} rss_kib={} process_hwm_kib={}",
            self.count,
            self.partial,
            phase,
            elapsed.as_micros(),
            changes.allocations,
            changes.reallocations,
            changes.deallocations,
            changes.bytes_allocated,
            changes.bytes_deallocated,
            changes.bytes_reallocated,
            memory_kib("VmRSS:").map_or_else(|| "n/a".into(), |n| n.to_string()),
            memory_kib("VmHWM:").map_or_else(|| "n/a".into(), |n| n.to_string())
        );
    }
}

#[test]
#[ignore = "isolated model timing and process-wide allocator statistics"]
fn watch_da_mass_operations() {
    let count = std::env::var("OPCLOOK_BENCH_TAGS")
        .unwrap_or_else(|_| "1000".into())
        .parse::<usize>()
        .unwrap();
    assert!(matches!(count, 1 | 255 | 256 | 257 | 1_000 | 10_000));
    let partial = std::env::var("OPCLOOK_BENCH_PARTIAL").as_deref() == Ok("1");
    assert!(!partial || (count > 1 && reply::EXPECTS_ACK));
    let case = Case { count, partial };
    let mut app = App::new_test();
    app.record_dispatches_for_test();
    let session = SessionId::FIRST;
    app.seed_session(session, EndpointSpec::da("", "Bench.Simulated"));
    let items = || {
        (0..count)
            .map(|i| (format!("Plant.Pump.Tag{i:05}"), format!("T{i:05}")))
            .collect()
    };
    let batch = items();
    case.measure("add_send", || assert!(app.add_items(session, batch)));
    assert_eq!(app.rows().len(), count);
    // The test recorder clones command payloads. Keep these out of the
    // allocation/timing regions, and never label App commands as SDK calls.
    let mut adds = app.dispatched_for_test().into_iter().filter_map(|command| {
        if let CommandKind::AddItems { items } = command.kind {
            Some((command.request_id.unwrap(), items))
        } else {
            None
        }
    });
    let (request, specs) = adds.next().expect("expected an AddItems command");
    assert!(adds.next().is_none());
    assert_eq!(specs.len(), count);
    let rejected_add = partial.then(|| specs.get(count / 2).unwrap().key);
    let results = specs
        .into_iter()
        .map(|spec| {
            let result = if Some(spec.key) == rejected_add {
                Err(BackendMsg::InvalidItemHandle)
            } else {
                Ok(reply::registered())
            };
            (spec.key, result)
        })
        .collect();
    case.measure("add_reply_with_fixture_sync", || {
        app.on_event_for_test_with_request(session, request, EventKind::AddItems { results });
    });
    assert!(
        app.rows()
            .iter()
            .all(|row| !row.pending && row.writable == (Some(row.key) != rejected_add))
    );
    let duplicates = items();
    case.measure("repeat_add", || {
        assert!(!app.add_items(session, duplicates))
    });
    assert_eq!(app.rows().len(), count);

    // Select only registered rows. The rejected add is intentionally retained.
    app.selected_rows = app
        .rows()
        .iter()
        .filter(|row| row.writable)
        .map(|row| row.key)
        .collect();
    let accepted = count - usize::from(partial);
    assert_eq!(app.selected_rows.len(), accepted);
    case.measure("remove_send", || app.remove_selected_rows());
    let mut removals = app.dispatched_for_test().into_iter().filter_map(|command| {
        if let CommandKind::RemoveItems { keys } = command.kind {
            Some((command.request_id.unwrap(), keys))
        } else {
            None
        }
    });
    let (request, keys) = removals.next().expect("expected a RemoveItems command");
    assert!(removals.next().is_none());
    assert_eq!(keys.len(), accepted);
    if reply::EXPECTS_ACK {
        assert_eq!(
            app.rows().len(),
            count,
            "cannot hide rows before DA acknowledgement"
        );
    }
    let rejected_remove = partial.then(|| *keys.get(accepted / 2).unwrap());
    let response = reply::removed(keys, rejected_remove);
    case.measure("remove_reply_with_fixture_sync", || {
        app.on_event_for_test_with_request(session, request, response);
    });
    let expected = [rejected_add, rejected_remove]
        .into_iter()
        .flatten()
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(
        app.rows()
            .iter()
            .map(|r| r.key)
            .collect::<std::collections::HashSet<_>>(),
        expected
    );
    println!(
        "watch_da tags={count} add_ok={accepted} remove_ok={} retained={}",
        accepted - usize::from(partial),
        app.rows().len()
    );
}
