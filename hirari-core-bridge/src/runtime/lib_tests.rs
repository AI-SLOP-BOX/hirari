use std::sync::{Mutex, OnceLock};

use crate::engine_edit_ext::TrackEditExt;
use crate::hirari_wavetable_synth::HirariWavetableSynthEngine;
use crate::loudness_analyzer::LoudnessAnalyzerEngine;
use crate::passive_curing_eq::PassiveCuringEqEngine;
use crate::tape_machine::TapeMachineEngine;
use crate::true_peak_limiter::TruePeakLimiterEngine;
use crate::virtuoso_space::VirtuosoSpaceEngine;

include!("lib_tests_sandbox.rs");
include!("lib_tests_midi_history.rs");
include!("lib_tests_midi_transforms.rs");
include!("lib_tests_midi_monitor.rs");
include!("lib_tests_midi_learn_clear.rs");
include!("lib_tests_midi_humanize_selection.rs");
include!("lib_tests_midi_edge_quantize.rs");
include!("lib_tests_midi_duplicate_selection.rs");
include!("lib_tests_midi_overlap_trim.rs");
include!("lib_tests_midi_selection_merge.rs");
include!("lib_tests_midi_modifiers_apply.rs");
include!("lib_tests_midi_selection_range.rs");
include!("lib_tests_midi_note_mute.rs");
include!("lib_tests_midi_selection_repeat.rs");
include!("lib_tests_midi_logical_editor.rs");
include!("lib_tests_midi_selection_mono.rs");
include!("lib_tests_midi_selection_delete.rs");
include!("lib_tests_midi_selection_strum.rs");
include!("lib_tests_midi_scale_suggestions.rs");
include!("lib_tests_midi_selection_legato_mono.rs");
include!("lib_tests_midi_selection_grid_split.rs");
include!("lib_tests_midi_selection_duplicate_bar.rs");
include!("lib_tests_midi_selection_quantize_lengths.rs");
include!("lib_tests_mix_snapshot_diff.rs");
include!("lib_tests_midi_key_detection.rs");
include!("lib_tests_audio_key_detection.rs");
include!("lib_tests_midi_expression.rs");
include!("lib_tests_composition.rs");
include!("lib_tests_rendering.rs");
include!("lib_tests_render_assertions.rs");
include!("lib_tests_render_verification.rs");
include!("lib_tests_automation.rs");
include!("lib_tests_preview_synth.rs");
include!("lib_tests_automation_edit.rs");
include!("lib_tests_note_edits.rs");
include!("lib_tests_plugin_edit.rs");
include!("lib_tests_plugin_hydration.rs");
include!("lib_tests_routing.rs");
include!("lib_tests_track_freeze.rs");
include!("lib_tests_analysis_reads.rs");
include!("lib_tests_offline_bounce.rs");
include!("lib_tests_project_load.rs");
include!("lib_tests_project_roundtrip.rs");
include!("lib_tests_project_rollback.rs");
include!("lib_tests_arranger_sections.rs");

#[test]
fn engine_event_ops_contract() {
    let mut ev = crate::ffi::BridgeEvent {
        timestamp: 0,
        event_type: 0,
        track_id: 0,
        value: 0.0,
        label: [0; 128],
    };
    assert!(!crate::engine_event_ops::pop_event(std::ptr::null_mut(), &mut ev));
    assert!(!crate::engine_event_ops::set_automation_record_mode(std::ptr::null_mut(), 0));
    assert!(!crate::engine_event_ops::execute_vocal_remover(std::ptr::null_mut(), 1));
    assert_eq!(crate::engine_event_ops::get_track_correlation(std::ptr::null_mut(), 1), 1.0);
}
include!("lib_tests_track_versions.rs");
include!("lib_tests_audio_track_versions.rs");
include!("lib_tests_time_warp.rs");
include!("lib_tests_engine_dsp_load.rs");
include!("lib_tests_engine_performance.rs");
include!("lib_tests_engine_latency.rs");
include!("lib_tests_engine_pdc_update.rs");
include!("lib_tests_midi_panic.rs");
include!("lib_tests_cd_cue.rs");
include!("lib_tests_ddp_export.rs");
include!("lib_tests_cd_image.rs");
include!("lib_tests_ddp_package.rs");
include!("lib_tests_wav_cue.rs");
include!("lib_tests_measured_hrtf.rs");
include!("lib_tests_broadcast_delivery.rs");
include!("lib_tests_score_breaks.rs");
include!("lib_tests_score_publication.rs");
include!("lib_tests_workspace_layouts.rs");
