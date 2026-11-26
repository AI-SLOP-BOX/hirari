#!/bin/sh
set -eu

metadata_dir=${1:-release-metadata}
checksums="$metadata_dir/SHA256SUMS"

if [ ! -s "$checksums" ]; then
    echo "error: checksum manifest is missing: $checksums" >&2
    exit 1
fi

manifest_dir=$(CDPATH= cd -- "$(dirname "$checksums")" && pwd -P)
sha256_file() {
    if command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | awk '{print $1}'
    elif command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | awk '{print $1}'
    else
        echo "error: shasum or sha256sum is required" >&2
        exit 1
    fi
}
while IFS='  ' read -r expected path; do
    [ -n "${expected:-}" ] || continue
    case "$expected" in
        *[!0-9a-fA-F]*) echo "error: invalid SHA-256 value" >&2; exit 1 ;;
    esac
    [ "${#expected}" -eq 64 ] || { echo "error: invalid SHA-256 length" >&2; exit 1; }
    case "$path" in
        "$manifest_dir/"*) target=${path#"$manifest_dir/"} ;;
        "$metadata_dir/"*) target=${path#"$metadata_dir/"} ;;
        /*) echo "error: checksum target escapes metadata directory: $path" >&2; exit 1 ;;
        *) target=$path ;;
    esac
    case "$target" in
        ''|/*|..|../*|*/..|*/../*)
            echo "error: invalid checksum target: $target" >&2
            exit 1
            ;;
    esac
    [ -f "$manifest_dir/$target" ] || { echo "error: checksum target missing: $target" >&2; exit 1; }
    actual=$(sha256_file "$manifest_dir/$target")
    [ "$actual" = "$expected" ] || { echo "error: checksum mismatch: $target" >&2; exit 1; }
    echo "verified: $target"
done < "$checksums"

test -s "$manifest_dir/commit.txt" || { echo "error: source commit is missing" >&2; exit 1; }
test -f "$manifest_dir/worktree-status.txt" || { echo "error: worktree status is missing" >&2; exit 1; }
sbom_count=$(find "$manifest_dir" -maxdepth 1 -type f -name '*-sbom.cdx.json' | wc -l | tr -d ' ')
[ "$sbom_count" -gt 0 ] || { echo "error: no workspace SBOM was recorded" >&2; exit 1; }
if [ "${HIRARI_RELEASE_MODE:-0}" = "1" ] && [ -s "$manifest_dir/worktree-status.txt" ]; then
    echo "error: distribution metadata was generated from a dirty worktree" >&2
    exit 1
fi
