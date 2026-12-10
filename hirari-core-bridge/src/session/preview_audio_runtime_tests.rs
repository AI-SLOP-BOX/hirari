use super::*;
use std::io::Write;

#[test]
fn registers_decodes_and_assigns_pcm16_wav() {
    let path = std::env::temp_dir().join(format!("hirari-preview-{}.wav", std::process::id()));
    let samples = [0i16, 16384i16, -16384i16];
    let data_len = samples.len() * 2;
    let riff_len = 36 + data_len;
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(riff_len as u32).to_le_bytes());
    bytes.extend_from_slice(b"WAVE");
    bytes.extend_from_slice(b"fmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&44100u32.to_le_bytes());
    bytes.extend_from_slice(&88200u32.to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(data_len as u32).to_le_bytes());
    for sample in samples {
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    let mut file = std::fs::File::create(&path).unwrap();
    file.write_all(&bytes).unwrap();

    let mut runtime = PreviewAudioRuntime::new();
    let id = runtime.register_file(&path).unwrap();
    assert_eq!(runtime.register_file(&path).unwrap(), id);
    assert_eq!(runtime.asset_count(), 1);
    assert!(runtime.assign_pad(3, Some(id)));
    assert_eq!(runtime.pad_asset(3), Some(id));
    assert_eq!(runtime.pad_samples(3).unwrap().len(), 3);
    assert_eq!(runtime.asset_audio(id).unwrap().1, 44100.0);
    let _ = std::fs::remove_file(path);
}

#[test]
fn preserves_stereo_96khz_metadata_on_unicode_path() {
    let directory = std::env::temp_dir().join(format!(
        "hirari-preview-unicode-{}-音声",
        std::process::id()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("ステレオ素材.wav");
    let interleaved = [16_384i16, -16_384i16, 8_192i16, -8_192i16];
    let data_len = interleaved.len() * 2;
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36u32 + data_len as u32).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&96_000u32.to_le_bytes());
    bytes.extend_from_slice(&(96_000u32 * 4).to_le_bytes());
    bytes.extend_from_slice(&4u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(data_len as u32).to_le_bytes());
    for sample in interleaved {
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    std::fs::write(&path, bytes).unwrap();

    let mut runtime = PreviewAudioRuntime::new();
    let id = runtime.register_file(&path).unwrap();
    let catalog = runtime.catalog();
    assert_eq!(catalog.len(), 1);
    assert_eq!(catalog[0].sample_rate, 96_000.0);
    assert_eq!(catalog[0].frames, 2);
    assert_eq!(runtime.assets.get(&id).unwrap().channels, 2);
    let (decoded, sample_rate) = runtime.asset_audio(id).unwrap();
    assert_eq!(sample_rate, 96_000.0);
    assert_eq!(decoded.len(), 2);
    assert!(decoded.iter().all(|sample| sample.abs() < 1.0e-6));

    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir(directory).unwrap();
}

#[test]
fn decodes_float32_wav_samples() {
    let path =
        std::env::temp_dir().join(format!("hirari-preview-float-{}.wav", std::process::id()));
    let samples = [0.25f32, -0.5f32];
    let data_len = samples.len() * 4;
    let riff_len = 36 + data_len;
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(riff_len as u32).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&3u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&48000u32.to_le_bytes());
    bytes.extend_from_slice(&192000u32.to_le_bytes());
    bytes.extend_from_slice(&4u16.to_le_bytes());
    bytes.extend_from_slice(&32u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(data_len as u32).to_le_bytes());
    for sample in samples {
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    std::fs::File::create(&path)
        .unwrap()
        .write_all(&bytes)
        .unwrap();

    let mut runtime = PreviewAudioRuntime::new();
    let id = runtime.register_file(&path).unwrap();
    let (decoded, rate) = runtime.asset_audio(id).unwrap();
    assert_eq!(rate, 48000.0);
    assert!((decoded[0] - 0.25).abs() < 1.0e-6);
    assert!((decoded[1] + 0.5).abs() < 1.0e-6);
    let _ = std::fs::remove_file(path);
}

#[test]
fn decodes_rf64_pcm16_using_ds64_data_size() {
    let path = std::env::temp_dir().join(format!(
        "hirari-preview-rf64-{}-{}.wav",
        std::process::id(),
        std::thread::current().name().unwrap_or("test")
    ));
    let samples = [0i16, 16384i16];
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RF64");
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    bytes.extend_from_slice(b"WAVE");
    bytes.extend_from_slice(b"ds64");
    bytes.extend_from_slice(&28u32.to_le_bytes());
    bytes.extend_from_slice(&76u64.to_le_bytes());
    bytes.extend_from_slice(&4u64.to_le_bytes());
    bytes.extend_from_slice(&2u64.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(b"fmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&48000u32.to_le_bytes());
    bytes.extend_from_slice(&96000u32.to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    for sample in samples {
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    std::fs::write(&path, bytes).unwrap();
    let mut runtime = PreviewAudioRuntime::new();
    let id = runtime.register_file(&path).unwrap();
    let (decoded, rate) = runtime.asset_audio(id).unwrap();
    assert_eq!(rate, 48000.0);
    assert_eq!(decoded.len(), 2);
    assert!((decoded[1] - 0.5).abs() < 1.0e-3);
    let _ = std::fs::remove_file(path);
}

#[test]
fn decodes_pcm24_extremes() {
    let path =
        std::env::temp_dir().join(format!("hirari-preview-pcm24-{}.wav", std::process::id()));
    let raw_samples = [0x7f_ffffu32, 0x80_0000u32];
    let data_len = raw_samples.len() * 3;
    let riff_len = 36 + data_len;
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(riff_len as u32).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&44100u32.to_le_bytes());
    bytes.extend_from_slice(&132300u32.to_le_bytes());
    bytes.extend_from_slice(&3u16.to_le_bytes());
    bytes.extend_from_slice(&24u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(data_len as u32).to_le_bytes());
    for raw in raw_samples {
        bytes.push((raw & 0xff) as u8);
        bytes.push(((raw >> 8) & 0xff) as u8);
        bytes.push(((raw >> 16) & 0xff) as u8);
    }
    std::fs::File::create(&path)
        .unwrap()
        .write_all(&bytes)
        .unwrap();

    let mut runtime = PreviewAudioRuntime::new();
    let id = runtime.register_file(&path).unwrap();
    let (decoded, _) = runtime.asset_audio(id).unwrap();
    assert!((decoded[0] - 0.9999999).abs() < 1.0e-5);
    assert!((decoded[1] + 1.0).abs() < 1.0e-6);
    let _ = std::fs::remove_file(path);
}

#[test]
fn decodes_pcm32_extremes() {
    let path =
        std::env::temp_dir().join(format!("hirari-preview-pcm32-{}.wav", std::process::id()));
    let samples = [0i32, 1_073_741_824i32, i32::MIN, i32::MAX];
    let data_len = samples.len() * 4;
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36u32 + data_len as u32).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&88_200u32.to_le_bytes());
    bytes.extend_from_slice(&(88_200u32 * 4).to_le_bytes());
    bytes.extend_from_slice(&4u16.to_le_bytes());
    bytes.extend_from_slice(&32u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(data_len as u32).to_le_bytes());
    for sample in samples {
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    std::fs::write(&path, bytes).unwrap();

    let mut runtime = PreviewAudioRuntime::new();
    let id = runtime.register_file(&path).unwrap();
    let (decoded, rate) = runtime.asset_audio(id).unwrap();
    assert_eq!(rate, 88_200.0);
    assert_eq!(decoded.len(), 4);
    assert!(decoded[0].abs() < 1.0e-7);
    assert!((decoded[1] - 0.5).abs() < 1.0e-7);
    assert!((decoded[2] + 1.0).abs() < 1.0e-7);
    assert!((decoded[3] - 1.0).abs() < 1.0e-6);
    let _ = std::fs::remove_file(path);
}

#[test]
fn rejects_partial_pcm_frame() {
    let path =
        std::env::temp_dir().join(format!("hirari-preview-partial-{}.wav", std::process::id()));
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&37u32.to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&44100u32.to_le_bytes());
    bytes.extend_from_slice(&88200u32.to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.push(0);
    std::fs::File::create(&path)
        .unwrap()
        .write_all(&bytes)
        .unwrap();

    let mut runtime = PreviewAudioRuntime::new();
    assert!(runtime.register_file(&path).is_err());
    let _ = std::fs::remove_file(path);
}

#[test]
fn library_scan_skips_corrupt_and_empty_wavs() {
    let directory = std::env::temp_dir().join(format!(
        "hirari-preview-scan-invalid-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join("empty.wav"), []).unwrap();
    std::fs::write(directory.join("corrupt.wav"), b"not a wave file").unwrap();

    let mut runtime = PreviewAudioRuntime::new();
    assert_eq!(runtime.scan(&directory).unwrap(), 0);
    assert!(runtime.catalog().is_empty());

    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn background_scan_queue_returns_index_entries_and_applies_them() {
    let directory =
        std::env::temp_dir().join(format!("hirari-preview-scan-queue-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&44u32.to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&48_000u32.to_le_bytes());
    bytes.extend_from_slice(&48_000u32.to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&0u32.to_le_bytes());
    std::fs::write(directory.join("queued.wav"), &bytes).unwrap();

    let queue_runtime = PreviewAudioRuntime::new();
    let generation = queue_runtime.queue_scan(directory.clone());
    let mut completed = None;
    for _ in 0..200 {
        if let Some((finished, entries)) = queue_runtime.take_completed_scan() {
            assert_eq!(finished, generation);
            completed = Some(entries);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    let entries = completed.expect("queued scan must complete");
    let entries = entries.unwrap();
    assert_eq!(entries.len(), 1);
    assert!(entries[0].content_hash.len() == 64);

    let mut runtime = PreviewAudioRuntime::new();
    assert_eq!(runtime.apply_index(&entries), 1);

    let missing = queue_runtime.queue_scan(directory.join("does-not-exist"));
    let mut completed = None;
    for _ in 0..200 {
        if let Some((finished, entries)) = queue_runtime.take_completed_scan() {
            assert_eq!(finished, missing);
            completed = Some(entries);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(completed.expect("refusal must complete").is_err());

    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn background_scan_results_are_not_visible_to_other_runtimes() {
    // Regression: completion queues used to be process-global, so any other
    // polling core could steal and discard this runtime's scan result,
    // leaving the owner's UI stuck on SCANNING forever.
    let owner = PreviewAudioRuntime::new();
    let bystander = PreviewAudioRuntime::new();
    let missing = std::env::temp_dir().join(format!(
        "hirari-preview-scan-isolation-{}-missing",
        std::process::id()
    ));
    let generation = owner.queue_scan(missing);
    let mut completed = None;
    for _ in 0..200 {
        if let Some((finished, entries)) = owner.take_completed_scan() {
            assert_eq!(finished, generation);
            completed = Some(entries);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(
        completed
            .expect("owner must receive its scan result")
            .is_err(),
        "a missing scan root must complete as an error"
    );
    assert!(
        bystander.take_completed_scan().is_none(),
        "another runtime must never consume this runtime's scan"
    );
}

#[test]
fn preview_can_follow_project_tempo_without_mutating_source() {
    let path =
        std::env::temp_dir().join(format!("hirari-preview-tempo-{}.wav", std::process::id()));
    let samples = [0i16, 8_192i16, 16_384i16, 24_576i16];
    let data_len = samples.len() * 2;
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36u32 + data_len as u32).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&48_000u32.to_le_bytes());
    bytes.extend_from_slice(&96_000u32.to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(data_len as u32).to_le_bytes());
    for sample in samples {
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    std::fs::write(&path, bytes).unwrap();
    let mut runtime = PreviewAudioRuntime::new();
    let id = runtime.register_file(&path).unwrap();
    let synced = runtime.tempo_synced_audio(id, 120.0, 60.0).unwrap();
    assert_eq!(synced.len(), 8);
    assert_eq!(runtime.asset_samples(id).unwrap().len(), 4);
    std::fs::remove_file(path).unwrap();
}

// Slow gated decode stub (fn-pointer seam for queue_decode_with): records
// concurrency and blocks until the test releases it, so the number of
// workers that ever entered decoding while 100 requests are queued is
// directly observable. Only the two tests below use these statics.
static DECODE_STUB_CURRENT: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
static DECODE_STUB_MAX: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static DECODE_STUB_CALLS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
static DECODE_STUB_RELEASED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

fn gated_decode_stub(_path: &Path) -> Result<(Vec<f32>, f64), String> {
    use std::sync::atomic::Ordering;
    let current = DECODE_STUB_CURRENT.fetch_add(1, Ordering::AcqRel) + 1;
    DECODE_STUB_MAX.fetch_max(current, Ordering::AcqRel);
    DECODE_STUB_CALLS.fetch_add(1, Ordering::AcqRel);
    // Bounded spin: a failed assertion must not hang the suite forever.
    for _ in 0..10_000 {
        if DECODE_STUB_RELEASED.load(Ordering::Acquire) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    DECODE_STUB_CURRENT.fetch_sub(1, Ordering::AcqRel);
    Ok((vec![0.0], 44_100.0))
}

#[test]
fn rapid_decode_queue_is_capped_and_only_newest_completes() {
    use std::sync::atomic::Ordering;
    for counter in [&DECODE_STUB_CURRENT, &DECODE_STUB_MAX, &DECODE_STUB_CALLS] {
        counter.store(0, Ordering::SeqCst);
    }
    DECODE_STUB_RELEASED.store(false, Ordering::SeqCst);

    let path =
        std::env::temp_dir().join(format!("hirari-preview-gated-{}.wav", std::process::id()));
    std::fs::write(&path, b"stub").unwrap();
    let runtime = PreviewAudioRuntime::new();
    let mut last = 0;
    for _ in 0..100 {
        last = runtime.queue_decode_with(path.clone(), gated_decode_stub);
    }
    assert_eq!(last, 100, "generations stay monotonic under coalescing");

    std::thread::sleep(std::time::Duration::from_millis(150));
    // Gated workers cannot finish, so the pending newest generation has
    // not been spawned yet: only the capped in-flight workers may have
    // entered the decoder.
    assert!(
        DECODE_STUB_CURRENT.load(Ordering::SeqCst) <= MAX_PREVIEW_WORK_IN_FLIGHT,
        "concurrent decodes must stay at the cap"
    );
    assert!(
        DECODE_STUB_CALLS.load(Ordering::SeqCst) <= MAX_PREVIEW_WORK_IN_FLIGHT,
        "100 rapid clicks must not spawn 100 decodes"
    );

    DECODE_STUB_RELEASED.store(true, Ordering::SeqCst);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let (generation, result) = loop {
        if let Some(done) = runtime.take_completed_decode() {
            break done;
        }
        assert!(std::time::Instant::now() < deadline, "decode never completed");
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    assert_eq!(generation, 100, "only the newest generation completes");
    assert!(result.is_ok());
    assert!(DECODE_STUB_MAX.load(Ordering::SeqCst) <= MAX_PREVIEW_WORK_IN_FLIGHT);
    // At most the initial capped workers plus the drained newest decode.
    assert!(DECODE_STUB_CALLS.load(Ordering::SeqCst) <= MAX_PREVIEW_WORK_IN_FLIGHT + 1);
    let _ = std::fs::remove_file(path);
}

static SCAN_STUB_CURRENT: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
static SCAN_STUB_MAX: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static SCAN_STUB_CALLS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
static SCAN_STUB_RELEASED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

fn gated_scan_stub(_root: &Path) -> Result<Vec<PreviewAudioIndexEntry>, String> {
    use std::sync::atomic::Ordering;
    let current = SCAN_STUB_CURRENT.fetch_add(1, Ordering::AcqRel) + 1;
    SCAN_STUB_MAX.fetch_max(current, Ordering::AcqRel);
    SCAN_STUB_CALLS.fetch_add(1, Ordering::AcqRel);
    for _ in 0..10_000 {
        if SCAN_STUB_RELEASED.load(Ordering::Acquire) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    SCAN_STUB_CURRENT.fetch_sub(1, Ordering::AcqRel);
    Ok(Vec::new())
}

#[test]
fn rapid_scan_queue_is_capped_and_only_newest_completes() {
    use std::sync::atomic::Ordering;
    for counter in [&SCAN_STUB_CURRENT, &SCAN_STUB_MAX, &SCAN_STUB_CALLS] {
        counter.store(0, Ordering::SeqCst);
    }
    SCAN_STUB_RELEASED.store(false, Ordering::SeqCst);

    let runtime = PreviewAudioRuntime::new();
    let mut last = 0;
    for _ in 0..100 {
        last = runtime.queue_scan_with(std::env::temp_dir(), gated_scan_stub);
    }
    assert_eq!(last, 100, "generations stay monotonic under coalescing");

    std::thread::sleep(std::time::Duration::from_millis(150));
    assert!(SCAN_STUB_CURRENT.load(Ordering::SeqCst) <= MAX_PREVIEW_WORK_IN_FLIGHT);
    assert!(SCAN_STUB_CALLS.load(Ordering::SeqCst) <= MAX_PREVIEW_WORK_IN_FLIGHT);

    SCAN_STUB_RELEASED.store(true, Ordering::SeqCst);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let (generation, entries) = loop {
        if let Some(done) = runtime.take_completed_scan() {
            break done;
        }
        assert!(std::time::Instant::now() < deadline, "scan never completed");
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    assert_eq!(generation, 100, "only the newest generation completes");
    assert!(entries.unwrap().is_empty());
    assert!(SCAN_STUB_MAX.load(Ordering::SeqCst) <= MAX_PREVIEW_WORK_IN_FLIGHT);
    assert!(SCAN_STUB_CALLS.load(Ordering::SeqCst) <= MAX_PREVIEW_WORK_IN_FLIGHT + 1);
}

// Panicking stubs (fn-pointer seams): a decoder/scan panic must surface as
// that generation's error result and must free the gate slot. Each test
// below uses its own statics so parallel tests cannot interfere.

fn wait_for_decode_result(
    runtime: &PreviewAudioRuntime,
) -> (u64, Result<(Vec<f32>, f64), String>) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        if let Some(done) = runtime.take_completed_decode() {
            return done;
        }
        assert!(std::time::Instant::now() < deadline, "decode never completed");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn wait_for_scan_result(
    runtime: &PreviewAudioRuntime,
) -> (u64, Result<Vec<PreviewAudioIndexEntry>, String>) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        if let Some(done) = runtime.take_completed_scan() {
            return done;
        }
        assert!(std::time::Instant::now() < deadline, "scan never completed");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn wait_for_stub_calls(counter: &std::sync::atomic::AtomicUsize, expected: usize) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let calls = counter.load(std::sync::atomic::Ordering::SeqCst);
        if calls >= expected {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "stub never reached {expected} calls (saw {calls})"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

static PANIC_DECODE_CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn panic_twice_decode_stub(_path: &Path) -> Result<(Vec<f32>, f64), String> {
    let call = PANIC_DECODE_CALLS.fetch_add(1, std::sync::atomic::Ordering::AcqRel) + 1;
    if call <= 2 {
        panic!("stub decode panic");
    }
    Ok((vec![0.0], 44_100.0))
}

#[test]
fn panicking_decode_publishes_error_and_frees_gate_slot() {
    use std::sync::atomic::Ordering;
    PANIC_DECODE_CALLS.store(0, Ordering::SeqCst);

    let path =
        std::env::temp_dir().join(format!("hirari-preview-panic-decode-{}.wav", std::process::id()));
    std::fs::write(&path, b"stub").unwrap();
    let runtime = PreviewAudioRuntime::new();

    // Two panics would saturate the cap-2 gate if their slots leaked.
    for expected_generation in [1, 2] {
        let generation = runtime.queue_decode_with(path.clone(), panic_twice_decode_stub);
        assert_eq!(generation, expected_generation);
        let (finished, result) = wait_for_decode_result(&runtime);
        assert_eq!(finished, expected_generation);
        assert_eq!(result, Err("preview decode panicked".to_owned()));
    }

    // The gate must still accept and complete new work promptly.
    let generation = runtime.queue_decode_with(path.clone(), panic_twice_decode_stub);
    assert_eq!(generation, 3);
    let (finished, result) = wait_for_decode_result(&runtime);
    assert_eq!(finished, 3);
    assert!(result.is_ok(), "decode after two panics must complete: {result:?}");

    let _ = std::fs::remove_file(path);
}

static GATED_PANIC_DECODE_CALLS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
static GATED_PANIC_DECODE_RELEASED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

fn gated_panic_decode_stub(_path: &Path) -> Result<(Vec<f32>, f64), String> {
    use std::sync::atomic::Ordering;
    let call = GATED_PANIC_DECODE_CALLS.fetch_add(1, Ordering::AcqRel) + 1;
    if call <= MAX_PREVIEW_WORK_IN_FLIGHT {
        // Bounded spin: a failed assertion must not hang the suite forever.
        for _ in 0..10_000 {
            if GATED_PANIC_DECODE_RELEASED.load(Ordering::Acquire) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("stub gated decode panic");
    }
    Ok((vec![0.0], 44_100.0))
}

#[test]
fn panicking_decode_with_pending_newest_still_drains() {
    use std::sync::atomic::Ordering;
    GATED_PANIC_DECODE_CALLS.store(0, Ordering::SeqCst);
    GATED_PANIC_DECODE_RELEASED.store(false, Ordering::SeqCst);

    let path = std::env::temp_dir().join(format!(
        "hirari-preview-panic-pending-decode-{}.wav",
        std::process::id()
    ));
    std::fs::write(&path, b"stub").unwrap();
    let runtime = PreviewAudioRuntime::new();
    let first = runtime.queue_decode_with(path.clone(), gated_panic_decode_stub);
    // Queue the next generation only once this worker has entered the
    // stub (past its generation-before-decode check) and is blocked.
    wait_for_stub_calls(&GATED_PANIC_DECODE_CALLS, 1);
    let second = runtime.queue_decode_with(path.clone(), gated_panic_decode_stub);
    wait_for_stub_calls(&GATED_PANIC_DECODE_CALLS, MAX_PREVIEW_WORK_IN_FLIGHT);
    let pending = runtime.queue_decode_with(path.clone(), gated_panic_decode_stub);
    assert_eq!((first, second, pending), (1, 2, 3));

    // Both in-flight workers are blocked inside the stub; the newest
    // generation is parked in the pending slot.
    GATED_PANIC_DECODE_RELEASED.store(true, Ordering::SeqCst);

    // The panicking workers are superseded (their errors are discarded);
    // the drain must still run the pending newest decode to completion.
    let (finished, result) = wait_for_decode_result(&runtime);
    assert_eq!(finished, pending, "only the newest generation completes");
    assert!(result.is_ok(), "pending decode after panics must complete: {result:?}");

    // And every slot is free again for the next request.
    let next = runtime.queue_decode_with(path.clone(), gated_panic_decode_stub);
    let (finished, result) = wait_for_decode_result(&runtime);
    assert_eq!(finished, next);
    assert!(result.is_ok());

    let _ = std::fs::remove_file(path);
}

static PANIC_SCAN_CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn panic_twice_scan_stub(_root: &Path) -> Result<Vec<PreviewAudioIndexEntry>, String> {
    let call = PANIC_SCAN_CALLS.fetch_add(1, std::sync::atomic::Ordering::AcqRel) + 1;
    if call <= 2 {
        panic!("stub scan panic");
    }
    Ok(Vec::new())
}

#[test]
fn panicking_scan_publishes_error_and_frees_gate_slot() {
    use std::sync::atomic::Ordering;
    PANIC_SCAN_CALLS.store(0, Ordering::SeqCst);

    let runtime = PreviewAudioRuntime::new();
    for expected_generation in [1, 2] {
        let generation =
            runtime.queue_scan_with(std::env::temp_dir(), panic_twice_scan_stub);
        assert_eq!(generation, expected_generation);
        let (finished, result) = wait_for_scan_result(&runtime);
        assert_eq!(finished, expected_generation);
        assert_eq!(result.err(), Some("preview scan panicked".to_owned()));
    }

    let generation = runtime.queue_scan_with(std::env::temp_dir(), panic_twice_scan_stub);
    assert_eq!(generation, 3);
    let (finished, result) = wait_for_scan_result(&runtime);
    assert_eq!(finished, 3);
    assert!(result.is_ok(), "scan after two panics must complete: {result:?}");
}

static GATED_PANIC_SCAN_CALLS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
static GATED_PANIC_SCAN_RELEASED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

fn gated_panic_scan_stub(_root: &Path) -> Result<Vec<PreviewAudioIndexEntry>, String> {
    use std::sync::atomic::Ordering;
    let call = GATED_PANIC_SCAN_CALLS.fetch_add(1, Ordering::AcqRel) + 1;
    if call <= MAX_PREVIEW_WORK_IN_FLIGHT {
        for _ in 0..10_000 {
            if GATED_PANIC_SCAN_RELEASED.load(Ordering::Acquire) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("stub gated scan panic");
    }
    Ok(Vec::new())
}

#[test]
fn panicking_scan_with_pending_newest_still_drains() {
    use std::sync::atomic::Ordering;
    GATED_PANIC_SCAN_CALLS.store(0, Ordering::SeqCst);
    GATED_PANIC_SCAN_RELEASED.store(false, Ordering::SeqCst);

    let runtime = PreviewAudioRuntime::new();
    let first = runtime.queue_scan_with(std::env::temp_dir(), gated_panic_scan_stub);
    wait_for_stub_calls(&GATED_PANIC_SCAN_CALLS, 1);
    let second = runtime.queue_scan_with(std::env::temp_dir(), gated_panic_scan_stub);
    wait_for_stub_calls(&GATED_PANIC_SCAN_CALLS, MAX_PREVIEW_WORK_IN_FLIGHT);
    let pending = runtime.queue_scan_with(std::env::temp_dir(), gated_panic_scan_stub);
    assert_eq!((first, second, pending), (1, 2, 3));

    // Both in-flight workers are blocked inside the stub; the newest
    // generation is parked in the pending slot.
    GATED_PANIC_SCAN_RELEASED.store(true, Ordering::SeqCst);

    let (finished, result) = wait_for_scan_result(&runtime);
    assert_eq!(finished, pending, "only the newest generation completes");
    assert!(result.is_ok(), "pending scan after panics must complete: {result:?}");

    let next = runtime.queue_scan_with(std::env::temp_dir(), gated_panic_scan_stub);
    let (finished, result) = wait_for_scan_result(&runtime);
    assert_eq!(finished, next);
    assert!(result.is_ok());
}
