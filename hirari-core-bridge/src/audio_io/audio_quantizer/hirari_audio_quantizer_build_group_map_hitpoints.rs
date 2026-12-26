

/// Hitpoints variant of [`hirari_audio_quantizer_build_group_map`]: each
/// stored hitpoint is the peak for its grid cell instead of the
/// scanned onset. Existing `#[no_mangle]` signatures unchanged.
#[no_mangle]
pub unsafe extern "C" fn hirari_audio_quantizer_build_group_map_hitpoints(
    inputs: *const *const f32,
    channels: u32,
    len: u64,
    timeline_start: u64,
    grid_beats: f64,
    strength: f32,
    swing: f32,
    tempo_map: *mut c_void,
    sample_rate: f64,
    hitpoints: *const u64,
    hitpoint_count: usize,
) -> *mut c_void {
    if hitpoint_count == 0 || hitpoints.is_null() {
        return std::ptr::null_mut();
    }
    let points = unsafe { std::slice::from_raw_parts(hitpoints, hitpoint_count) };
    if !hitpoints_valid(points) {
        return std::ptr::null_mut();
    }
    unsafe {
        hirari_audio_quantizer_build_group_map_inner(
            inputs,
            channels,
            len,
            timeline_start,
            grid_beats,
            strength,
            swing,
            tempo_map,
            sample_rate,
            None,
            Some(points),
        )
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn hirari_audio_quantizer_build_group_map_inner(
    inputs: *const *const f32,
    channels: u32,
    len: u64,
    timeline_start: u64,
    grid_beats: f64,
    strength: f32,
    swing: f32,
    tempo_map: *mut c_void,
    sample_rate: f64,
    groove: Option<(&[HirariAudioQuantizerGroovePoint], f64)>,
    hitpoints: Option<&[u64]>,
) -> *mut c_void {
    if inputs.is_null()
        || channels == 0
        || channels > 32
        || !(2..=MAX_WARP_SAMPLES).contains(&len)
        || timeline_start > u64::MAX - len
        || !grid_beats.is_finite()
        || grid_beats <= 0.0
        || !strength.is_finite()
        || !swing.is_finite()
        || !crate::dsp_limits::is_supported_sample_rate(sample_rate)
        || tempo_map.is_null()
    {
        return std::ptr::null_mut();
    }
    let inputs = std::slice::from_raw_parts(inputs, channels as usize);
    if inputs.iter().any(|pointer| pointer.is_null()) {
        return std::ptr::null_mut();
    }
    let timeline_end = timeline_start + len;
    let start_beat = unsafe {
        crate::tempo::hirari_tempo_map_samples_to_beats(tempo_map, timeline_start, sample_rate)
    };
    let end_beat = unsafe {
        crate::tempo::hirari_tempo_map_samples_to_beats(tempo_map, timeline_end, sample_rate)
    };
    if !start_beat.is_finite() || !end_beat.is_finite() || end_beat <= start_beat {
        return std::ptr::null_mut();
    }

    let mut channel_rms = Vec::with_capacity(channels as usize);
    let mut strongest_rms = 0.0f64;
    for &pointer in inputs {
        let samples = std::slice::from_raw_parts(pointer, len as usize);
        let energy: f64 = samples
            .iter()
            .filter(|sample| sample.is_finite())
            .map(|sample| *sample as f64 * *sample as f64)
            .sum();
        let rms = (energy / len as f64).sqrt();
        channel_rms.push(rms);
        strongest_rms = strongest_rms.max(rms);
    }
    if !strongest_rms.is_finite() || strongest_rms <= 1.0e-12 {
        return std::ptr::null_mut();
    }
    let rms_floor = 1.0e-9f64.max(strongest_rms * 0.05);
    let channel_scale: Vec<f64> = channel_rms
        .iter()
        .map(|rms| 1.0 / rms.max(rms_floor))
        .collect();
    let normalized_frame_energy = |frame: u64| {
        let mut energy = 0.0;
        let mut active = 0u32;
        for channel in 0..channels as usize {
            let sample = unsafe { *inputs[channel].add(frame as usize) };
            if !sample.is_finite() || channel_rms[channel] <= 1.0e-12 {
                continue;
            }
            let normalized = sample as f64 * channel_scale[channel];
            energy += normalized * normalized;
            active += 1;
        }
        if active > 0 {
            energy / active as f64
        } else {
            0.0
        }
    };

    let mut markers = Vec::new();
    markers.push((0, 0));
    let strength = strength.clamp(0.0, 1.0) as f64;
    let swing = swing.clamp(-1.0, 1.0) as f64;
    let first_grid = (start_beat / grid_beats).floor() + 1.0;
    let last_grid = (end_beat / grid_beats).ceil();
    if !first_grid.is_finite()
        || !last_grid.is_finite()
        || last_grid - first_grid > len as f64 + 1.0
    {
        return std::ptr::null_mut();
    }
    let mut grid_index = first_grid;
    while grid_index < last_grid {
        let grid_beat = grid_index * grid_beats;
        let first_beat = start_beat.max(grid_beat - grid_beats * 0.5);
        let last_beat = end_beat.min(grid_beat + grid_beats * 0.5);
        let first_absolute = unsafe {
            crate::tempo::hirari_tempo_map_beats_to_samples(tempo_map, first_beat, sample_rate)
        };
        let last_absolute = unsafe {
            crate::tempo::hirari_tempo_map_beats_to_samples(tempo_map, last_beat, sample_rate)
        };
        if last_absolute <= first_absolute || first_absolute >= timeline_end {
            grid_index += 1.0;
            continue;
        }
        let first = if first_absolute > timeline_start {
            len.min(first_absolute - timeline_start)
        } else {
            0
        };
        let last = if last_absolute > timeline_start {
            len.min(last_absolute - timeline_start)
        } else {
            0
        };
        let window = ((last - first) / 8).clamp(8, 128);
        let scan_hop = ((last - first) / 32).clamp(1, 8);
        // Hitpoint mode: the stored hitpoint inside this grid cell is
        // the peak by definition; cells without one produce no marker.
        let hitpoint_peak = hitpoints
            .and_then(|points| points.iter().copied().find(|&peak| peak >= first && peak < last));
        if hitpoints.is_some() && hitpoint_peak.is_none() {
            grid_index += 1.0;
            continue;
        }
        let mut preceding_energy = 0.0;
        let mut following_energy = 0.0;
        let preceding_start = if first > window { first - window } else { 0 };
        for frame in preceding_start..first {
            preceding_energy += normalized_frame_energy(frame);
        }
        for frame in first..(first + window).min(len) {
            following_energy += normalized_frame_energy(frame);
        }
        let mut strongest_onset = 0.0;
        let mut peak_sample = first;
        if let Some(hitpoint) = hitpoint_peak {
            peak_sample = hitpoint;
            strongest_onset = 1.0;
        } else {
            let mut candidate = first;
            while candidate < last {
                let preceding_rms = (preceding_energy.max(0.0) / window as f64).sqrt();
                let following_rms = (following_energy.max(0.0) / window as f64).sqrt();
                let onset_flux = following_rms - preceding_rms;
                if onset_flux > strongest_onset {
                    strongest_onset = onset_flux;
                    peak_sample = candidate;
                }
                let next = last.min(candidate + scan_hop);
                for frame in candidate..next {
                    if frame >= window {
                        preceding_energy -= normalized_frame_energy(frame - window);
                    }
                    preceding_energy += normalized_frame_energy(frame);
                    following_energy -= normalized_frame_energy(frame);
                    if frame <= u64::MAX - window && frame + window < len {
                        following_energy += normalized_frame_energy(frame + window);
                    }
                }
                candidate = next;
            }
        }
        if strongest_onset >= 0.025 {
            let peak_beat = unsafe {
                crate::tempo::hirari_tempo_map_samples_to_beats(
                    tempo_map, timeline_start + peak_sample.min(len - 1), sample_rate)
            };
            if !peak_beat.is_finite() {
                return std::ptr::null_mut();
            }
            let swing_beat = if grid_index % 2.0 >= 0.5 {
                swing * 0.3 * grid_beats
            } else {
                0.0
            };
            // A groove replaces swing entirely: the target grid line is
            // shifted by the groove offset nearest that line.
            let groove_target_beat = groove.map(|(points, length_beats)| {
                grid_beat + groove_offset_beats(points, length_beats, grid_beat)
            });
            let target_beat = peak_beat
                + strength
                    * (groove_target_beat.unwrap_or(grid_beat + swing_beat) - peak_beat);
            if !target_beat.is_finite() {
                return std::ptr::null_mut();
            }
            let target_absolute = unsafe {
                crate::tempo::hirari_tempo_map_beats_to_samples(tempo_map, target_beat, sample_rate)
            };
            let timeline_sample = if target_absolute > timeline_start {
                len.saturating_sub(1).min(target_absolute - timeline_start)
            } else {
                1
            };
            let source_sample = peak_sample.clamp(1, len - 1);
            if source_sample > markers.last().unwrap().0
                && timeline_sample > markers.last().unwrap().1
            {
                markers.push((source_sample, timeline_sample));
            } else if groove.is_some() || hitpoints.is_some() {
                // In groove/hitpoint mode a non-increasing warp point
                // would make the timeline ambiguous; fail the whole
                // map instead of silently dropping the point (the
                // compute layer also re-checks monotonicity).
                return std::ptr::null_mut();
            }
        }
        grid_index += 1.0;
    }
    if markers
        .last()
        .is_some_and(|marker| marker.0 < len && marker.1 < len)
    {
        markers.push((len, len));
    }
    if markers.len() < 2 || markers.last() != Some(&(len, len)) {
        return std::ptr::null_mut();
    }
    Box::into_raw(Box::new(markers)).cast()
}

#[no_mangle]
pub unsafe extern "C" fn hirari_audio_quantizer_map_destroy(map: *mut c_void) {
    if !map.is_null() {
        drop(Box::from_raw(map.cast::<Vec<(u64, u64)>>()));
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_audio_quantizer_map_count(map: *const c_void) -> usize {
    if map.is_null() {
        0
    } else {
        (*map.cast::<Vec<(u64, u64)>>()).len()
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_audio_quantizer_map_get(
    map: *const c_void,
    index: usize,
    source: *mut u64,
    timeline: *mut u64,
) -> bool {
    if map.is_null() || source.is_null() || timeline.is_null() {
        return false;
    }
    let Some((source_value, timeline_value)) = (&*map.cast::<Vec<(u64, u64)>>()).get(index) else {
        return false;
    };
    *source = *source_value;
    *timeline = *timeline_value;
    true
}

#[cfg(test)]
mod group_envelope_tests {
    use super::{
        hirari_audio_quantizer_build_group_envelope, hirari_audio_quantizer_build_group_warp_maps,
        hirari_audio_quantizer_group_warp_map_count, hirari_audio_quantizer_group_warp_maps_destroy,
        hirari_audio_quantizer_project_group_map, HirariAudioQuantizeChannelView,
        HirariAudioQuantizerMapPoint, HirariAudioQuantizerTargetView,
    };
    use crate::region_warp::HirariWarpMarker;

    #[test]
    fn group_envelope_normalizes_microphone_gain_and_resamples() {
        let quiet = [0.5_f32; 4];
        let loud = [1.0_f32; 4];
        let channels = [
            HirariAudioQuantizeChannelView {
                samples: quiet.as_ptr(),
                span: quiet.len() as u64,
                source_frames_per_timeline_frame: 1.0,
            },
            HirariAudioQuantizeChannelView {
                samples: loud.as_ptr(),
                span: loud.len() as u64,
                source_frames_per_timeline_frame: 1.0,
            },
        ];
        let mut output = [0.0_f32; 4];
        assert!(unsafe {
            hirari_audio_quantizer_build_group_envelope(
                channels.as_ptr(), channels.len(), output.len() as u64,
                output.as_mut_ptr(), output.len(),
            )
        });
        assert_eq!(output, [1.0; 4]);
    }

    #[test]
    fn group_envelope_rejects_silence_and_short_output() {
        let silent = [0.0_f32; 4];
        let channels = [HirariAudioQuantizeChannelView {
            samples: silent.as_ptr(),
            span: silent.len() as u64,
            source_frames_per_timeline_frame: 1.0,
        }];
        let mut output = [0.0_f32; 4];
        assert!(!unsafe {
            hirari_audio_quantizer_build_group_envelope(
                channels.as_ptr(), channels.len(), 4, output.as_mut_ptr(), output.len(),
            )
        });
        assert!(!unsafe {
            hirari_audio_quantizer_build_group_envelope(
                channels.as_ptr(), channels.len(), 4, output.as_mut_ptr(), output.len() - 1,
            )
        });
    }

    #[test]
    fn groove_offset_nearest_tie_and_wrap() {
        use super::{groove_offset_beats, HirariAudioQuantizerGroovePoint};
        let points = [
            HirariAudioQuantizerGroovePoint { tick_beats: 0.0, offset_beats: 0.1 },
            HirariAudioQuantizerGroovePoint { tick_beats: 1.0, offset_beats: 0.2 },
            HirariAudioQuantizerGroovePoint { tick_beats: 2.0, offset_beats: 0.3 },
        ];
        assert!((groove_offset_beats(&points, 0.0, 0.9) - 0.2).abs() < 1.0e-12);
        // Midpoint tie resolves to the later point.
        assert!((groove_offset_beats(&points, 0.0, 0.5) - 0.2).abs() < 1.0e-12);
        // Absolute edges clamp to the end points.
        assert!((groove_offset_beats(&points, 0.0, 99.0) - 0.3).abs() < 1.0e-12);
        // Wrapped: beat 4.1 lands at local 1.1 of a 3-beat cycle.
        assert!((groove_offset_beats(&points, 3.0, 4.1) - 0.2).abs() < 1.0e-12);
        // Wrapped seam: local 2.9 is nearer the wrapped first point
        // (distance 0.1 across the seam) than the last point (0.9).
        assert!((groove_offset_beats(&points, 3.0, 2.9) - 0.1).abs() < 1.0e-12);
        assert_eq!(groove_offset_beats(&[], 3.0, 1.0), 0.0);
    }

    #[test]
    fn shared_timeline_map_projects_to_source_with_forced_endpoints() {
        let map = [
            HirariAudioQuantizerMapPoint { source_sample: 0, timeline_sample: 0 },
            HirariAudioQuantizerMapPoint { source_sample: 2, timeline_sample: 2 },
            HirariAudioQuantizerMapPoint { source_sample: 3, timeline_sample: 2 },
            HirariAudioQuantizerMapPoint { source_sample: 4, timeline_sample: 4 },
        ];
        let mut output = [HirariWarpMarker::default(); 6];
        let mut count = 0;
        assert!(unsafe {
            hirari_audio_quantizer_project_group_map(
                map.as_ptr(), map.len(), 8, 4, 2.0,
                output.as_mut_ptr(), output.len(), &mut count,
            )
        });
        assert_eq!(count, 3);
        assert_eq!((output[0].source_sample, output[0].timeline_sample), (0, 0));
        assert_eq!((output[1].source_sample, output[1].timeline_sample), (4, 2));
        assert_eq!(output[1].transient, 1);
        assert_eq!((output[2].source_sample, output[2].timeline_sample), (8, 4));
        assert_eq!(output[2].transient, 0);
    }

    #[test]
    fn warp_map_builder_refuses_rates_and_tempos_outside_the_shared_ranges() {
        // Constant (non-silent) signal: the envelope is flat, so the shared
        // map is just the identity endpoints and projection succeeds
        // whenever the entrance admits the pair.
        let samples = [0.5_f32; 8192];
        let channels = [HirariAudioQuantizeChannelView {
            samples: samples.as_ptr(),
            span: samples.len() as u64,
            source_frames_per_timeline_frame: 1.0,
        }];
        let targets = [HirariAudioQuantizerTargetView {
            source_span: samples.len() as u64,
            source_frames_per_timeline_frame: 1.0,
        }];
        let build = |sample_rate: f64, base_tempo: f64| unsafe {
            hirari_audio_quantizer_build_group_warp_maps(
                channels.as_ptr(),
                channels.len(),
                targets.as_ptr(),
                targets.len(),
                samples.len() as u64,
                0,
                1.0,
                1.0,
                0.0,
                sample_rate,
                base_tempo,
                std::ptr::null(),
                0,
            )
        };
        for rejected_rate in
            [0.0, -1.0, 100.0, 7_999.9, 384_000.1, 1.0e9, f64::NAN, f64::INFINITY]
        {
            assert!(
                build(rejected_rate, 120.0).is_null(),
                "rate {rejected_rate} must be refused"
            );
        }
        for rejected_tempo in [0.0, -1.0, 19.9, 300.1, 1_000.0, f64::NAN, f64::INFINITY] {
            assert!(
                build(48_000.0, rejected_tempo).is_null(),
                "tempo {rejected_tempo} must be refused"
            );
        }
        for (accepted_rate, accepted_tempo) in
            [(8_000.0, 20.0), (48_000.0, 120.0), (384_000.0, 300.0)]
        {
            let maps = build(accepted_rate, accepted_tempo);
            assert!(
                !maps.is_null(),
                "rate {accepted_rate} / tempo {accepted_tempo} must stay admitted"
            );
            assert_eq!(unsafe { hirari_audio_quantizer_group_warp_map_count(maps, 0) }, 2);
            unsafe { hirari_audio_quantizer_group_warp_maps_destroy(maps) };
        }
    }
}
