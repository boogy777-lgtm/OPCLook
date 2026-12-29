#!/usr/bin/env bash
# Run the Rune GUI headlessly and exercise the real UA client on the Linux host.
# DA COM and the elevated network helper are verified on Windows.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."
target="$(rustc -vV | sed -n 's/^host: //p')"
if [[ "$target" != *-linux-* ]]; then
    echo "Expected a Linux rustc host, got $target" >&2
    exit 1
fi
# Override the project's default Windows target, including child cargo processes.
export CARGO_BUILD_TARGET="$target"

cargo fmt --all -- --check
# Cargo embeds the checked-in panel. Reject stale limits or translations in
# GitHub Actions without requiring Node.js for a local desktop build.
if [[ "${GITHUB_ACTIONS:-}" == true ]]; then
    (
        cd crates/cli/monitor
        npm ci --ignore-scripts --no-fund --no-audit
        npm run check
    )
fi
python3 docs/testing/test-ua-sdk-source.py
metadata="$(mktemp)"
trap 'rm -f -- "$metadata"' EXIT
cargo metadata --locked --format-version 1 --filter-platform "$target" > "$metadata"
python3 docs/testing/ua-sdk-source.py --metadata "$metadata"

cargo check --locked --workspace --exclude opclook-nethelper --all-targets --features opclook/ui-snapshots
cargo build --locked -p opclook-cli
python3 scripts/check-cli-boundary.py "$target"
cargo test --locked -p opclook-cli --bin opclook-cli response_forwarding_allocations -- --ignored --test-threads=1 --nocapture
cargo test --locked --release -p opclook-cli --test process local_listener_ -- --nocapture
cargo build --locked -p opclook
cargo test --locked --workspace --exclude opclook-nethelper --features opclook/ui-snapshots,opclook-engine-probe/diagnostics
# Reuse libtest's isolated GUI model, the packaged CLI and native Unix IPC.
python3 scripts/test-live-monitor.py --mode smoke
# Separate test processes keep process RSS peaks independent of other sizes.
bash scripts/measure-watch-da.sh
