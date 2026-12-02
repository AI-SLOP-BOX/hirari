# Building Hirari DAW

The packaged release targets macOS. Linux can run the desktop preview from
source, including playback and recording through JACK.

## Linux audio preview

Place the AmeUI and AmeKit sources next to Hirari at `../AmeUI` and
`../AmeKit`. Start the desktop preview with `cargo run --locked -p hirari-ui`.
For live audio, start a JACK server or use PipeWire's JACK compatibility
service. If the compatibility library is only available through `pw-jack`,
launch the same command with `pw-jack` in front.

Hirari connects to the first available physical JACK stereo output and the
first physical input device. The JACK server controls the hardware rate.
Hirari converts input and output at the device boundary when the project's
sample rate differs. The project retains its original timeline and export
rate. Offline editing and rendering remain available when JACK cannot start.

## macOS requirements

- macOS 14 or newer
- Apple Silicon or Intel 64-bit Mac
- Xcode Command Line Tools
- Rustup; the repository selects the exact toolchain in `rust-toolchain.toml`
- CMake 3.20 or newer for the aggregate verification targets
- FFmpeg for optional MP3 and FLAC import/export checks

Install the Xcode tools once:

```sh
xcode-select --install
```

Install Rust from <https://rustup.rs>, then prepare a checkout:

```sh
scripts/setup_dev.sh
```

On a disposable or freshly provisioned machine, the same command can install
the minimal Rust toolchain automatically:

```sh
HIRARI_AUTO_INSTALL_RUST=1 scripts/setup_dev.sh
```

The installer is opt-in and uses the official rustup endpoint over TLS; without
the variable, the script never changes the host toolchain.

## Build and test

```sh
cargo build --workspace --locked
HIRARI_NATIVE_TEST_ISOLATION=1 RUST_TEST_THREADS=1 cargo test --workspace --locked
```

The workspace suite is serialized because several integration contracts own
process-global macOS audio and plugin-host resources. Parallel lifecycle stress
is exercised separately by `scripts/run_parallel_worker_smoke.sh`.

Build the macOS application bundle:

```sh
scripts/build_app.sh
```

Verify the normal GUI launch path (the smoke test closes the app afterward):

```sh
scripts/run_app_launch_smoke.sh
```

For device- and display-dependent acceptance, use
[`docs/MANUAL_E2E_CHECKLIST.md`](MANUAL_E2E_CHECKLIST.md).

The result is written to `packaging/Hirari DAW.app`. Generated bundles, plugins,
rendered audio, logs, and local SDKs are intentionally excluded from Git.

Generate release SBOMs and a checksum for the complete app bundle:

```sh
scripts/generate_release_metadata.sh release-metadata "packaging/Hirari DAW.app"
```

This writes CycloneDX SBOMs, `SHA256SUMS`, and a portable app ZIP under
`release-metadata/`.

Verify the generated release files before publishing:

```sh
scripts/verify_release_metadata.sh release-metadata
```

To review a dirty checkout without deleting user work, generate a classified
status report:

```sh
scripts/classify_worktree_changes.sh
```

The report separates product source, tooling, documentation, third-party
assets, and generated artifacts so cleanup can be reviewed before committing.

For a release candidate, run the strict gate:

```sh
cmake -S . -B build
cmake --build build --target hirari-verify-release
```

For a lightweight packaged-app smoke (build, headless readiness, signature,
SBOM, and checksum verification), run:

```sh
scripts/run_release_smoke.sh
```

VST3, third-party plugin, hardware-device, signing, and notarization checks need
their corresponding local SDKs, fixtures, devices, and credentials. A missing
capability must be reported as unavailable, never as a successful test.

## Test boundaries

CTest labels separate portable contracts from tests that require external
devices or plug-in SDKs. After configuring with CMake, run the portable suite
with:

```sh
ctest --test-dir build -L portable --output-on-failure
```

The native plug-in compile contract uses repository-owned fixtures and is
portable. Real AU and CoreAudio checks are explicit targets and are not
included in the portable CTest set:

```sh
# macOS only:
cmake --build build --target hirari-test-au
cmake --build build --target hirari-test-plugin-matrix
cmake --build build --target hirari-test-macos-device
```

For a capability-by-capability report that records missing fixtures or
devices as `SKIPPED`, run `hirari-test-real-device-matrix`. Set
`HIRARI_REAL_DEVICE_STRICT=1` to fail when any capability is skipped. Release
verification remains stricter and requires its configured real plug-in and
hardware paths.

## Distribution signing and notarization

Local development bundles are ad-hoc signed. For distribution, provide a
Developer ID Application certificate and a notarization profile through the
macOS Keychain (never commit credentials):

```sh
codesign --force --deep --options runtime \
  --sign "Developer ID Application: YOUR TEAM" "packaging/Hirari DAW.app"
ditto -c -k --sequesterRsrc --keepParent \
  "packaging/Hirari DAW.app" "Hirari-DAW.zip"
xcrun notarytool submit "Hirari-DAW.zip" --keychain-profile "hirari-notary" --wait
xcrun stapler staple "packaging/Hirari DAW.app"
spctl --assess --type execute --verbose=4 "packaging/Hirari DAW.app"
```

Replace the certificate and Keychain profile with values owned by the release
operator. `spctl` is expected to reject the local ad-hoc build until this
distribution flow has been completed.
