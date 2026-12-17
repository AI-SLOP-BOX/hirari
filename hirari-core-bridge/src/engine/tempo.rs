#[derive(Clone, Debug, PartialEq)]
pub struct TempoEvent {
    pub sample_pos: u64,
    pub bpm: f64,
    pub ramp: bool,
    pub world_beats: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct NativeTempoMapEvent {
    sample_pos: u64,
    bpm: f64,
    ramp: bool,
    world_beats: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct NativeTimeSignatureEvent {
    sample_pos: u64,
    numerator: u8,
    denominator: u8,
    beat: f64,
}

struct NativeTempoMap {
    events: arc_swap::ArcSwap<Vec<NativeTempoMapEvent>>,
    signatures: arc_swap::ArcSwap<Vec<NativeTimeSignatureEvent>>,
    writer: std::sync::Mutex<()>,
    sample_rate_bits: std::sync::atomic::AtomicU64,
    /// False until a mutator or rescale records an authoring rate.
    /// The initial 48 kHz in `sample_rate_bits` is only a placeholder
    /// default, NOT an authority: before anchoring, every anchor
    /// sits at position 0 (scale-invariant) and replay must fall
    /// back to its captured rate instead of converting against 48k.
    rate_anchored: std::sync::atomic::AtomicBool,
    current_bpm_bits: std::sync::atomic::AtomicU32,
}

impl NativeTempoMap {
    fn new() -> Self {
        Self {
            events: arc_swap::ArcSwap::from_pointee(Vec::new()),
            signatures: arc_swap::ArcSwap::from_pointee(vec![NativeTimeSignatureEvent {
                sample_pos: 0,
                numerator: 4,
                denominator: 4,
                beat: 0.0,
            }]),
            writer: std::sync::Mutex::new(()),
            sample_rate_bits: std::sync::atomic::AtomicU64::new(48_000.0f64.to_bits()),
            rate_anchored: std::sync::atomic::AtomicBool::new(false),
            current_bpm_bits: std::sync::atomic::AtomicU32::new(120.0f32.to_bits()),
        }
    }
}

unsafe fn tempo_map_from_ptr<'a>(state: *const std::ffi::c_void) -> Option<&'a NativeTempoMap> {
    if state.is_null() {
        None
    } else {
        Some(unsafe { &*state.cast::<NativeTempoMap>() })
    }
}

#[no_mangle]
pub extern "C" fn hirari_tempo_map_create() -> *mut std::ffi::c_void {
    Box::into_raw(Box::new(NativeTempoMap::new())).cast()
}

#[no_mangle]
pub unsafe extern "C" fn hirari_tempo_map_destroy(state: *mut std::ffi::c_void) {
    if !state.is_null() {
        unsafe { drop(Box::from_raw(state.cast::<NativeTempoMap>())) };
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_tempo_map_add_tempo(
    state: *mut std::ffi::c_void,
    sample_pos: u64,
    bpm: f64,
    sample_rate: f64,
    ramp: bool,
) -> bool {
    let Some(state) = (unsafe { state.cast::<NativeTempoMap>().as_ref() }) else {
        return false;
    };
    let _writer = state
        .writer
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let current = state.events.load_full();
    let mut candidate = vec![
        NativeTempoMapEvent {
            sample_pos: 0,
            bpm: 0.0,
            ramp: false,
            world_beats: 0.0,
        };
        current.len().saturating_add(1)
    ];
    let count = unsafe {
        hirari_tempo_add_event_at_sample(
            current.as_ptr().cast(),
            current.len(),
            candidate.as_mut_ptr().cast(),
            candidate.len(),
            sample_pos,
            bpm,
            ramp,
            sample_rate,
        )
    };
    if count == 0 {
        return false;
    }
    candidate.truncate(count);
    state
        .sample_rate_bits
        .store(sample_rate.to_bits(), std::sync::atomic::Ordering::Relaxed);
    state
        .rate_anchored
        .store(true, std::sync::atomic::Ordering::Relaxed);
    state.events.store(std::sync::Arc::new(candidate));
    true
}

#[no_mangle]
pub unsafe extern "C" fn hirari_tempo_map_replace_events_at_beats(
    state: *mut std::ffi::c_void,
    events: *const std::ffi::c_void,
    event_count: usize,
    sample_rate: f64,
) -> bool {
    let Some(state) = (unsafe { state.cast::<NativeTempoMap>().as_ref() }) else {
        return false;
    };
    if events.is_null() || event_count == 0 {
        return false;
    }
    let _writer = state
        .writer
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut candidate = unsafe {
        std::slice::from_raw_parts(events.cast::<NativeTempoMapEvent>(), event_count).to_vec()
    };
    if !unsafe {
        hirari_tempo_replace_events_at_beats(
            candidate.as_mut_ptr().cast(),
            event_count,
            sample_rate,
        )
    } {
        return false;
    }
    state
        .sample_rate_bits
        .store(sample_rate.to_bits(), std::sync::atomic::Ordering::Relaxed);
    state
        .rate_anchored
        .store(true, std::sync::atomic::Ordering::Relaxed);
    state.events.store(std::sync::Arc::new(candidate));
    true
}

#[no_mangle]
pub unsafe extern "C" fn hirari_tempo_map_remove_tempo(
    state: *mut std::ffi::c_void,
    sample_pos: u64,
    sample_rate: f64,
) -> bool {
    let Some(state) = (unsafe { state.cast::<NativeTempoMap>().as_ref() }) else {
        return false;
    };
    let _writer = state
        .writer
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let current = state.events.load_full();
    let mut candidate = vec![
        NativeTempoMapEvent {
            sample_pos: 0,
            bpm: 0.0,
            ramp: false,
            world_beats: 0.0,
        };
        current.len()
    ];
    let count = unsafe {
        hirari_tempo_remove_event_at_sample(
            current.as_ptr().cast(),
            current.len(),
            candidate.as_mut_ptr().cast(),
            candidate.len(),
            sample_pos,
            sample_rate,
        )
    };
    if count == 0 {
        return false;
    }
    candidate.truncate(count);
    state
        .sample_rate_bits
        .store(sample_rate.to_bits(), std::sync::atomic::Ordering::Relaxed);
    state
        .rate_anchored
        .store(true, std::sync::atomic::Ordering::Relaxed);
    state.events.store(std::sync::Arc::new(candidate));
    true
}

#[no_mangle]
pub unsafe extern "C" fn hirari_tempo_map_clear(
    state: *mut std::ffi::c_void,
    sample_rate: f64,
    initial_bpm: f64,
) -> bool {
    let Some(state) = (unsafe { state.cast::<NativeTempoMap>().as_ref() }) else {
        return false;
    };
    // Clearing commits the replacement base event and records the rate
    // as the anchor later rescales replay against, so both must admit
    // the shared ranges every save/load gate requires (rate via
    // `dsp_limits`, BPM 20..=300 like the project tempo contracts and
    // `hirari_tempo_replace_events_at_beats`), not merely positive
    // values a persisted project would later refuse.
    if !crate::dsp_limits::is_supported_sample_rate(sample_rate)
        || !initial_bpm.is_finite()
        || !(20.0..=300.0).contains(&initial_bpm)
    {
        return false;
    }
    let _writer = state
        .writer
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    state
        .events
        .store(std::sync::Arc::new(vec![NativeTempoMapEvent {
            sample_pos: 0,
            bpm: initial_bpm,
            ramp: false,
            world_beats: 0.0,
        }]));
    state
        .sample_rate_bits
        .store(sample_rate.to_bits(), std::sync::atomic::Ordering::Relaxed);
    state
        .rate_anchored
        .store(true, std::sync::atomic::Ordering::Relaxed);
    true
}

#[no_mangle]
pub unsafe extern "C" fn hirari_tempo_map_add_time_signature(
    state: *mut std::ffi::c_void,
    beat: f64,
    numerator: u8,
    denominator: u8,
    sample_rate: f64,
) -> bool {
    let Some(state) = (unsafe { state.cast::<NativeTempoMap>().as_ref() }) else {
        return false;
    };
    let _writer = state
        .writer
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let signatures = state.signatures.load_full();
    let tempos = state.events.load_full();
    let mut candidate = vec![
        NativeTimeSignatureEvent {
            sample_pos: 0,
            numerator: 0,
            denominator: 0,
            beat: 0.0,
        };
        signatures.len().saturating_add(1)
    ];
    let count = unsafe {
        hirari_time_signature_add(
            signatures.as_ptr().cast(),
            signatures.len(),
            candidate.as_mut_ptr().cast(),
            candidate.len(),
            tempos.as_ptr().cast(),
            tempos.len(),
            beat,
            numerator,
            denominator,
            sample_rate,
        )
    };
    if count == 0 {
        return false;
    }
    candidate.truncate(count);
    // Record the authoring rate like every tempo-event mutator: the
    // recorded rate is the rescale authority, and a signature-only
    // edit must not leave it stale (round-21 audit).
    state
        .sample_rate_bits
        .store(sample_rate.to_bits(), std::sync::atomic::Ordering::Relaxed);
    state
        .rate_anchored
        .store(true, std::sync::atomic::Ordering::Relaxed);
    state.signatures.store(std::sync::Arc::new(candidate));
    true
}

#[no_mangle]
pub unsafe extern "C" fn hirari_tempo_map_remove_time_signature(
    state: *mut std::ffi::c_void,
    beat: f64,
    sample_rate: f64,
) -> bool {
    let Some(state) = (unsafe { state.cast::<NativeTempoMap>().as_ref() }) else {
        return false;
    };
    let _writer = state
        .writer
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let current = state.signatures.load_full();
    let mut candidate = vec![
        NativeTimeSignatureEvent {
            sample_pos: 0,
            numerator: 0,
            denominator: 0,
            beat: 0.0,
        };
        current.len()
    ];
    let count = unsafe {
        hirari_time_signature_remove(
            current.as_ptr().cast(),
            current.len(),
            candidate.as_mut_ptr().cast(),
            candidate.len(),
            beat,
            sample_rate,
        )
    };
    if count == 0 {
        return false;
    }
    candidate.truncate(count);
    state
        .sample_rate_bits
        .store(sample_rate.to_bits(), std::sync::atomic::Ordering::Relaxed);
    state
        .rate_anchored
        .store(true, std::sync::atomic::Ordering::Relaxed);
    state.signatures.store(std::sync::Arc::new(candidate));
    true
}

#[no_mangle]
pub unsafe extern "C" fn hirari_tempo_map_clear_time_signatures(
    state: *mut std::ffi::c_void,
) -> bool {
    let Some(state) = (unsafe { state.cast::<NativeTempoMap>().as_ref() }) else {
        return false;
    };
    let _writer = state
        .writer
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    state
        .signatures
        .store(std::sync::Arc::new(vec![NativeTimeSignatureEvent {
            sample_pos: 0,
            numerator: 4,
            denominator: 4,
            beat: 0.0,
        }]));
    true
}

/// The rate the map last recorded (by a mutator or a rescale): the
/// authoring rate of the anchors currently stored. History replay
/// uses it to convert captured-rate coordinates to current units.
/// `None` until a mutator anchors a rate — the initial 48 kHz
/// placeholder must never be trusted as an authoring rate.
pub(crate) fn recorded_sample_rate(state: *mut std::ffi::c_void) -> Option<f64> {
    let state = (unsafe { state.cast::<NativeTempoMap>().as_ref() })?;
    if !state.rate_anchored.load(std::sync::atomic::Ordering::Relaxed) {
        return None;
    }
    let rate = f64::from_bits(state.sample_rate_bits.load(std::sync::atomic::Ordering::Relaxed));
    (rate.is_finite() && rate > 0.0).then_some(rate)
}

/// Rescales every anchor's `sample_pos` (tempo events and time signatures)
/// from the rate the map itself recorded (`sample_rate_bits`, written by
/// every tempo mutator) to `new_rate`, preserving `world_beats`. The stored
/// rate is authoritative — there is no caller-supplied old rate — so a call
/// at the already-authored rate is a no-op: a `prepare_to_play` that follows
/// a project load, which authors the map at the document rate before
/// re-preparing, cannot double-scale it. A never-authored map
/// (default anchors only, all at position 0) just records the new
/// rate. Returns false, untouched, for a null map, an invalid
/// `new_rate`, or an invalid recorded rate.
///
/// Silent by design: this publishes directly under the writer lock and
/// records no undo entry, posts no history, and marks nothing changed — a
/// device format swap is not a tempo edit, and the caller runs it inside
/// the quiesced format transaction. Declared history residual: undo/redo
/// closures recorded before a switch captured old-rate `sample_pos` and
/// `sample_rate` (see `set_tempo_at` / `apply_tempo_event` in the runtime
/// tempo edit hosts), so replaying such an entry after a switch re-applies
/// at the captured old coordinates; this function neither creates nor
/// rewrites those entries, and fixing replay belongs to the history layer
/// (capture beats, re-resolve at the replay rate). See
/// `rescale_tempo_events` for collapse handling.
#[no_mangle]
pub unsafe extern "C" fn hirari_tempo_map_rescale_for_sample_rate(
    state: *mut std::ffi::c_void,
    new_rate: f64,
) -> bool {
    let Some(state) = (unsafe { state.cast::<NativeTempoMap>().as_ref() }) else {
        return false;
    };
    if !crate::dsp_limits::is_supported_sample_rate(new_rate) {
        return false;
    }
    let _writer = state
        .writer
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let old_rate = f64::from_bits(
        state
            .sample_rate_bits
            .load(std::sync::atomic::Ordering::Relaxed),
    );
    if !crate::dsp_limits::is_supported_sample_rate(old_rate) {
        return false;
    }
    if !state.rate_anchored.load(std::sync::atomic::Ordering::Relaxed) {
        // Never authored: every anchor sits at position 0, which is
        // scale-invariant — record the new rate without scaling.
        state
            .sample_rate_bits
            .store(new_rate.to_bits(), std::sync::atomic::Ordering::Relaxed);
        state
            .rate_anchored
            .store(true, std::sync::atomic::Ordering::Relaxed);
        return true;
    }
    if old_rate == new_rate {
        return true;
    }
    let mut events = (*state.events.load_full()).clone();
    if !rescale_tempo_events(&mut events, old_rate, new_rate) {
        return false;
    }
    let mut signatures = (*state.signatures.load_full()).clone();
    if !rescale_time_signature_events(&mut signatures, old_rate, new_rate) {
        return false;
    }
    state
        .sample_rate_bits
        .store(new_rate.to_bits(), std::sync::atomic::Ordering::Relaxed);
    state
        .rate_anchored
        .store(true, std::sync::atomic::Ordering::Relaxed);
    state.events.store(std::sync::Arc::new(events));
    state.signatures.store(std::sync::Arc::new(signatures));
    true
}

#[no_mangle]
pub unsafe extern "C" fn hirari_tempo_map_get_event_count(state: *const std::ffi::c_void) -> usize {
    unsafe { tempo_map_from_ptr(state) }.map_or(0, |map| map.events.load().len())
}

/// Copies the tempo events in the order the project encoder expects.
pub(crate) unsafe fn project_tempo_events(state: *const std::ffi::c_void) -> Vec<(u64, f64, bool)> {
    let Some(map) = (unsafe { tempo_map_from_ptr(state) }) else {
        return Vec::new();
    };
    map.events
        .load()
        .iter()
        .map(|event| (event.sample_pos, event.bpm, event.ramp))
        .collect()
}

#[no_mangle]
pub unsafe extern "C" fn hirari_tempo_map_copy_events(
    state: *const std::ffi::c_void,
    output: *mut std::ffi::c_void,
    capacity: usize,
) -> usize {
    let Some(map) = (unsafe { tempo_map_from_ptr(state) }) else {
        return 0;
    };
    let events = map.events.load();
    if output.is_null() || capacity < events.len() {
        return events.len();
    }
    unsafe {
        std::slice::from_raw_parts_mut(output.cast::<NativeTempoMapEvent>(), events.len())
            .copy_from_slice(&events);
    }
    events.len()
}

#[no_mangle]
pub unsafe extern "C" fn hirari_tempo_map_get_event_at(
    state: *const std::ffi::c_void,
    sample_pos: u64,
    output: *mut std::ffi::c_void,
) -> bool {
    let Some(map) = (unsafe { tempo_map_from_ptr(state) }) else {
        return false;
    };
    if output.is_null() {
        return false;
    }
    let events = map.events.load();
    let Some(event) = events.iter().find(|event| event.sample_pos == sample_pos) else {
        return false;
    };
    unsafe { output.cast::<NativeTempoMapEvent>().write(*event) };
    true
}

#[no_mangle]
pub unsafe extern "C" fn hirari_tempo_map_get_signature_count(
    state: *const std::ffi::c_void,
) -> usize {
    unsafe { tempo_map_from_ptr(state) }.map_or(0, |map| map.signatures.load().len())
}

#[no_mangle]
pub unsafe extern "C" fn hirari_tempo_map_copy_signatures(
    state: *const std::ffi::c_void,
    output: *mut std::ffi::c_void,
    capacity: usize,
) -> usize {
    let Some(map) = (unsafe { tempo_map_from_ptr(state) }) else {
        return 0;
    };
    let signatures = map.signatures.load();
    if output.is_null() || capacity < signatures.len() {
        return signatures.len();
    }
    unsafe {
        std::slice::from_raw_parts_mut(output.cast::<NativeTimeSignatureEvent>(), signatures.len())
            .copy_from_slice(&signatures);
    }
    signatures.len()
}

#[no_mangle]
pub unsafe extern "C" fn hirari_tempo_map_get_signature_at(
    state: *const std::ffi::c_void,
    beat: f64,
    output: *mut std::ffi::c_void,
) -> bool {
    let Some(map) = (unsafe { tempo_map_from_ptr(state) }) else {
        return false;
    };
    let signatures = map.signatures.load();
    unsafe {
        hirari_time_signature_find(signatures.as_ptr().cast(), signatures.len(), beat, output)
    }
}

/// Finds the last signature event at or before `beat` (the segment
/// actually playing at that beat), writing its beat/numerator/
/// denominator through the out-pointers. Returns false when no event
/// sits at or before the beat (callers fall back to their default).
/// Unlike `get_signature_at` (exact-beat lookup), this never guesses:
/// events are compared by their stored beat values.
#[no_mangle]
pub unsafe extern "C" fn hirari_tempo_map_get_signature_before(
    state: *const std::ffi::c_void,
    beat: f64,
    out_beat: *mut f64,
    out_numerator: *mut u8,
    out_denominator: *mut u8,
) -> bool {
    let Some(map) = (unsafe { tempo_map_from_ptr(state) }) else {
        return false;
    };
    if out_beat.is_null()
        || out_numerator.is_null()
        || out_denominator.is_null()
        || !beat.is_finite()
        || beat < 0.0
    {
        return false;
    }
    let signatures = map.signatures.load();
    let Some(event) = signatures
        .iter()
        .filter(|event| event.beat <= beat + 1e-9)
        .max_by(|left, right| {
            left.beat
                .partial_cmp(&right.beat)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
    else {
        return false;
    };
    unsafe {
        *out_beat = event.beat;
        *out_numerator = event.numerator;
        *out_denominator = event.denominator;
    }
    true
}

#[no_mangle]
pub unsafe extern "C" fn hirari_tempo_map_samples_to_beats(
    state: *const std::ffi::c_void,
    samples: u64,
    sample_rate: f64,
) -> f64 {
    let Some(map) = (unsafe { tempo_map_from_ptr(state) }) else {
        return 0.0;
    };
    let events = map.events.load();
    unsafe {
        hirari_tempo_samples_to_beats(events.as_ptr().cast(), events.len(), samples, sample_rate)
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_tempo_map_beats_to_samples(
    state: *const std::ffi::c_void,
    beats: f64,
    sample_rate: f64,
) -> u64 {
    let Some(map) = (unsafe { tempo_map_from_ptr(state) }) else {
        return 0;
    };
    let events = map.events.load();
    unsafe {
        hirari_tempo_beats_to_samples(events.as_ptr().cast(), events.len(), beats, sample_rate)
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_tempo_map_get_current_bpm(state: *const std::ffi::c_void) -> f32 {
    unsafe { tempo_map_from_ptr(state) }.map_or(120.0, |map| {
        f32::from_bits(
            map.current_bpm_bits
                .load(std::sync::atomic::Ordering::Acquire),
        )
    })
}

/// Reads the authored tempo at an offline block's position.
/// `state` must be null or a live tempo map.
pub(crate) unsafe fn bpm_at_sample(state: *const std::ffi::c_void, sample: u64) -> f64 {
    let Some(map) = (unsafe { tempo_map_from_ptr(state) }) else {
        return 120.0;
    };
    let events = map.events.load();
    if events.is_empty() {
        f64::from(unsafe { hirari_tempo_map_get_current_bpm(state) })
    } else {
        unsafe { hirari_tempo_bpm_at_sample(events.as_ptr().cast(), events.len(), sample) }
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_tempo_map_set_current_bpm(state: *mut std::ffi::c_void, bpm: f32) {
    if let Some(map) = unsafe { state.cast::<NativeTempoMap>().as_ref() } {
        map.current_bpm_bits
            .store(bpm.to_bits(), std::sync::atomic::Ordering::Release);
    }
}

fn valid_time_signature(beat: f64, numerator: u8, denominator: u8, sample_rate: f64) -> bool {
    beat.is_finite()
        && beat >= 0.0
        && (1..=32).contains(&numerator)
        && matches!(denominator, 1 | 2 | 4 | 8 | 16 | 32)
        && crate::dsp_limits::is_supported_sample_rate(sample_rate)
}

#[no_mangle]
pub unsafe extern "C" fn hirari_time_signature_add(
    source: *const std::ffi::c_void,
    signature_count: usize,
    output: *mut std::ffi::c_void,
    output_capacity: usize,
    tempo_events: *const std::ffi::c_void,
    tempo_event_count: usize,
    beat: f64,
    numerator: u8,
    denominator: u8,
    sample_rate: f64,
) -> usize {
    if output.is_null()
        || output_capacity < signature_count.saturating_add(1)
        || (signature_count > 0 && source.is_null())
        || !valid_time_signature(beat, numerator, denominator, sample_rate)
    {
        return 0;
    }
    let mut candidate = if signature_count == 0 {
        Vec::new()
    } else {
        std::slice::from_raw_parts(source.cast::<NativeTimeSignatureEvent>(), signature_count)
            .to_vec()
    };
    let index = candidate.partition_point(|event| event.beat < beat);
    let sample_pos =
        hirari_tempo_beats_to_samples(tempo_events, tempo_event_count, beat, sample_rate);
    if candidate.get(index).is_some_and(|event| event.beat == beat) {
        candidate[index].sample_pos = sample_pos;
        candidate[index].numerator = numerator;
        candidate[index].denominator = denominator;
    } else {
        candidate.insert(
            index,
            NativeTimeSignatureEvent {
                sample_pos,
                numerator,
                denominator,
                beat,
            },
        );
    }
    std::slice::from_raw_parts_mut(output.cast::<NativeTimeSignatureEvent>(), candidate.len())
        .copy_from_slice(&candidate);
    candidate.len()
}

#[no_mangle]
pub unsafe extern "C" fn hirari_time_signature_remove(
    source: *const std::ffi::c_void,
    signature_count: usize,
    output: *mut std::ffi::c_void,
    output_capacity: usize,
    beat: f64,
    sample_rate: f64,
) -> usize {
    if source.is_null()
        || output.is_null()
        || signature_count <= 1
        || output_capacity < signature_count
        || !beat.is_finite()
        || beat <= 0.0
        || !crate::dsp_limits::is_supported_sample_rate(sample_rate)
    {
        return 0;
    }
    let mut candidate =
        std::slice::from_raw_parts(source.cast::<NativeTimeSignatureEvent>(), signature_count)
            .to_vec();
    let Some(index) = candidate
        .iter()
        .position(|event| (event.beat - beat).abs() < 1.0e-9)
    else {
        return 0;
    };
    candidate.remove(index);
    std::slice::from_raw_parts_mut(output.cast::<NativeTimeSignatureEvent>(), candidate.len())
        .copy_from_slice(&candidate);
    candidate.len()
}

#[no_mangle]
pub unsafe extern "C" fn hirari_time_signature_find(
    signatures: *const std::ffi::c_void,
    signature_count: usize,
    beat: f64,
    output: *mut std::ffi::c_void,
) -> bool {
    if signatures.is_null()
        || signature_count == 0
        || output.is_null()
        || !beat.is_finite()
        || beat < 0.0
    {
        return false;
    }
    let signatures = std::slice::from_raw_parts(
        signatures.cast::<NativeTimeSignatureEvent>(),
        signature_count,
    );
    let Some(event) = signatures
        .iter()
        .find(|event| (event.beat - beat).abs() < 1.0e-9)
    else {
        return false;
    };
    *output.cast::<NativeTimeSignatureEvent>() = *event;
    true
}

#[no_mangle]
pub unsafe extern "C" fn hirari_tempo_add_event_at_sample(
    source: *const std::ffi::c_void,
    event_count: usize,
    output: *mut std::ffi::c_void,
    output_capacity: usize,
    sample_pos: u64,
    bpm: f64,
    ramp: bool,
    sample_rate: f64,
) -> usize {
    // This kernel commits the event the map wrapper then anchors at
    // `sample_rate`, so it admits the shared rate range and the project
    // BPM range (20..=300) like `hirari_tempo_replace_events_at_beats`,
    // instead of any positive value the contracts later refuse. The
    // pure conversion kernels keep their own guards untouched.
    if output.is_null()
        || output_capacity < event_count.saturating_add(1)
        || !bpm.is_finite()
        || !(20.0..=300.0).contains(&bpm)
        || !crate::dsp_limits::is_supported_sample_rate(sample_rate)
        || (event_count > 0 && source.is_null())
    {
        return 0;
    }
    let mut candidate = if event_count == 0 {
        Vec::new()
    } else {
        std::slice::from_raw_parts(source.cast::<NativeTempoMapEvent>(), event_count).to_vec()
    };
    let index = candidate.partition_point(|event| event.sample_pos < sample_pos);
    if candidate
        .get(index)
        .is_some_and(|event| event.sample_pos == sample_pos)
    {
        candidate[index].bpm = bpm;
        candidate[index].ramp = ramp;
    } else {
        candidate.insert(
            index,
            NativeTempoMapEvent {
                sample_pos,
                bpm,
                ramp,
                world_beats: 0.0,
            },
        );
    }
    recalculate_tempo_events(&mut candidate, sample_rate);
    std::slice::from_raw_parts_mut(output.cast::<NativeTempoMapEvent>(), candidate.len())
        .copy_from_slice(&candidate);
    candidate.len()
}

#[no_mangle]
pub unsafe extern "C" fn hirari_tempo_remove_event_at_sample(
    source: *const std::ffi::c_void,
    event_count: usize,
    output: *mut std::ffi::c_void,
    output_capacity: usize,
    sample_pos: u64,
    sample_rate: f64,
) -> usize {
    if source.is_null()
        || output.is_null()
        || output_capacity < event_count
        || event_count <= 1
        || sample_pos == 0
        || !crate::dsp_limits::is_supported_sample_rate(sample_rate)
    {
        return 0;
    }
    let mut candidate =
        std::slice::from_raw_parts(source.cast::<NativeTempoMapEvent>(), event_count).to_vec();
    let index = candidate.partition_point(|event| event.sample_pos < sample_pos);
    if candidate
        .get(index)
        .is_none_or(|event| event.sample_pos != sample_pos)
    {
        return 0;
    }
    candidate.remove(index);
    recalculate_tempo_events(&mut candidate, sample_rate);
    std::slice::from_raw_parts_mut(output.cast::<NativeTempoMapEvent>(), candidate.len())
        .copy_from_slice(&candidate);
    candidate.len()
}

#[path = "tempo_recalc.rs"]
mod recalc;
pub(crate) use recalc::*;

fn safe_native_sample_offset(base: u64, offset: f64) -> u64 {
    if offset.is_finite() && offset > 0.0 {
        // Project documents persist beat positions, while the native map is
        // sample-accurate. Truncating a value that is only a few ULPs below an
        // integer moves the event one sample earlier on every save/load cycle.
        // Nearest-sample quantization makes beat -> sample -> beat stable.
        base.saturating_add(offset.round() as u64)
    } else {
        base
    }
}

#[path = "tempo_orchestrator.rs"]
mod orchestrator;
pub use orchestrator::{TapTempo, TempoOrchestrator};

#[cfg(test)]
mod commit_gate_tests {
    use super::*;

    fn sentinel_event() -> NativeTempoMapEvent {
        NativeTempoMapEvent {
            sample_pos: 999,
            bpm: 999.0,
            ramp: true,
            world_beats: 9.0,
        }
    }

    #[test]
    fn clear_refuses_out_of_shared_ranges_without_touching_events_or_anchor() {
        let map = hirari_tempo_map_create();
        assert!(!map.is_null());
        unsafe {
            assert!(hirari_tempo_map_clear(map, 48_000.0, 120.0));
            for (rate, bpm) in [
                (100.0, 120.0),
                (7_999.9, 120.0),
                (384_000.1, 120.0),
                (1.0e9, 120.0),
                (f64::NAN, 120.0),
                (48_000.0, 0.0),
                (48_000.0, 19.9),
                (48_000.0, 300.1),
                (48_000.0, 1_000.0),
                (48_000.0, f64::INFINITY),
            ] {
                assert!(
                    !hirari_tempo_map_clear(map, rate, bpm),
                    "rate {rate} / bpm {bpm} must be refused"
                );
                assert_eq!(
                    hirari_tempo_map_get_event_count(map),
                    1,
                    "a refused clear at {rate}/{bpm} must keep the seeded event"
                );
                assert_eq!(
                    recorded_sample_rate(map),
                    Some(48_000.0),
                    "a refused clear at {rate}/{bpm} must not re-anchor the rate"
                );
                let mut event = sentinel_event();
                assert!(hirari_tempo_map_get_event_at(
                    map,
                    0,
                    (&mut event as *mut NativeTempoMapEvent).cast::<std::ffi::c_void>(),
                ));
                assert_eq!(event.bpm, 120.0, "the seeded base tempo must survive");
            }
            // The map wrapper commits through the same ranges.
            assert!(!hirari_tempo_map_add_tempo(map, 48_000, 1_000.0, 48_000.0, false));
            assert!(!hirari_tempo_map_add_tempo(map, 48_000, 120.0, 100.0, false));
            assert_eq!(hirari_tempo_map_get_event_count(map), 1);
            // Both shared bounds still clear and anchor.
            assert!(hirari_tempo_map_clear(map, crate::dsp_limits::MIN_SAMPLE_RATE, 20.0));
            assert_eq!(
                recorded_sample_rate(map),
                Some(crate::dsp_limits::MIN_SAMPLE_RATE)
            );
            assert!(hirari_tempo_map_clear(map, crate::dsp_limits::MAX_SAMPLE_RATE, 300.0));
            assert_eq!(
                recorded_sample_rate(map),
                Some(crate::dsp_limits::MAX_SAMPLE_RATE)
            );
            hirari_tempo_map_destroy(map);
        }
    }

    #[test]
    fn add_event_refuses_out_of_shared_ranges_without_writing() {
        for (rate, bpm) in [
            (100.0, 120.0),
            (7_999.9, 120.0),
            (384_000.1, 120.0),
            (f64::NAN, 120.0),
            (48_000.0, 0.0),
            (48_000.0, 19.9),
            (48_000.0, 300.1),
            (48_000.0, f64::NEG_INFINITY),
        ] {
            let mut output = [sentinel_event(), sentinel_event()];
            let count = unsafe {
                hirari_tempo_add_event_at_sample(
                    std::ptr::null(),
                    0,
                    output.as_mut_ptr().cast(),
                    output.len(),
                    0,
                    bpm,
                    false,
                    rate,
                )
            };
            assert_eq!(count, 0, "rate {rate} / bpm {bpm} must be refused");
            assert_eq!(
                (output[0].sample_pos, output[0].bpm, output[0].world_beats),
                (999, 999.0, 9.0),
                "a refused add at {rate}/{bpm} must not write the output"
            );
        }
        for (rate, bpm) in [
            (crate::dsp_limits::MIN_SAMPLE_RATE, 20.0),
            (48_000.0, 120.0),
            (crate::dsp_limits::MAX_SAMPLE_RATE, 300.0),
        ] {
            let mut output = [sentinel_event(), sentinel_event()];
            let count = unsafe {
                hirari_tempo_add_event_at_sample(
                    std::ptr::null(),
                    0,
                    output.as_mut_ptr().cast(),
                    output.len(),
                    0,
                    bpm,
                    false,
                    rate,
                )
            };
            assert_eq!(count, 1, "rate {rate} / bpm {bpm} must commit");
            assert_eq!(output[0].bpm, bpm);
        }
    }

    #[test]
    fn rescale_and_edits_follow_the_shared_sample_rate_range() {
        let map = hirari_tempo_map_create();
        assert!(!map.is_null());
        unsafe {
            assert!(hirari_tempo_map_clear(map, 48_000.0, 120.0));
            assert!(hirari_tempo_map_add_tempo(map, 48_000, 140.0, 48_000.0, false));
            for rejected in [100.0, 7_999.9, 384_000.1, 1.0e9] {
                assert!(!hirari_tempo_map_rescale_for_sample_rate(map, rejected));
                assert_eq!(recorded_sample_rate(map), Some(48_000.0));
                let mut event = sentinel_event();
                assert!(hirari_tempo_map_get_event_at(
                    map,
                    48_000,
                    (&mut event as *mut NativeTempoMapEvent).cast::<std::ffi::c_void>(),
                ));
                assert_eq!(event.sample_pos, 48_000);
            }
            assert!(hirari_tempo_map_rescale_for_sample_rate(
                map,
                crate::dsp_limits::MIN_SAMPLE_RATE
            ));
            assert_eq!(
                recorded_sample_rate(map),
                Some(crate::dsp_limits::MIN_SAMPLE_RATE)
            );
            assert!(hirari_tempo_map_rescale_for_sample_rate(
                map,
                crate::dsp_limits::MAX_SAMPLE_RATE
            ));
            assert_eq!(
                recorded_sample_rate(map),
                Some(crate::dsp_limits::MAX_SAMPLE_RATE)
            );
            hirari_tempo_map_destroy(map);
        }
    }

    #[test]
    fn signature_and_sample_removals_follow_the_shared_sample_rate_range() {
        let mut signatures = [
            NativeTimeSignatureEvent {
                sample_pos: 0,
                numerator: 4,
                denominator: 4,
                beat: 0.0,
            },
            NativeTimeSignatureEvent {
                sample_pos: 0,
                numerator: 4,
                denominator: 4,
                beat: 0.0,
            },
        ];
        unsafe {
            let count = hirari_time_signature_add(
                std::ptr::null(),
                0,
                signatures.as_mut_ptr().cast(),
                signatures.len(),
                std::ptr::null(),
                0,
                1.0,
                3,
                4,
                48_000.0,
            );
            assert_eq!(count, 1);
            let added = hirari_time_signature_add(
                signatures.as_ptr().cast(),
                1,
                signatures.as_mut_ptr().cast(),
                signatures.len(),
                std::ptr::null(),
                0,
                2.0,
                6,
                8,
                48_000.0,
            );
            assert_eq!(added, 2);
            for rejected in [100.0, 7_999.9, 384_000.1] {
                let mut refused = [
                    NativeTimeSignatureEvent {
                        sample_pos: 999,
                        numerator: 9,
                        denominator: 9,
                        beat: 9.0,
                    },
                    NativeTimeSignatureEvent {
                        sample_pos: 999,
                        numerator: 9,
                        denominator: 9,
                        beat: 9.0,
                    },
                ];
                assert_eq!(
                    hirari_time_signature_add(
                        std::ptr::null(),
                        0,
                        refused.as_mut_ptr().cast(),
                        refused.len(),
                        std::ptr::null(),
                        0,
                        1.0,
                        3,
                        4,
                        rejected,
                    ),
                    0
                );
                assert_eq!(refused[0].sample_pos, 999);
                assert_eq!(
                    hirari_time_signature_remove(
                        signatures.as_ptr().cast(),
                        2,
                        refused.as_mut_ptr().cast(),
                        refused.len(),
                        2.0,
                        rejected,
                    ),
                    0
                );
                assert_eq!(refused[0].sample_pos, 999);
            }
            let removed = hirari_time_signature_remove(
                signatures.as_ptr().cast(),
                2,
                signatures.as_mut_ptr().cast(),
                signatures.len(),
                2.0,
                48_000.0,
            );
            assert_eq!(removed, 1);
        }
        let mut events = [
            NativeTempoMapEvent {
                sample_pos: 0,
                bpm: 120.0,
                ramp: false,
                world_beats: 0.0,
            },
            NativeTempoMapEvent {
                sample_pos: 48_000,
                bpm: 140.0,
                ramp: false,
                world_beats: 2.0,
            },
        ];
        unsafe {
            for rejected in [100.0, 7_999.9, 384_000.1] {
                let mut refused = [sentinel_event(), sentinel_event()];
                assert_eq!(
                    hirari_tempo_remove_event_at_sample(
                        events.as_ptr().cast(),
                        2,
                        refused.as_mut_ptr().cast(),
                        refused.len(),
                        48_000,
                        rejected,
                    ),
                    0
                );
                assert_eq!(refused[0].sample_pos, 999);
            }
            let removed = hirari_tempo_remove_event_at_sample(
                events.as_ptr().cast(),
                2,
                events.as_mut_ptr().cast(),
                events.len(),
                48_000,
                48_000.0,
            );
            assert_eq!(removed, 1);
            assert_eq!(events[0].sample_pos, 0);
        }
    }
}
