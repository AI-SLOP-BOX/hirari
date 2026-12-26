

/// The manual delay a freeze render starts from for one source track:
/// its delay-automation lane evaluated at render position 0, or
/// `base_delay_samples` (the runtime's current atomic) when the lane is
/// empty or absent.
///
/// This is the same sampling the offline fanout applies per sub-chunk —
/// `process_accumulated` at playhead 0 runs `update_delay_automation(0)`
/// into the atomic, and the fanout then passes that atomic as the send
/// kernel's additional delay — evaluated here at build time so the
/// settled seed total matches the first sub-chunk's requested total.
/// The live atomic instead holds the lane value at the last live
/// playhead (or the base manual delay when no lane exists), which
/// differs from the value at 0 whenever automation moved the delay
/// between position 0 and the current playhead; seeding from it made
/// the first sub-chunk run a spurious ≤64-sample crossfade from the
/// stale total to the render-start total. The evaluation uses a local
/// hint cursor, never the store's live hint, so seeding does not move
/// the live automation scan position (the evaluator's binary-search
/// fallback would make either cursor correct, but the live one is not
/// this render's to move).
fn manual_delay_at_render_start(base_delay_samples: u32, automation: *mut c_void) -> u32 {
    if automation.is_null() {
        return base_delay_samples;
    }
    let mut count = 0usize;
    let points = unsafe {
        crate::track_automation_store::hirari_track_automation_store_points(
            automation,
            TRACK_DELAY_AUTOMATION_KIND,
            &mut count,
        )
    };
    if points.is_null() || count == 0 {
        return base_delay_samples;
    }
    let mut hint = 0usize;
    let normalized = unsafe {
        crate::realtime_automation::hirari_realtime_automation_evaluate(
            points.cast(),
            count,
            0.0,
            &mut hint,
        )
    };
    delay_samples_from_normalized(normalized)
}include!("candidate_track_ids.rs");
include!("publish_silent_sidechain_source.rs");


/// Copies one runtime tap into owned planes (the common window only).
fn freeze_copy_tap(tap: Option<crate::track_runtime::Tap>, left: &mut [f32], right: &mut [f32]) {
    if let Some(tap) = tap {
        let count = left.len().min(right.len());
        unsafe {
            ptr::copy_nonoverlapping(tap.left, left.as_mut_ptr(), count);
            ptr::copy_nonoverlapping(tap.right, right.as_mut_ptr(), count);
        }
    }
}

/// Sums `source * gain` into the destination planes, sanitizing
/// non-finite source samples to silence (the bus accumulate kernel's
/// rule) so a corrupt plane can never poison the destination block.
fn freeze_sum_into(
    dest_left: &mut [f32],
    dest_right: &mut [f32],
    source_left: &[f32],
    source_right: &[f32],
    gain: f32,
) {
    if !gain.is_finite() {
        return;
    }
    let frames = dest_left
        .len()
        .min(dest_right.len())
        .min(source_left.len())
        .min(source_right.len());
    for index in 0..frames {
        if source_left[index].is_finite() {
            dest_left[index] += source_left[index] * gain;
        }
        if source_right[index].is_finite() {
            dest_right[index] += source_right[index] * gain;
        }
    }
}

#[cfg(test)]
mod freeze_sidechain_order_tests {
    use super::{dependency_order, sidechain_render_order};
    use std::collections::HashMap;

    fn edges(pairs: &[(u32, &[u32])]) -> HashMap<u32, Vec<u32>> {
        pairs
            .iter()
            .map(|(dest, sources)| (*dest, sources.to_vec()))
            .collect()
    }

    #[test]
    fn deepest_sources_render_first() {
        // target <- a <- b: b must publish before a's chain reads it.
        let order = sidechain_render_order(
            &[10, 20],
            &edges(&[(1, &[10]), (10, &[20]), (20, &[])]),
            1,
        );
        assert_eq!(order, vec![20, 10]);
    }

    #[test]
    fn shared_sources_render_once_before_every_consumer() {
        // Diamond: target <- a, target <- b, a <- c, b <- c.
        let order = sidechain_render_order(
            &[10, 20, 30],
            &edges(&[(1, &[10, 20]), (10, &[30]), (20, &[30]), (30, &[])]),
            1,
        );
        assert_eq!(order.len(), 3);
        assert_eq!(order[0], 30, "the shared source renders first");
        assert!(order.contains(&10) && order.contains(&20));
    }

    #[test]
    fn cycles_fall_back_to_discovery_order_without_dropping_sources() {
        // Registration rejects cycles, but a gate-only manual link could
        // form one: nothing is ready, so both survive in discovery order.
        let order = sidechain_render_order(&[10, 20], &edges(&[(1, &[10]), (10, &[20]), (20, &[10])]), 1);
        assert_eq!(order, vec![10, 20]);
    }

    #[test]
    fn no_links_render_nothing() {
        assert!(sidechain_render_order(&[], &edges(&[(1, &[])]), 1).is_empty());
    }

    #[test]
    fn routed_contributors_render_before_the_source_they_feed() {
        // Participant walk: feeder <- mid <- source, each feeding the next.
        let order = dependency_order(
            &[10, 20, 30],
            &edges(&[(10, &[20]), (20, &[30]), (30, &[])]),
            &[],
        );
        assert_eq!(order, vec![30, 20, 10]);
    }

    #[test]
    fn routed_cycles_fall_back_to_discovery_order_without_dropping_nodes() {
        // bus_a <-> bus_b sends: neither is ready first, both survive in
        // discovery order (the walk is bounded by the visited set).
        let order = dependency_order(
            &[10, 20],
            &edges(&[(10, &[20]), (20, &[10])]),
            &[],
        );
        assert_eq!(order, vec![10, 20]);
    }

    #[test]
    fn detector_and_routed_edges_compose_in_one_order() {
        // source(10) reads detector 20 and routed feeder 30; 20 is fed
        // by routed 30 too. Everything upstream of 10 renders first.
        let order = dependency_order(
            &[10, 20, 30],
            &edges(&[(10, &[20, 30]), (20, &[30]), (30, &[])]),
            &[],
        );
        assert_eq!(order, vec![30, 20, 10]);
    }
}

#[cfg(test)]
mod freeze_send_pdc_seed_tests {
    use super::{delay_samples_from_normalized, manual_delay_at_render_start};
    use crate::track_automation_store::{
        hirari_track_automation_store_create, hirari_track_automation_store_destroy,
        hirari_track_automation_store_hint, hirari_track_automation_store_set_points,
        AutomationPoint, KIND_TRACK_DELAY,
    };

    /// A real automation store carrying `points` on the delay lane.
    /// The caller destroys it with [`destroy_store`].
    fn store_with_delay_lane(points: &[(f64, f32)]) -> *mut std::ffi::c_void {
        let store = hirari_track_automation_store_create();
        assert!(!store.is_null());
        let lane: Vec<AutomationPoint> = points
            .iter()
            .map(|&(time, value)| AutomationPoint {
                time,
                value,
                curve: 0.0,
            })
            .collect();
        unsafe {
            hirari_track_automation_store_set_points(
                store,
                KIND_TRACK_DELAY,
                lane.as_ptr(),
                lane.len(),
            )
        };
        store
    }

    fn destroy_store(store: *mut std::ffi::c_void) {
        unsafe { hirari_track_automation_store_destroy(store) };
    }

    /// The normalized lane value that maps to exactly `samples` manual
    /// delay samples under `delay_samples_from_normalized` (an exact
    /// binary fraction for the small counts used here).
    fn normalized(samples: u32) -> f32 {
        samples as f32 / 8192.0
    }

    #[test]
    fn render_start_delay_uses_lane_value_at_zero_not_the_live_atomic() {
        // Lane: 3 samples at position 0, 11 samples by sample 8192. The
        // live atomic at freeze-build time holds the value at the current
        // playhead (11 here); the seed must use the position-0 value (3),
        // which is what the first freeze sub-chunk's fanout will pass.
        let store = store_with_delay_lane(&[(0.0, normalized(3)), (8192.0, normalized(11))]);
        // The live hint cursor must not move: seeding evaluates with a
        // local cursor, never the store's.
        let hint = unsafe { hirari_track_automation_store_hint(store, KIND_TRACK_DELAY) };
        assert!(!hint.is_null());
        unsafe { *hint = 1 };
        let at_start = manual_delay_at_render_start(11, store);
        let live_hint_after = unsafe { *hint };
        destroy_store(store);
        assert_eq!(at_start, 3, "seed delay is the lane value at position 0");
        assert_eq!(live_hint_after, 1, "seeding must not move the live hint");
    }

    #[test]
    fn render_start_delay_holds_first_point_before_the_lane_starts() {
        // A lane whose first point sits after 0 evaluates at 0 to that
        // first value — exactly what update_delay_automation(0) stores
        // on the first freeze block.
        let store = store_with_delay_lane(&[(1000.0, normalized(5)), (2000.0, normalized(9))]);
        let at_start = manual_delay_at_render_start(9, store);
        destroy_store(store);
        assert_eq!(at_start, 5);
    }

    #[test]
    fn render_start_delay_without_a_lane_is_the_base_delay_unchanged() {
        // No-automation case: the seed read is byte-identical to the old
        // live-atomic read, for an empty lane and for a missing store.
        let store = hirari_track_automation_store_create();
        assert!(!store.is_null());
        let from_empty_lane = manual_delay_at_render_start(7, store);
        destroy_store(store);
        assert_eq!(from_empty_lane, 7);
        assert_eq!(
            manual_delay_at_render_start(7, std::ptr::null_mut()),
            7,
            "a missing automation store falls back to the base delay"
        );
    }

    #[test]
    fn normalized_delay_mapping_matches_the_runtime_scaling() {
        assert_eq!(delay_samples_from_normalized(0.0), 0);
        assert_eq!(delay_samples_from_normalized(normalized(3)), 3);
        assert_eq!(delay_samples_from_normalized(1.0), 8192);
        assert_eq!(delay_samples_from_normalized(2.0), 8192, "clamped above 1");
        assert_eq!(delay_samples_from_normalized(-1.0), 0, "clamped below 0");
    }

    /// Processes one block through a send-PDC kernel and returns its
    /// output planes (mirrors the freeze fanout's kernel call).
    fn process_block(
        handle: *mut std::ffi::c_void,
        input_left: &[f32],
        input_right: &[f32],
        additional_delay: u32,
    ) -> (Vec<f32>, Vec<f32>) {
        let mut output_left = vec![0.0; input_left.len()];
        let mut output_right = vec![0.0; input_right.len()];
        assert!(unsafe {
            crate::routing_graph_pdc::hirari_send_pdc_process(
                handle,
                input_left.as_ptr(),
                input_right.as_ptr(),
                output_left.as_mut_ptr(),
                output_right.as_mut_ptr(),
                input_left.len() as u32,
                additional_delay,
                1.0,
            )
        });
        (output_left, output_right)
    }

    #[test]
    fn first_freeze_sub_chunk_runs_settled_when_live_delay_moved_since_zero() {
        // Round-34 P3-8: the source's delay lane reads 11 samples at the
        // live playhead but 3 at render position 0. Seeding the
        // freeze-local kernel with the render-start manual delay (3)
        // settles it at requested 5 + 3 = 8, so the first sub-chunk —
        // whose fanout passes the post-process position-0 delay (3) —
        // runs with no crossfade and sample-equals a settled reference.
        let store = store_with_delay_lane(&[(0.0, normalized(3)), (8192.0, normalized(11))]);
        let manual_at_start = manual_delay_at_render_start(11, store);
        destroy_store(store);
        assert_eq!(manual_at_start, 3);

        let input_left: Vec<f32> = (0..64).map(|t| t as f32 * 0.01 - 0.3).collect();
        let input_right: Vec<f32> = (0..64).map(|t| 0.25 - t as f32 * 0.005).collect();

        // Reference: a kernel seeded settled at the same render-start
        // total, driven with the same first-block additional delay.
        let reference = crate::routing_graph_pdc::hirari_send_pdc_create();
        assert!(!reference.is_null());
        unsafe {
            crate::routing_graph_pdc::send_pdc_seed_settled(reference, 5, manual_at_start);
        }
        let (expected_left, expected_right) =
            process_block(reference, &input_left, &input_right, manual_at_start);
        // The settled reference is the plain 8-sample delay: silence
        // before sample 8, no dry crossfade leak in the head.
        for t in 0..64 {
            let expected = if t >= 8 { input_left[t - 8] } else { 0.0 };
            assert_eq!(expected_left[t], expected, "reference left at {t}");
            assert_eq!(
                expected_right[t],
                if t >= 8 { input_right[t - 8] } else { 0.0 },
                "reference right at {t}"
            );
        }
        unsafe { crate::routing_graph_pdc::hirari_send_pdc_destroy(reference) };

        // The freeze seed under test: same settle, then the first
        // sub-chunk exactly as the fanout drives it (additional delay =
        // the source's post-process delay at position 0).
        let seeded = crate::routing_graph_pdc::hirari_send_pdc_create();
        assert!(!seeded.is_null());
        unsafe {
            crate::routing_graph_pdc::send_pdc_seed_settled(seeded, 5, manual_at_start);
        }
        let snapshot_before = unsafe {
            crate::routing_graph_pdc::send_pdc_kernel_snapshot(seeded)
        }
        .expect("fresh kernel snapshot");
        assert_eq!(snapshot_before.active, 8, "seeded active == requested total");
        assert_eq!(snapshot_before.previous, 8);
        assert_eq!(snapshot_before.transition_remaining, 0);

        let (left, right) = process_block(seeded, &input_left, &input_right, manual_at_start);
        assert_eq!(left, expected_left, "first sub-chunk equals the settled reference");
        assert_eq!(right, expected_right);
        let snapshot_after = unsafe {
            crate::routing_graph_pdc::send_pdc_kernel_snapshot(seeded)
        }
        .expect("kernel snapshot after the first block");
        assert_eq!(snapshot_after.active, 8, "no transition was triggered");
        assert_eq!(snapshot_after.previous, 8);
        assert_eq!(snapshot_after.transition_remaining, 0);
        unsafe { crate::routing_graph_pdc::hirari_send_pdc_destroy(seeded) };

        // Contrast: the old build-time atomic seed (11) settles at 16, so
        // the same first sub-chunk (additional 3, total 8) would see
        // requested != active and run the spurious 64-sample crossfade —
        // its head differs from the settled reference. This pins why the
        // render-start value matters, not just that settled kernels work.
        let stale = crate::routing_graph_pdc::hirari_send_pdc_create();
        assert!(!stale.is_null());
        unsafe { crate::routing_graph_pdc::send_pdc_seed_settled(stale, 5, 11) };
        // A 32-sample head keeps the 64-sample crossfade still in flight
        // when the snapshot is taken.
        let (stale_left, _) = process_block(
            stale,
            &input_left[..32],
            &input_right[..32],
            manual_at_start,
        );
        let stale_snapshot = unsafe {
            crate::routing_graph_pdc::send_pdc_kernel_snapshot(stale)
        }
        .expect("kernel snapshot after the stale-seeded block");
        assert_ne!(snapshot_after.active, stale_snapshot.previous);
        assert_eq!(stale_snapshot.previous, 16, "stale seed settled at the live total");
        assert_eq!(stale_snapshot.active, 8, "first block retargets to the render total");
        assert!(
            stale_snapshot.transition_remaining > 0,
            "the stale seed leaves a crossfade running at the head"
        );
        assert_ne!(
            stale_left.as_slice(),
            &expected_left[..32],
            "the stale-seeded head is not the settled output"
        );
        unsafe { crate::routing_graph_pdc::hirari_send_pdc_destroy(stale) };
    }
}

#[cfg(test)]
mod volta_stage_filter_tests {
    use super::*;

    #[test]
    fn stage_note_suppresses_volta_notes_on_the_wrong_pass() {
        // Batch 587: block-level proof of the batch-585 filter —
        // inside a published repeat section, volta-2 notes are
        // suppressed on the first pass and volta-1 notes on the
        // latched repeat pass; outside the section they play.
        // Notes address an unmapped track, so staging takes the
        // preview-voice branch and lands in the block MIDI buffer.
        let raw = unsafe { hirari_engine_block_create(HirariEngineBlockHandles::default()) };
        assert!(!raw.is_null(), "block state must be created");
        let state_ptr = raw.cast::<EngineBlockState>();
        let starts = [4_000u64];
        let ends = [8_000u64];
        let stored = unsafe {
            hirari_engine_block_set_repeat_sections(raw, starts.as_ptr(), ends.as_ptr(), 1)
        };
        assert_eq!(stored, 1);
        let note = |volta: u8, start_sample: u64| ScheduledMidiNoteFfi {
            track_id: 99,
            pitch: 60,
            velocity: 100,
            midi_channel: 0,
            articulation_id: 0,
            start_sample,
            length_samples: 480,
            probability: 100,
            region_id: 0,
            volta,
        };
        let mut stage = MidiStage {
            state: state_ptr,
            view: View::default(),
            sample_rate: 48_000.0,
            playhead: 4_000,
        };
        let ctx = std::ptr::from_mut(&mut stage).cast::<std::ffi::c_void>();
        let events = |raw: *mut std::ffi::c_void| unsafe {
            hirari_midi_buffer_event_count((*raw.cast::<EngineBlockState>()).block_midi)
        };
        // First pass (latch clear): volta 2 suppressed, volta 1 plays.
        unsafe { stage_note(ctx, &note(2, 6_000), 0, 0) };
        assert_eq!(events(raw), 0, "volta 2 must not stage on the first pass");
        unsafe { stage_note(ctx, &note(1, 6_000), 0, 0) };
        assert_eq!(events(raw), 1, "volta 1 stages on the first pass");
        // Repeat pass (latch set, as after the jump): volta 1
        // suppressed, volta 2 plays.
        unsafe { (*state_ptr).repeat_latched[0].store(true, Ordering::Release) };
        unsafe { stage_note(ctx, &note(1, 6_000), 0, 0) };
        assert_eq!(events(raw), 1, "volta 1 must not stage on the repeat pass");
        unsafe { stage_note(ctx, &note(2, 6_000), 0, 0) };
        assert_eq!(events(raw), 2, "volta 2 stages on the repeat pass");
        // Outside the section both endings always play.
        unsafe { stage_note(ctx, &note(1, 9_000), 0, 0) };
        assert_eq!(events(raw), 3, "outside-section notes are never suppressed");
        unsafe { stage_note(ctx, &note(0, 6_000), 0, 0) };
        assert_eq!(events(raw), 4, "plain notes always play");

        unsafe { hirari_engine_block_destroy(raw) };
    }
}

#[path = "../engine_block_midi.rs"]
mod block_midi;

#[path = "../engine_block_ffi.rs"]
mod block_ffi;
pub use block_ffi::*;

#[path = "../engine_block_state_impl.rs"]
mod state_impl;
#[allow(unused_imports)]
pub(crate) use state_impl::*;
