#!/bin/sh
set -eu

# Sign and notarize the already-verified app bundle for distribution.
# build_app.sh uses an ad-hoc signature for local preview; this script is the
# explicit production boundary and requires both a Developer ID identity and a
# notarization keychain profile.
ROOT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
APP_DIR=${1:-"$ROOT_DIR/packaging/Hirari DAW.app"}
case "$APP_DIR" in
    /*) : ;;
    *) APP_DIR="$ROOT_DIR/$APP_DIR" ;;
esac

if [ "$(uname -s)" != "Darwin" ]; then
    echo "release signing requires macOS" >&2
    exit 1
fi
command -v codesign >/dev/null 2>&1 || { echo "codesign is required" >&2; exit 1; }
command -v xcrun >/dev/null 2>&1 || { echo "xcrun is required for notarization" >&2; exit 1; }
command -v ditto >/dev/null 2>&1 || { echo "ditto is required for notarization" >&2; exit 1; }
test -d "$APP_DIR" || { echo "application bundle not found: $APP_DIR" >&2; exit 1; }
APP_DIR=$(CDPATH= cd -- "$APP_DIR" && pwd -P)
: "${HIRARI_CODESIGN_IDENTITY:?set HIRARI_CODESIGN_IDENTITY to a Developer ID Application identity}"
: "${HIRARI_NOTARY_PROFILE:?set HIRARI_NOTARY_PROFILE to a notarytool keychain profile}"

# Ensure the bundle passed to signing is structurally complete before mutating
# its signature.  This also catches stale/hand-assembled bundles.
"$ROOT_DIR/scripts/verify_release_bundle.sh" "$APP_DIR"

codesign --force --deep --options runtime --timestamp \
    --sign "$HIRARI_CODESIGN_IDENTITY" "$APP_DIR"
codesign --verify --deep --strict --verbose=2 "$APP_DIR"

# A production identity must not resolve to the ad-hoc marker or an empty
# identity.  `codesign -dv` writes details to stderr, so capture both streams.
DETAILS=$(codesign -dv --verbose=4 "$APP_DIR" 2>&1 || true)
case "$DETAILS" in
    *"Authority=Developer ID Application"*) : ;;
    *) echo "bundle is not signed by a Developer ID Application identity" >&2; exit 1 ;;
esac

# Require the complete wait/staple/validate sequence and fail closed on any
# missing tool or rejected submission. Keep the archive in a private temporary
# directory so every exit path removes it.
ARCHIVE_DIR=$(mktemp -d "${TMPDIR:-/tmp}/hirari-notary.XXXXXX")
cleanup() { rm -rf "$ARCHIVE_DIR"; }
trap cleanup EXIT INT TERM
ARCHIVE="$ARCHIVE_DIR/$(basename "$APP_DIR").zip"
ditto -c -k --sequesterRsrc --keepParent "$APP_DIR" "$ARCHIVE"
xcrun notarytool submit "$ARCHIVE" --keychain-profile "$HIRARI_NOTARY_PROFILE" --wait
xcrun stapler staple "$APP_DIR"
xcrun stapler validate "$APP_DIR"
codesign --verify --deep --strict "$APP_DIR"

echo "Release signing and notarization verified: $APP_DIR"
