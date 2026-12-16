//! Publication store for a track's frozen render.
//!
//! The snapshot is a Rust audio storage produced by the freeze render
//! (`track_freeze_host.rs`). This store keeps the rendered storages alive and
//! publishes the current one through an atomic the realtime runtime loads
//! without locking. A replaced snapshot stays alive until the control thread
//! retires it after the audio callback has been quiesced.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

pub(crate) struct FrozenAudio(*mut c_void);

// After publication neither the callback nor history mutates the planes.
// The final owner destroys the opaque storage on the control side.
unsafe impl Send for FrozenAudio {}
unsafe impl Sync for FrozenAudio {}

impl Drop for FrozenAudio {
    fn drop(&mut self) {
        unsafe { crate::audio_buffer_ops::hirari_audio_buffer_storage_destroy(self.0) };
    }
}

#[derive(Clone)]
enum HistoryAudio {
    Cached(Weak<FrozenAudio>),
    InMemory(Arc<FrozenAudio>),
}

#[derive(Clone)]
pub(crate) struct FrozenHistoryRender {
    audio: HistoryAudio,
    pub(crate) path: Vec<u8>,
    pub(crate) total_samples: u64,
    pub(crate) sample_rate: u32,
    /// A wet freeze captures post-strip audio (the finalise stage was
    /// applied during capture), so playback must skip the strip stage
    /// for this snapshot (see `FrozenStore::wet`). Dry renders carry
    /// `false` and keep the historical live-strip playback.
    pub(crate) wet: bool,
}

impl FrozenHistoryRender {
    pub(crate) fn audio(&self) -> Option<Arc<FrozenAudio>> {
        match &self.audio {
            HistoryAudio::Cached(weak) => weak.upgrade(),
            HistoryAudio::InMemory(audio) => Some(audio.clone()),
        }
    }
}

pub struct FrozenStore {
    retained: Mutex<Vec<Arc<FrozenAudio>>>,
    path: Mutex<Vec<u8>>,
    current: AtomicPtr<c_void>,
    frozen: AtomicBool,
    /// Wet-freeze snapshot flag: the published audio already carries
    /// the finalise/strip stage (fader, pan, automation, EQ, VCA, PDC),
    /// so live playback of this snapshot skips `finalize` instead of
    /// applying the strip a second time. The publish FFI's trailing
    /// `project_generation`/`audio_generation` parameters are generation
    /// stamps (the freeze host passes 0/0), not flag slots, and are left
    /// untouched; wet travels on this field through the crate-internal
    /// publish variant (`publish_snapshot`), with the FFI publishing dry.
    /// Stored before `frozen` flips true (Release), read after it
    /// (Acquire), so a realtime reader never sees a wet snapshot with a
    /// stale dry flag.
    wet: AtomicBool,
    total_samples: AtomicU64,
    sample_rate: AtomicU32,
    project_generation: AtomicU64,
    audio_generation: AtomicU64,
}

impl FrozenStore {
    fn reset_publication(&self) {
        self.frozen.store(false, Ordering::Release);
        self.current.store(std::ptr::null_mut(), Ordering::Release);
        self.wet.store(false, Ordering::Release);
        self.total_samples.store(0, Ordering::Relaxed);
        self.sample_rate.store(0, Ordering::Relaxed);
        self.project_generation.store(0, Ordering::Relaxed);
        self.audio_generation.store(0, Ordering::Relaxed);
        self.path.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    fn retire(&self) {
        let mut retained = self.retained.lock().unwrap_or_else(|e| e.into_inner());
        let current = self.current.load(Ordering::Acquire);
        retained.retain(|audio| audio.0 == current);
    }

    fn publish(
        &self,
        audio: Arc<FrozenAudio>,
        total_samples: u64,
        sample_rate: u32,
        project_generation: u64,
        audio_generation: u64,
        wet: bool,
        path: &[u8],
    ) {
        let handle = audio.0;
        let mut retained = self.retained.lock().unwrap_or_else(|e| e.into_inner());
        if !retained.iter().any(|render| Arc::ptr_eq(render, &audio)) {
            retained.push(audio);
        }
        *self.path.lock().unwrap_or_else(|e| e.into_inner()) = path.to_vec();
        self.total_samples.store(total_samples, Ordering::Relaxed);
        self.sample_rate.store(sample_rate, Ordering::Relaxed);
        self.project_generation
            .store(project_generation, Ordering::Relaxed);
        self.audio_generation
            .store(audio_generation, Ordering::Relaxed);
        // Wet is published ahead of `frozen` so the Acquire load of
        // `frozen` in the realtime reader orders the wet load after it.
        self.wet.store(wet, Ordering::Release);
        self.current.store(handle, Ordering::Release);
        self.frozen.store(true, Ordering::Release);
    }
}

unsafe fn store<'a>(state: *const c_void) -> Option<&'a FrozenStore> {
    state.cast::<FrozenStore>().as_ref()
}

#[no_mangle]
pub extern "C" fn hirari_track_frozen_store_create() -> *mut c_void {
    Box::into_raw(Box::new(FrozenStore {
        retained: Mutex::new(Vec::new()),
        path: Mutex::new(Vec::new()),
        current: AtomicPtr::new(std::ptr::null_mut()),
        frozen: AtomicBool::new(false),
        wet: AtomicBool::new(false),
        total_samples: AtomicU64::new(0),
        sample_rate: AtomicU32::new(0),
        project_generation: AtomicU64::new(0),
        audio_generation: AtomicU64::new(0),
    }))
    .cast()
}

#[no_mangle]
pub unsafe extern "C" fn hirari_track_frozen_store_destroy(state: *mut c_void) {
    if state.is_null() {
        return;
    }
    drop(Box::from_raw(state.cast::<FrozenStore>()));
}

/// Shared publication body for the FFI entry and the crate-internal wet
/// variant. Takes ownership of `audio` on success; a rejected publication
/// leaves the storage with the caller so it can release it itself.
unsafe fn publish_snapshot(
    state: *const c_void,
    audio: *mut c_void,
    channels: u32,
    frames: u64,
    total_samples: u64,
    sample_rate: u32,
    project_generation: u64,
    audio_generation: u64,
    wet: bool,
    path: *const u8,
    path_len: usize,
) -> bool {
    let Some(store) = store(state) else {
        return false;
    };
    // The stored rate is gathered verbatim into the layout's
    // `frozen_sample_rate` and revalidated on save/load against the
    // project rate, which itself sits in the shared 8_000..=384_000 Hz
    // range; the freeze WAV writer refuses the same range. A merely
    // nonzero rate would publish a snapshot no save can admit.
    if audio.is_null()
        || channels == 0
        || frames == 0
        || total_samples == 0
        || total_samples > frames
        || !(8_000..=384_000).contains(&sample_rate)
    {
        return false;
    }
    let slice = if path_len == 0 {
        &[][..]
    } else if path.is_null() {
        return false;
    } else {
        std::slice::from_raw_parts(path, path_len)
    };
    store.publish(
        Arc::new(FrozenAudio(audio)),
        total_samples,
        sample_rate,
        project_generation,
        audio_generation,
        wet,
        slice,
    );
    true
}

/// Takes ownership of `audio` on success. A rejected publication leaves the
/// storage with the caller so it can release it itself. The FFI publication
/// is always dry (pre-strip capture, live strip applies on playback); the
/// signature is unchanged — wet snapshots publish through
/// [`publish_frozen_wet_snapshot`] with the generation stamps at 0/0,
/// exactly as the freeze host's dry publications already pass them.
#[no_mangle]
pub unsafe extern "C" fn hirari_track_frozen_store_publish(
    state: *const c_void,
    audio: *mut c_void,
    channels: u32,
    frames: u64,
    total_samples: u64,
    sample_rate: u32,
    project_generation: u64,
    audio_generation: u64,
    path: *const u8,
    path_len: usize,
) -> bool {
    publish_snapshot(
        state,
        audio,
        channels,
        frames,
        total_samples,
        sample_rate,
        project_generation,
        audio_generation,
        false,
        path,
        path_len,
    )
}

/// Crate-internal wet counterpart of `hirari_track_frozen_store_publish`:
/// the snapshot was captured post-strip, so playback bypasses the strip
/// stage (`hirari_track_frozen_store_is_wet`). Same ownership contract.
pub(crate) unsafe fn publish_frozen_wet_snapshot(
    state: *const c_void,
    audio: *mut c_void,
    channels: u32,
    frames: u64,
    total_samples: u64,
    sample_rate: u32,
    wet: bool,
    path: *const u8,
    path_len: usize,
) -> bool {
    publish_snapshot(
        state,
        audio,
        channels,
        frames,
        total_samples,
        sample_rate,
        0,
        0,
        wet,
        path,
        path_len,
    )
}

/// Capture under the track lock. Cache-backed history does not keep old audio
/// buffers alive once the track releases them.
pub(crate) unsafe fn capture_history_render(state: *const c_void) -> Option<FrozenHistoryRender> {
    let store = store(state)?;
    let current = store.current.load(Ordering::Acquire);
    let retained = store.retained.lock().unwrap_or_else(|e| e.into_inner());
    let audio = retained.iter().find(|audio| audio.0 == current)?;
    let path = store.path.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let audio = if path.is_empty() {
        HistoryAudio::InMemory(audio.clone())
    } else {
        HistoryAudio::Cached(Arc::downgrade(audio))
    };
    Some(FrozenHistoryRender {
        audio,
        path,
        total_samples: store.total_samples.load(Ordering::Relaxed),
        sample_rate: store.sample_rate.load(Ordering::Relaxed),
        wet: store.frozen.load(Ordering::Acquire) && store.wet.load(Ordering::Acquire),
    })
}

pub(crate) unsafe fn republish_history_audio(
    state: *const c_void,
    render: &FrozenHistoryRender,
    audio: Arc<FrozenAudio>,
) -> bool {
    let Some(store) = store(state) else {
        return false;
    };
    store.publish(
        audio,
        render.total_samples,
        render.sample_rate,
        0,
        0,
        render.wet,
        &render.path,
    );
    true
}

#[no_mangle]
pub unsafe extern "C" fn hirari_track_frozen_store_clear(state: *const c_void) {
    if let Some(store) = store(state) {
        store.reset_publication();
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_track_frozen_store_retire(state: *const c_void) {
    if let Some(store) = store(state) {
        store.retire();
    }
}

/// How many rendered storages the store is still keeping alive. Everything but
/// the current publication can be released once the callback has been quiesced,
/// so this is the count the control side watches for a leak.
#[no_mangle]
pub unsafe extern "C" fn hirari_track_frozen_store_retained_count(state: *const c_void) -> usize {
    store(state).map_or(0, |store| {
        store
            .retained
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len()
    })
}

#[no_mangle]
pub unsafe extern "C" fn hirari_track_frozen_store_current(state: *const c_void) -> *const c_void {
    match store(state) {
        Some(store) if store.frozen.load(Ordering::Acquire) => {
            store.current.load(Ordering::Acquire)
        }
        _ => std::ptr::null(),
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_track_frozen_store_is_frozen(state: *const c_void) -> bool {
    store(state).is_some_and(|store| store.frozen.load(Ordering::Acquire))
}

/// Whether the current publication is wet (post-strip capture; playback
/// skips the strip). False for dry snapshots and when nothing is frozen,
/// so a stale flag can never read wet on an unpublished store.
#[no_mangle]
pub unsafe extern "C" fn hirari_track_frozen_store_is_wet(state: *const c_void) -> bool {
    store(state).is_some_and(|store| {
        store.frozen.load(Ordering::Acquire) && store.wet.load(Ordering::Acquire)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hirari_track_frozen_store_total_samples(state: *const c_void) -> u64 {
    store(state).map_or(0, |store| store.total_samples.load(Ordering::Relaxed))
}

#[no_mangle]
pub unsafe extern "C" fn hirari_track_frozen_store_sample_rate(state: *const c_void) -> u32 {
    store(state).map_or(0, |store| store.sample_rate.load(Ordering::Relaxed))
}

#[no_mangle]
pub unsafe extern "C" fn hirari_track_frozen_store_project_generation(state: *const c_void) -> u64 {
    store(state).map_or(0, |store| store.project_generation.load(Ordering::Relaxed))
}

#[no_mangle]
pub unsafe extern "C" fn hirari_track_frozen_store_audio_generation(state: *const c_void) -> u64 {
    store(state).map_or(0, |store| store.audio_generation.load(Ordering::Relaxed))
}

#[no_mangle]
pub unsafe extern "C" fn hirari_track_frozen_store_path_len(state: *const c_void) -> usize {
    store(state).map_or(0, |store| {
        store.path.lock().unwrap_or_else(|e| e.into_inner()).len()
    })
}

#[no_mangle]
pub unsafe extern "C" fn hirari_track_frozen_store_path_copy(
    state: *const c_void,
    out: *mut u8,
    capacity: usize,
) -> usize {
    let Some(store) = store(state) else {
        return 0;
    };
    let path = store.path.lock().unwrap_or_else(|e| e.into_inner());
    if !out.is_null() && capacity >= path.len() && !path.is_empty() {
        std::ptr::copy_nonoverlapping(path.as_ptr(), out, path.len());
    }
    path.len()
}

/// Records a cache path for an already published freeze. Rejected when the
/// store has no current publication.
#[no_mangle]
pub unsafe extern "C" fn hirari_track_frozen_store_set_path(
    state: *const c_void,
    path: *const u8,
    path_len: usize,
) -> bool {
    let Some(store) = store(state) else {
        return false;
    };
    if !store.frozen.load(Ordering::Acquire) || path_len == 0 {
        return false;
    }
    if path.is_null() {
        return false;
    }
    *store.path.lock().unwrap_or_else(|e| e.into_inner()) =
        std::slice::from_raw_parts(path, path_len).to_vec();
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio_buffer_ops::{
        hirari_audio_buffer_storage_create, hirari_audio_buffer_storage_destroy,
        hirari_audio_buffer_storage_read_pointer, hirari_audio_buffer_storage_reserve_buffer,
        hirari_audio_buffer_storage_resize, hirari_audio_buffer_storage_samples,
        hirari_audio_buffer_storage_write_pointer,
    };

    fn storage(channels: u32, samples: u32) -> *mut c_void {
        let handle = { hirari_audio_buffer_storage_create() };
        assert_eq!(
            unsafe { hirari_audio_buffer_storage_reserve_buffer(handle, channels, samples) },
            0
        );
        assert!(unsafe { hirari_audio_buffer_storage_resize(handle, channels, samples) });
        handle
    }

    fn fill(handle: *mut c_void, channel: u32, value: f32) {
        let plane = unsafe { hirari_audio_buffer_storage_write_pointer(handle, channel) };
        let frames = unsafe { hirari_audio_buffer_storage_samples(handle) };
        for index in 0..frames {
            unsafe { *plane.add(index as usize) = value };
        }
    }

    fn sample(handle: *mut c_void, channel: u32, index: u32) -> f32 {
        unsafe { *hirari_audio_buffer_storage_read_pointer(handle, channel, 0).add(index as usize) }
    }

    fn store() -> *mut c_void {
        hirari_track_frozen_store_create()
    }

    #[test]
    fn publication_reports_state_and_keeps_the_current_render_alive() {
        let handle = store();
        unsafe {
            assert!(!hirari_track_frozen_store_is_frozen(handle));
            assert!(hirari_track_frozen_store_current(handle).is_null());
            assert_eq!(hirari_track_frozen_store_retained_count(handle), 0);
            let first = storage(2, 960);
            fill(first, 0, 1.5);
            assert!(hirari_track_frozen_store_publish(
                handle,
                first,
                2,
                960,
                960,
                48000,
                3,
                4,
                b"/tmp/a.wav".as_ptr(),
                10,
            ));
            assert!(hirari_track_frozen_store_is_frozen(handle));
            assert_eq!(hirari_track_frozen_store_current(handle), first);
            assert_eq!(hirari_track_frozen_store_total_samples(handle), 960);
            assert_eq!(hirari_track_frozen_store_sample_rate(handle), 48000);
            assert_eq!(hirari_track_frozen_store_project_generation(handle), 3);
            assert_eq!(hirari_track_frozen_store_audio_generation(handle), 4);
            assert_eq!(hirari_track_frozen_store_path_len(handle), 10);
            let mut path = [0u8; 10];
            assert_eq!(
                hirari_track_frozen_store_path_copy(handle, path.as_mut_ptr(), path.len()),
                10
            );
            assert_eq!(&path, b"/tmp/a.wav");

            let second = storage(2, 480);
            fill(second, 0, 2.5);
            assert!(hirari_track_frozen_store_publish(
                handle,
                second,
                2,
                480,
                480,
                44100,
                5,
                6,
                std::ptr::null(),
                0,
            ));
            assert_eq!(hirari_track_frozen_store_current(handle), second);
            assert_eq!(hirari_track_frozen_store_path_len(handle), 0);
            assert_eq!(hirari_track_frozen_store_retained_count(handle), 2);

            // Retirement releases the replaced render but never the one an
            // in-flight callback may still be reading.
            hirari_track_frozen_store_retire(handle);
            assert_eq!(hirari_track_frozen_store_retained_count(handle), 1);
            assert_eq!(sample(second, 0, 0), 2.5);

            assert!(hirari_track_frozen_store_set_path(
                handle,
                b"/cache.wav".as_ptr(),
                10
            ));
            assert_eq!(hirari_track_frozen_store_path_len(handle), 10);
            hirari_track_frozen_store_clear(handle);
            assert!(!hirari_track_frozen_store_is_frozen(handle));
            assert!(hirari_track_frozen_store_current(handle).is_null());
            assert_eq!(hirari_track_frozen_store_total_samples(handle), 0);
            assert!(!hirari_track_frozen_store_set_path(
                handle,
                b"x".as_ptr(),
                1
            ));
            hirari_track_frozen_store_retire(handle);
            assert_eq!(hirari_track_frozen_store_retained_count(handle), 0);
            hirari_track_frozen_store_destroy(handle);
        }
    }

    #[test]
    fn destroying_a_store_releases_every_render_it_still_holds() {
        let handle = store();
        unsafe {
            for frames in [64u32, 128] {
                let audio = storage(2, frames);
                assert!(hirari_track_frozen_store_publish(
                    handle,
                    audio,
                    2,
                    frames as u64,
                    frames as u64,
                    48_000,
                    0,
                    0,
                    std::ptr::null(),
                    0,
                ));
            }
            assert_eq!(hirari_track_frozen_store_retained_count(handle), 2);
            hirari_track_frozen_store_destroy(handle);
        }
    }

    #[test]
    fn rejects_missing_store_and_empty_publication() {
        unsafe {
            assert!(!hirari_track_frozen_store_publish(
                std::ptr::null(),
                std::ptr::null_mut(),
                2,
                1,
                1,
                48000,
                0,
                0,
                std::ptr::null(),
                0,
            ));
            assert_eq!(
                hirari_track_frozen_store_retained_count(std::ptr::null()),
                0
            );
            let handle = store();
            let audio = storage(2, 8);
            for (channels, frames, total, rate) in [
                (0u32, 8u64, 8u64, 48_000u32),
                (2, 100, 101, 48_000),
                (2, 8, 8, 0),
            ] {
                assert!(!hirari_track_frozen_store_publish(
                    handle,
                    audio,
                    channels,
                    frames,
                    total,
                    rate,
                    0,
                    0,
                    std::ptr::null(),
                    0,
                ));
            }
            // A rejected publication leaves the render with the caller.
            assert_eq!(hirari_track_frozen_store_retained_count(handle), 0);
            assert!(!hirari_track_frozen_store_is_frozen(handle));
            assert!(!hirari_track_frozen_store_publish(
                handle,
                std::ptr::null_mut(),
                2,
                8,
                8,
                48_000,
                0,
                0,
                std::ptr::null(),
                0,
            ));
            hirari_audio_buffer_storage_destroy(audio);
            hirari_track_frozen_store_destroy(handle);
        }
    }

    #[test]
    fn publication_outside_the_shared_rate_range_is_refused_without_publishing() {
        let handle = store();
        let audio = storage(2, 8);
        unsafe {
            // Below 8_000 Hz (or above 384_000 Hz) the publication is
            // refused up front: the rate would be gathered verbatim into
            // the layout and revalidated against the project rate on
            // save/load, and the freeze WAV writer refuses the same
            // range. The wet variant shares the gate. A refused
            // publication leaves the render with the caller, so the same
            // storage drives every refused attempt.
            for rejected in [1u32, 7_999, 384_001, u32::MAX] {
                assert!(!hirari_track_frozen_store_publish(
                    handle,
                    audio,
                    2,
                    8,
                    8,
                    rejected,
                    0,
                    0,
                    std::ptr::null(),
                    0,
                ));
            }
            assert!(!publish_frozen_wet_snapshot(
                handle,
                audio,
                2,
                8,
                8,
                100,
                true,
                std::ptr::null(),
                0,
            ));
            assert_eq!(hirari_track_frozen_store_retained_count(handle), 0);
            assert!(!hirari_track_frozen_store_is_frozen(handle));
            assert_eq!(hirari_track_frozen_store_sample_rate(handle), 0);

            for accepted in [8_000u32, 384_000] {
                let render = if accepted == 8_000 { audio } else { storage(2, 8) };
                assert!(hirari_track_frozen_store_publish(
                    handle,
                    render,
                    2,
                    8,
                    8,
                    accepted,
                    0,
                    0,
                    std::ptr::null(),
                    0,
                ));
                assert_eq!(hirari_track_frozen_store_sample_rate(handle), accepted);
            }

            // A refused publication must not disturb the stored snapshot.
            let stray = storage(2, 8);
            assert!(!hirari_track_frozen_store_publish(
                handle,
                stray,
                2,
                8,
                8,
                100,
                0,
                0,
                std::ptr::null(),
                0,
            ));
            assert!(hirari_track_frozen_store_is_frozen(handle));
            assert_eq!(hirari_track_frozen_store_sample_rate(handle), 384_000);
            hirari_audio_buffer_storage_destroy(stray);
            hirari_track_frozen_store_destroy(handle);
        }
    }
}
