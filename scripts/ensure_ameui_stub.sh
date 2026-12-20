#!/bin/sh
# Creates placeholders for the unpublished `ame-ui` and `ame-kit` path
# dependencies so `cargo` can load and resolve the workspace (Cargo.lock is
# committed; the stub declares the exact same dependency closure so
# `--locked` keeps working).
#
# The stub is only a manifest: it is never built. Building Hirari against
# the placeholder is unsupported; without the real AmeUI tree there is no
# way to build the desktop UI. Hirari's engine-only checks and the
# internal Linux CI run against the real AmeUI tree and are not available
# to forks.
set -eu

ROOT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
AMEUI_DIR="${AMEUI_DIR:-$ROOT_DIR/../AmeUI}"
AMEKIT_DIR="$ROOT_DIR/../AmeKit/native"

if [ ! -f "$AMEKIT_DIR/Cargo.toml" ]; then
    mkdir -p "$AMEKIT_DIR/src"
    cat > "$AMEKIT_DIR/Cargo.toml" <<'TOML'
[package]
name = "ame-kit"
version = "0.1.0"
edition = "2021"
license = "MIT"

[dependencies]
ame-ui = { path = "../../AmeUI" }
libc = "0.2"
TOML
    printf '//! Manifest-only placeholder for AmeKit.\n' > "$AMEKIT_DIR/src/lib.rs"
    echo "Created a placeholder at $AMEKIT_DIR (manifest only; not buildable)"
fi

PROTOCOL_DIR="$ROOT_DIR/../AmeKit/plugin-protocol"
if [ ! -f "$PROTOCOL_DIR/Cargo.toml" ]; then
    mkdir -p "$PROTOCOL_DIR/src"
    cat > "$PROTOCOL_DIR/Cargo.toml" <<'TOML'
[package]
name = "hirari-plugin-protocol"
version = "0.1.0"
edition = "2021"
license = "MIT"
description = "Allocation-free Rust ABI primitives shared with the isolated plugin worker."

[lib]
path = "src/lib.rs"

[build-dependencies]
cc = "1"

[[bin]]
name = "hirari-plugin-host-worker"
path = "src/bin/plugin_worker.rs"
required-features = ["worker-runtime"]

[features]
worker-runtime = []

[target.'cfg(unix)'.dependencies]
libc = "0.2"

[target.'cfg(target_os = "macos")'.dependencies]
coreaudio-sys = { version = "0.2.18", default-features = false, features = ["audio_unit"] }
TOML
    printf '//! Manifest-only placeholder for the plugin protocol crate.\n' > "$PROTOCOL_DIR/src/lib.rs"
    mkdir -p "$PROTOCOL_DIR/src/bin"
    printf '//! Manifest-only placeholder for the plugin worker.\nfn main() {}\n' > "$PROTOCOL_DIR/src/bin/plugin_worker.rs"
    echo "Created a placeholder at $PROTOCOL_DIR (manifest only; not buildable)"
fi

CATALOG_DIR="$ROOT_DIR/../AmeKit/plugin-catalog"
if [ ! -f "$CATALOG_DIR/Cargo.toml" ]; then
    mkdir -p "$CATALOG_DIR/src"
    cat > "$CATALOG_DIR/Cargo.toml" <<'TOML'
[package]
name = "amekit-plugin-catalog"
version = "0.1.0"
edition = "2021"
license = "MIT"
description = "Filesystem plugin catalog, discovery, blacklist, registry, and fingerprint stores shared by AmeKit hosts."

[dependencies]
serde = { version = "1.0", features = ["derive"] }
serde_json = "1.0"
sha2 = "0.10"

[target.'cfg(unix)'.dependencies]
libc = "0.2"
TOML
    printf '//! Manifest-only placeholder for the plugin catalog crate.\n' > "$CATALOG_DIR/src/lib.rs"
    echo "Created a placeholder at $CATALOG_DIR (manifest only; not buildable)"
fi

if [ -f "$AMEUI_DIR/Cargo.toml" ]; then
    echo "AmeUI sibling already present at $AMEUI_DIR - leaving it alone"
    exit 0
fi

mkdir -p "$AMEUI_DIR/src"
AMEUI_DIR="$AMEUI_DIR" python3 - "$ROOT_DIR/Cargo.lock" <<'PY'
import re
import sys

import os

lock_path, out_dir = sys.argv[1], os.environ["AMEUI_DIR"]
lock = open(lock_path, encoding="utf-8").read()

manifest = re.search(
    r'\[\[package\]\]\nname = "ame-ui"\nversion = "([^"]+)"\ndependencies = \[\n(.*?)\]\n',
    lock,
    re.S,
)
if not manifest:
    sys.exit("ensure_ameui_stub: Cargo.lock has no ame-ui entry; refusing to guess")

uuidless = [
    (re.match(r"(\S+)(?: (\S+))?$", entry).group(1),
     re.match(r"(\S+)(?: (\S+))?$", entry).group(2))
    for entry in re.findall(r'"([^"]+)"', manifest.group(2))
]

pkg_versions = {}
for name, version in re.findall(
    r'\[\[package\]\]\nname = "([^"]+)"\nversion = "([^"]+)"', lock
):
    pkg_versions.setdefault(name, set()).add(version)

deps = []
for name, pinned in uuidless:
    if pinned is None:
        versions = pkg_versions.get(name, set())
        if len(versions) != 1:
            sys.exit(
                f"ensure_ameui_stub: ambiguous lock versions for {name}: {sorted(versions)}"
            )
        pinned = versions.pop()
    deps.append((name, pinned.split('+', 1)[0]))

print(f"ensure_ameui_stub: generating stub at {out_dir} with {len(deps)} pinned deps")
lines = [
    "[package]",
    'name = "ame-ui"',
    'version = "0.1.0"',
    'edition = "2021"',
    "",
    "# Placeholder for the private AmeUI crate. Manifest only; never built.",
    '[lib]\npath = "src/lib.rs"',
    "",
    "[dependencies]",
]
# Cargo.lock preserves versions but omits feature selections. Mirror the
# feature union of the real UI dependency so the engine-only lock resolves
# without adding e.g. Image AVIF codecs or the GTK tray implementation.
feature_options = {
    "arboard": 'default-features = false, features = ["wayland-data-control", "image-data"]',
    "getrandom": 'features = ["wasm_js"]',
    "image": 'default-features = false, features = ["png", "jpeg", "webp", "gif"]',
    "muda": "default-features = false",
    "parley": 'features = ["complex-scripts"]',
    "serde": 'features = ["derive"]',
    "tray-icon": 'default-features = false, features = ["ksni"]',
    "winit": 'default-features = false, features = ["rwh_06", "x11", "wayland", "wayland-dlopen", "wayland-csd-adwaita", "android-native-activity"]',
    "x11rb": "default-features = false",
}
for name, pinned in deps:
    if name in feature_options:
        lines.append(f'{name} = {{ version = "={pinned}", {feature_options[name]} }}')
    else:
        lines.append(f'{name} = "={pinned}"')
with open(out_dir + "/Cargo.toml", "w", encoding="utf-8") as fh:
    fh.write("\n".join(lines) + "\n")
PY
printf '//! Placeholder for the private ame-ui crate. Manifest only; never built.\n' > "$AMEUI_DIR/src/lib.rs"
echo "Created a placeholder AmeUI sibling at $AMEUI_DIR (manifest only; not buildable)"
