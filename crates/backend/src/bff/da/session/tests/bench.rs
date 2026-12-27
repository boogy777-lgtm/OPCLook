//! CI runs each DA test in its own process with --exact --nocapture.
//! This is an in-process comparison of two request shapes in the same build,
//! not an archived binary, external OPC server or DCOM latency measurement.
use super::*;
use stats_alloc::{INSTRUMENTED_SYSTEM, Region, StatsAlloc};
use std::{alloc::System, time::Instant};

#[global_allocator]
static GLOBAL: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

fn process_peak() -> Option<u64> {
    let output = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command"])
        .arg(format!(
            "(Get-Process -Id {}).PeakWorkingSet64",
            std::process::id()
        ))
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    std::str::from_utf8(&output.stdout)
        .ok()?
        .trim()
        .parse()
        .ok()
}

fn run(count: u32, single: bool) {
    let apartment = ComApartment::mta().unwrap();
    let service = Arc::new(TestServer::default());
    let mut session = test_session(&apartment, &service);
    let keys: Vec<_> = (1..=count).map(|n| ItemKey::new(n).unwrap()).collect();
    let items: Vec<_> = keys.iter().copied().map(spec).collect();
    let width = if single { 1 } else { items.len() };

    let allocations = Region::new(GLOBAL);
    let start = Instant::now();
    for packet in items.chunks(width) {
        let (results, _) = session.add(packet);
        assert_eq!(results.len(), packet.len());
        assert!(results.iter().all(|(_, result)| result.is_ok()));
    }
    let add_us = start.elapsed().as_micros();
    let added = allocations.change();
    assert_eq!(session.items.len(), keys.len());

    let allocations = Region::new(GLOBAL);
    let start = Instant::now();
    for packet in keys.chunks(width) {
        let results = session.remove(packet);
        assert_eq!(results.len(), packet.len());
        assert!(results.iter().all(|(_, result)| result.is_ok()));
    }
    let remove_us = start.elapsed().as_micros();
    let removed = allocations.change();
    assert!(session.items.is_empty() && session.server_handles.is_empty());
    session.close().unwrap();

    let state = service.0.lock().unwrap();
    let calls = if single {
        keys.len()
    } else {
        keys.len().div_ceil(ITEM_BATCH)
    };
    assert_eq!(state.add_sizes.len(), calls);
    assert_eq!(state.remove_sizes.len(), calls);
    assert!(state.add_sizes.iter().all(|n| *n <= ITEM_BATCH));
    assert_eq!(state.remove_sizes, state.add_sizes);
    assert_eq!(state.removed.len(), keys.len());

    // Global counters include both client and fixture Rust allocations but
    // exclude CoTaskMem. Working set includes COM, runtime and test harness.
    // Never report mixed-process statistics from a concurrent test run.
    if count >= 1000 && std::env::args_os().any(|arg| arg == "--exact") {
        let peak = process_peak().map_or_else(|| "unavailable".into(), |n| n.to_string());
        println!(
            "DA_INPROC items={count} singleton={single} add_calls={} remove_calls={} add_us={add_us} remove_us={remove_us} add_alloc={} add_realloc={} add_bytes={} remove_alloc={} remove_realloc={} remove_bytes={} peak_working_set_bytes={peak}",
            state.add_sizes.len(),
            state.remove_sizes.len(),
            added.allocations,
            added.reallocations,
            added.bytes_allocated,
            removed.allocations,
            removed.reallocations,
            removed.bytes_allocated
        );
    }
}

#[test]
fn packet_boundaries() {
    for count in [1, 255, 256, 257] {
        run(count, false);
    }
}

#[test]
fn singleton_1000() {
    run(1000, true);
}
#[test]
fn batched_1000() {
    run(1000, false);
}
#[test]
fn singleton_10000() {
    run(10000, true);
}
#[test]
fn batched_10000() {
    run(10000, false);
}
