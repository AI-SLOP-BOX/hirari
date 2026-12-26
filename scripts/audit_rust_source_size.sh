#!/bin/sh
set -eu

# Keep first-party Rust sources reviewable: no file may exceed 800 lines.
# Generated include! parts count too; vendored/generated trees are excluded.
ROOT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
LIMIT=${HIRARI_RUST_SOURCE_LINE_LIMIT:-800}
STATUS=0
for FILE in $(find "$ROOT_DIR/hirari-ui/src" "$ROOT_DIR/hirari-core-bridge/src" -type f -name '*.rs'); do
  LINES=$(wc -l < "$FILE")
  if [ "$LINES" -gt "$LIMIT" ]; then
    printf '%5d %s\n' "$LINES" "${FILE#$ROOT_DIR/}"
    STATUS=1
  fi
done
if [ "$STATUS" -ne 0 ]; then
  echo "RUST_SOURCE_SIZE_LIMIT_EXCEEDED (limit=$LIMIT)" >&2
  exit "$STATUS"
fi
echo "RUST_SOURCE_SIZE_OK (limit=$LIMIT)"
