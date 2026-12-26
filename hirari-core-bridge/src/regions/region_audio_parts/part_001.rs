
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr;
use std::sync::{Mutex, OnceLock};
use std::thread;

use crate::region_edit_host::{host_ops, HirariRegionHostOps};
use crate::waveform_cache::{analysis_waveform_peak_envelope, resample_waveform_peak_envelope};

/// Matches the native `get_region_audio_interleaved` guard.
#[cfg(test)]
const MAX_INTERLEAVED_FRAMES: u32 = 16 * 1024 * 1024;
/// Matches the native ARA2 range-read guard.
const MAX_RANGE_SAMPLES: u32 = 1 << 20;
const MAX_CHANNELS: u32 = 32;
const MAX_PATH_BYTES: usize = 1 << 20;
/// The cache stores one fixed-resolution envelope per region.
const CACHED_PEAK_COUNT: u32 = 2048;
/// Enough source detail for a zoomed timeline or a repeated phrase.
const TIMELINE_PEAK_COUNT: u32 = 1024;

/// Owned `Vec<f32>` returned to the native caller, which copies it into a
/// `rust::Vec` and destroys the handle.
struct FloatBuffer(Vec<f32>);

fn float_buffer(values: Vec<f32>) -> *mut c_void {
    Box::into_raw(Box::new(FloatBuffer(values))).cast()
}

#[no_mangle]
pub unsafe extern "C" fn hirari_float_buffer_len(buffer: *const c_void) -> usize {
    unsafe { buffer.cast::<FloatBuffer>().as_ref() }.map_or(0, |buffer| buffer.0.len())
}

#[no_mangle]
pub unsafe extern "C" fn hirari_float_buffer_data(buffer: *const c_void) -> *const f32 {
    unsafe { buffer.cast::<FloatBuffer>().as_ref() }.map_or(ptr::null(), |buffer| buffer.0.as_ptr())
}

#[no_mangle]
pub unsafe extern "C" fn hirari_float_buffer_destroy(buffer: *mut c_void) {
    if !buffer.is_null() {
        drop(unsafe { Box::from_raw(buffer.cast::<FloatBuffer>()) });
    }
}

fn finite(value: f32) -> f32 {
    if value.is_finite() {
        value
    } else {
        0.0
    }
}

/// A native audio buffer retained for the duration of one call or one cache
/// build. `audio_view` hands out channel pointers that stay valid until the
/// handle is released.
struct RetainedAudio {
    ops: HirariRegionHostOps,
    handle: *mut c_void,
}

impl RetainedAudio {
    fn summary(&self) -> Option<(u32, u64)> {
        let view = self.ops.audio_view?;
        let mut samples = 0u64;
        let channels = unsafe { view(self.handle, ptr::null_mut(), 0, &mut samples) };
        if channels == 0 || channels > MAX_CHANNELS {
            return None;
        }
        Some((channels, samples))
    }

    /// Returns the channel count, the frame count, and one pointer per channel.
    fn view(&self) -> Option<(u32, u64, Vec<*const f32>)> {
        let (channels, samples) = self.summary()?;
        if samples == 0 {
            return None;
        }
        let view = self.ops.audio_view?;
        let mut pointers = vec![ptr::null(); channels as usize];
        let mut written_samples = 0u64;
        if unsafe {
            view(
                self.handle,
                pointers.as_mut_ptr(),
                pointers.len(),
                &mut written_samples,
            )
        } != channels
        {
            return None;
        }
        if pointers.iter().any(|pointer| pointer.is_null()) {
            return None;
        }
        Some((channels, samples, pointers))
    }
}

impl Drop for RetainedAudio {
    fn drop(&mut self) {
        if let Some(release) = self.ops.release_audio {
            unsafe { release(self.handle) };
        }
    }
}

// The handle is only read through immutable channel pointers after the native
// decoder returns it, and releasing it only drops a shared reference.
unsafe impl Send for RetainedAudio {}

fn region_path(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
) -> Option<Vec<u8>> {
    let path = ops.region_path?;
    let length = unsafe { path(host, track_id, region_id, ptr::null_mut(), 0) };
    if length == 0 || length > MAX_PATH_BYTES {
        return None;
    }
    let mut bytes = vec![0u8; length];
    if unsafe { path(host, track_id, region_id, bytes.as_mut_ptr(), bytes.len()) } != length {
        return None;
    }
    Some(bytes)
}

fn decode(ops: &HirariRegionHostOps, path: &[u8]) -> Option<(RetainedAudio, f64)> {
    // The import cache owns decoding and the planar build; this only wraps the
    // owned handle so the region can read it through the host callbacks.
    let (handle, sample_rate, _channels, _frames) =
        crate::audio_import_cache::import_audio_file(path)?;
    Some((RetainedAudio { ops: *ops, handle }, sample_rate))
}

fn opened_region(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
) -> Option<(RetainedAudio, f64)> {
    let path = region_path(ops, host, track_id, region_id)?;
    decode(ops, &path)
}

/// Decodes one region's full source file to mono samples at its native
/// sample rate. The slice spans the whole source (not the trimmed
/// region window); callers offset by the region's source offset.
/// Returns `None` for undecodable regions or absurdly long sources.
pub(crate) fn region_source_mono_samples(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
) -> Option<(Vec<f32>, f64)> {
    const MAX_FRAMES: u64 = 1 << 24;
    if host.is_null() || track_id == 0 || region_id == 0 {
        return None;
    }
    let ops = host_ops()?;
    let (audio, sample_rate) = opened_region(&ops, host, track_id, region_id)?;
    let (channels, samples, pointers) = audio.view()?;
    if samples == 0 || samples > MAX_FRAMES {
        return None;
    }
    let slices = channel_slices(&pointers, samples);
    let frames = samples as usize;
    let mut mono = Vec::with_capacity(frames);
    for frame in 0..frames {
        let mut sum = 0.0f32;
        for slice in &slices {
            sum += finite(slice[frame]);
        }
        mono.push(sum / slices.len().max(1) as f32);
    }
    let _ = channels;
    Some((mono, sample_rate))
}

fn channel_slices(pointers: &[*const f32], samples: u64) -> Vec<&[f32]> {
    pointers
        .iter()
        .map(|pointer| unsafe { std::slice::from_raw_parts(*pointer, samples as usize) })
        .collect()
}

#[cfg(test)]
fn interleaved_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    max_frames: u32,
) -> Vec<f32> {
    if host.is_null() || max_frames == 0 || max_frames > MAX_INTERLEAVED_FRAMES {
        return Vec::new();
    }
    let Some((audio, _)) = opened_region(ops, host, track_id, region_id) else {
        return Vec::new();
    };
    let Some((channels, samples, pointers)) = audio.view() else {
        return Vec::new();
    };
    if channels != 2 || samples > u64::from(max_frames) {
        return Vec::new();
    }
    let frames = samples as usize;
    let left = unsafe { std::slice::from_raw_parts(pointers[0], frames) };
    let right = unsafe { std::slice::from_raw_parts(pointers[1], frames) };
    let mut out = Vec::with_capacity(frames * 2);
    for frame in 0..frames {
        out.push(finite(left[frame]));
        out.push(finite(right[frame]));
    }
    out
}

fn range_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    start_frame: u64,
    frames: u32,
    channels: u32,
) -> Vec<f32> {
    if track_id == 0
        || region_id == 0
        || frames == 0
        || channels == 0
        || channels > MAX_CHANNELS
        || frames > MAX_RANGE_SAMPLES / channels
    {
        return Vec::new();
    }
    let Some((audio, _)) = opened_region(ops, host, track_id, region_id) else {
        return Vec::new();
    };
    let Some((available_channels, samples, pointers)) = audio.view() else {
        return Vec::new();
    };
    if channels > available_channels || start_frame >= samples {
        return Vec::new();
    }
    let read_frames = u64::from(frames).min(samples - start_frame) as usize;
    let start = start_frame as usize;
    let sources = channel_slices(&pointers[..channels as usize], samples);
    let mut out = Vec::with_capacity(read_frames * channels as usize);
    for frame in 0..read_frames {
        for source in &sources {
            out.push(finite(source[start + frame]));
        }
    }
    out
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_audio_interleaved_range(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    start_frame: u64,
    frames: u32,
    channels: u32,
) -> *mut c_void {
    let Some(ops) = host_ops() else {
        return float_buffer(Vec::new());
    };
    float_buffer(range_with(
        &ops,
        host,
        track_id,
        region_id,
        start_frame,
        frames,
        channels,
    ))
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_source_frame_count(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
) -> u64 {
    if host.is_null() || track_id == 0 || region_id == 0 {
        return 0;
    }
    let Some(ops) = host_ops() else { return 0 };
    opened_region(&ops, host, track_id, region_id)
        .and_then(|(audio, _)| audio.summary().map(|(_, samples)| samples))
        .unwrap_or(0)
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_source_sample_rate(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
) -> f64 {
    if host.is_null() || track_id == 0 || region_id == 0 {
        return 0.0;
    }
    let Some(ops) = host_ops() else { return 0.0 };
    let Some((_, sample_rate)) = opened_region(&ops, host, track_id, region_id) else {
        return 0.0;
    };
    if sample_rate.is_finite() && sample_rate > 0.0 {
        sample_rate
    } else {
        0.0
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_audio_channel_count(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
) -> u32 {
    if host.is_null() {
        return 0;
    }
    let Some(ops) = host_ops() else { return 0 };
    opened_region(&ops, host, track_id, region_id)
        .and_then(|(audio, _)| audio.summary().map(|(channels, _)| channels))
        .unwrap_or(0)
}

#[derive(Default)]
struct PeakEntry {
    peaks: Option<Vec<f32>>,
    /// Bumped by invalidation so an in-flight build cannot republish.
    generation: u64,
    building: bool,
}

static PEAK_CACHE: OnceLock<Mutex<HashMap<(usize, u32), PeakEntry>>> = OnceLock::new();

fn peak_cache() -> &'static Mutex<HashMap<(usize, u32), PeakEntry>> {
    PEAK_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn cached_resampled(key: (usize, u32), num_peaks: u32) -> Option<Vec<f32>> {
    let cache = peak_cache().lock().ok()?;
    let peaks = cache.get(&key)?.peaks.as_ref()?;
    Some(resample_waveform_peak_envelope(peaks, num_peaks))
}

/// Per-host bound on cached peak entries (~16 MiB of envelopes). The
/// cache is invalidated per region on edits and cleared per host on
/// project switch, but a session that only grows regions would otherwise
/// retain every envelope forever; evict completed entries of the same
/// host (rebuilds are on-demand, so this only costs a re-decode).
const MAX_PEAK_CACHE_ENTRIES_PER_HOST: usize = 1024;

/// Registers a build for the current entry generation. Returns the generation
/// a worker must publish under, or `None` when a build is already running.
fn register_build(key: (usize, u32)) -> Option<u64> {
    let mut cache = peak_cache().lock().ok()?;
    if !cache.contains_key(&key)
        && cache.keys().filter(|(host, _)| *host == key.0).count()
            >= MAX_PEAK_CACHE_ENTRIES_PER_HOST
    {
        if let Some(evict) = cache
            .iter()
            .find(|((host, _), entry)| *host == key.0 && !entry.building)
            .map(|(evict_key, _)| *evict_key)
        {
            cache.remove(&evict);
        }
    }
    let entry = cache.entry(key).or_default();
    if entry.building {
        return None;
    }
    entry.building = true;
    Some(entry.generation)
}

fn publish_build(key: (usize, u32), generation: u64, peaks: Option<Vec<f32>>) {
    let Ok(mut cache) = peak_cache().lock() else {
        return;
    };
    let Some(entry) = cache.get_mut(&key) else {
        return;
    };
    entry.building = false;
    if entry.generation == generation {
        entry.peaks = peaks;
    }
    if entry.peaks.is_none() {
        cache.remove(&key);
    }
}

fn build_peaks(audio: &RetainedAudio) -> Option<Vec<f32>> {
    let (channels, samples, pointers) = audio.view()?;
    let slices = channel_slices(&pointers, samples);
    let right = if channels > 1 { slices[1] } else { slices[0] };
    let peaks = analysis_waveform_peak_envelope(slices[0], right, CACHED_PEAK_COUNT);
    (peaks.len() == CACHED_PEAK_COUNT as usize * 2).then_some(peaks)
}

fn spawn_build(key: (usize, u32), generation: u64, audio: RetainedAudio) {
    let spawned = thread::Builder::new()
        .name("hirari-region-waveform".to_owned())
        .spawn(move || {
            let peaks = build_peaks(&audio);
            publish_build(key, generation, peaks);
        });
    if spawned.is_err() {
        publish_build(key, generation, None);
    }
}

/// Retain the buffer used for playback while the engine is alive. For an
/// unloaded region give the worker an owned path to try instead.
pub(crate) fn queue_region_waveform(host: *mut c_void, track_id: u32, region_id: u32) -> u64 {
    let Some(ops) = host_ops() else {
        return 0;
    };
    let audio = ops.retain_audio.and_then(|retain| {
        let handle = unsafe { retain(host, track_id, region_id) };
        (!handle.is_null()).then(|| RetainedAudio { ops, handle })
    });
    let path = if audio.is_none() {
        region_path(&ops, host, track_id, region_id)
    } else {
        None
    };
    if audio.is_none() && path.is_none() {
        return 0;
    }
    crate::async_snapshots::queue_waveform_snapshot(move || {
        let Some(audio) = audio.or_else(|| decode(&ops, path.as_deref()?).map(|(audio, _)| audio))
        else {
            return Vec::new();
        };
        let Some((channels, samples, pointers)) = audio.view() else {
            return Vec::new();
        };
        let slices = channel_slices(&pointers, samples);
        let right = if channels > 1 { slices[1] } else { slices[0] };
        analysis_waveform_peak_envelope(slices[0], right, TIMELINE_PEAK_COUNT)
    })
}

fn waveform_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    num_peaks: u32,
) -> Vec<f32> {
    if host.is_null() || region_id == 0 || num_peaks == 0 {
        return Vec::new();
    }
    let key = (host as usize, region_id);
    if let Some(peaks) = cached_resampled(key, num_peaks) {
        return peaks;
    }
    let Some((audio, _)) = opened_region(ops, host, track_id, region_id) else {
        return Vec::new();
    };
    let Some((channels, samples, pointers)) = audio.view() else {
        return Vec::new();
    };
    let slices = channel_slices(&pointers, samples);
    let right = if channels > 1 { slices[1] } else { slices[0] };
    let peaks = analysis_waveform_peak_envelope(slices[0], right, num_peaks);
    if let Some(generation) = register_build(key) {
        spawn_build(key, generation, audio);
    }
    peaks
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_waveform(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    num_peaks: u32,
) -> *mut c_void {
    let Some(ops) = host_ops() else {
        return float_buffer(Vec::new());
    };
    float_buffer(waveform_with(&ops, host, track_id, region_id, num_peaks))
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_waveform_forget(host: *mut c_void, region_id: u32) {
    if host.is_null() || region_id == 0 {
        return;
    }
    let Ok(mut cache) = peak_cache().lock() else {
        return;
    };
    let key = (host as usize, region_id);
    let Some(entry) = cache.get_mut(&key) else {
        return;
    };
    entry.generation = entry.generation.wrapping_add(1);
    entry.peaks = None;
    if !entry.building {
        cache.remove(&key);
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_waveform_clear(host: *mut c_void) {
    if host.is_null() {
        return;
    }
    let Ok(mut cache) = peak_cache().lock() else {
        return;
    };
    let owner = host as usize;
    cache.retain(|(entry_owner, _), _| *entry_owner != owner);
}
