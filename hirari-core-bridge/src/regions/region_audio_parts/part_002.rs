

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    struct FakeHost {
        audio: Vec<Vec<f32>>,
        sample_rate: f64,
        decodes: AtomicUsize,
    }

    unsafe extern "C" fn fake_region_path(
        _host: *mut c_void,
        _track_id: u32,
        _region_id: u32,
        out: *mut u8,
        capacity: usize,
    ) -> usize {
        let path = b"fake.wav";
        if !out.is_null() && capacity >= path.len() {
            unsafe { ptr::copy_nonoverlapping(path.as_ptr(), out, path.len()) };
        }
        path.len()
    }

    unsafe extern "C" fn fake_view(
        handle: *mut c_void,
        out: *mut *const f32,
        capacity: usize,
        samples: *mut u64,
    ) -> u32 {
        let channels = unsafe { &*handle.cast::<Vec<Vec<f32>>>() };
        if let Some(samples) = unsafe { samples.as_mut() } {
            *samples = channels.first().map_or(0, |channel| channel.len() as u64);
        }
        if !out.is_null() && capacity >= channels.len() {
            for (index, channel) in channels.iter().enumerate() {
                unsafe { out.add(index).write(channel.as_ptr()) };
            }
        }
        channels.len() as u32
    }

    unsafe extern "C" fn fake_release(handle: *mut c_void) {
        drop(unsafe { Box::from_raw(handle.cast::<Vec<Vec<f32>>>()) });
    }

    // The import callbacks are keyed by media path, not by host, so the
    // fixture publishes the host the current thread should read.
    thread_local! {
        static CURRENT_HOST: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    fn fake_import_acquire(
        _path: *const u8,
        _length: usize,
        rate: *mut f64,
        handle: *mut *mut c_void,
    ) -> i32 {
        let host = CURRENT_HOST.with(|entry| entry.get());
        let host = unsafe { &*(host as *const FakeHost) };
        host.decodes.fetch_add(1, Ordering::AcqRel);
        let channels = host.audio.clone();
        unsafe {
            *rate = host.sample_rate;
            *handle = Box::into_raw(Box::new(channels)).cast();
        }
        crate::audio_import_cache::HIRARI_IMPORT_CACHE_HIT
    }

    fn fake_import_decode(
        _path: *const u8,
        _length: usize,
    ) -> crate::preview_audio_runtime::NativeDecodedAudio {
        crate::preview_audio_runtime::NativeDecodedAudio {
            samples: ptr::null_mut(),
            sample_count: 0,
            channels: 0,
            sample_rate: 0.0,
            bits_per_sample: 0,
            status: 3,
        }
    }

    /// Every import the region audio path makes is served as a cache hit from
    /// the host fixture; the planar data is still owned by Rust.
    fn fake_import() -> crate::audio_import_cache::ImportOps {
        crate::audio_import_cache::ImportOps {
            acquire: fake_import_acquire,
            store: |_, _, _, _| true,
            create: |_| ptr::null_mut(),
            storage: |handle| handle,
            channels: |handle| unsafe { &*handle.cast::<Vec<Vec<f32>>>() }.len() as u32,
            frames: |handle| {
                unsafe { &*handle.cast::<Vec<Vec<f32>>>() }
                    .first()
                    .map_or(0, |channel| channel.len() as u64)
            },
            weak: |_| ptr::null_mut(),
            release: |_| {},
            decode: fake_import_decode,
        }
    }

    fn fake_ops() -> HirariRegionHostOps {
        HirariRegionHostOps {
            region_path: Some(fake_region_path),
            audio_view: Some(fake_view),
            release_audio: Some(fake_release),
            ..Default::default()
        }
    }

    // The peak cache is keyed by host address; leak the fixture so a later
    // test cannot allocate a host at the same address and inherit its entries.
    fn fake_host(audio: Vec<Vec<f32>>, sample_rate: f64) -> *mut c_void {
        let host = Box::into_raw(Box::new(FakeHost {
            audio,
            sample_rate,
            decodes: AtomicUsize::new(0),
        }))
        .cast();
        CURRENT_HOST.with(|entry| entry.set(host as usize));
        crate::audio_import_cache::set_import_ops(Some(fake_import()));
        host
    }

    fn decode_count(host: *mut c_void) -> usize {
        unsafe { &*host.cast::<FakeHost>() }
            .decodes
            .load(Ordering::Acquire)
    }

    fn cached_peaks(host: *mut c_void, region_id: u32) -> Option<Vec<f32>> {
        peak_cache()
            .lock()
            .ok()?
            .get(&(host as usize, region_id))?
            .peaks
            .clone()
    }

    fn wait_for_cache(host: *mut c_void, region_id: u32) -> Vec<f32> {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(peaks) = cached_peaks(host, region_id) {
                return peaks;
            }
            assert!(Instant::now() < deadline, "waveform build did not finish");
            thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn interleaved_requires_stereo_and_sanitizes_non_finite() {
        let ops = fake_ops();
        let mono = fake_host(vec![vec![0.5, 0.25]], 48_000.0);
        assert!(interleaved_with(&ops, mono, 1, 1, 16).is_empty());

        let stereo = fake_host(
            vec![vec![0.5, f32::NAN, -0.25], vec![f32::INFINITY, 0.75, -1.0]],
            44_100.0,
        );
        assert_eq!(
            interleaved_with(&ops, stereo, 1, 1, 16),
            vec![0.5, 0.0, 0.0, 0.75, -0.25, -1.0]
        );
        assert!(interleaved_with(&ops, stereo, 1, 1, 2).is_empty());
    }

    #[test]
    fn range_reads_requested_channels_and_clamps_to_end() {
        let ops = fake_ops();
        let host = fake_host(
            vec![vec![0.0, 1.0, 2.0, 3.0], vec![10.0, 11.0, 12.0, 13.0]],
            48_000.0,
        );
        assert_eq!(
            range_with(&ops, host, 1, 1, 1, 10, 2),
            vec![1.0, 11.0, 2.0, 12.0, 3.0, 13.0]
        );
        assert_eq!(range_with(&ops, host, 1, 1, 1, 1, 1), vec![1.0]);
        assert!(range_with(&ops, host, 1, 1, 4, 1, 1).is_empty());
        assert!(range_with(&ops, host, 1, 1, 0, 1, 3).is_empty());
        assert!(range_with(&ops, host, 0, 1, 0, 1, 1).is_empty());
    }

    #[test]
    fn waveform_builds_cached_peaks_and_reuses_them() {
        let ops = fake_ops();
        let host = fake_host(
            vec![
                (0..4096).map(|index| (index as f32 * 0.01).sin()).collect(),
                (0..4096).map(|index| (index as f32 * 0.02).cos()).collect(),
            ],
            48_000.0,
        );
        let first = waveform_with(&ops, host, 1, 7, 64);
        assert_eq!(first.len(), 128);
        let cached = wait_for_cache(host, 7);
        assert_eq!(cached.len(), CACHED_PEAK_COUNT as usize * 2);

        let decodes_before = decode_count(host);
        let second = waveform_with(&ops, host, 1, 7, 32);
        assert_eq!(second.len(), 64);
        assert_eq!(decode_count(host), decodes_before);
        assert_eq!(second, resample_waveform_peak_envelope(&cached, 32));
        unsafe { hirari_region_waveform_clear(host) };
    }

    #[test]
    fn forget_invalidates_cache_and_drops_stale_builds() {
        let ops = fake_ops();
        let host = fake_host(vec![vec![0.5; 1024], vec![-0.5; 1024]], 48_000.0);
        let key = (host as usize, 3);
        peak_cache().lock().unwrap().insert(
            key,
            PeakEntry {
                peaks: Some(vec![0.25; 8]),
                generation: 0,
                building: false,
            },
        );
        assert_eq!(cached_resampled(key, 4), Some(vec![0.25; 8]));

        let generation = register_build(key).unwrap();
        unsafe { hirari_region_waveform_forget(host, 3) };
        assert!(cached_resampled(key, 4).is_none());
        publish_build(key, generation, Some(vec![1.0; 8]));
        assert!(peak_cache().lock().unwrap().get(&key).is_none());

        let rebuilt = waveform_with(&ops, host, 1, 3, 8);
        assert_eq!(rebuilt.len(), 16);
        unsafe { hirari_region_waveform_clear(host) };
    }

    #[test]
    fn peak_cache_evicts_completed_entries_past_the_per_host_cap() {
        let host = 0xF000_0000usize;
        {
            let mut cache = peak_cache().lock().unwrap();
            for region_id in 0..MAX_PEAK_CACHE_ENTRIES_PER_HOST as u32 {
                cache.insert(
                    (host, region_id),
                    PeakEntry {
                        peaks: Some(vec![0.0; 2]),
                        generation: 0,
                        building: false,
                    },
                );
            }
        }
        let new_key = (host, u32::MAX);
        assert!(register_build(new_key).is_some());
        let cache = peak_cache().lock().unwrap();
        let same_host = cache.keys().filter(|(owner, _)| *owner == host).count();
        assert_eq!(same_host, MAX_PEAK_CACHE_ENTRIES_PER_HOST);
        assert!(cache.contains_key(&new_key));
        drop(cache);
        peak_cache()
            .lock()
            .unwrap()
            .retain(|(owner, _), _| *owner != host);
    }

    #[test]
    fn accessors_report_source_metadata() {
        let ops = fake_ops();
        let host = fake_host(vec![vec![0.0; 256], vec![0.0; 256]], 44_100.0);
        let (_, sample_rate) = opened_region(&ops, host, 1, 1).unwrap();
        assert_eq!(sample_rate, 44_100.0);
        assert_eq!(
            opened_region(&ops, host, 1, 1)
                .and_then(|(audio, _)| audio.summary())
                .unwrap(),
            (2, 256)
        );
        unsafe { hirari_region_waveform_clear(host) };
    }
}
