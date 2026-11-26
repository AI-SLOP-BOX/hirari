#!/bin/sh
set -eu

ROOT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
TEST_DIR=$(mktemp -d "${TMPDIR:-/tmp}/hirari-release-script-test.XXXXXX")
TEST_DIR=$(CDPATH= cd -- "$TEST_DIR" && pwd)
cleanup() { rm -rf "$TEST_DIR"; }
trap cleanup EXIT INT TERM
REPO="$TEST_DIR/repo with spaces"
MOCK_BIN="$TEST_DIR/mock-bin"
MOCK_CARGO_LOG="$TEST_DIR/cargo.log"
mkdir -p "$REPO/scripts" "$REPO/packaging/macos" \
    "$REPO/hirari-ui/resources/demo_audio" "$MOCK_BIN"
cp "$ROOT_DIR/scripts/build_app.sh" "$ROOT_DIR/scripts/build_plugin_worker.sh" \
    "$ROOT_DIR/scripts/generate_release_metadata.sh" \
    "$ROOT_DIR/scripts/verify_release_metadata.sh" \
    "$ROOT_DIR/scripts/sign_and_notarize_release.sh" "$REPO/scripts/"
printf '%s\n' '#!/bin/sh' 'exit 0' > "$REPO/scripts/verify_release_bundle.sh"
chmod 755 "$REPO/scripts/verify_release_bundle.sh"
printf '%s\n' '<plist/>' > "$REPO/packaging/macos/Info.plist"
for notice in LICENSE THIRD_PARTY_NOTICES.md LICENSE-COMBINED-DISTRIBUTION.md; do
    printf '%s\n' "test notice: $notice" > "$REPO/$notice"
done
for asset in \
    drums_short.wav drums.wav bass.wav sub.wav chords.wav lead.wav \
    pads_short.wav pads.wav guitar_l.wav guitar_r.wav vocals.wav bgv.wav fx.wav
do
    printf '%s\n' "test asset: $asset" > "$REPO/hirari-ui/resources/demo_audio/$asset"
done

cat > "$MOCK_BIN/cargo" <<'MOCK'
#!/bin/sh
set -eu
printf '%s\n' "$*" >> "$MOCK_CARGO_LOG"
if [ "${1:-}" = "cyclonedx" ]; then
    mkdir -p hirari-ui hirari-core-bridge
    printf '%s\n' '{"bomFormat":"CycloneDX","specVersion":"1.6"}' > hirari-ui/hirari-sbom.json
    printf '%s\n' '{"bomFormat":"CycloneDX","specVersion":"1.6"}' > hirari-core-bridge/hirari-sbom.json
    exit 0
fi
target=
package=
locked=0
while [ "$#" -gt 0 ]; do
    case "$1" in
        --target-dir)
            target=$2
            shift 2
            ;;
        -p)
            package=$2
            shift 2
            ;;
        --locked)
            locked=1
            shift
            ;;
        *)
            shift
            ;;
    esac
done
[ "$locked" -eq 1 ] || { echo "mock cargo requires --locked" >&2; exit 1; }
[ -n "$target" ] || { echo "mock cargo requires --target-dir" >&2; exit 1; }
case "$package" in
    hirari-ui)
        mkdir -p "$target/release"
        printf '%s\n' '#!/bin/sh' 'exit 0' > "$target/release/hirari-ui"
        chmod 755 "$target/release/hirari-ui"
        ;;
    hirari-plugin-protocol)
        mkdir -p "$target/release"
        printf '%s\n' '#!/bin/sh' 'exit 0' > "$target/release/hirari-plugin-host-worker"
        chmod 755 "$target/release/hirari-plugin-host-worker"
        ;;
    *)
        echo "unexpected mock cargo package: $package" >&2
        exit 1
        ;;
esac
MOCK
cat > "$MOCK_BIN/codesign" <<'MOCK'
#!/bin/sh
if [ "${1:-}" = "-dv" ]; then
    printf '%s\n' 'Authority=Developer ID Application'
fi
exit 0
MOCK
cat > "$MOCK_BIN/git" <<'MOCK'
#!/bin/sh
set -eu
case "$*" in
    'rev-parse HEAD') printf '%040d\n' 0 ;;
    'status --porcelain')
        if [ "${MOCK_GIT_DIRTY:-0}" = "1" ]; then
            printf '%s\n' ' M tracked-file'
        fi
        ;;
    *) echo "unexpected mock git command: $*" >&2; exit 1 ;;
esac
MOCK
cat > "$MOCK_BIN/ditto" <<'MOCK'
#!/bin/sh
set -eu
for output do :; done
printf '%s\n' 'mock release archive' > "$output"
MOCK
cat > "$MOCK_BIN/uname" <<'MOCK'
#!/bin/sh
printf '%s\n' Darwin
MOCK
cat > "$MOCK_BIN/xcrun" <<'MOCK'
#!/bin/sh
set -eu
printf '%s\n' "$*" >> "$MOCK_XCRUN_LOG"
MOCK
chmod 755 "$MOCK_BIN/cargo" "$MOCK_BIN/codesign" "$MOCK_BIN/git" \
    "$MOCK_BIN/ditto" "$MOCK_BIN/uname" "$MOCK_BIN/xcrun"
: > "$MOCK_CARGO_LOG"

(
    cd "$TEST_DIR"
    PATH="$MOCK_BIN:$PATH" \
    MOCK_CARGO_LOG="$MOCK_CARGO_LOG" \
    CARGO_TARGET_DIR="relative-target" \
    HIRARI_PLUGIN_WORKER_OUTPUT="relative-output/worker" \
        "$REPO/scripts/build_app.sh"
)
APP="$REPO/packaging/Hirari DAW.app"
test -x "$APP/Contents/MacOS/Hirari DAW"
test -x "$APP/Contents/MacOS/hirari-plugin-host-worker"
test -x "$REPO/relative-target/release/hirari-ui"
test -x "$REPO/relative-output/worker"
test ! -e "$TEST_DIR/relative-target"
test ! -e "$TEST_DIR/relative-output"
asset_count=$(find "$APP/Contents/Resources/demo_audio" -type f -name '*.wav' | wc -l | tr -d ' ')
[ "$asset_count" -eq 13 ]
[ "$(grep -c -- '--locked' "$MOCK_CARGO_LOG")" -eq 2 ]
[ "$(grep -c -- "--target-dir $REPO/relative-target" "$MOCK_CARGO_LOG")" -eq 2 ]

: > "$MOCK_CARGO_LOG"
(
    cd "$TEST_DIR"
    PATH="$MOCK_BIN:$PATH" \
    MOCK_CARGO_LOG="$MOCK_CARGO_LOG" \
    CARGO_TARGET_DIR="worker-target" \
    HIRARI_PLUGIN_WORKER_OUTPUT="worker-output/worker" \
        "$REPO/scripts/build_plugin_worker.sh"
)
test -x "$REPO/worker-target/release/hirari-plugin-host-worker"
test -x "$REPO/worker-output/worker"
test ! -e "$TEST_DIR/worker-target"

rm "$REPO/hirari-ui/resources/demo_audio/fx.wav"
: > "$MOCK_CARGO_LOG"
if (
    cd "$TEST_DIR"
    PATH="$MOCK_BIN:$PATH" \
    MOCK_CARGO_LOG="$MOCK_CARGO_LOG" \
    CARGO_TARGET_DIR="relative-target" \
    HIRARI_PLUGIN_WORKER_OUTPUT="relative-output/worker" \
        "$REPO/scripts/build_app.sh"
) >"$TEST_DIR/missing-asset.log" 2>&1; then
    echo "build_app.sh accepted a missing required audio asset" >&2
    exit 1
fi
[ ! -s "$MOCK_CARGO_LOG" ]
grep -q 'Missing required starter audio asset: fx.wav' "$TEST_DIR/missing-asset.log"

: > "$MOCK_CARGO_LOG"
(
    cd "$TEST_DIR"
    PATH="$MOCK_BIN:$PATH" MOCK_CARGO_LOG="$MOCK_CARGO_LOG" \
        "$REPO/scripts/generate_release_metadata.sh" metadata "$APP"
)
(
    cd "$TEST_DIR"
    PATH="$MOCK_BIN:$PATH" MOCK_CARGO_LOG="$MOCK_CARGO_LOG" \
        "$REPO/scripts/verify_release_metadata.sh" "repo with spaces/metadata"
)
test -s "$REPO/metadata/SHA256SUMS"
test -s "$REPO/metadata/commit.txt"
test -s "$REPO/metadata/hirari-ui-sbom.cdx.json"

: > "$MOCK_CARGO_LOG"
if (
    cd "$TEST_DIR"
    PATH="$MOCK_BIN:$PATH" MOCK_CARGO_LOG="$MOCK_CARGO_LOG" MOCK_GIT_DIRTY=1 \
    HIRARI_RELEASE_MODE=1 \
        "$REPO/scripts/generate_release_metadata.sh" metadata "$APP"
) >"$TEST_DIR/dirty-metadata.log" 2>&1; then
    echo "release metadata accepted a dirty distribution worktree" >&2
    exit 1
fi
[ ! -s "$MOCK_CARGO_LOG" ]
grep -q 'requires a clean source worktree' "$TEST_DIR/dirty-metadata.log"

if (
    cd "$TEST_DIR"
    PATH="$MOCK_BIN:$PATH" HIRARI_CODESIGN_IDENTITY='Developer ID Application: Test' \
        "$REPO/scripts/sign_and_notarize_release.sh" "$APP"
) >"$TEST_DIR/missing-profile.log" 2>&1; then
    echo "distribution signing accepted a missing notary profile" >&2
    exit 1
fi
grep -q 'HIRARI_NOTARY_PROFILE' "$TEST_DIR/missing-profile.log"

NOTARY_TMP="$TEST_DIR/notary-tmp"
MOCK_XCRUN_LOG="$TEST_DIR/xcrun.log"
mkdir -p "$NOTARY_TMP"
: > "$MOCK_XCRUN_LOG"
(
    cd "$TEST_DIR"
    PATH="$MOCK_BIN:$PATH" \
    MOCK_XCRUN_LOG="$MOCK_XCRUN_LOG" \
    TMPDIR="$NOTARY_TMP" \
    HIRARI_CODESIGN_IDENTITY='Developer ID Application: Test' \
    HIRARI_NOTARY_PROFILE='test-profile' \
        "$REPO/scripts/sign_and_notarize_release.sh" "$APP"
)
grep -q '^notarytool submit .*--keychain-profile test-profile --wait$' "$MOCK_XCRUN_LOG"
grep -q '^stapler staple ' "$MOCK_XCRUN_LOG"
grep -q '^stapler validate ' "$MOCK_XCRUN_LOG"
[ "$(find "$NOTARY_TMP" -type f | wc -l | tr -d ' ')" -eq 0 ]

echo "release build script contracts passed"
