#!/bin/sh
set -eu

# Reproducible clean-check gate. The target directory is disposable and is
# never placed inside the repository, so a stale local build cannot satisfy
# this check accidentally.
ROOT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
CLEAN_TARGET=${HIRARI_CLEAN_TARGET_DIR:-${TMPDIR:-/tmp}/hirari-clean-target.$$.${RANDOM:-0}}
KEEP=${HIRARI_KEEP_CLEAN_TARGET:-0}
cleanup() {
  [ "$KEEP" = 1 ] || rm -rf "$CLEAN_TARGET"
}
trap cleanup EXIT INT TERM
mkdir -p "$CLEAN_TARGET"
cd "$ROOT_DIR"

# A clean macOS UI build can temporarily require several GiB. Fail before
# compilation when the filesystem cannot hold a meaningful result.
AVAILABLE_KIB=$(df -Pk "$CLEAN_TARGET" | awk 'NR==2 {print $4}')
if [ "${AVAILABLE_KIB:-0}" -lt 8388608 ]; then
  echo "clean build requires at least 8 GiB free at $CLEAN_TARGET" >&2
  exit 1
fi

for required in \
  Cargo.lock rust-toolchain.toml \
  hirari-ui/resources/demo_audio/drums_short.wav \
  hirari-ui/resources/demo_audio/drums.wav \
  hirari-ui/resources/demo_audio/bass.wav \
  hirari-ui/resources/demo_audio/sub.wav \
  hirari-ui/resources/demo_audio/chords.wav \
  hirari-ui/resources/demo_audio/lead.wav \
  hirari-ui/resources/demo_audio/pads_short.wav \
  hirari-ui/resources/demo_audio/pads.wav \
  hirari-ui/resources/demo_audio/guitar_l.wav \
  hirari-ui/resources/demo_audio/guitar_r.wav \
  hirari-ui/resources/demo_audio/vocals.wav \
  hirari-ui/resources/demo_audio/bgv.wav \
  hirari-ui/resources/demo_audio/fx.wav
do
  git ls-files --error-unmatch "$required" >/dev/null 2>&1 || {
    echo "clean build requires tracked input: $required" >&2
    exit 1
  }
done

export CARGO_TARGET_DIR="$CLEAN_TARGET"
export CARGO_INCREMENTAL=0
cargo fetch --locked
cargo check --workspace --all-targets --locked
cargo test --workspace --all-targets --locked -- --test-threads=1
cargo test --manifest-path "$ROOT_DIR/../AmeKit/plugin-protocol/Cargo.toml" --features worker-runtime --all-targets --locked -- --test-threads=1
if [ "${HIRARI_CLEAN_BUILD_APP:-0}" = "1" ]; then
  "$ROOT_DIR/scripts/build_app.sh"
  "$ROOT_DIR/scripts/verify_release_bundle.sh" "$ROOT_DIR/packaging/Hirari DAW.app"
fi
printf 'clean build verification passed: %s\n' "$CLEAN_TARGET"
