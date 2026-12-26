

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};

    const SEQ: Ordering = Ordering::SeqCst;

    fn test_lock(handle: *mut c_void) -> *mut c_void {
        if test_alive(handle) {
            handle
        } else {
            std::ptr::null_mut()
        }
    }

    fn test_alive(handle: *mut c_void) -> bool {
        handle as usize % 2 == 0
    }

    fn test_release(_handle: *mut c_void) {}

    const TEST_OPS: WeakOps = WeakOps {
        lock: test_lock,
        alive: test_alive,
        release: test_release,
    };

    fn identity(size: u64, seconds: u64) -> FileIdentity {
        FileIdentity {
            size,
            modified: SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(seconds),
        }
    }

    #[test]
    fn path_validation_rejects_empty_oversized_and_nul_paths() {
        assert_eq!(path_text(std::ptr::null(), 0), None);
        assert_eq!(path_text(b"a\0b".as_ptr(), 3), None);
        assert_eq!(path_text(std::ptr::null(), 10), None);
        assert_eq!(
            path_text(b"audio.wav".as_ptr(), 9).as_deref(),
            Some("audio.wav")
        );
    }

    #[test]
    fn lookup_requires_a_matching_identity() {
        let mut entries = BTreeMap::new();
        entries.insert(
            "a.wav".to_string(),
            CachedImport {
                identity: identity(10, 1),
                sample_rate: 48_000.0,
                weak_audio: 2,
            },
        );
        assert!(lookup(&mut entries, "a.wav", identity(10, 2), TEST_OPS).is_none());
        assert_eq!(
            lookup(&mut entries, "a.wav", identity(10, 1), TEST_OPS),
            Some((48_000.0, 2))
        );
        assert_eq!(entries.len(), 1);
    }

    #[test]
    fn lookup_drops_a_dead_buffer() {
        let mut entries = BTreeMap::new();
        entries.insert(
            "a.wav".to_string(),
            CachedImport {
                identity: identity(10, 1),
                sample_rate: 44_100.0,
                weak_audio: 3,
            },
        );
        assert!(lookup(&mut entries, "a.wav", identity(10, 1), TEST_OPS).is_none());
        assert!(entries.is_empty());
    }

    #[test]
    fn insert_purges_dead_entries_and_caps_the_table() {
        let mut entries = BTreeMap::new();
        insert(
            &mut entries,
            "dead.wav".to_string(),
            identity(1, 1),
            44_100.0,
            3,
            TEST_OPS,
        );
        assert!(entries.is_empty());

        for index in 0..=MAX_CACHED_IMPORTS {
            insert(
                &mut entries,
                format!("{index:05}.wav"),
                identity(1, 1),
                44_100.0,
                2 * (index + 1),
                TEST_OPS,
            );
        }
        assert_eq!(entries.len(), MAX_CACHED_IMPORTS);
        assert!(!entries.contains_key("00000.wav"));
        assert!(entries.contains_key("01024.wav"));
    }

    // --- import orchestration -------------------------------------------------
    //
    // The storages are real Rust audio storage, so the fixtures only replace the
    // host handle helpers: acquire verdict, decoder result and cache offer.

    use crate::audio_buffer_ops::{
        hirari_audio_buffer_storage_create, hirari_audio_buffer_storage_destroy,
        hirari_audio_buffer_storage_read_pointer, hirari_audio_buffer_storage_resize,
    };

    static IMPORT_LOCK: Mutex<()> = Mutex::new(());
    static ACQUIRE_MODE: AtomicUsize = AtomicUsize::new(0);
    static HIT_CHANNELS: AtomicU32 = AtomicU32::new(2);
    static HIT_FRAMES: AtomicUsize = AtomicUsize::new(8);
    static HIT_RATE_BITS: AtomicU64 = AtomicU64::new(48_000f64.to_bits());
    static DECODE_STATUS: AtomicU32 = AtomicU32::new(0);
    static DECODE_CHANNELS: AtomicU32 = AtomicU32::new(2);
    static DECODE_FRAMES: AtomicUsize = AtomicUsize::new(4);
    static DECODE_RATE_BITS: AtomicU64 = AtomicU64::new(44_100f64.to_bits());
    static DECODES: AtomicUsize = AtomicUsize::new(0);
    static RELEASES: AtomicUsize = AtomicUsize::new(0);
    static STORED: AtomicUsize = AtomicUsize::new(0);

    fn reset_import(decode_status: u32, frames: usize) {
        ACQUIRE_MODE.store(0, SEQ);
        HIT_CHANNELS.store(2, SEQ);
        HIT_FRAMES.store(frames, SEQ);
        HIT_RATE_BITS.store(48_000f64.to_bits(), SEQ);
        DECODE_STATUS.store(decode_status, SEQ);
        DECODE_CHANNELS.store(2, SEQ);
        DECODE_FRAMES.store(frames, SEQ);
        DECODE_RATE_BITS.store(44_100f64.to_bits(), SEQ);
        DECODES.store(0, SEQ);
        RELEASES.store(0, SEQ);
        STORED.store(0, SEQ);
    }

    fn test_acquire(
        _path: *const u8,
        _length: usize,
        rate: *mut f64,
        out: *mut *mut c_void,
    ) -> i32 {
        match ACQUIRE_MODE.load(SEQ) {
            0 => {
                let storage = { hirari_audio_buffer_storage_create() };
                let frames = HIT_FRAMES.load(SEQ) as u32;
                unsafe {
                    hirari_audio_buffer_storage_reserve_buffer(
                        storage,
                        HIT_CHANNELS.load(SEQ),
                        frames,
                    );
                    hirari_audio_buffer_storage_resize(storage, HIT_CHANNELS.load(SEQ), frames)
                };
                unsafe {
                    *rate = f64::from_bits(HIT_RATE_BITS.load(SEQ));
                    *out = storage;
                }
                HIRARI_IMPORT_CACHE_HIT
            }
            1 => HIRARI_IMPORT_NEEDS_DECODE,
            2 => HIRARI_IMPORT_FILE_NOT_FOUND,
            _ => HIRARI_IMPORT_EMPTY_PATH,
        }
    }

    /// An interleaved block of `(frame * 10 + channel)` samples, boxed the same
    /// way the decoder hands one over so the guard can release it.
    fn test_decode(_path: *const u8, _length: usize) -> NativeDecodedAudio {
        DECODES.fetch_add(1, SEQ);
        let channels = DECODE_CHANNELS.load(SEQ) as usize;
        let frames = DECODE_FRAMES.load(SEQ);
        let mut block = Vec::with_capacity(channels * frames);
        for frame in 0..frames {
            for channel in 0..channels {
                block.push((frame * 10 + channel) as f32);
            }
        }
        let mut block = block.into_boxed_slice();
        let samples = block.as_mut_ptr();
        let sample_count = block.len();
        std::mem::forget(block);
        NativeDecodedAudio {
            samples,
            sample_count,
            channels: channels as u32,
            sample_rate: f64::from_bits(DECODE_RATE_BITS.load(SEQ)),
            bits_per_sample: 24,
            status: DECODE_STATUS.load(SEQ),
        }
    }

    /// Mirrors the native helper: the handle it returns publishes the storage
    /// the import writes into.
    fn test_create(out_storage: *mut *mut c_void) -> *mut c_void {
        let storage = { hirari_audio_buffer_storage_create() };
        if !out_storage.is_null() {
            unsafe { *out_storage = storage };
        }
        storage
    }

    fn test_import_ops() -> ImportOps {
        ImportOps {
            acquire: test_acquire,
            store: |_, _, _, weak| {
                STORED.store(weak as usize, SEQ);
                true
            },
            create: test_create,
            storage: |handle| handle,
            channels: |storage| unsafe { hirari_audio_buffer_storage_channels(storage) },
            frames: |storage| u64::from(unsafe { hirari_audio_buffer_storage_samples(storage) }),
            weak: |handle| handle,
            release: |handle| {
                RELEASES.fetch_add(1, SEQ);
                unsafe { hirari_audio_buffer_storage_destroy(handle) };
            },
            decode: test_decode,
        }
    }

    #[test]
    fn usable_rate_keeps_only_the_supported_range() {
        for accepted in [
            crate::dsp_limits::MIN_SAMPLE_RATE,
            44_100.0,
            crate::dsp_limits::MAX_SAMPLE_RATE,
        ] {
            assert_eq!(usable_rate(accepted), accepted, "{accepted} must stay usable");
        }
        for rejected in [0.0, -1.0, 7_999.9, 384_000.1, f64::NAN, f64::INFINITY] {
            assert_eq!(usable_rate(rejected), 0.0, "{rejected} must map to the unusable marker");
        }
    }

    #[test]
    fn import_hands_over_a_hit_and_refuses_an_unusable_one() {
        let _guard = IMPORT_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let ops = test_import_ops();

        reset_import(0, 8);
        let (handle, rate, channels, frames) =
            import_with(&ops, b"cached.wav").expect("a hit is an import");
        assert_eq!(rate, 48_000.0);
        assert_eq!((channels, frames), (2, 8));
        assert_eq!(RELEASES.load(SEQ), 0);
        assert_eq!(DECODES.load(SEQ), 0);
        unsafe { hirari_audio_buffer_storage_destroy(handle) };

        // A cached entry with no samples is released back, not imported.
        reset_import(0, 0);
        assert!(import_with(&ops, b"cached.wav").is_none());
        assert_eq!(RELEASES.load(SEQ), 1);

        // An empty rate is not usable, but the buffer still is.
        reset_import(0, 4);
        HIT_RATE_BITS.store(f64::NAN.to_bits(), SEQ);
        let (handle, rate, _, _) = import_with(&ops, b"cached.wav").unwrap();
        assert_eq!(rate, 0.0);
        unsafe { hirari_audio_buffer_storage_destroy(handle) };

        // Below the supported range is likewise unusable, not a real rate.
        reset_import(0, 4);
        HIT_RATE_BITS.store(4_000.0f64.to_bits(), SEQ);
        let (handle, rate, _, _) = import_with(&ops, b"cached.wav").unwrap();
        assert_eq!(rate, 0.0);
        unsafe { hirari_audio_buffer_storage_destroy(handle) };
    }

    #[test]
    fn import_only_decodes_when_the_cache_asks_for_it() {
        let _guard = IMPORT_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let ops = test_import_ops();

        // Mode 2 is a missing file and mode 3 an unrepresentable path; neither
        // is a decode request.
        for mode in [2usize, 3] {
            reset_import(0, 4);
            ACQUIRE_MODE.store(mode, SEQ);
            assert!(import_with(&ops, b"gone.wav").is_none());
            assert_eq!(DECODES.load(SEQ), 0);
            assert_eq!(RELEASES.load(SEQ), 0);
        }
    }

    #[test]
    fn import_rejects_a_failed_or_empty_decode() {
        let _guard = IMPORT_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let ops = test_import_ops();

        reset_import(3, 4);
        ACQUIRE_MODE.store(1, SEQ);
        assert!(import_with(&ops, b"broken.wav").is_none());
        assert_eq!(DECODES.load(SEQ), 1);
        assert_eq!(RELEASES.load(SEQ), 0);

        // A zero-length decode never reaches the buffer at all.
        reset_import(0, 0);
        ACQUIRE_MODE.store(1, SEQ);
        assert!(import_with(&ops, b"empty.wav").is_none());
        assert_eq!(RELEASES.load(SEQ), 0);
    }

    #[test]
    fn import_builds_planar_channels_and_offers_the_buffer_to_the_cache() {
        let _guard = IMPORT_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let ops = test_import_ops();
        reset_import(0, 4);
        ACQUIRE_MODE.store(1, SEQ);

        let (handle, rate, channels, frames) =
            import_with(&ops, b"fresh.wav").expect("a decode is an import");
        assert_eq!(rate, 44_100.0);
        assert_eq!((channels, frames), (2, 4));
        let read = |channel: u32, offset: u32| unsafe {
            *hirari_audio_buffer_storage_read_pointer(handle, channel, offset)
        };
        assert_eq!([read(0, 0), read(0, 1), read(0, 3)], [0.0, 10.0, 30.0]);
        assert_eq!([read(1, 0), read(1, 2)], [1.0, 21.0]);
        // The cache is offered the same buffer the region now owns.
        assert_eq!(STORED.load(SEQ), handle as usize);
        assert_eq!(RELEASES.load(SEQ), 0);
        unsafe { hirari_audio_buffer_storage_destroy(handle) };
    }
}
