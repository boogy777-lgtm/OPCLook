#!/usr/bin/env bash
# App/Engine measurements only. The optional baseline requires local history.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
export CARGO_BUILD_TARGET="$(rustc -vV | sed -n 's/^host: //p')"
export CARGO_INCREMENTAL=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_DEV_DEBUG=0
cases=(0 1)
if [[ "${1:-}" == "--baseline" ]]; then
    base=30808099f372dacc3d06bfa8952f97346ca3d5c2
    echo "Measuring pre-U28 model $base (no partial RemoveItems replies)"
    git cat-file -e "$base^{commit}"
    temp="$(mktemp -d)"
    trap 'rm -rf -- "$temp"' EXIT
    git archive "$base" | tar -xf - -C "$temp"
    cp tests/perf_watch_da.rs "$temp/tests/"
    # Only the fixture's reply type changes. No production source is modified.
    cat > "$temp/tests/support/watch_da_reply.rs" <<'RUST'
use opclook::bff::model::{EventKind, ItemInfo, ItemKey, VarType};
pub const EXPECTS_ACK: bool = false;
pub fn registered() -> ItemInfo {
    ItemInfo { ua_binding: None, data_type: Some("VT_R8".into()), type_id: Some(VarType::R8.0), writable: true }
}
pub fn removed(keys: Vec<ItemKey>, rejected: Option<ItemKey>) -> EventKind {
    assert!(rejected.is_none());
    EventKind::Removed { keys }
}
RUST
    cd "$temp"
    cases=(0)
else
    echo "Measuring Watch model $(git rev-parse HEAD)"
fi
for partial in "${cases[@]}"; do
    for tags in 1000 10000; do
        OPCLOOK_BENCH_TAGS="$tags" OPCLOOK_BENCH_PARTIAL="$partial" \
            cargo test --locked --workspace --exclude opclook-nethelper \
            --features opclook/ui-snapshots,opclook-engine-probe/diagnostics \
            --test perf_watch_da -- --ignored --test-threads=1 --nocapture
    done
done
