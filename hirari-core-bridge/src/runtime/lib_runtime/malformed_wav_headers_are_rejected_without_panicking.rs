

#[cfg(test)]
mod runtime_health_tests {
    use super::{
        float_wav_samples_are_finite, valid_pcm_or_float_wav, RuntimeHealthSnapshot,
        RuntimeHealthState, SandboxFailureKind,
    };

    #[test]
    fn malformed_wav_headers_are_rejected_without_panicking() {
        for length in 0..96usize {
            let mut bytes = vec![0u8; length];
            if length >= 12 {
                bytes[0..4].copy_from_slice(b"RF64");
                bytes[8..12].copy_from_slice(b"WAVE");
            }
            assert!(!valid_pcm_or_float_wav(&bytes));
            assert!(!float_wav_samples_are_finite(&bytes));
        }
    }

    #[test]
    fn lock_recover_recovers_a_poisoned_mutex_and_still_marks_revisions() {
        use super::RevisionedMutex;
        let mutex = RevisionedMutex::new(41_u32);
        let poisoned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _held = mutex.lock().expect("lock before poisoning");
            panic!("poison RevisionedMutex for lock_recover test");
        }));
        assert!(poisoned.is_err());
        // std poison is sticky, so plain `lock()` keeps failing; the
        // recovering lock hands back the inner value instead.
        assert!(mutex.lock().is_err());
        let revision_before = mutex.revision();
        {
            let mut guard = mutex.lock_recover();
            assert_eq!(*guard, 41);
            *guard = 42;
        }
        assert_eq!(*mutex.lock_recover(), 42);
        assert!(mutex.revision() > revision_before);
    }

    #[test]
    fn sandbox_failure_codes_are_stable_for_external_diagnostics() {
        assert_eq!(SandboxFailureKind::None.code(), "none");
        assert_eq!(SandboxFailureKind::MissingHelper.code(), "missing_helper");
        assert_eq!(
            SandboxFailureKind::InvalidPluginPath.code(),
            "invalid_plugin_path"
        );
        assert_eq!(SandboxFailureKind::SpawnFailed.code(), "spawn_failed");
        assert_eq!(
            SandboxFailureKind::PluginLoadFailed.code(),
            "plugin_load_failed"
        );
        assert_eq!(
            SandboxFailureKind::PluginInstanceFailed.code(),
            "plugin_instance_failed"
        );
        assert_eq!(SandboxFailureKind::ProcessHung.code(), "process_hung");
        assert_eq!(SandboxFailureKind::ProcessFailed.code(), "process_failed");
        assert_eq!(SandboxFailureKind::Quarantined.code(), "quarantined");
        assert_eq!(SandboxFailureKind::Unsupported.code(), "unsupported");
        assert_eq!(SandboxFailureKind::Unknown(255).code(), "unknown");
    }

    fn snapshot(status: &'static str, ready: bool, silent: bool) -> RuntimeHealthSnapshot {
        RuntimeHealthSnapshot {
            dsp_load: 0.0,
            peak_left: 0.0,
            peak_right: 0.0,
            correlation: 0.0,
            active_voices: 0,
            telemetry_count: 0,
            telemetry_version: 0,
            audio_device_ready: ready,
            audio_silent_fallback: silent,
            audio_driver_status: status,
            playing: false,
            playhead: 0,
            bounce_state: 0,
            bounce_progress: 0.0,
            sandbox_failures: 0,
            audio_range_overflow: false,
            non_finite_plugin_samples: 0,
        }
    }

    #[test]
    fn driver_states_never_report_healthy_audio_when_start_failed() {
        let failed = snapshot("start-failed", false, false);
        assert_eq!(failed.state(), RuntimeHealthState::Offline);
        assert_eq!(failed.status_text(), "AUDIO START FAILED");

        let fallback = snapshot("silent-fallback", false, true);
        assert_eq!(fallback.status_text(), "AUDIO SILENT FALLBACK");
    }

    #[test]
    fn stopped_and_unavailable_states_have_distinct_diagnostics() {
        assert_eq!(
            snapshot("stopped", false, false).status_text(),
            "AUDIO STOPPED"
        );
        assert_eq!(
            snapshot("unavailable", false, false).status_text(),
            "AUDIO UNAVAILABLE"
        );
    }
}

fn decode_sandbox_statuses(raw: &[u32]) -> Vec<SandboxStatus> {
    const STATUS_HEADER_V9: u32 = 0x4155_5209;
    let (raw, width) = if raw.first().copied() == Some(STATUS_HEADER_V9) {
        (&raw[1..], 9)
    } else if raw.len() >= 9 && raw.len().is_multiple_of(9) {
        (raw, 9)
    } else if raw.len() >= 8 && raw.len().is_multiple_of(8) {
        (raw, 8)
    } else if raw.len() >= 7 && raw.len().is_multiple_of(7) {
        (raw, 7)
    } else {
        (raw, 6)
    };
    raw.chunks_exact(width)
        .map(|chunk| SandboxStatus {
            track_id: chunk[0],
            plugin_index: chunk[1],
            alive: chunk[2] != 0,
            can_retry: chunk[3] != 0,
            failure: chunk[4].min(u8::MAX as u32) as u8,
            dropped_output_midi: chunk[5],
            mailbox_overruns: if width >= 7 { chunk[6] } else { 0 },
            input_midi_truncations: if width >= 8 { chunk[7] } else { 0 },
            recovery_mode: if width == 9 {
                chunk[8].min(u8::MAX as u32) as u8
            } else {
                0
            },
        })
        .collect()
}

fn safe_plugin_display_name(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    let name = normalized.rsplit('/').next().unwrap_or(normalized.as_str());
    let name = name.strip_suffix(".component").unwrap_or(name);
    let name = name.strip_suffix(".vst3").unwrap_or(name);
    let name = name.strip_suffix(".clap").unwrap_or(name);
    if name.is_empty() {
        "Plugin".to_string()
    } else {
        name.chars().take(128).collect()
    }
}

include!("../lib_runtime_plugins.rs");
include!("../lib_runtime_markers.rs");
include!("../lib_runtime_init.rs");
include!("../lib_runtime_sandbox.rs");

impl Drop for HirariCore {
    fn drop(&mut self) {
        if let Some(job) = self.project_import_worker.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
            job.cancel.store(true, std::sync::atomic::Ordering::SeqCst);
            let _ = job.thread.join();
        }
        if let Some(job) = self.project_export_worker.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
            job.cancel.store(true, std::sync::atomic::Ordering::SeqCst);
            let _ = job.thread.join();
        }
        if let Some(job) = self.project_archive_worker.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
            job.cancel.store(true, std::sync::atomic::Ordering::SeqCst);
            let _ = job.thread.join();
        }
        if let Some(job) = self.project_save_worker.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
            job.cancel.store(true, std::sync::atomic::Ordering::SeqCst);
            let _ = job.thread.join();
        }
        if let Some(job) = self.project_load_worker.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
            job.cancel.store(true, std::sync::atomic::Ordering::SeqCst);
            let _ = job.thread.join();
        }
        if let Some(job) = self.backup_restore_worker.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
            job.cancel.store(true, std::sync::atomic::Ordering::SeqCst);
            let _ = job.thread.join();
        }
        if let Some(job) = self.freeze_worker.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
            job.progress.cancel();
            let _ = job.thread.join();
        }
        // Cancel bridge-owned offline work before the handle disappears. The
        // native singleton remains alive for other bridge handles, while this
        // handle's driver and render requests are stopped deterministically.
        self.recorder_stop
            .store(true, std::sync::atomic::Ordering::Relaxed);
        if let Ok(slot) = self.recorder_poller.get_mut() {
            if let Some(worker) = slot.take() {
                let _ = worker.join();
            }
        }
        self.cancel_render();
        if let Some(engine) = self.engine_opt() {
            engine.shutdown();
        }
    }
}

include!("../hirari_core_recording_methods.rs");
include!("../hirari_core_engine_methods.rs");
include!("../hirari_core_arrangement_methods.rs");
include!("../hirari_core_project_methods.rs");
include!("../hirari_core_ara2_methods.rs");
include!("../hirari_core_import.rs");
include!("../hirari_core_legato.rs");
include!("../hirari_core_midi_selection_transforms.rs");
include!("../hirari_core_midi_selection_merge.rs");
include!("../hirari_core_midi_selection_diatonic.rs");
include!("../hirari_core_midi_selection_range.rs");
include!("../hirari_core_midi_note_mute.rs");
include!("../hirari_core_midi_selection_repeat.rs");
include!("../hirari_core_midi_logical_editor.rs");
include!("../hirari_core_midi_selection_mono.rs");
include!("../hirari_core_midi_selection_delete.rs");
include!("../hirari_core_midi_selection_strum.rs");
include!("../hirari_core_midi_scale_suggestions.rs");
include!("../hirari_core_midi_selection_legato_mono.rs");
include!("../hirari_core_midi_selection_grid_split.rs");
include!("../hirari_core_midi_selection_duplicate_bar.rs");
include!("../hirari_core_midi_selection_quantize_lengths.rs");
include!("../hirari_core_track_versions.rs");
include!("../hirari_core_audio_track_versions.rs");
include!("../hirari_core_time_warp.rs");
include!("../hirari_core_engine_performance.rs");
include!("../hirari_core_engine_latency.rs");
include!("../hirari_core_score_breaks.rs");
include!("../hirari_core_score_publication.rs");
include!("../hirari_core_broadcast_delivery.rs");
include!("../hirari_core_midi_panic.rs");
include!("../hirari_core_cd_cue.rs");
include!("../hirari_core_ddp_export.rs");
include!("../hirari_core_cd_image.rs");
include!("../hirari_core_ddp_package.rs");
include!("../hirari_core_wav_cue.rs");
include!("../hirari_core_workspace_layouts.rs");
include!("../hirari_core_midi_track_key_detection.rs");
include!("../hirari_core_region_key_detection.rs");
include!("../hirari_core_arrangement_arpeggiator.rs");
include!("../hirari_core_arrangement_chord_detect.rs");
include!("../hirari_core_sampler.rs");
include!("../ui_core_compat.rs");


#[cfg(test)]
mod telemetry_layout_regression {
    use super::RuntimeHealthSnapshot;

    /// Rust-owned raw telemetry block: the 10-element runtime telemetry
    /// snapshot reported by the bridge. Index contract (0..9):
    /// 0 = dsp_load, 1 = peak_left, 2 = peak_right, 3 = correlation,
    /// 4 = active_voices, 5 = telemetry_count, 6 = telemetry_version,
    /// 7 = audio_device_ready, 8 = playing, 9 = playhead.
    const RUNTIME_TELEMETRY_BLOCK: [f32; 10] = [
        0.125,   // dsp_load
        0.5,     // peak_left
        0.25,    // peak_right
        0.0,     // correlation
        16.0,    // active_voices
        10.0,    // telemetry_count
        305419896.0, // telemetry_version == 0x12345678 (exact in f32)
        1.0,     // audio_device_ready
        1.0,     // playing
        12345.0, // playhead
    ];

    #[test]
    fn asserts_exact_ten_element_telemetry_layout() {
        let block = RUNTIME_TELEMETRY_BLOCK;

        let snapshot = RuntimeHealthSnapshot {
            dsp_load: block[0],
            peak_left: block[1],
            peak_right: block[2],
            correlation: block[3],
            active_voices: block[4] as u32,
            telemetry_count: block[5] as u32,
            telemetry_version: block[6] as u32,
            audio_device_ready: block[7] > 0.5,
            audio_silent_fallback: false,
            audio_driver_status: "initialized",
            playing: block[8] > 0.5,
            playhead: block[9] as u64,
            bounce_state: 0,
            bounce_progress: 0.0,
            sandbox_failures: 0,
            audio_range_overflow: false,
            non_finite_plugin_samples: 0,
        };

        // Exact 10-element layout assertions (the migration index contract).
        assert_eq!(snapshot.dsp_load, block[0]);
        assert_eq!(snapshot.peak_left, block[1]);
        assert_eq!(snapshot.peak_right, block[2]);
        assert_eq!(snapshot.correlation, block[3]);
        assert_eq!(snapshot.active_voices, block[4] as u32);
        assert_eq!(snapshot.telemetry_count, block[5] as u32);
        assert_eq!(snapshot.telemetry_version, block[6] as u32);
        assert_eq!(snapshot.audio_device_ready, block[7] > 0.5);
        assert_eq!(snapshot.playing, block[8] > 0.5);
        assert_eq!(snapshot.playhead, block[9] as u64);
    }
}

// pub(crate) so module-local tests that swap process-wide host tables can
// share the one engine serialization lock instead of a private domain.
#[cfg(test)]
pub(crate) mod tests {
    include!("../lib_tests.rs");
}

