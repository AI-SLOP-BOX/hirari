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

blocks = re.split(r"\n\[\[package\]\]\n", "\n" + lock)
local_pkgs = {}
for block in blocks:
    head = re.match(r"name = \"([^\"]+)\"\nversion = \"([^\"]+)\"\n", block)
    if not head:
        continue
    if re.search(r"^source = ", block, re.M):
        continue
    local_pkgs[head.group(1)] = (head.group(2), block)

if "ame-ui" not in local_pkgs:
    sys.exit("ensure_ameui_stub: Cargo.lock has no ame-ui entry; refusing to guess")

pkg_versions = {}
for name, version in re.findall(
    r"\[\[package\]\]\nname = \"([^\"]+)\"\nversion = \"([^\"]+)\"", lock
):
    pkg_versions.setdefault(name, set()).add(version)

def dep_entries(body):
    match = re.search(r"dependencies = \[\n(.*?)\]\n", body, re.S)
    if not match:
        return []
    entries = []
    for raw in re.findall(r"\"([^\"]+)\"", match.group(1)):
        parts = raw.split()
        entries.append((parts[0], parts[1] if len(parts) > 1 else None))
    return entries

def pin_for(name, pinned):
    if pinned is None:
        versions = pkg_versions.get(name, set())
        if len(versions) != 1:
            sys.exit(
                f"ensure_ameui_stub: ambiguous lock versions for {name}: {sorted(versions)}"
            )
        pinned = next(iter(versions))
    return pinned.split("+", 1)[0]

local_children = {}

def collect_children(name, body):
    for dep_name, _ in dep_entries(body):
        if dep_name in local_pkgs and dep_name != name and dep_name not in local_children:
            local_children[dep_name] = local_pkgs[dep_name]
            collect_children(dep_name, local_pkgs[dep_name][1])

collect_children("ame-ui", local_pkgs["ame-ui"][1])

feature_options = {
    "arboard": "default-features = false, features = [\"wayland-data-control\", \"image-data\"]",
    "getrandom": "features = [\"wasm_js\"]",
    "image": "default-features = false, features = [\"png\", \"jpeg\", \"webp\", \"gif\"]",
    "muda": "default-features = false",
    "naga": "features = [\"wgsl-in\"]",
    "parley": "features = [\"complex-scripts\"]",
    "serde": "features = [\"derive\"]",
    "tray-icon": "default-features = false, features = [\"ksni\"]",
    "winit": "default-features = false, features = [\"rwh_06\", \"x11\", \"wayland\", \"wayland-dlopen\", \"wayland-csd-adwaita\", \"android-native-activity\"]",
    "x11rb": "default-features = false",
}

def write_stub(name, version, body, out_path):
    entries = dep_entries(body)
    deps = [
        (dep_name, pin_for(dep_name, pinned), dep_name in local_children)
        for dep_name, pinned in entries
    ]
    print(f"ensure_ameui_stub: generating stub at {out_path} with {len(deps)} pinned deps")
    lines = [
        "[package]",
        f"name = \"{name}\"",
        f"version = \"{version}\"",
        "edition = \"2021\"",
        "",
        "# Placeholder for the private AmeUI crate. Manifest only; never built.",
        "[lib]\npath = \"src/lib.rs\"",
        "",
        "[dependencies]",
    ]
    for dep_name, pinned, is_local in deps:
        if is_local:
            child_version = local_children[dep_name][0]
            lines.append(
                f"{dep_name} = {{ path = \"crates/{dep_name}\", version = \"={child_version}\" }}"
            )
        elif dep_name in feature_options:
            lines.append(f"{dep_name} = {{ version = \"={pinned}\", {feature_options[dep_name]} }}")
        else:
            lines.append(f"{dep_name} = \"={pinned}\"")
    os.makedirs(out_path + "/src", exist_ok=True)
    with open(out_path + "/Cargo.toml", "w", encoding="utf-8") as fh:
        fh.write("\n".join(lines) + "\n")
    with open(out_path + "/src/lib.rs", "w", encoding="utf-8") as fh:
        fh.write(f"//! Placeholder for the private {name} crate. Manifest only; never built.\n")

ame_version, ame_body = local_pkgs["ame-ui"]
write_stub("ame-ui", ame_version, ame_body, out_dir)
for child_name, (child_version, child_body) in sorted(local_children.items()):
    write_stub(child_name, child_version, child_body, out_dir + "/crates/" + child_name)
PY
printf "//! Placeholder for the private ame-ui crate. Manifest only; never built.\n" > "$AMEUI_DIR/src/lib.rs"
echo "Created a placeholder AmeUI sibling at $AMEUI_DIR (manifest only; not buildable)"
