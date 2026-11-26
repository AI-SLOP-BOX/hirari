#!/bin/sh
set -eu

repository_root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$repository_root"
app_dir="$repository_root/packaging/Hirari DAW.app"
release_mode=${HIRARI_RELEASE_MODE:-0}
case "$release_mode" in
    0|1) : ;;
    *) echo "HIRARI_RELEASE_MODE must be 0 or 1" >&2; exit 1 ;;
esac

if [ "$release_mode" = "1" ]; then
    : "${HIRARI_CODESIGN_IDENTITY:?HIRARI_CODESIGN_IDENTITY is required for a distribution release}"
    : "${HIRARI_EXPECTED_ARCH:?HIRARI_EXPECTED_ARCH is required for a distribution release}"
    : "${HIRARI_NOTARY_PROFILE:?HIRARI_NOTARY_PROFILE is required for a distribution release}"
    export HIRARI_RELEASE_MODE=1
    if [ -n "$(git status --porcelain)" ]; then
        echo "distribution release requires a clean source worktree" >&2
        git status --short >&2
        exit 1
    fi
fi

./scripts/build_app.sh
HIRARI_RELEASE_MODE="$release_mode" ./scripts/verify_release_bundle.sh "$app_dir"
HIRARI_HEADLESS=1 "$app_dir/Contents/MacOS/Hirari DAW"
HIRARI_APP_PATH="$app_dir" ./scripts/run_app_launch_smoke.sh
codesign --verify --deep --strict "$app_dir"

# A distribution release is not complete until the hardened signature has been
# notarized and stapled. Re-run the strict bundle gate against that final tree
# before recording its checksum.
if [ "$release_mode" = "1" ]; then
    ./scripts/sign_and_notarize_release.sh "$app_dir"
    HIRARI_RELEASE_MODE=1 ./scripts/verify_release_bundle.sh "$app_dir"
fi

HIRARI_RELEASE_MODE="$release_mode" ./scripts/generate_release_metadata.sh release-metadata "$app_dir"
HIRARI_RELEASE_MODE="$release_mode" ./scripts/verify_release_metadata.sh release-metadata

echo "Hirari release smoke passed"
