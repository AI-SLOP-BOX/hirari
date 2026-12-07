fn main() {
    // The bridge is pure Rust: no C++ translation units remain, so this script
    // only declares the macOS frameworks the audio/MIDI/video hosts link against.
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();

    if target_os == "macos" {
        println!("cargo:rustc-link-lib=framework=Foundation");
        println!("cargo:rustc-link-lib=framework=CoreAudio");
        println!("cargo:rustc-link-lib=framework=CoreMIDI");
        println!("cargo:rustc-link-lib=framework=AudioToolbox");
        println!("cargo:rustc-link-lib=framework=AVFoundation");
        println!("cargo:rustc-link-lib=framework=CoreGraphics");
        println!("cargo:rustc-link-lib=framework=CoreMedia");
    }

    println!("cargo::rustc-check-cfg=cfg(hirari_ara_sdk)");
    compile_ara_sdk_probe();
}

/// Compiles the vendored Celemony ARA_API probe TU when the submodule is
/// checked out (third_party/ARA_SDK). Without it (CI checkouts that do
/// not init submodules) the build stays SDK-neutral and Rust reports
/// the SDK as not vendored.
fn compile_ara_sdk_probe() {
    let manifest_dir =
        std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let api_dir = manifest_dir.join("../third_party/ARA_SDK/ARA_API");
    let header = api_dir.join("ARAInterface.h");
    if !header.exists() {
        println!(
            "cargo:warning=ARA SDK headers not found at {}; building SDK-neutral",
            header.display()
        );
        return;
    }
    let version_cmake = api_dir.join("ARA_Version.cmake");
    let (major, minor, patch) = version_cmake
        .exists()
        .then(|| std::fs::read_to_string(&version_cmake).unwrap_or_default())
        .map(|text| {
            let parse = |name: &str| -> u32 {
                text.lines()
                    .find(|line| line.contains(name))
                    .and_then(|line| {
                        line.trim_start_matches("set(")
                            .trim_end_matches(')')
                            .split_whitespace()
                            .next_back()
                    })
                    .and_then(|value| value.parse().ok())
                    .unwrap_or(0)
            };
            (
                parse("ARA_MAJOR_VERSION"),
                parse("ARA_MINOR_VERSION"),
                parse("ARA_PATCH_VERSION"),
            )
        })
        .unwrap_or((0, 0, 0));
    let probe = manifest_dir.join("cpp/ara_sdk_probe.cpp");
    println!("cargo:rerun-if-changed={}", probe.display());
    println!("cargo:rerun-if-changed={}", header.display());
    println!("cargo:rerun-if-changed={}", version_cmake.display());
    let major = major.to_string();
    let minor = minor.to_string();
    let patch = patch.to_string();
    cc::Build::new()
        .cpp(true)
        .std("c++17")
        .include(&api_dir)
        .define("HIRARI_ARA_SDK_MAJOR", major.as_str())
        .define("HIRARI_ARA_SDK_MINOR", minor.as_str())
        .define("HIRARI_ARA_SDK_PATCH", patch.as_str())
        .file(&probe)
        .compile("hirari_ara_sdk_probe");
    println!("cargo:rustc-cfg=hirari_ara_sdk");
}
