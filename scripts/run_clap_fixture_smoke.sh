#!/bin/sh
set -eu

ROOT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
TARGET_DIR=${CARGO_TARGET_DIR:-$ROOT_DIR/target}
case "$TARGET_DIR" in
    /*) ;;
    *) TARGET_DIR="$ROOT_DIR/$TARGET_DIR" ;;
esac
cd "$ROOT_DIR"
export CARGO_TARGET_DIR="$TARGET_DIR"
# The engine-side sandbox call chain needs more than the 2 MiB default a Rust
# test thread gets, so the worker handshake overflows it before the helper is
# even spawned. Honour a caller-provided value.
export RUST_MIN_STACK="${RUST_MIN_STACK:-8388608}"

"$ROOT_DIR/scripts/build_plugin_worker.sh"
"$ROOT_DIR/scripts/build_clap_fixture.sh"

cargo test -p hirari-core-bridge --test plugin_sandbox_workflow --no-run --quiet
TEST_BIN=$(find "$TARGET_DIR/debug/deps" -type f -perm -111 \
    -name 'plugin_sandbox_workflow-*' -print0 | xargs -0 ls -t 2>/dev/null | head -n 1)
test -x "$TEST_BIN"

for TEST_NAME in \
    minimal_clap_fixture_instantiates_in_the_isolated_worker \
    minimal_clap_fixture_processes_continuous_audio_blocks_without_stale_output \
    minimal_clap_fixture_parameter_uses_its_native_range \
    minimal_clap_fixture_audio_ports_match_declared_layout \
    crashing_clap_worker_is_restarted_then_quarantined \
    repeated_mailbox_overruns_quarantine_then_recover_to_audio
do
    if ! "$TEST_BIN" --list 2>/dev/null | grep -Eq "^${TEST_NAME}: test$"; then
        echo "CLAP smoke test is missing from selected binary: $TEST_NAME" >&2
        exit 2
    fi
    HIRARI_PLUGIN_HOST_BIN="$ROOT_DIR/build-tools/hirari-plugin-host-worker" \
    HIRARI_CLAP_FIXTURE="$ROOT_DIR/build-tools/minimal-gain.clap" \
    HIRARI_PLUGIN_PATHS="$ROOT_DIR/build-tools" \
    "$TEST_BIN" "$TEST_NAME" --exact --ignored --test-threads=1
done
