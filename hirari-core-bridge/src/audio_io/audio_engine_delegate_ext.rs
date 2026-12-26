//! Inherent entry points for the engine operations that used to be relayed
//! through two C++ layers: the `AudioEngine` wrapper forwarder and a
//! `HirariUnifiedEngine` method that only called one `hirari_*` function.
//! Both layers are gone; the calls land in the same Rust policy directly.

use std::ffi::c_void;

use crate::{
    control_edit_host, layout_gather, plugin_edit_host, plugin_sandbox_maintenance,
    region_edit_host, region_jobs,
};

use crate::realtime_vca_manager::{
    hirari_vca_add_group, hirari_vca_clear, hirari_vca_get_cumulative_gain,
    hirari_vca_resolve_hierarchy, hirari_vca_snapshot_json,
};
use crate::region_alignment::HirariRegionAlignmentTargetId;
use crate::region_audio::{
    hirari_float_buffer_data, hirari_float_buffer_destroy, hirari_float_buffer_len,
    hirari_region_audio_channel_count, hirari_region_audio_interleaved_range,
    hirari_region_source_frame_count, hirari_region_source_sample_rate, hirari_region_waveform,
};
use crate::region_time_jobs::{hirari_region_finalize_quantize, hirari_region_quantize_status};
use crate::routing_edit_host::{
    hirari_routing_edit_set_feedback_route, hirari_routing_edit_set_phase_invert,
    hirari_routing_edit_set_route, hirari_routing_edit_set_route_gain,
    hirari_routing_edit_set_send_route, hirari_routing_edit_set_sidechain_link,
    hirari_routing_edit_set_track_armed, hirari_routing_edit_set_track_delay_samples,
};
use crate::track_edit_host::{
    hirari_track_add, hirari_track_duplicate, hirari_track_move, hirari_track_remove,
};
use crate::undo_edit_host::hirari_engine_sync_structural_changes;

// Scalar field ids shared with the C++ mirror in rust_ffi.hpp.
const SCALAR_CLIP_GAIN: i32 = 1;
const SCALAR_MUTED: i32 = 2;
const SCALAR_LOCKED: i32 = 8;
const SCALAR_REVERSE: i32 = 3;
const SCALAR_PITCH_SEMITONES: i32 = 4;
const SCALAR_LOOP_COUNT: i32 = 5;
const SCALAR_SYNC_GROUP: i32 = 6;
const SCALAR_FADES: i32 = 7;
const SCALAR_FADE_SHAPES: i32 = 10;
const SCALAR_PITCH_PRESERVE_WARP: i32 = 9;

fn core_mut(engine: &crate::AudioEngine) -> *mut crate::HirariUnifiedEngine {
    let core: *const crate::HirariUnifiedEngine = crate::get_unified_engine(engine);
    core as *mut crate::HirariUnifiedEngine
}

/// # Safety
/// `engine` must own a live unified engine (every `AudioEngine` does for its
/// whole lifetime) and the caller must have exclusive control-plane access:
/// this hands out a mutable view without proving exclusivity, so two overlapping
/// calls would alias. The engine is `!Send`/`!Sync` and every caller runs on the
/// session's owning thread; the audio callback reaches the graph through its
/// own driver-host pointer and never through this helper.
#[allow(clippy::mut_from_ref)]
unsafe fn pinned(engine: &crate::AudioEngine) -> core::pin::Pin<&mut crate::HirariUnifiedEngine> {
    unsafe { core::pin::Pin::new_unchecked(&mut *core_mut(engine)) }
}

pub(crate) fn host(engine: &crate::AudioEngine) -> *mut c_void {
    let core: *const crate::HirariUnifiedEngine = crate::get_unified_engine(engine);
    core as *mut c_void
}

/// Address of the Rust driver host the engine constructed, for the reads in
/// `audio_driver_view`. Zero means no host -- off macOS there is never one, and
/// on macOS it is the absent host the deleted C++ null guards named.
pub(crate) fn driver_host(engine: &crate::AudioEngine) -> usize {
    engine.audio_driver_host()
}

fn learn_state(engine: &crate::AudioEngine) -> *const c_void {
    let core: *const crate::HirariUnifiedEngine = crate::get_unified_engine(engine);
    unsafe { (*core).midi_learn_state() as *const c_void }
}

fn preview_state(engine: &crate::AudioEngine) -> *mut c_void {
    let core: *const crate::HirariUnifiedEngine = crate::get_unified_engine(engine);
    unsafe { (*core).preview_synth_state() as *mut c_void }
}

fn pdc_state(engine: &crate::AudioEngine) -> *const c_void {
    let core: *const crate::HirariUnifiedEngine = crate::get_unified_engine(engine);
    unsafe { (*core).pdc_state() as *const c_void }
}

fn preview_sampler(engine: &crate::AudioEngine) -> *const c_void {
    let core: *const crate::HirariUnifiedEngine = crate::get_unified_engine(engine);
    unsafe { (*core).preview_sampler() as *const c_void }
}

fn metronome(engine: &crate::AudioEngine) -> *mut c_void {
    let core: *const crate::HirariUnifiedEngine = crate::get_unified_engine(engine);
    unsafe { (*core).metronome_state() as *mut c_void }
}

fn routing_engine(engine: &crate::AudioEngine) -> *const c_void {
    let core: *const crate::HirariUnifiedEngine = crate::get_unified_engine(engine);
    unsafe { (*core).routing_engine_state() as *const c_void }
}

fn bytes(text: &str) -> *const u8 {
    text.as_ptr()
}

impl crate::AudioEngine {
    pub fn add_track(&self, t_type: u32) -> u32 {
        unsafe { hirari_track_add(host(self), t_type) }
    }

    pub fn remove_track(&self, id: u32) -> bool {
        unsafe { hirari_track_remove(host(self), id) }
    }

    /// Moves an existing track to `to_index` (0-based engine table index),
    /// clamped by the table, with one undo entry that restores the order.
    pub fn move_track(&self, id: u32, to_index: usize) -> bool {
        unsafe { hirari_track_move(host(self), id, to_index) }
    }

    pub fn duplicate_track(&self, id: u32) -> u32 {
        unsafe { hirari_track_duplicate(host(self), id) }
    }

    pub fn set_track_name(&self, id: u32, name: &str) -> bool {
        unsafe {
            control_edit_host::hirari_control_edit_rename_track(
                host(self),
                id,
                bytes(name),
                name.len(),
            )
        }
    }

    pub fn add_plugin(&self, tid: u32, plugin_type: u32) -> bool {
        unsafe { plugin_edit_host::hirari_plugin_edit_add(host(self), tid, plugin_type) }
    }

    /// Project-load variant: no undo entry and no structural rebuild per
    /// instance; the loader publishes one rebuild after hydration finishes.
    pub fn add_plugin_silent(&self, tid: u32, plugin_type: u32) -> bool {
        unsafe { plugin_edit_host::hirari_plugin_edit_add_silent(host(self), tid, plugin_type) }
    }

    pub fn remove_plugin(&self, tid: u32, plugin_index: u32) -> bool {
        unsafe { plugin_edit_host::hirari_plugin_edit_remove(host(self), tid, plugin_index) }
    }

    pub fn add_sandboxed_plugin(&self, tid: u32, path: &str) -> bool {
        unsafe {
            plugin_edit_host::hirari_plugin_edit_add_sandboxed(
                host(self),
                tid,
                bytes(path),
                path.len(),
            )
        }
    }

    /// Project-load variant: no undo entry and no structural rebuild per
    /// instance; the loader publishes one rebuild after hydration finishes.
    pub fn add_sandboxed_plugin_silent(&self, tid: u32, path: &str) -> bool {
        unsafe {
            plugin_edit_host::hirari_plugin_edit_add_sandboxed_silent(
                host(self),
                tid,
                bytes(path),
                path.len(),
            )
        }
    }

    pub fn set_phase_invert(&self, tid: u32, inverted: bool) -> bool {
        unsafe { hirari_routing_edit_set_phase_invert(host(self), tid, inverted) }
    }

    pub fn set_track_armed(&self, tid: u32, armed: bool) -> bool {
        unsafe { hirari_routing_edit_set_track_armed(host(self), tid, armed) }
    }

    pub fn set_track_delay_samples(&self, tid: u32, samples: u32) -> bool {
        unsafe { hirari_routing_edit_set_track_delay_samples(host(self), tid, samples) }
    }

    pub fn set_route(&self, source_id: u32, dest_id: u32, enabled: bool) -> bool {
        unsafe { hirari_routing_edit_set_route(host(self), source_id, dest_id, enabled) }
    }

    pub fn set_macro_value(&self, macro_index: u32, value: f32) {
        unsafe {
            control_edit_host::hirari_control_edit_set_macro_value(host(self), macro_index, value)
        }
    }

    pub fn get_vca_track_gain(&self, track_id: u32) -> f32 {
        hirari_vca_get_cumulative_gain(track_id)
    }

    pub fn clear_vca_groups(&self) {
        hirari_vca_clear()
    }

    pub fn set_expression_map_pro(&self, tid: u32, json: String) -> bool {
        unsafe {
            crate::expression_map_edit_host::hirari_expression_map_edit_set_pro(
                host(self),
                tid,
                bytes(&json),
                json.len(),
                self.undo_state() as *mut c_void,
                self.log_state() as *const c_void,
            )
        }
    }

    pub fn replace_region_audio(&self, tid: u32, rid: u32, path: &str) -> bool {
        unsafe {
            region_edit_host::hirari_region_edit_replace_audio(
                host(self),
                tid,
                rid,
                bytes(path),
                path.len(),
            )
        }
    }

    pub fn complete_region_import(&self, ticket: u64) -> u8 {
        unsafe { region_jobs::hirari_region_import_complete(host(self), ticket) }
    }

    pub fn move_region(&self, tid: u32, rid: u32, start: f64) -> bool {
        unsafe { region_edit_host::hirari_region_edit_move(host(self), tid, rid, start) }
    }

    pub fn move_region_sync_group(&self, tid: u32, rid: u32, start: f64) -> bool {
        unsafe { region_edit_host::hirari_region_edit_move_sync_group(host(self), tid, rid, start) }
    }

    pub fn remove_region(&self, tid: u32, rid: u32) -> bool {
        unsafe { region_edit_host::hirari_region_edit_remove(host(self), tid, rid) }
    }

    pub fn duplicate_region(&self, tid: u32, rid: u32, start_sample: u64) -> u32 {
        unsafe { region_edit_host::hirari_region_duplicate(host(self), tid, rid, start_sample) }
    }

    pub fn set_region_gain(&self, tid: u32, rid: u32, gain: f32) -> bool {
        self.set_region_scalar(tid, rid, SCALAR_CLIP_GAIN, gain, 0.0)
    }

    pub fn set_region_muted(&self, tid: u32, rid: u32, muted: bool) -> bool {
        self.set_region_scalar(tid, rid, SCALAR_MUTED, if muted { 1.0 } else { 0.0 }, 0.0)
    }

    pub fn set_region_locked(&self, tid: u32, rid: u32, locked: bool) -> bool {
        self.set_region_scalar(tid, rid, SCALAR_LOCKED, if locked { 1.0 } else { 0.0 }, 0.0)
    }

    pub fn set_region_fades(&self, tid: u32, rid: u32, fade_in: f32, fade_out: f32) -> bool {
        self.set_region_scalar(tid, rid, SCALAR_FADES, fade_in, fade_out)
    }

    pub fn set_region_fade_shapes(
        &self,
        tid: u32,
        rid: u32,
        fade_in_shape: u8,
        fade_out_shape: u8,
    ) -> bool {
        self.set_region_scalar(
            tid,
            rid,
            SCALAR_FADE_SHAPES,
            f32::from_bits(u32::from(fade_in_shape)),
            f32::from_bits(u32::from(fade_out_shape)),
        )
    }

    pub fn set_region_reverse(&self, tid: u32, rid: u32, reverse: bool) -> bool {
        self.set_region_scalar(
            tid,
            rid,
            SCALAR_REVERSE,
            if reverse { 1.0 } else { 0.0 },
            0.0,
        )
    }

    pub fn slip_region(&self, tid: u32, rid: u32, delta_samples: f64) -> bool {
        unsafe { region_edit_host::hirari_region_edit_slip(host(self), tid, rid, delta_samples) }
    }

    pub fn set_region_trim(&self, tid: u32, rid: u32, start_norm: f32, end_norm: f32) -> bool {
        unsafe {
            region_edit_host::hirari_region_edit_trim(host(self), tid, rid, start_norm, end_norm)
        }
    }

    pub fn set_region_name(&self, tid: u32, rid: u32, name: &str) -> bool {
        unsafe {
            region_edit_host::hirari_region_edit_name(
                host(self),
                tid,
                rid,
                name.as_ptr(),
                name.len(),
            )
        }
    }

    pub fn set_region_warp_ratio(&self, tid: u32, rid: u32, ratio: f64) -> bool {
        unsafe { region_edit_host::hirari_region_edit_warp_ratio(host(self), tid, rid, ratio) }
    }

    pub fn set_region_pitch_semitones(&self, tid: u32, rid: u32, semitones: f32) -> bool {
        self.set_region_scalar(tid, rid, SCALAR_PITCH_SEMITONES, semitones, 0.0)
    }

    pub fn set_region_loop_count(&self, tid: u32, rid: u32, count: u32) -> bool {
        self.set_region_scalar(tid, rid, SCALAR_LOOP_COUNT, f32::from_bits(count), 0.0)
    }

    pub fn set_region_sync_group(&self, tid: u32, rid: u32, group: u32) -> bool {
        self.set_region_scalar(tid, rid, SCALAR_SYNC_GROUP, f32::from_bits(group), 0.0)
    }

    pub fn clear_region_audio_note_segments(&self, tid: u32, rid: u32) -> bool {
        unsafe { region_edit_host::hirari_region_edit_note_clear(host(self), tid, rid) }
    }

    pub fn finalize_region_audio_note_analysis(&self, tid: u32, rid: u32) -> bool {
        unsafe { region_jobs::hirari_region_pitch_analysis_finalize(host(self), tid, rid) }
    }

    pub fn region_quantize_status(&self, tid: u32, rid: u32) -> u8 {
        unsafe { hirari_region_quantize_status(host(self), tid, rid) }
    }

    pub fn finalize_region_quantize(&self, tid: u32, rid: u32) -> bool {
        unsafe { hirari_region_finalize_quantize(host(self), tid, rid) }
    }

    pub fn get_region_source_frame_count(&self, tid: u32, rid: u32) -> u64 {
        unsafe { hirari_region_source_frame_count(host(self), tid, rid) }
    }

    pub fn get_region_sample_rate(&self, tid: u32, rid: u32) -> f64 {
        unsafe { hirari_region_source_sample_rate(host(self), tid, rid) }
    }

    pub fn get_region_channel_count(&self, tid: u32, rid: u32) -> u32 {
        unsafe { hirari_region_audio_channel_count(host(self), tid, rid) }
    }

    pub fn queue_region_import(&self, tid: u32, path: &str, start_sample: u64) -> u64 {
        unsafe {
            region_jobs::hirari_region_import_queue(
                host(self),
                tid,
                bytes(path),
                path.len(),
                start_sample,
            )
        }
    }

    pub fn set_plugin_parameter(
        &self,
        tid: u32,
        plugin_index: u32,
        parameter_id: u32,
        value: f32,
    ) -> bool {
        unsafe {
            plugin_edit_host::hirari_plugin_edit_set_parameter(
                host(self),
                tid,
                plugin_index,
                parameter_id,
                value,
            )
        }
    }

    pub fn set_plugin_parameter_without_undo(
        &self,
        tid: u32,
        plugin_index: u32,
        parameter_id: u32,
        value: f32,
    ) -> bool {
        unsafe {
            plugin_edit_host::hirari_plugin_edit_set_parameter_without_undo(
                host(self),
                tid,
                plugin_index,
                parameter_id,
                value,
            )
        }
    }

    pub fn bind_midi_cc_to_macro(
        &self,
        channel: u8,
        cc: u8,
        macro_index: u32,
        minimum: f32,
        maximum: f32,
        curve: f32,
        pickup: bool,
    ) -> bool {
        unsafe {
            control_edit_host::hirari_control_edit_bind_midi_cc(
                host(self),
                channel,
                cc as u16,
                macro_index,
                minimum,
                maximum,
                curve,
                pickup,
            )
        }
    }

    pub fn bind_midi_cc14_to_macro(
        &self,
        channel: u8,
        controller: u16,
        macro_index: u32,
        minimum: f32,
        maximum: f32,
        curve: f32,
        pickup: bool,
    ) -> bool {
        unsafe {
            control_edit_host::hirari_control_edit_bind_midi_cc14(
                host(self),
                channel,
                controller,
                macro_index,
                minimum,
                maximum,
                curve,
                pickup,
            )
        }
    }

    pub fn set_route_gain(&self, source_id: u32, dest_id: u32, gain: f32, enabled: bool) -> bool {
        unsafe { hirari_routing_edit_set_route_gain(host(self), source_id, dest_id, gain, enabled) }
    }

    pub fn set_send_route(
        &self,
        source_id: u32,
        dest_id: u32,
        gain: f32,
        pre_fader: bool,
        enabled: bool,
    ) -> bool {
        unsafe {
            hirari_routing_edit_set_send_route(
                host(self),
                source_id,
                dest_id,
                gain,
                pre_fader,
                enabled,
            )
        }
    }

    pub fn set_feedback_route(
        &self,
        source_id: u32,
        dest_id: u32,
        gain: f32,
        enabled: bool,
    ) -> bool {
        unsafe {
            hirari_routing_edit_set_feedback_route(host(self), source_id, dest_id, gain, enabled)
        }
    }

    pub fn set_region_pitch_preserve_warp(&self, tid: u32, rid: u32, enabled: bool) -> bool {
        self.set_region_scalar(
            tid,
            rid,
            SCALAR_PITCH_PRESERVE_WARP,
            if enabled { 1.0 } else { 0.0 },
            0.0,
        )
    }

    pub fn set_region_audio_note_segment(
        &self,
        tid: u32,
        rid: u32,
        start: f64,
        end: f64,
        pitch_cents: f64,
        formant_cents: f64,
    ) -> bool {
        unsafe {
            region_edit_host::hirari_region_edit_note_segment(
                host(self),
                tid,
                rid,
                start,
                end,
                pitch_cents,
                formant_cents,
            )
        }
    }

    pub fn set_region_audio_note_anchor(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        position: f64,
        pitch_cents: f64,
        formant_cents: f64,
    ) -> bool {
        unsafe {
            region_edit_host::hirari_region_edit_note_anchor(
                host(self),
                tid,
                rid,
                segment_start,
                position,
                pitch_cents,
                formant_cents,
            )
        }
    }

    pub fn set_region_audio_note_pitch_anchor(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        position: f64,
        pitch_cents: f64,
    ) -> bool {
        unsafe {
            region_edit_host::hirari_region_edit_note_pitch_anchor(
                host(self),
                tid,
                rid,
                segment_start,
                position,
                pitch_cents,
            )
        }
    }

    pub fn set_region_audio_note_formant_anchor(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        position: f64,
        formant_cents: f64,
    ) -> bool {
        unsafe {
            region_edit_host::hirari_region_edit_note_formant_anchor(
                host(self),
                tid,
                rid,
                segment_start,
                position,
                formant_cents,
            )
        }
    }

    pub fn move_region_audio_note_anchor(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        old_position: f64,
        new_position: f64,
        value_cents: f64,
        edit_formant: bool,
    ) -> bool {
        unsafe {
            region_edit_host::hirari_region_edit_note_move_anchor(
                host(self),
                tid,
                rid,
                segment_start,
                old_position,
                new_position,
                value_cents,
                edit_formant,
            )
        }
    }

    pub fn quantize_region_audio_note_pitch(
        &self,
        tid: u32,
        rid: u32,
        root_note: i32,
        scale_mask: u16,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_quantize(
                host(self),
                tid,
                rid,
                root_note,
                scale_mask,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn shift_region_audio_note_pitch(
        &self,
        tid: u32,
        rid: u32,
        delta_cents: f64,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_shift_pitch(
                host(self),
                tid,
                rid,
                delta_cents,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn shift_region_audio_note_segment_pitch(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        delta_cents: f64,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_shift_segment_pitch(
                host(self),
                tid,
                rid,
                segment_start,
                delta_cents,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn shift_region_audio_note_selected_pitch(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
        delta_cents: f64,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_shift_selected_segment_pitch(
                host(self),
                tid,
                rid,
                if segment_starts.is_empty() {
                    std::ptr::null()
                } else {
                    segment_starts.as_ptr()
                },
                segment_starts.len(),
                delta_cents,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn reset_region_audio_note_segment(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_reset_segment(
                host(self),
                tid,
                rid,
                segment_start,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn reset_region_audio_note_selected_segment(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_reset_selected_segment(
                host(self),
                tid,
                rid,
                if segment_starts.is_empty() {
                    std::ptr::null()
                } else {
                    segment_starts.as_ptr()
                },
                segment_starts.len(),
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn reset_region_audio_note_segments(&self, tid: u32, rid: u32) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_reset_segments(
                host(self),
                tid,
                rid,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn reset_region_audio_note_segment_pitch(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_reset_segment_pitch(
                host(self),
                tid,
                rid,
                segment_start,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn reset_region_audio_note_selected_segment_pitch(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_reset_selected_segment_pitch(
                host(self),
                tid,
                rid,
                if segment_starts.is_empty() {
                    std::ptr::null()
                } else {
                    segment_starts.as_ptr()
                },
                segment_starts.len(),
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn reset_region_audio_note_segment_formant(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_reset_segment_formant(
                host(self),
                tid,
                rid,
                segment_start,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn reset_region_audio_note_selected_segment_formant(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_reset_selected_segment_formant(
                host(self),
                tid,
                rid,
                if segment_starts.is_empty() {
                    std::ptr::null()
                } else {
                    segment_starts.as_ptr()
                },
                segment_starts.len(),
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn reset_region_audio_note_segments_pitch(&self, tid: u32, rid: u32) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_reset_segments_pitch(
                host(self),
                tid,
                rid,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn reset_region_audio_note_segments_formant(&self, tid: u32, rid: u32) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_reset_segments_formant(
                host(self),
                tid,
                rid,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn shift_region_audio_note_segment_formant(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        delta_cents: f64,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_shift_segment_formant(
                host(self),
                tid,
                rid,
                segment_start,
                delta_cents,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn shift_region_audio_note_selected_formant(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
        delta_cents: f64,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_shift_selected_segment_formant(
                host(self),
                tid,
                rid,
                if segment_starts.is_empty() {
                    std::ptr::null()
                } else {
                    segment_starts.as_ptr()
                },
                segment_starts.len(),
                delta_cents,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn shift_region_audio_note_formant(
        &self,
        tid: u32,
        rid: u32,
        delta_cents: f64,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_shift_formant(
                host(self),
                tid,
                rid,
                delta_cents,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn snap_region_audio_note_anchor_positions(
        &self,
        tid: u32,
        rid: u32,
        plan: &[(f64, f64, f64)],
    ) -> Option<usize> {
        let flat: Vec<f64> = plan.iter().flat_map(|(a, b, c)| [*a, *b, *c]).collect();
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_snap_anchor_positions(
                host(self),
                tid,
                rid,
                if flat.is_empty() {
                    std::ptr::null()
                } else {
                    flat.as_ptr()
                },
                plan.len(),
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn replace_region_audio_note_segments_edit(
        &self,
        tid: u32,
        rid: u32,
        segments: &[crate::ffi::NativeNoteSegment],
    ) -> bool {
        let flat: Vec<f64> = segments
            .iter()
            .flat_map(|s| {
                [
                    s.startSeconds,
                    s.endSeconds,
                    s.detectedPitchCents,
                    s.pitchOffsetCents,
                    s.formantOffsetCents,
                ]
            })
            .collect();
        unsafe {
            region_edit_host::hirari_region_edit_note_replace_segments(
                host(self),
                tid,
                rid,
                if flat.is_empty() {
                    std::ptr::null()
                } else {
                    flat.as_ptr()
                },
                segments.len(),
            )
        }
    }

    /// Read-only VariAudio segment snapshot as
    /// `(start_seconds, end_seconds, detected_pitch_cents, pitch_offset_cents)`
    /// tuples in store order. Empty when the region has no segments.
    pub fn region_audio_note_segments(&self, tid: u32, rid: u32) -> Vec<(f64, f64, f64, f64)> {
        let mut count = 0usize;
        let _ = unsafe {
            region_edit_host::hirari_region_edit_note_segments_snapshot(
                host(self),
                tid,
                rid,
                std::ptr::null_mut(),
                0,
                &mut count,
            )
        };
        if count == 0 || count > 8192 {
            return Vec::new();
        }
        let mut values = vec![0.0f64; count * 4];
        let mut written = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_segments_snapshot(
                host(self),
                tid,
                rid,
                values.as_mut_ptr(),
                values.len(),
                &mut written,
            )
        };
        if !applied || written != count {
            return Vec::new();
        }
        values
            .chunks_exact(4)
            .map(|chunk| (chunk[0], chunk[1], chunk[2], chunk[3]))
            .collect()
    }

    /// Read-only anchor snapshot for one segment as
    /// `(position_seconds, pitch_cents, formant_cents)` triples in
    /// store order. Empty when the segment is unknown or unanchored.
    pub fn region_audio_note_segment_anchors(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> Vec<(f64, f64, f64)> {
        let mut count = 0usize;
        let _ = unsafe {
            region_edit_host::hirari_region_edit_note_segment_anchors_snapshot(
                host(self),
                tid,
                rid,
                segment_start,
                std::ptr::null_mut(),
                0,
                &mut count,
            )
        };
        if count == 0 || count > 8192 {
            return Vec::new();
        }
        let mut values = vec![0.0f64; count * 3];
        let mut written = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_segment_anchors_snapshot(
                host(self),
                tid,
                rid,
                segment_start,
                values.as_mut_ptr(),
                values.len(),
                &mut written,
            )
        };
        if !applied || written != count {
            return Vec::new();
        }
        values
            .chunks_exact(3)
            .map(|chunk| (chunk[0], chunk[1], chunk[2]))
            .collect()
    }

    pub fn duplicate_region_audio_note_segment(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        new_start: f64,
    ) -> bool {
        unsafe {
            region_edit_host::hirari_region_edit_note_duplicate_segment(
                host(self),
                tid,
                rid,
                segment_start,
                new_start,
            )
        }
    }

    pub fn duplicate_region_audio_note_selected_segments(
        &self,
        tid: u32,
        rid: u32,
        specs: &[(f64, f64)],
    ) -> Option<usize> {
        let flat: Vec<f64> = specs.iter().flat_map(|(a, b)| [*a, *b]).collect();
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_duplicate_selected(
                host(self),
                tid,
                rid,
                if flat.is_empty() {
                    std::ptr::null()
                } else {
                    flat.as_ptr()
                },
                specs.len(),
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn move_region_audio_note_segment(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        delta_seconds: f64,
    ) -> bool {
        unsafe {
            region_edit_host::hirari_region_edit_note_move_segment(
                host(self),
                tid,
                rid,
                segment_start,
                delta_seconds,
            )
        }
    }

    pub fn move_region_audio_note_selected_segments(
        &self,
        tid: u32,
        rid: u32,
        plan: &[(f64, f64, f64)],
    ) -> Option<usize> {
        let flat: Vec<f64> = plan.iter().flat_map(|(a, b, c)| [*a, *b, *c]).collect();
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_move_selected(
                host(self),
                tid,
                rid,
                if flat.is_empty() {
                    std::ptr::null()
                } else {
                    flat.as_ptr()
                },
                plan.len(),
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn trim_region_audio_note_segment(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        new_start: f64,
        new_end: f64,
    ) -> bool {
        self.quantize_region_audio_note_timing(tid, rid, &[(segment_start, new_start, new_end)])
            == Some(1)
    }

    pub fn quantize_region_audio_note_timing(
        &self,
        tid: u32,
        rid: u32,
        plan: &[(f64, f64, f64)],
    ) -> Option<usize> {
        let flat: Vec<f64> = plan.iter().flat_map(|(a, b, c)| [*a, *b, *c]).collect();
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_quantize_timing(
                host(self),
                tid,
                rid,
                if flat.is_empty() {
                    std::ptr::null()
                } else {
                    flat.as_ptr()
                },
                plan.len(),
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn quantize_region_audio_note_segment_anchors(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        root_note: i32,
        scale_mask: u16,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_quantize_segment_anchors(
                host(self),
                tid,
                rid,
                segment_start,
                root_note,
                scale_mask,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn quantize_region_audio_note_segment_pitch(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        root_note: i32,
        scale_mask: u16,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_quantize_segment_pitch(
                host(self),
                tid,
                rid,
                segment_start,
                root_note,
                scale_mask,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn quantize_region_audio_note_selected_pitch(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
        root_note: i32,
        scale_mask: u16,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_quantize_selected_pitch(
                host(self),
                tid,
                rid,
                if segment_starts.is_empty() {
                    std::ptr::null()
                } else {
                    segment_starts.as_ptr()
                },
                segment_starts.len(),
                root_note,
                scale_mask,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn quantize_region_audio_note_selected_anchors(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
        root_note: i32,
        scale_mask: u16,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_quantize_selected_anchors(
                host(self),
                tid,
                rid,
                if segment_starts.is_empty() {
                    std::ptr::null()
                } else {
                    segment_starts.as_ptr()
                },
                segment_starts.len(),
                root_note,
                scale_mask,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn quantize_region_audio_note_anchors(
        &self,
        tid: u32,
        rid: u32,
        root_note: i32,
        scale_mask: u16,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_quantize_anchors(
                host(self),
                tid,
                rid,
                root_note,
                scale_mask,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn remove_region_audio_note_anchor(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        position_seconds: f64,
    ) -> bool {
        unsafe {
            region_edit_host::hirari_region_edit_note_remove_anchor(
                host(self),
                tid,
                rid,
                segment_start,
                position_seconds,
            )
        }
    }

    pub fn set_region_audio_note_segment_formant_target(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        target_cents: f64,
    ) -> bool {
        unsafe {
            region_edit_host::hirari_region_edit_note_set_formant_target(
                host(self),
                tid,
                rid,
                segment_start,
                target_cents,
            )
        }
    }

    pub fn set_region_audio_note_selected_formant_target(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
        target_cents: f64,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_set_selected_formant_target(
                host(self),
                tid,
                rid,
                if segment_starts.is_empty() {
                    std::ptr::null()
                } else {
                    segment_starts.as_ptr()
                },
                segment_starts.len(),
                target_cents,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn set_region_audio_note_segment_pitch_target(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        target_pitch: f64,
    ) -> bool {
        unsafe {
            region_edit_host::hirari_region_edit_note_set_pitch_target(
                host(self),
                tid,
                rid,
                segment_start,
                target_pitch,
            )
        }
    }

    pub fn set_region_audio_note_selected_pitch_target(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
        target_pitch: f64,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_set_selected_pitch_target(
                host(self),
                tid,
                rid,
                if segment_starts.is_empty() {
                    std::ptr::null()
                } else {
                    segment_starts.as_ptr()
                },
                segment_starts.len(),
                target_pitch,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn scale_region_audio_note_formant_deviations(
        &self,
        tid: u32,
        rid: u32,
        factor: f64,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_scale_formant(
                host(self),
                tid,
                rid,
                factor,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn scale_region_audio_note_pitch_deviations(
        &self,
        tid: u32,
        rid: u32,
        factor: f64,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_scale_pitch(
                host(self),
                tid,
                rid,
                factor,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn scale_region_audio_note_segment_pitch_deviations(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        factor: f64,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_scale_segment_pitch(
                host(self),
                tid,
                rid,
                segment_start,
                factor,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn scale_region_audio_note_selected_pitch_deviations(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
        factor: f64,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_scale_selected_pitch(
                host(self),
                tid,
                rid,
                if segment_starts.is_empty() {
                    std::ptr::null()
                } else {
                    segment_starts.as_ptr()
                },
                segment_starts.len(),
                factor,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn scale_region_audio_note_segment_formant_deviations(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        factor: f64,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_scale_segment_formant(
                host(self),
                tid,
                rid,
                segment_start,
                factor,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn scale_region_audio_note_selected_formant_deviations(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
        factor: f64,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_scale_selected_formant(
                host(self),
                tid,
                rid,
                if segment_starts.is_empty() {
                    std::ptr::null()
                } else {
                    segment_starts.as_ptr()
                },
                segment_starts.len(),
                factor,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn smooth_region_audio_note_formant(&self, tid: u32, rid: u32) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_smooth_formant(
                host(self),
                tid,
                rid,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn flatten_region_audio_note_formant(&self, tid: u32, rid: u32) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_flatten_formant(
                host(self),
                tid,
                rid,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn flatten_region_audio_note_pitch(&self, tid: u32, rid: u32) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_flatten(host(self), tid, rid, &mut changed)
        };
        applied.then_some(changed)
    }

    pub fn smooth_region_audio_note_pitch(&self, tid: u32, rid: u32) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_smooth(host(self), tid, rid, &mut changed)
        };
        applied.then_some(changed)
    }

    pub fn smooth_region_audio_note_segment_pitch(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_smooth_segment_pitch(
                host(self),
                tid,
                rid,
                segment_start,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn smooth_region_audio_note_selected_pitch(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_smooth_selected_pitch(
                host(self),
                tid,
                rid,
                if segment_starts.is_empty() {
                    std::ptr::null()
                } else {
                    segment_starts.as_ptr()
                },
                segment_starts.len(),
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn smooth_region_audio_note_segment_formant(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_smooth_segment_formant(
                host(self),
                tid,
                rid,
                segment_start,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn smooth_region_audio_note_selected_formant(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_smooth_selected_formant(
                host(self),
                tid,
                rid,
                if segment_starts.is_empty() {
                    std::ptr::null()
                } else {
                    segment_starts.as_ptr()
                },
                segment_starts.len(),
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn flatten_region_audio_note_segment_pitch(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_flatten_segment_pitch(
                host(self),
                tid,
                rid,
                segment_start,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn flatten_region_audio_note_selected_pitch(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_flatten_selected_pitch(
                host(self),
                tid,
                rid,
                if segment_starts.is_empty() {
                    std::ptr::null()
                } else {
                    segment_starts.as_ptr()
                },
                segment_starts.len(),
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn flatten_region_audio_note_segment_formant(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_flatten_segment_formant(
                host(self),
                tid,
                rid,
                segment_start,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn flatten_region_audio_note_selected_formant(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_flatten_selected_formant(
                host(self),
                tid,
                rid,
                if segment_starts.is_empty() {
                    std::ptr::null()
                } else {
                    segment_starts.as_ptr()
                },
                segment_starts.len(),
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn join_region_audio_note_segment(&self, tid: u32, rid: u32, segment_start: f64) -> bool {
        unsafe {
            region_edit_host::hirari_region_edit_note_join(host(self), tid, rid, segment_start)
        }
    }

    pub fn join_region_audio_note_selected_segments(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_join_selected(
                host(self),
                tid,
                rid,
                if segment_starts.is_empty() {
                    std::ptr::null()
                } else {
                    segment_starts.as_ptr()
                },
                segment_starts.len(),
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn split_region_audio_note_segment(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        at_seconds: f64,
    ) -> bool {
        unsafe {
            region_edit_host::hirari_region_edit_note_split(
                host(self),
                tid,
                rid,
                segment_start,
                at_seconds,
            )
        }
    }

    pub fn split_region_audio_note_selected_segments(
        &self,
        tid: u32,
        rid: u32,
        specs: &[(f64, f64)],
    ) -> Option<usize> {
        let flat: Vec<f64> = specs.iter().flat_map(|(a, b)| [*a, *b]).collect();
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_split_selected(
                host(self),
                tid,
                rid,
                if flat.is_empty() {
                    std::ptr::null()
                } else {
                    flat.as_ptr()
                },
                specs.len(),
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn warp_region_audio_note_segment(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        new_start: f64,
        new_end: f64,
    ) -> bool {
        unsafe {
            region_edit_host::hirari_region_edit_note_warp(
                host(self),
                tid,
                rid,
                segment_start,
                new_start,
                new_end,
            )
        }
    }

    pub fn warp_region_audio_note_selected_segments(
        &self,
        tid: u32,
        rid: u32,
        specs: &[(f64, f64, f64)],
    ) -> Option<usize> {
        let flat: Vec<f64> = specs.iter().flat_map(|(a, b, c)| [*a, *b, *c]).collect();
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_warp_selected(
                host(self),
                tid,
                rid,
                if flat.is_empty() {
                    std::ptr::null()
                } else {
                    flat.as_ptr()
                },
                specs.len(),
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn remove_region_audio_note_segment(&self, tid: u32, rid: u32, segment_start: f64) -> bool {
        unsafe {
            region_edit_host::hirari_region_edit_note_remove(host(self), tid, rid, segment_start)
        }
    }

    pub fn start_region_audio_note_analysis(&self, tid: u32, rid: u32, sample_rate: f64) -> bool {
        unsafe {
            region_jobs::hirari_region_pitch_analysis_start(host(self), tid, rid, sample_rate)
        }
    }

    pub fn region_audio_note_analysis_status(&self, tid: u32, rid: u32) -> u8 {
        unsafe { region_jobs::hirari_region_pitch_analysis_status(host(self), tid, rid) }
    }

    pub fn align_regions_to_reference(
        &self,
        reference_tid: u32,
        reference_rid: u32,
        target_tids: &[u32],
        target_rids: &[u32],
    ) -> bool {
        if target_tids.is_empty()
            || target_tids.len() != target_rids.len()
            || target_tids.len() > 32
        {
            return false;
        }
        let targets: Vec<HirariRegionAlignmentTargetId> = target_tids
            .iter()
            .zip(target_rids)
            .map(|(&track_id, &region_id)| HirariRegionAlignmentTargetId {
                track_id,
                region_id,
            })
            .collect();
        unsafe {
            crate::region_time_jobs::hirari_region_align_to_reference(
                host(self),
                reference_tid,
                reference_rid,
                targets.as_ptr(),
                targets.len(),
            )
        }
    }

    pub fn region_alignment_status(&self, reference_tid: u32, reference_rid: u32) -> u8 {
        unsafe {
            crate::region_time_jobs::hirari_region_alignment_status(
                host(self),
                reference_tid,
                reference_rid,
            )
        }
    }

    pub fn finalize_region_alignment(&self, reference_tid: u32, reference_rid: u32) -> bool {
        unsafe {
            crate::region_time_jobs::hirari_region_finalize_alignment(
                host(self),
                reference_tid,
                reference_rid,
            )
        }
    }

    pub fn quantize_region_sync_group(
        &self,
        tid: u32,
        rid: u32,
        strength: f32,
        grid_beats: f64,
        swing: f32,
    ) -> bool {
        unsafe {
            crate::region_time_jobs::hirari_region_quantize_sync_group(
                host(self),
                tid,
                rid,
                strength,
                grid_beats,
                swing,
            )
        }
    }

    pub fn quantize_region_sync_group_groove(
        &self,
        tid: u32,
        rid: u32,
        strength: f32,
        grid_beats: f64,
        groove_points: &[crate::audio_quantizer::HirariAudioQuantizerGroovePoint],
        groove_length_beats: f64,
    ) -> bool {
        unsafe {
            crate::region_time_jobs::hirari_region_quantize_sync_group_groove(
                host(self),
                tid,
                rid,
                strength,
                grid_beats,
                groove_points.as_ptr(),
                groove_points.len(),
                groove_length_beats,
            )
        }
    }

    pub fn quantize_region_sync_group_hitpoints(
        &self,
        tid: u32,
        rid: u32,
        strength: f32,
        grid_beats: f64,
        swing: f32,
        hitpoints: &[u64],
    ) -> bool {
        unsafe {
            crate::region_time_jobs::hirari_region_quantize_sync_group_hitpoints(
                host(self),
                tid,
                rid,
                strength,
                grid_beats,
                swing,
                hitpoints.as_ptr(),
                hitpoints.len(),
            )
        }
    }

    pub fn set_expression_map(
        &self,
        tid: u32,
        packed: Vec<u32>,
        json: String,
        articulation_id: u32,
    ) -> bool {
        unsafe {
            crate::expression_map_edit_host::hirari_expression_map_edit_set(
                host(self),
                tid,
                packed.as_ptr(),
                packed.len(),
                bytes(&json),
                json.len(),
                articulation_id,
                self.undo_state() as *mut c_void,
                self.log_state() as *const c_void,
            )
        }
    }

    fn set_region_scalar(&self, tid: u32, rid: u32, field: i32, a: f32, b: f32) -> bool {
        unsafe { region_edit_host::hirari_region_edit_scalar(host(self), tid, rid, field, a, b) }
    }
}

/// Rust hands out owned float buffers; copying and releasing one here keeps the
/// single decoder path in Rust instead of keeping a C++ mirror of it.
#[path = "audio_engine_delegate_mixer_ext.rs"]
mod mixer_ext;
