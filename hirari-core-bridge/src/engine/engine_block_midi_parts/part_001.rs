use super::*;

/// Next bar-boundary accent for this block under the active meter:
/// `(samples until the accent, bar length in samples)`. The accent
/// schedule is derived per block from the tempo map's signature at
/// the playhead beat, so accents land on barlines in any meter
/// (including fractional bar lengths like 7/8). `(u64::MAX, 0)`
/// means no accent falls in this block.
fn meter_accent_schedule(
    tempo: *mut c_void,
    playhead: u64,
    sample_rate: f64,
    bpm: f64,
    frames: u32,
) -> (u64, u64) {
    const NONE: (u64, u64) = (u64::MAX, 0);
    if !(bpm.is_finite() && bpm > 0.0) || !(sample_rate.is_finite() && sample_rate > 0.0) {
        return NONE;
    }
    let beat = unsafe { hirari_tempo_map_samples_to_beats(tempo, playhead, sample_rate) };
    if !beat.is_finite() {
        return NONE;
    }
    let (mut segment_start, mut bar_len) = (0.0f64, 4.0f64);
    let (mut out_beat, mut out_num, mut out_den) = (0.0f64, 4u8, 4u8);
    if unsafe {
        hirari_tempo_map_get_signature_before(
            tempo,
            beat,
            &mut out_beat,
            &mut out_num,
            &mut out_den,
        )
    } && out_den > 0
    {
        segment_start = out_beat;
        bar_len = f64::from(out_num) * 4.0 / f64::from(out_den);
    }
    if !(bar_len > 0.0) || !bar_len.is_finite() {
        return NONE;
    }
    let rel = ((beat - segment_start) / bar_len).max(0.0);
    let mut next_bar_beat = segment_start + rel.floor() * bar_len;
    if beat - next_bar_beat > 1e-9 {
        next_bar_beat += bar_len;
    }
    let next_sample =
        unsafe { hirari_tempo_map_beats_to_samples(tempo, next_bar_beat, sample_rate) };
    let offset = next_sample.saturating_sub(playhead);
    if offset >= u64::from(frames) {
        return NONE;
    }
    let interval = (bar_len * (60.0 / bpm) * sample_rate).round();
    if !(interval >= 1.0) || interval > u64::MAX as f64 {
        return NONE;
    }
    (offset, interval as u64)
}

/// Multi-output aux-graph helpers (round-16 P1-1 remainder). Bindings
/// live in the contract registry keyed by this block state's address;
/// the routing kernel carries only main-pair edges, so the walk
/// applies aux edges itself: ordering here, solo/offline admission in
/// `should_process`, and the post-process tap in `walk_graph`.

/// Whether aux edges admit `track_id` past the kernel eligibility
/// decision: in a solo-in-place block the aux closure of the solo set
/// (both directions, like kernel route/send edges), and in an offline
/// stem render the bound source of the aux target. Pure over the
/// binding snapshot so the semantics are unit-testable without a
/// block state.
fn aux_edge_admits_track(
    bindings: &[crate::project_contracts::AuxOutputBinding],
    track_id: u32,
    any_solo: bool,
    solo_nodes: &[u32],
    offline_target_active: bool,
    offline_target_id: u32,
) -> bool {
    if offline_target_active && offline_target_id != 0 {
        return bindings.iter().any(|binding| {
            binding.source_track_id == track_id
                && binding.destination_track_id == offline_target_id
        });
    }
    if !any_solo || solo_nodes.is_empty() {
        return false;
    }
    let mut eligible: Vec<u32> = solo_nodes.to_vec();
    for _ in 0..bindings.len() + 1 {
        let mut grew = false;
        for binding in bindings {
            if eligible.contains(&binding.destination_track_id)
                && !eligible.contains(&binding.source_track_id)
            {
                eligible.push(binding.source_track_id);
                grew = true;
            }
            if eligible.contains(&binding.source_track_id)
                && !eligible.contains(&binding.destination_track_id)
            {
                eligible.push(binding.destination_track_id);
                grew = true;
            }
        }
        if !grew {
            break;
        }
    }
    eligible.contains(&track_id)
}

/// Moves every bound destination after its source in the resolved
/// process order (stable single-element rotations, bounded passes so
/// chained aux bindings settle). The kernel order cannot know aux
/// edges — they carry no kernel route — so without this the tap could
/// sum into a destination the walk already passed, where the block's
/// staged work clear would erase it.
fn ensure_aux_process_order(
    order: &mut [u32],
    bindings: &[crate::project_contracts::AuxOutputBinding],
) {
    for _ in 0..bindings.len() + 1 {
        let mut moved = false;
        for binding in bindings {
            let (Some(source_pos), Some(dest_pos)) = (
                order.iter().position(|&id| id == binding.source_track_id),
                order
                    .iter()
                    .position(|&id| id == binding.destination_track_id),
            ) else {
                continue;
            };
            if dest_pos < source_pos {
                order[dest_pos..=source_pos].rotate_right(1);
                moved = true;
            }
        }
        if !moved {
            break;
        }
    }
}

/// Sums one staged aux plane into a destination work tap at `gain`,
/// sanitizing non-finite plane samples to silence (the bus
/// accumulate kernel's rule) so a corrupt plane can never poison the
/// destination block.
fn sum_aux_plane_into(
    dest_left: &mut [f32],
    dest_right: &mut [f32],
    src_left: &[f32],
    src_right: &[f32],
    gain: f32,
) {
    if !gain.is_finite() {
        return;
    }
    let frames = dest_left
        .len()
        .min(dest_right.len())
        .min(src_left.len())
        .min(src_right.len());
    for index in 0..frames {
        if src_left[index].is_finite() {
            dest_left[index] += src_left[index] * gain;
        }
        if src_right[index].is_finite() {
            dest_right[index] += src_right[index] * gain;
        }
    }
}
