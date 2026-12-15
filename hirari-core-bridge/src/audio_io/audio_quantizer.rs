use crate::region_warp::HirariWarpMarker;
use std::ffi::c_void;

const MAX_WARP_SAMPLES: u64 = 16_777_216;
const SUPPORTED_QUANTIZE_GRIDS: [f64; 13] = [
    1.0,
    0.5,
    0.25,
    0.125,
    0.0625,
    2.0 / 3.0,
    1.0 / 3.0,
    1.0 / 6.0,
    1.0 / 12.0,
    1.5,
    0.75,
    0.375,
    0.1875,
];

/// Keeps the quantizer's public setting bounds beside its Rust implementation.
#[no_mangle]
pub extern "C" fn hirari_audio_quantizer_settings_validate(
    track_id: u32,
    region_id: u32,
    strength: f32,
    grid_beats: f64,
    swing: f32,
) -> bool {
    track_id != 0
        && region_id != 0
        && strength.is_finite()
        && (0.0..=1.0).contains(&strength)
        && grid_beats.is_finite()
        && SUPPORTED_QUANTIZE_GRIDS
            .iter()
            .any(|grid| (grid - grid_beats).abs() < 1.0e-9)
        && swing.is_finite()
        && (-1.0..=1.0).contains(&swing)
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct HirariAudioQuantizeChannelView {
    pub samples: *const f32,
    pub span: u64,
    pub source_frames_per_timeline_frame: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct HirariAudioQuantizerMapPoint {
    pub source_sample: u64,
    pub timeline_sample: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct HirariAudioQuantizerTargetView {
    pub source_span: u64,
    pub source_frames_per_timeline_frame: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct HirariAudioQuantizerTempoEvent {
    pub sample_pos: u64,
    pub bpm: f64,
    pub ramp: bool,
    pub world_beats: f64,
}

/// One groove point already converted from ticks to beats by the control
/// plane (`tick / 960.0`, `tick_offset / 960.0`). Points must be strictly
/// increasing in `tick_beats`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct HirariAudioQuantizerGroovePoint {
    pub tick_beats: f64,
    pub offset_beats: f64,
}

/// Nearest groove offset (in beats) for `beat`. `length_beats > 0` wraps
/// the search modulo the cycle, including across the seam; ties resolve
/// to the later point, mirroring `midi::groove` tick semantics converted
/// to beats. Returns 0.0 for an empty template.
pub fn groove_offset_beats(
    points: &[HirariAudioQuantizerGroovePoint],
    length_beats: f64,
    beat: f64,
) -> f64 {
    let Some(first) = points.first() else {
        return 0.0;
    };
    if !beat.is_finite() {
        return 0.0;
    }
    let wrapped = length_beats > 0.0 && length_beats.is_finite();
    let local = if wrapped {
        beat.rem_euclid(length_beats)
    } else {
        beat
    };
    let index = points.partition_point(|point| point.tick_beats < local);
    let offset_of = |point: &HirariAudioQuantizerGroovePoint| {
        if point.offset_beats.is_finite() {
            point.offset_beats
        } else {
            0.0
        }
    };
    if index == 0 {
        if wrapped && points.len() > 1 {
            let last = &points[points.len() - 1];
            let wrap_distance = local + (length_beats - last.tick_beats);
            if wrap_distance < first.tick_beats - local {
                return offset_of(last);
            }
        }
        return offset_of(first);
    }
    if index == points.len() {
        let last = &points[index - 1];
        if wrapped && points.len() > 1 {
            let wrap_distance = (length_beats - local) + first.tick_beats;
            if wrap_distance <= local - last.tick_beats {
                return offset_of(first);
            }
        }
        return offset_of(last);
    }
    let previous = &points[index - 1];
    let next = &points[index];
    if local - previous.tick_beats < next.tick_beats - local {
        offset_of(previous)
    } else {
        offset_of(next)
    }
}

fn hitpoints_valid(points: &[u64]) -> bool {
    !points.is_empty() && points.windows(2).all(|pair| pair[0] < pair[1])
}

fn groove_points_valid(points: &[HirariAudioQuantizerGroovePoint], length_beats: f64) -> bool {
    (length_beats == 0.0 || (length_beats.is_finite() && length_beats > 0.0))
        && points.iter().all(|point| {
            point.tick_beats.is_finite() && point.offset_beats.is_finite()
        })
        && points.windows(2).all(|pair| pair[0].tick_beats < pair[1].tick_beats)
        && (length_beats == 0.0
            || points
                .last()
                .is_none_or(|last| length_beats > last.tick_beats))
}

struct HirariAudioQuantizerGroupMaps {
    targets: Vec<Vec<HirariWarpMarker>>,
}

/// Builds one synchronized transient map and projects it to every region's
/// native source rate. The audio engine passes immutable channel views; Rust
/// owns the complete analysis, tempo snapshot, and projection pipeline.
#[no_mangle]
pub unsafe extern "C" fn hirari_audio_quantizer_build_group_warp_maps(
    channels: *const HirariAudioQuantizeChannelView,
    channel_count: usize,
    targets: *const HirariAudioQuantizerTargetView,
    target_count: usize,
    timeline_length: u64,
    timeline_start: u64,
    grid_beats: f64,
    strength: f32,
    swing: f32,
    sample_rate: f64,
    base_tempo: f64,
    tempo_events: *const HirariAudioQuantizerTempoEvent,
    tempo_event_count: usize,
) -> *mut c_void {
    unsafe {
        hirari_audio_quantizer_build_group_warp_maps_inner(
            channels,
            channel_count,
            targets,
            target_count,
            timeline_length,
            timeline_start,
            grid_beats,
            strength,
            swing,
            sample_rate,
            base_tempo,
            tempo_events,
            tempo_event_count,
            None,
            None,
        )
    }
}

/// Groove variant of [`hirari_audio_quantizer_build_group_warp_maps`]: the
/// groove target replaces the swing target. The existing `#[no_mangle]`
/// signature above is unchanged for current callers.
#[no_mangle]
pub unsafe extern "C" fn hirari_audio_quantizer_build_group_warp_maps_groove(
    channels: *const HirariAudioQuantizeChannelView,
    channel_count: usize,
    targets: *const HirariAudioQuantizerTargetView,
    target_count: usize,
    timeline_length: u64,
    timeline_start: u64,
    grid_beats: f64,
    strength: f32,
    swing: f32,
    sample_rate: f64,
    base_tempo: f64,
    tempo_events: *const HirariAudioQuantizerTempoEvent,
    tempo_event_count: usize,
    groove_points: *const HirariAudioQuantizerGroovePoint,
    groove_point_count: usize,
    groove_length_beats: f64,
) -> *mut c_void {
    if groove_point_count == 0 || groove_points.is_null() {
        return std::ptr::null_mut();
    }
    let points = unsafe { std::slice::from_raw_parts(groove_points, groove_point_count) };
    if !groove_points_valid(points, groove_length_beats) {
        return std::ptr::null_mut();
    }
    unsafe {
        hirari_audio_quantizer_build_group_warp_maps_inner(
            channels,
            channel_count,
            targets,
            target_count,
            timeline_length,
            timeline_start,
            grid_beats,
            strength,
            swing,
            sample_rate,
            base_tempo,
            tempo_events,
            tempo_event_count,
            Some((points, groove_length_beats)),
            None,
        )
    }
}

/// Hitpoints variant of [`hirari_audio_quantizer_build_group_warp_maps`]:
/// each stored hitpoint (region-relative timeline sample) is the peak
/// for its grid cell instead of the scanned onset. The existing
/// `#[no_mangle]` signatures are unchanged for current callers.
#[no_mangle]
pub unsafe extern "C" fn hirari_audio_quantizer_build_group_warp_maps_hitpoints(
    channels: *const HirariAudioQuantizeChannelView,
    channel_count: usize,
    targets: *const HirariAudioQuantizerTargetView,
    target_count: usize,
    timeline_length: u64,
    timeline_start: u64,
    grid_beats: f64,
    strength: f32,
    swing: f32,
    sample_rate: f64,
    base_tempo: f64,
    tempo_events: *const HirariAudioQuantizerTempoEvent,
    tempo_event_count: usize,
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
        hirari_audio_quantizer_build_group_warp_maps_inner(
            channels,
            channel_count,
            targets,
            target_count,
            timeline_length,
            timeline_start,
            grid_beats,
            strength,
            swing,
            sample_rate,
            base_tempo,
            tempo_events,
            tempo_event_count,
            None,
            Some(points),
        )
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn hirari_audio_quantizer_build_group_warp_maps_inner(
    channels: *const HirariAudioQuantizeChannelView,
    channel_count: usize,
    targets: *const HirariAudioQuantizerTargetView,
    target_count: usize,
    timeline_length: u64,
    timeline_start: u64,
    grid_beats: f64,
    strength: f32,
    swing: f32,
    sample_rate: f64,
    base_tempo: f64,
    tempo_events: *const HirariAudioQuantizerTempoEvent,
    tempo_event_count: usize,
    groove: Option<(&[HirariAudioQuantizerGroovePoint], f64)>,
    hitpoints: Option<&[u64]>,
) -> *mut c_void {
    // The pair must admit exactly what the tempo-map commit below
    // (`hirari_tempo_map_clear`) commits: the shared rate range and the
    // project tempo range. A merely positive pair would be refused by
    // that commit, fall through to the empty map's conversion defaults,
    // and build a warp map at a tempo nobody asked for.
    if channels.is_null()
        || targets.is_null()
        || channel_count == 0
        || channel_count > 32
        || target_count == 0
        || target_count > 32
        || timeline_length < 2
        || timeline_length > MAX_WARP_SAMPLES
        || timeline_start.checked_add(timeline_length).is_none()
        || !crate::dsp_limits::is_supported_sample_rate(sample_rate)
        || !base_tempo.is_finite()
        || !(20.0..=300.0).contains(&base_tempo)
        || (tempo_event_count != 0 && tempo_events.is_null())
        || tempo_event_count > 100_000
    {
        return std::ptr::null_mut();
    }

    let channels = unsafe { std::slice::from_raw_parts(channels, channel_count) };
    let targets = unsafe { std::slice::from_raw_parts(targets, target_count) };
    let tempo_events = if tempo_event_count == 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(tempo_events, tempo_event_count) }
    };
    if targets.iter().any(|target| {
        target.source_span < 2
            || !target.source_frames_per_timeline_frame.is_finite()
            || target.source_frames_per_timeline_frame <= 0.0
    }) {
        return std::ptr::null_mut();
    }

    let mut envelope = vec![0.0f32; timeline_length as usize];
    if !unsafe {
        hirari_audio_quantizer_build_group_envelope(
            channels.as_ptr(),
            channels.len(),
            timeline_length,
            envelope.as_mut_ptr(),
            envelope.len(),
        )
    } {
        return std::ptr::null_mut();
    }

    let tempo_map = crate::tempo::hirari_tempo_map_create();
    if tempo_map.is_null() {
        return std::ptr::null_mut();
    }
    unsafe {
        crate::tempo::hirari_tempo_map_clear(tempo_map, sample_rate, base_tempo);
        for event in tempo_events {
            crate::tempo::hirari_tempo_map_add_tempo(
                tempo_map,
                event.sample_pos,
                event.bpm,
                sample_rate,
                event.ramp,
            );
        }
    }
    let inputs = [envelope.as_ptr()];
    let map = unsafe {
        hirari_audio_quantizer_build_group_map_inner(
            inputs.as_ptr(),
            1,
            timeline_length,
            timeline_start,
            grid_beats,
            strength,
            swing,
            tempo_map,
            sample_rate,
            groove,
            hitpoints,
        )
    };
    unsafe { crate::tempo::hirari_tempo_map_destroy(tempo_map) };
    if map.is_null() {
        return std::ptr::null_mut();
    }

    let map_count = unsafe { hirari_audio_quantizer_map_count(map) };
    if map_count == 0 || map_count > MAX_WARP_SAMPLES as usize {
        unsafe { hirari_audio_quantizer_map_destroy(map) };
        return std::ptr::null_mut();
    }
    let mut native_map = vec![HirariAudioQuantizerMapPoint::default(); map_count];
    for (index, point) in native_map.iter_mut().enumerate() {
        if !unsafe {
            hirari_audio_quantizer_map_get(
                map,
                index,
                &mut point.source_sample,
                &mut point.timeline_sample,
            )
        } {
            unsafe { hirari_audio_quantizer_map_destroy(map) };
            return std::ptr::null_mut();
        }
    }
    unsafe { hirari_audio_quantizer_map_destroy(map) };

    let mut projected_targets = Vec::with_capacity(target_count);
    for target in targets {
        let capacity = match map_count.checked_add(2) {
            Some(capacity) => capacity,
            None => return std::ptr::null_mut(),
        };
        let mut projected = vec![HirariWarpMarker::default(); capacity];
        let mut projected_count = 0;
        if !unsafe {
            hirari_audio_quantizer_project_group_map(
                native_map.as_ptr(),
                native_map.len(),
                target.source_span,
                timeline_length,
                target.source_frames_per_timeline_frame,
                projected.as_mut_ptr(),
                projected.len(),
                &mut projected_count,
            )
        } {
            return std::ptr::null_mut();
        }
        projected.truncate(projected_count);
        projected_targets.push(projected);
    }

    Box::into_raw(Box::new(HirariAudioQuantizerGroupMaps {
        targets: projected_targets,
    }))
    .cast()
}

#[no_mangle]
pub unsafe extern "C" fn hirari_audio_quantizer_group_warp_map_count(
    maps: *const c_void,
    target_index: usize,
) -> usize {
    let Some(maps) = (unsafe { maps.cast::<HirariAudioQuantizerGroupMaps>().as_ref() }) else {
        return 0;
    };
    maps.targets.get(target_index).map_or(0, Vec::len)
}

#[no_mangle]
pub unsafe extern "C" fn hirari_audio_quantizer_group_warp_map_copy(
    maps: *const c_void,
    target_index: usize,
    output: *mut HirariWarpMarker,
    output_capacity: usize,
) -> bool {
    let Some(maps) = (unsafe { maps.cast::<HirariAudioQuantizerGroupMaps>().as_ref() }) else {
        return false;
    };
    let Some(target) = maps.targets.get(target_index) else {
        return false;
    };
    if target.len() > output_capacity || (!target.is_empty() && output.is_null()) {
        return false;
    }
    if !target.is_empty() {
        unsafe { std::slice::from_raw_parts_mut(output, target.len()).copy_from_slice(target) };
    }
    true
}

#[no_mangle]
pub unsafe extern "C" fn hirari_audio_quantizer_group_warp_maps_destroy(maps: *mut c_void) {
    if !maps.is_null() {
        drop(unsafe { Box::from_raw(maps.cast::<HirariAudioQuantizerGroupMaps>()) });
    }
}

/// Projects the shared timeline map into one region's source coordinates,
/// preserving only strictly increasing points and forcing both endpoints.
#[no_mangle]
pub unsafe extern "C" fn hirari_audio_quantizer_project_group_map(
    map: *const HirariAudioQuantizerMapPoint,
    map_count: usize,
    source_span: u64,
    timeline_span: u64,
    source_frames_per_timeline_frame: f64,
    output: *mut HirariWarpMarker,
    output_capacity: usize,
    output_count: *mut usize,
) -> bool {
    if map.is_null()
        || map_count == 0
        || map_count > MAX_WARP_SAMPLES as usize
        || map_count.checked_add(2).is_none()
        || source_span == 0
        || timeline_span == 0
        || timeline_span > MAX_WARP_SAMPLES
        || !source_frames_per_timeline_frame.is_finite()
        || source_frames_per_timeline_frame <= 0.0
        || output.is_null()
        || output_count.is_null()
        || output_capacity < map_count.saturating_add(2)
    {
        return false;
    }
    let map = std::slice::from_raw_parts(map, map_count);
    let mut markers = Vec::with_capacity(map_count + 2);
    for (index, point) in map.iter().enumerate() {
        let source_sample = if index + 1 == map_count {
            source_span
        } else {
            ((point.source_sample as f64 * source_frames_per_timeline_frame).round() as u64)
                .min(source_span)
        };
        let timeline_sample = point.timeline_sample;
        if markers.last().is_some_and(|previous: &HirariWarpMarker| {
            source_sample <= previous.source_sample || timeline_sample <= previous.timeline_sample
        }) {
            continue;
        }
        markers.push(HirariWarpMarker {
            source_sample,
            timeline_sample,
            transient: (index > 0 && index + 1 < map_count) as u8,
        });
    }
    if markers.first().is_none_or(|marker| marker.source_sample != 0 || marker.timeline_sample != 0)
    {
        markers.insert(0, HirariWarpMarker::default());
    }
    let replace_with_endpoint = markers.last().is_some_and(|marker| {
        marker.source_sample >= source_span || marker.timeline_sample >= timeline_span
    });
    if replace_with_endpoint {
        if let Some(last) = markers.last_mut() {
            *last = HirariWarpMarker {
                source_sample: source_span,
                timeline_sample: timeline_span,
                transient: 0,
            };
        }
    } else {
        markers.push(HirariWarpMarker {
            source_sample: source_span,
            timeline_sample: timeline_span,
            transient: 0,
        });
    }
    if markers.len() < 2 || markers.len() > output_capacity {
        return false;
    }
    std::slice::from_raw_parts_mut(output, markers.len()).copy_from_slice(&markers);
    *output_count = markers.len();
    true
}

/// RMS-normalizes each microphone, resamples it at the timeline rate, and
/// combines the channels into one phase-coherent analysis envelope.
#[no_mangle]
pub unsafe extern "C" fn hirari_audio_quantizer_build_group_envelope(
    channels: *const HirariAudioQuantizeChannelView,
    channel_count: usize,
    timeline_length: u64,
    output: *mut f32,
    output_capacity: usize,
) -> bool {
    if channels.is_null()
        || output.is_null()
        || channel_count == 0
        || channel_count > 32
        || timeline_length < 2
        || timeline_length > MAX_WARP_SAMPLES
        || output_capacity < timeline_length as usize
    {
        return false;
    }
    let channels = std::slice::from_raw_parts(channels, channel_count);
    let mut rms_values = Vec::with_capacity(channel_count);
    let mut strongest_rms = 0.0_f64;
    for channel in channels {
        if channel.samples.is_null()
            || channel.span < 2
            || !channel.source_frames_per_timeline_frame.is_finite()
            || channel.source_frames_per_timeline_frame <= 0.0
        {
            return false;
        }
        let mut energy = 0.0_f64;
        let mut finite_samples = 0_u64;
        for frame in 0..channel.span as usize {
            let sample = unsafe { *channel.samples.add(frame) };
            if sample.is_finite() {
                energy += sample as f64 * sample as f64;
                finite_samples += 1;
            }
        }
        let rms = if finite_samples > 0 {
            (energy / finite_samples as f64).sqrt()
        } else {
            0.0
        };
        if !rms.is_finite() {
            return false;
        }
        strongest_rms = strongest_rms.max(rms);
        rms_values.push(rms);
    }
    if strongest_rms <= 1.0e-12 {
        return false;
    }
    let rms_floor = (strongest_rms * 0.05).max(1.0e-9);
    let scales: Vec<f64> = rms_values
        .iter()
        .map(|rms| 1.0 / rms.max(rms_floor))
        .collect();
    let output = std::slice::from_raw_parts_mut(output, timeline_length as usize);
    for (frame, output_sample) in output.iter_mut().enumerate() {
        let mut energy = 0.0_f64;
        let mut active_channels = 0_u32;
        for (channel, scale) in channels.iter().zip(scales.iter().copied()) {
            let source_position = (frame as f64 * channel.source_frames_per_timeline_frame)
                .clamp(0.0, (channel.span - 1) as f64);
            let left = source_position as usize;
            let right = (left + 1).min(channel.span as usize - 1);
            let fraction = source_position - left as f64;
            let a = unsafe { *channel.samples.add(left) };
            let b = unsafe { *channel.samples.add(right) };
            if !a.is_finite() || !b.is_finite() {
                continue;
            }
            let normalized = (a as f64 + (b as f64 - a as f64) * fraction) * scale;
            if !normalized.is_finite() {
                continue;
            }
            energy += normalized * normalized;
            active_channels += 1;
        }
        *output_sample = if active_channels > 0 {
            (energy / active_channels as f64).sqrt() as f32
        } else {
            0.0
        };
    }
    true
}

#[no_mangle]
pub unsafe extern "C" fn hirari_audio_quantizer_build_group_map(
    inputs: *const *const f32,
    channels: u32,
    len: u64,
    timeline_start: u64,
    grid_beats: f64,
    strength: f32,
    swing: f32,
    tempo_map: *mut c_void,
    sample_rate: f64,
) -> *mut c_void {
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
            None,
        )
    }
}

/// Groove variant of [`hirari_audio_quantizer_build_group_map`]: each grid
/// line's target is `grid_beat + groove_offset_at(grid_beat)` instead of
/// the swing-shifted grid line.
#[no_mangle]
pub unsafe extern "C" fn hirari_audio_quantizer_build_group_map_groove(
    inputs: *const *const f32,
    channels: u32,
    len: u64,
    timeline_start: u64,
    grid_beats: f64,
    strength: f32,
    swing: f32,
    tempo_map: *mut c_void,
    sample_rate: f64,
    groove_points: *const HirariAudioQuantizerGroovePoint,
    groove_point_count: usize,
    groove_length_beats: f64,
) -> *mut c_void {
    if groove_point_count == 0 || groove_points.is_null() {
        return std::ptr::null_mut();
    }
    let points = unsafe { std::slice::from_raw_parts(groove_points, groove_point_count) };
    if !groove_points_valid(points, groove_length_beats) {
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
            Some((points, groove_length_beats)),
            None,
        )
    }
}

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
