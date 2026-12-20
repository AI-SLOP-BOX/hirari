//! One-shot preview-sample store and playback cursor. The control thread
//! publishes an immutable sample buffer and owns retired generations; the
//! audio callback only loads the published pointer and advances the cursor
//! through atomics, so replacing a sample never frees memory under it.

use crate::preview_sample::render_into;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, Ordering};
use std::sync::Mutex;

struct PreviewBuffer {
    samples: Box<[f32]>,
    source_rate: f64,
}

struct PreviewSampler {
    // One immutable snapshot is published with a single pointer store, so the
    // audio thread can never pair a new length/rate with an older buffer.
    published: AtomicPtr<PreviewBuffer>,
    trigger: AtomicBool,
    playing: AtomicBool,
    loop_enabled: AtomicBool,
    position_bits: AtomicU64,
    // Superseded buffers stay allocated until reclaim runs, which the caller
    // only does after the audio callbacks are known to be quiescent.
    owned: Mutex<Vec<Box<PreviewBuffer>>>,
}

unsafe fn sampler(handle: *const c_void) -> Option<&'static PreviewSampler> {
    if handle.is_null() {
        None
    } else {
        // SAFETY: handles are allocated and released by this module.
        Some(unsafe { &*handle.cast::<PreviewSampler>() })
    }
}

fn state(handle: *const c_void) -> PreviewSamplerState {
    PreviewSamplerState {
        sampler: unsafe { sampler(handle) },
    }
}

struct PreviewSamplerState {
    sampler: Option<&'static PreviewSampler>,
}

impl PreviewSamplerState {
    fn clear(&self) {
        let Some(sampler) = self.sampler else { return };
        sampler
            .published
            .store(std::ptr::null_mut(), Ordering::Release);
        sampler.trigger.store(false, Ordering::Release);
        sampler.playing.store(false, Ordering::Release);
        sampler.loop_enabled.store(false, Ordering::Release);
        sampler
            .position_bits
            .store(0.0f64.to_bits(), Ordering::Release);
    }

    fn set(&self, samples: *const f32, count: usize, source_rate: f64) {
        if samples.is_null() || count == 0 || !source_rate.is_finite() || source_rate <= 0.0 {
            self.clear();
            return;
        }
        let Some(sampler) = self.sampler else { return };
        // SAFETY: the caller guarantees `count` readable floats.
        let source = unsafe { std::slice::from_raw_parts(samples, count) };
        let buffer = Box::new(PreviewBuffer {
            samples: source.to_vec().into_boxed_slice(),
            source_rate,
        });
        let pointer = (&*buffer) as *const PreviewBuffer as *mut PreviewBuffer;
        let Ok(mut owned) = sampler.owned.lock() else {
            return;
        };
        owned.push(buffer);
        sampler.published.store(pointer, Ordering::Release);
    }

    fn reclaim(&self) {
        let Some(sampler) = self.sampler else { return };
        // Publication also holds `owned`, so loading the pointer after taking
        // the lock prevents retaining an older generation while dropping the
        // newly published one.
        let Ok(mut owned) = sampler.owned.lock() else {
            return;
        };
        let published = sampler.published.load(Ordering::Acquire);
        owned.retain(|buffer| std::ptr::eq(buffer.as_ref() as *const PreviewBuffer, published));
    }

    fn render(&self, target_rate: f64, left: *mut f32, right: *mut f32, frames: u32) {
        let Some(sampler) = self.sampler else { return };
        if sampler.trigger.swap(false, Ordering::AcqRel) {
            sampler
                .position_bits
                .store(0.0f64.to_bits(), Ordering::Release);
            sampler.playing.store(true, Ordering::Release);
        }
        let published = sampler.published.load(Ordering::Acquire);
        if published.is_null() || !sampler.playing.load(Ordering::Acquire) {
            sampler
                .position_bits
                .store(0.0f64.to_bits(), Ordering::Release);
            sampler.playing.store(false, Ordering::Release);
            return;
        }
        // SAFETY: the published snapshot stays allocated until reclaim, which
        // only runs while no callback is in flight. Its pointer, length and
        // rate were published together and are immutable for this generation.
        let snapshot = unsafe { &*published };
        let samples = snapshot.samples.as_ref();
        let (left, right) = unsafe {
            (
                std::slice::from_raw_parts_mut(left, frames as usize),
                std::slice::from_raw_parts_mut(right, frames as usize),
            )
        };
        let mut position = f64::from_bits(sampler.position_bits.load(Ordering::Acquire));
        let source_rate = snapshot.source_rate;
        let looped = sampler.loop_enabled.load(Ordering::Acquire);
        let mut offset = 0usize;
        let mut still_playing = true;
        while offset < frames as usize {
            let (chunk_still, rendered) = unsafe {
                render_into(
                    samples,
                    source_rate,
                    target_rate,
                    &mut left[offset..],
                    &mut right[offset..],
                    &mut position,
                )
            };
            offset += rendered;
            if chunk_still {
                still_playing = true;
                break;
            }
            if !looped {
                still_playing = false;
                break;
            }
            still_playing = true;
            if rendered == 0 {
                break;
            }
        }
        sampler
            .position_bits
            .store(position.to_bits(), Ordering::Release);
        sampler.playing.store(still_playing, Ordering::Release);
    }
}

#[no_mangle]
pub extern "C" fn hirari_preview_sampler_create() -> *mut c_void {
    Box::into_raw(Box::new(PreviewSampler {
        published: AtomicPtr::new(std::ptr::null_mut()),
        trigger: AtomicBool::new(false),
        playing: AtomicBool::new(false),
        loop_enabled: AtomicBool::new(false),
        position_bits: AtomicU64::new(0.0f64.to_bits()),
        owned: Mutex::new(Vec::new()),
    }))
    .cast()
}

#[no_mangle]
pub unsafe extern "C" fn hirari_preview_sampler_destroy(handle: *mut c_void) {
    if !handle.is_null() {
        // SAFETY: handle was returned by `hirari_preview_sampler_create`.
        drop(unsafe { Box::from_raw(handle.cast::<PreviewSampler>()) });
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_preview_sampler_set(
    handle: *const c_void,
    samples: *const f32,
    count: usize,
    source_rate: f64,
) {
    state(handle).set(samples, count, source_rate);
}

#[no_mangle]
pub unsafe extern "C" fn hirari_preview_sampler_clear(handle: *const c_void) {
    state(handle).clear();
}

#[no_mangle]
pub unsafe extern "C" fn hirari_preview_sampler_trigger(handle: *const c_void) {
    if let Some(sampler) = unsafe { sampler(handle) } {
        sampler.trigger.store(true, Ordering::Release);
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_preview_sampler_set_loop(handle: *const c_void, looped: bool) {
    if let Some(sampler) = unsafe { sampler(handle) } {
        sampler.loop_enabled.store(looped, Ordering::Release);
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_preview_sampler_reclaim(handle: *const c_void) {
    state(handle).reclaim();
}

#[no_mangle]
pub unsafe extern "C" fn hirari_preview_sampler_is_active(handle: *const c_void) -> bool {
    let Some(sampler) = (unsafe { sampler(handle) }) else {
        return false;
    };
    sampler.trigger.load(Ordering::Acquire) || sampler.playing.load(Ordering::Acquire)
}

#[no_mangle]
pub unsafe extern "C" fn hirari_preview_sampler_render(
    handle: *const c_void,
    target_rate: f64,
    left: *mut f32,
    right: *mut f32,
    frames: u32,
) {
    if left.is_null() || right.is_null() {
        return;
    }
    state(handle).render(target_rate, left, right, frames);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(sampler: *const c_void, frames: usize) -> (Vec<f32>, Vec<f32>) {
        let mut left = vec![0.0f32; frames];
        let mut right = vec![0.0f32; frames];
        unsafe {
            hirari_preview_sampler_render(
                sampler,
                48000.0,
                left.as_mut_ptr(),
                right.as_mut_ptr(),
                frames as u32,
            );
        }
        (left, right)
    }

    #[test]
    fn loop_keeps_the_sample_playing_past_its_end() {
        let sampler = hirari_preview_sampler_create();
        let samples = vec![0.5f32; 4];
        unsafe {
            hirari_preview_sampler_set(sampler, samples.as_ptr(), samples.len(), 48000.0);
            hirari_preview_sampler_set_loop(sampler, true);
            hirari_preview_sampler_trigger(sampler);
            let (first, _) = render(sampler, 4);
            assert!(first.iter().all(|value| *value != 0.0));
            let (second, _) = render(sampler, 4);
            assert!(second.iter().all(|value| *value != 0.0));
            assert!(hirari_preview_sampler_is_active(sampler));
            hirari_preview_sampler_destroy(sampler);
        }
    }

    #[test]
    fn trigger_renders_the_sample_and_stops_at_the_end() {
        let sampler = hirari_preview_sampler_create();
        let samples = vec![0.5f32; 8];
        unsafe {
            hirari_preview_sampler_set(sampler, samples.as_ptr(), samples.len(), 48000.0);
            hirari_preview_sampler_trigger(sampler);
            assert!(hirari_preview_sampler_is_active(sampler));
        }
        let (left, _) = render(sampler, 4);
        assert!(left.iter().any(|value| *value != 0.0));
        let _ = render(sampler, 4);
        let (tail, _) = render(sampler, 4);
        assert!(tail.iter().all(|value| *value == 0.0));
        unsafe {
            assert!(!hirari_preview_sampler_is_active(sampler));
            hirari_preview_sampler_destroy(sampler);
        }
    }

    #[test]
    fn clear_drops_the_published_buffer_after_reclaim() {
        let sampler = hirari_preview_sampler_create();
        let samples = vec![1.0f32; 4];
        unsafe {
            hirari_preview_sampler_set(sampler, samples.as_ptr(), samples.len(), 44100.0);
            hirari_preview_sampler_trigger(sampler);
            hirari_preview_sampler_clear(sampler);
            hirari_preview_sampler_reclaim(sampler);
            let (left, _) = render(sampler, 4);
            assert!(left.iter().all(|value| *value == 0.0));
            hirari_preview_sampler_destroy(sampler);
        }
    }

    #[test]
    fn invalid_input_clears_the_published_sample() {
        let sampler = hirari_preview_sampler_create();
        let samples = vec![1.0f32; 4];
        unsafe {
            hirari_preview_sampler_set(sampler, samples.as_ptr(), samples.len(), 44100.0);
            hirari_preview_sampler_set(sampler, samples.as_ptr(), samples.len(), -1.0);
            hirari_preview_sampler_trigger(sampler);
            let (left, _) = render(sampler, 4);
            assert!(left.iter().all(|value| *value == 0.0));
            hirari_preview_sampler_destroy(sampler);
        }
    }

    #[test]
    fn replacement_publishes_a_coherent_snapshot_and_reclaims_old_generations() {
        let sampler = hirari_preview_sampler_create();
        let live = unsafe { &*sampler.cast::<PreviewSampler>() };
        let short = vec![0.25f32; 4];
        let long = vec![0.5f32; 4_096];
        unsafe {
            hirari_preview_sampler_set(sampler, short.as_ptr(), short.len(), 44_100.0);
            let first = live.published.load(Ordering::Acquire);
            assert_eq!((&*first).samples.len(), short.len());
            assert_eq!((&*first).source_rate, 44_100.0);

            hirari_preview_sampler_set(sampler, long.as_ptr(), long.len(), 96_000.0);
            let second = live.published.load(Ordering::Acquire);
            assert_ne!(first, second);
            assert_eq!((&*second).samples.len(), long.len());
            assert_eq!((&*second).source_rate, 96_000.0);

            hirari_preview_sampler_reclaim(sampler);
        }
        let owned = live.owned.lock().expect("preview ownership lock");
        assert_eq!(owned.len(), 1);
        assert!(std::ptr::eq(
            owned[0].as_ref() as *const PreviewBuffer,
            live.published.load(Ordering::Acquire)
        ));
        drop(owned);
        unsafe { hirari_preview_sampler_destroy(sampler) };
    }

    #[test]
    fn concurrent_replacement_and_reclaim_keep_the_published_snapshot_owned() {
        let sampler = hirari_preview_sampler_create();
        let initial = vec![0.25f32; 64];
        unsafe {
            hirari_preview_sampler_set(sampler, initial.as_ptr(), initial.len(), 48_000.0);
        }
        let address = sampler as usize;
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let handle = address as *const c_void;
                for index in 0..512 {
                    let samples = vec![0.1f32; if index % 2 == 0 { 4 } else { 4_096 }];
                    let rate = if index % 2 == 0 { 44_100.0 } else { 96_000.0 };
                    unsafe {
                        hirari_preview_sampler_set(handle, samples.as_ptr(), samples.len(), rate);
                    }
                }
            });
            scope.spawn(|| {
                let handle = address as *const c_void;
                for _ in 0..512 {
                    unsafe { hirari_preview_sampler_reclaim(handle) };
                }
            });
        });
        let live = unsafe { &*sampler.cast::<PreviewSampler>() };
        let owned = live.owned.lock().expect("preview ownership lock");
        let published = live.published.load(Ordering::Acquire);
        assert!(!published.is_null());
        assert!(owned
            .iter()
            .any(|buffer| std::ptr::eq(buffer.as_ref() as *const PreviewBuffer, published)));
        drop(owned);
        unsafe { hirari_preview_sampler_reclaim(sampler) };
        let owned = live.owned.lock().expect("preview ownership lock");
        assert_eq!(owned.len(), 1);
        assert!(std::ptr::eq(
            owned[0].as_ref() as *const PreviewBuffer,
            live.published.load(Ordering::Acquire)
        ));
        drop(owned);
        unsafe {
            hirari_preview_sampler_trigger(sampler);
            let (left, right) = render(sampler, 32);
            assert!(left
                .iter()
                .chain(right.iter())
                .all(|value| value.is_finite()));
            hirari_preview_sampler_destroy(sampler);
        }
    }

    #[test]
    fn concurrent_replacement_and_render_keep_every_snapshot_finite() {
        let sampler = hirari_preview_sampler_create();
        let initial = vec![0.25f32; 4_096];
        unsafe {
            hirari_preview_sampler_set(sampler, initial.as_ptr(), initial.len(), 48_000.0);
            hirari_preview_sampler_trigger(sampler);
        }
        let address = sampler as usize;
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let handle = address as *const c_void;
                for index in 0..256 {
                    let samples = vec![0.1f32; if index % 2 == 0 { 4 } else { 4_096 }];
                    let rate = if index % 2 == 0 { 44_100.0 } else { 96_000.0 };
                    unsafe {
                        hirari_preview_sampler_set(handle, samples.as_ptr(), samples.len(), rate);
                    }
                }
            });
            scope.spawn(|| {
                let handle = address as *const c_void;
                for _ in 0..256 {
                    unsafe { hirari_preview_sampler_trigger(handle) };
                    let (left, right) = render(handle, 32);
                    assert!(left
                        .iter()
                        .chain(right.iter())
                        .all(|value| value.is_finite()));
                }
            });
        });
        unsafe {
            hirari_preview_sampler_reclaim(sampler);
            hirari_preview_sampler_destroy(sampler);
        }
    }
}
