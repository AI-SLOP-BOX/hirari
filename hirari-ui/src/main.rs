pub mod ameui;
pub mod diagnostics;
pub mod orchestrator;
pub mod settings;
pub mod ui_shared;

fn configure_plugin_worker() -> bool {
    let mut candidates = Vec::new();
    if let Ok(executable) = std::env::current_exe() {
        if let Some(parent) = executable.parent() {
            candidates.push(parent.join("hirari-plugin-host-worker"));
            candidates.push(
                parent
                    .join("../..")
                    .join("build-tools/hirari-plugin-host-worker"),
            );
        }
    }
    candidates.push(std::path::PathBuf::from(
        "build-tools/hirari-plugin-host-worker",
    ));
    if let Some(worker) = candidates
        .into_iter()
        .find(|path| is_usable_plugin_worker(path))
    {
        // Prefer the helper shipped beside the running app.  This avoids a
        // stale developer-shell variable silently selecting an older worker
        // after the app bundle has been updated. Both spellings are
        // overwritten: the catalog probes and the sandbox launch resolve
        // `AMEKIT_PLUGIN_HOST_BIN` before the legacy name, so setting
        // only the legacy one would let a stale generic variable win.
        std::env::set_var("AMEKIT_PLUGIN_HOST_BIN", &worker);
        std::env::set_var("HIRARI_PLUGIN_HOST_BIN", worker);
        return true;
    }
    false
}

fn is_executable_worker(path: &std::path::Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn is_usable_plugin_worker(path: &std::path::Path) -> bool {
    if !is_executable_worker(path) {
        return false;
    }
    let Ok(output) = std::process::Command::new(path)
        .arg("--capabilities")
        .output()
    else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&output.stdout) else {
        return false;
    };
    value
        .get("clap")
        .and_then(serde_json::Value::as_bool)
        .is_some()
        || value
            .get("au")
            .and_then(serde_json::Value::as_bool)
            .is_some()
        || value
            .get("vst3")
            .and_then(serde_json::Value::as_bool)
            .is_some()
}

fn main() {
    // Crash reports and the session log must be live before anything else
    // can fail; with `panic = "abort"` a hook-less crash leaves no trace.
    diagnostics::install();
    // Preserve the previous session's autosave before this session's timer
    // can overwrite it; the poll surfaces the recovery path in the UI.
    let recovery_notice = diagnostics::rotate_previous_autosave();
    let crash_notice = diagnostics::latest_crash_report();
    if let Some(report) = &crash_notice {
        log::warn!(
            "a crash report exists from a previous session: {}",
            report.display()
        );
    }
    let worker_configured = configure_plugin_worker();
    if worker_configured {
        log::info!(
            "plugin host worker resolved: {}",
            std::env::var("HIRARI_PLUGIN_HOST_BIN").unwrap_or_default()
        );
    } else {
        log::warn!("plugin host worker not found; plugin hosting is unavailable this session");
    }
    if std::env::var("HIRARI_HEADLESS").as_deref() == Ok("1") {
        if !worker_configured {
            eprintln!("HIRARI_HEADLESS_INIT_FAILED worker=missing");
            std::process::exit(1);
        }
        match hirari_core_bridge::HirariCore::new() {
            Ok(core) => {
                let layout_valid =
                    serde_json::from_str::<serde_json::Value>(&core.get_project_layout_json())
                        .is_ok_and(|value| value.is_array());
                let packaged_resources_present = std::env::current_exe()
                    .ok()
                    .and_then(|path| path.parent().map(std::path::Path::to_path_buf))
                    .and_then(|macos| macos.parent().map(std::path::Path::to_path_buf))
                    .is_some_and(|root| {
                        root.join("Resources").is_dir()
                            && root.join("Resources/hirari-resources.manifest").is_file()
                    });
                // `cargo run` has no .app bundle, so use the checked-in UI
                // resources during developer/headless smoke runs. Packaged
                // builds still require the signed manifest above.
                let dev_resources_present = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("resources/fonts")
                    .is_dir();
                let resources_present = packaged_resources_present || dev_resources_present;
                let health = core.runtime_health_snapshot();
                let audio_generation = core.audio_config_generation();
                let sample_rate = core.get_sample_rate();
                let native_engine_ready = audio_generation > 0
                    && sample_rate.is_finite()
                    && (8_000.0..=384_000.0).contains(&sample_rate);
                let strict_audio =
                    std::env::var("HIRARI_REQUIRE_HARDWARE_DEVICE").as_deref() == Ok("1");
                if layout_valid
                    && resources_present
                    && native_engine_ready
                    && (!strict_audio || health.audio_device_ready)
                {
                    println!(
                        "HIRARI_HEADLESS_READY native_engine=ready bridge=ready project_layout=valid resources=ready audio_device_ready={} audio_driver={} audio_generation={} sample_rate={} runtime_health={}",
                        health.audio_device_ready,
                        health.audio_driver_status,
                        audio_generation,
                        sample_rate,
                        health.status_text()
                    );
                } else {
                    eprintln!(
                        "HIRARI_HEADLESS_INIT_FAILED layout_valid={} resources_present={} native_engine_ready={} audio_generation={} sample_rate={} audio_device_ready={} audio_driver={} strict_audio={}",
                        layout_valid, resources_present, native_engine_ready,
                        audio_generation, sample_rate, health.audio_device_ready,
                        health.audio_driver_status, strict_audio
                    );
                    std::process::exit(1);
                }
            }
            Err(error) => {
                log::error!("native engine init failed: {error}");
                eprintln!("HIRARI_HEADLESS_INIT_FAILED native_engine={error}");
                std::process::exit(1);
            }
        }
        return;
    }
    ameui::run(recovery_notice, crash_notice);
}
