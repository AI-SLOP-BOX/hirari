/// Edge state for host-sync chase-start: whether the previous poll
/// already observed (and consumed) the process-global follower
/// chaseable (enabled + running + locked + external source). The
/// follower is process-global, so one process-wide flag is the
/// correct scope: auto-start fires only on the false→true edge,
/// never repeatedly against a locally stopped transport. Polls
/// update it only through `host_sync_poll_decision` below, so the
/// edge is consumed exactly when a poll observes an available
/// engine+position (or deliberately observes during preview) —
/// never by a poll that could not act.
static HOST_SYNC_WAS_CHASEABLE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Resolved inputs for one host-sync poll. Engine presence and the
/// transport-position computation are folded into one availability
/// flag because the poll may consume its chase edge only when both
/// succeeded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct HostSyncPollInputs {
    timed_out: bool,
    preview: bool,
    chaseable: bool,
    engine_and_position_available: bool,
    playing: bool,
}

/// What one host-sync poll does, decided purely from
/// [`HostSyncPollInputs`] plus the previous edge state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HostSyncPollAction {
    /// Stale lock expired outside preview: stop chase playback.
    StopOnTimeout,
    /// Playing: steady-state chase applies the position.
    ApplyPosition,
    /// Fresh edge: best-effort start, then apply the position once.
    ChaseStartOnce,
    /// Edge already consumed (local stop, or a driverless start
    /// that applied once): never fight the stopped transport.
    SuppressBeyondEdge,
    /// Observe only: update (or preserve) the edge, apply nothing.
    NoOp,
}

/// Pure poll decision: returns the action and the edge state to
/// store (`None` preserves the previous value). Round-23 S3
/// semantics:
///
/// - Timeout outside preview clears the edge and stops; timeout
///   during preview does neither — clearing there would turn a
///   post-preview relock into a fresh edge and auto-restart
///   against a local stop pressed during preview.
/// - Preview polls never apply, but still track the snapshot:
///   the stored edge becomes the current chaseable value, so a
///   lock acquired or lost during preview is neither lost nor
///   invented after preview ends.
/// - Unavailable engine/position preserves the edge (`None`):
///   the next poll with both available retries the same edge
///   instead of having it silently consumed.
/// - A fresh-edge start that does not take (driverless) still
///   stores `true` after its single apply: further polls while
///   stopped suppress rather than re-applying the playhead over
///   manual scrubbing. Once playing, the playing branch chases.
fn host_sync_poll_decision(
    inputs: HostSyncPollInputs,
    was_chaseable: bool,
) -> (HostSyncPollAction, Option<bool>) {
    if inputs.timed_out {
        if inputs.preview {
            return (HostSyncPollAction::NoOp, None);
        }
        return (HostSyncPollAction::StopOnTimeout, Some(false));
    }
    if inputs.preview {
        return (HostSyncPollAction::NoOp, Some(inputs.chaseable));
    }
    if !inputs.chaseable {
        return (HostSyncPollAction::NoOp, Some(false));
    }
    if !inputs.engine_and_position_available {
        return (HostSyncPollAction::NoOp, None);
    }
    if inputs.playing {
        return (HostSyncPollAction::ApplyPosition, Some(true));
    }
    if was_chaseable {
        return (HostSyncPollAction::SuppressBeyondEdge, Some(true));
    }
    (HostSyncPollAction::ChaseStartOnce, Some(true))
}

/// Monotonic microseconds on the since-boot epoch the MIDI hosts use
/// for feed timestamps (`CLOCK_MONOTONIC`, mirrored from
/// `linux_midi_host::monotonic_now_ns`), so
/// `host_poll_external_sync_timeout` comparisons are meaningful.
fn host_sync_monotonic_us() -> u64 {
    crate::sync_transport::host_monotonic_now_us()
}

/// Parses additive host-sync timecode preferences for the prefs-aware
/// configure route. Accepts either a flat fragment
/// (`{"project_fps":29,"auto_detect":false,"lock_frames":3}`; field
/// names are the `TimecodeLockPreferences` serialization names, with
/// `auto_detect` as a short alias) or a full `SyncProjectSettings`
/// JSON document, whose nested `timecode` object is used. A
/// top-level `mmc_device_id` (the full document's field, or the same
/// key on a flat fragment) is returned alongside; absent means the
/// broadcast id `0x7f`, the pre-filter accept-any behavior the legacy
/// route has always implied. Absent input and absent fields fall back
/// to [`TimecodeLockPreferences::host_auto_detect`] — the same values
/// the legacy protocol/source/enabled route has always implied,
/// except auto-detection, which is the round-20 host-follower fix:
/// the AUDIO card carries no project rate and `SyncProjectSettings`
/// is not stored by any production path, so the existing route has
/// no fps to thread and the host follower must adopt the wire rate.
/// Explicit preferences are honored verbatim (strict 30 + DF stays
/// honestly unlocked). Malformed JSON, wrong field types, and values
/// failing `TimecodeLockPreferences::validate` are errors; unknown
/// keys are ignored for forward compatibility.
fn parse_host_sync_preferences(
    preferences_json: Option<&str>,
) -> Result<(crate::sync_transport::TimecodeLockPreferences, u8), &'static str> {
    type Prefs = crate::sync_transport::TimecodeLockPreferences;
    let Some(raw) = preferences_json.map(str::trim).filter(|raw| !raw.is_empty()) else {
        return Ok((Prefs::host_auto_detect(), 0x7f));
    };
    if raw == "null" {
        return Ok((Prefs::host_auto_detect(), 0x7f));
    }
    let value: serde_json::Value = serde_json::from_str(raw).map_err(|_| "invalid")?;
    let object = value.as_object().ok_or("invalid")?;
    let fields = match object.get("timecode") {
        Some(nested) => nested.as_object().ok_or("invalid")?,
        None => object,
    };
    let mut prefs = Prefs::host_auto_detect();
    let uint_field = |name: &str| -> Result<Option<u64>, &'static str> {
        match fields.get(name) {
            None => Ok(None),
            Some(field) => field.as_u64().map(Some).ok_or("invalid"),
        }
    };
    if let Some(project_fps) = uint_field("project_fps")? {
        prefs.project_fps = u8::try_from(project_fps).map_err(|_| "invalid")?;
    }
    if let Some(lock_frames) = uint_field("lock_frames")? {
        prefs.lock_frames = u16::try_from(lock_frames).map_err(|_| "invalid")?;
    }
    if let Some(drop_out_frames) = uint_field("drop_out_frames")? {
        prefs.drop_out_frames = u16::try_from(drop_out_frames).map_err(|_| "invalid")?;
    }
    if let Some(inhibit_restart_ms) = uint_field("inhibit_restart_ms")? {
        prefs.inhibit_restart_ms = u32::try_from(inhibit_restart_ms).map_err(|_| "invalid")?;
    }
    for name in ["auto_detect_frame_rate", "auto_detect"] {
        if let Some(field) = fields.get(name) {
            prefs.auto_detect_frame_rate = field.as_bool().ok_or("invalid")?;
        }
    }
    let mmc_device_id = match object.get("mmc_device_id") {
        None => 0x7f,
        Some(field) => {
            let id = u8::try_from(field.as_u64().ok_or("invalid")?).map_err(|_| "invalid")?;
            if id > 0x7f {
                return Err("invalid");
            }
            id
        }
    };
    if prefs.validate() {
        Ok((prefs, mmc_device_id))
    } else {
        Err("invalid")
    }
}include!("export_queue_codec_extension.rs");
include!("finish_export_queue_job_json.rs");
include!("apply_host_external_sync_poll.rs");


#[cfg(test)]
mod export_queue_async_tests {
    use super::*;
    use std::path::PathBuf;

    fn queue_dir() -> PathBuf {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let folder =
            std::env::temp_dir().join(format!("hirari-export-queue-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&folder).unwrap();
        folder
    }

    fn job(name: &str, codec: &str) -> String {
        job_with_bitrate(name, codec, 0)
    }

    fn job_with_bitrate(name: &str, codec: &str, bitrate_kbps: u16) -> String {
        serde_json::json!({
            "name": name,
            "codec": codec,
            "bit_depth": 16,
            "sample_rate": 48000,
            "normalize": false,
            "lufs_target": -23.0,
            "bitrate_kbps": bitrate_kbps,
        })
        .to_string()
    }

    fn enqueue_with_bitrate(core: &HirariCore, name: &str, codec: &str, bitrate_kbps: u16) {
        let response: serde_json::Value = serde_json::from_str(
            &core.enqueue_export_job_json(&job_with_bitrate(name, codec, bitrate_kbps)),
        )
        .unwrap();
        assert_eq!(response["ok"], true, "enqueue {name}: {response}");
    }

    fn wait_for_bounce_done(core: &HirariCore) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        while !core
            .get_bounce_status()
            .is_some_and(|(state, _)| state == 3)
        {
            assert!(std::time::Instant::now() < deadline, "bounce never completed");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    fn decode_file(path: &std::path::Path) -> (Vec<f32>, f64, u32) {
        let (samples, rate, channels, _) =
            crate::preview_audio_runtime::decode_audio_channels(path)
                .unwrap_or_else(|error| panic!("decode {}: {error}", path.display()));
        (samples, rate, channels)
    }

    fn enqueue(core: &HirariCore, name: &str, codec: &str) {
        let response: serde_json::Value =
            serde_json::from_str(&core.enqueue_export_job_json(&job(name, codec))).unwrap();
        assert_eq!(response["ok"], true, "enqueue {name}: {response}");
    }

    fn queued_names(core: &HirariCore) -> Vec<String> {
        let snapshot: serde_json::Value =
            serde_json::from_str(&core.export_queue_snapshot_json()).unwrap();
        snapshot["jobs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|job| job["name"].as_str().unwrap().to_owned())
            .collect()
    }

    /// A one-beat instrument region so the async bounce has a real,
    /// non-empty project to render (mirrors the UI queue test setup).
    fn core_with_project() -> HirariCore {
        let core = HirariCore::new_offline().unwrap();
        let track = core.add_instrument_track();
        assert_ne!(track, 0);
        let start = core.beats_to_samples(0.0);
        let length = core.beats_to_samples(1.0);
        core.set_midi_note(track, 60, 100, start, length);
        core
    }

    #[test]
    fn export_queue_start_next_on_empty_queue_starts_nothing() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = core_with_project();
        let dir = queue_dir();
        let response: serde_json::Value =
            serde_json::from_str(&core.start_next_export_queue_job_json(&dir.to_string_lossy()))
                .unwrap();
        assert_eq!(response["ok"], true);
        assert_eq!(response["started"], false);
        assert_eq!(response["queued"], 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn export_queue_start_next_peeks_and_suffixes_collisions() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = core_with_project();
        let dir = queue_dir();
        // Pre-existing render forces the `_2` collision suffix (the
        // destination is the sanitized form of the job name).
        std::fs::write(dir.join("queue_a.wav"), b"existing").unwrap();
        enqueue(&core, "queue a", "WAV");
        enqueue(&core, "second", "WAV");
        let response: serde_json::Value =
            serde_json::from_str(&core.start_next_export_queue_job_json(&dir.to_string_lossy()))
                .unwrap();
        assert_eq!(response["ok"], true, "start: {response}");
        assert_eq!(response["started"], true);
        assert_eq!(response["name"], "queue a");
        assert!(
            response["destination"]
                .as_str()
                .unwrap()
                .ends_with("queue_a_2.wav"),
            "sanitized collision destination: {response}"
        );
        // Peeked, not popped: both jobs are still queued while the
        // bounce is in flight.
        assert_eq!(response["queued"], 2);
        assert_eq!(queued_names(&core), ["queue a", "second"]);
        // Let the worker finish so its session is idle for drop, then
        // confirm: exactly the front job leaves the queue.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !core
            .get_bounce_status()
            .is_some_and(|(state, _)| state == 3)
        {
            assert!(std::time::Instant::now() < deadline, "bounce never completed");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let settled: serde_json::Value =
            serde_json::from_str(&core.finish_export_queue_job_json("queue a", "completed", None))
                .unwrap();
        assert_eq!(settled["removed"], true);
        assert_eq!(queued_names(&core), ["second"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn export_queue_finish_failed_and_cancelled_drop_only_the_front_job() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = core_with_project();
        enqueue(&core, "first", "WAV");
        enqueue(&core, "second", "WAV");
        enqueue(&core, "third", "WAV");

        // A mismatched name removes nothing (the queue changed under
        // the run, or the UI settled a stale job).
        let settled: serde_json::Value = serde_json::from_str(
            &core.finish_export_queue_job_json("second", "completed", None),
        )
        .unwrap();
        assert_eq!(settled["removed"], false);
        assert_eq!(queued_names(&core), ["first", "second", "third"]);

        // Failed: front dropped, error recorded, rest intact.
        let settled: serde_json::Value = serde_json::from_str(
            &core.finish_export_queue_job_json("first", "failed", Some("boom")),
        )
        .unwrap();
        assert_eq!(settled["removed"], true);
        assert_eq!(queued_names(&core), ["second", "third"]);
        let snapshot: serde_json::Value =
            serde_json::from_str(&core.export_queue_snapshot_json()).unwrap();
        assert_eq!(snapshot["last_error"], "boom");

        // Cancelled: front dropped, error cleared, rest intact.
        let settled: serde_json::Value = serde_json::from_str(
            &core.finish_export_queue_job_json("second", "cancelled", None),
        )
        .unwrap();
        assert_eq!(settled["removed"], true);
        assert_eq!(queued_names(&core), ["third"]);
        let snapshot: serde_json::Value =
            serde_json::from_str(&core.export_queue_snapshot_json()).unwrap();
        assert!(snapshot["last_error"].is_null(), "snapshot: {snapshot}");

        // Unknown outcome is rejected without touching the queue.
        let settled: serde_json::Value =
            serde_json::from_str(&core.finish_export_queue_job_json("third", "exploded", None))
                .unwrap();
        assert_eq!(settled["ok"], false);
        assert_eq!(queued_names(&core), ["third"]);
    }

    #[test]
    fn export_queue_ffmpeg_gate_decision_names_ffmpeg_only_when_absent() {
        use crate::export::Codec;
        // WAV and AIFF never need ffmpeg.
        assert!(HirariCore::export_queue_ffmpeg_gate(&Codec::WAV, false).is_none());
        assert!(HirariCore::export_queue_ffmpeg_gate(&Codec::AIFF, false).is_none());
        // FLAC/MP3/AAC gate only when ffmpeg is absent, and the
        // message names ffmpeg (never a silent WAV fallback).
        for codec in [Codec::FLAC, Codec::MP3, Codec::AAC] {
            assert!(HirariCore::export_queue_ffmpeg_gate(&codec, true).is_none());
            let (code, message) = HirariCore::export_queue_ffmpeg_gate(&codec, false)
                .expect("absent ffmpeg must gate ffmpeg-backed codecs");
            assert_eq!(code, "ffmpeg_unavailable");
            assert!(message.contains("ffmpeg"), "message must name ffmpeg: {message}");
        }
    }

    #[test]
    fn encode_single_export_encodes_flac_and_consumes_scratch() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = core_with_project();
        let dir = queue_dir();
        // Gate diagnostic: WAV never gates; FLAC gates only without ffmpeg.
        let wav_gate: serde_json::Value =
            serde_json::from_str(&core.export_ffmpeg_gate_json("WAV")).unwrap();
        assert_eq!(wav_gate["ok"], true, "wav gate: {wav_gate}");
        let bad_gate: serde_json::Value =
            serde_json::from_str(&core.export_ffmpeg_gate_json("OGG")).unwrap();
        assert_eq!(bad_gate["code"], "invalid_export_codec");
        // Scratch render: 1s stereo sine at 48kHz as PCM16 WAV.
        let scratch = dir.join("scratch.wav");
        let samples: Vec<f32> = (0..48_000)
            .flat_map(|i| {
                let v = 0.25
                    * ((2.0 * std::f32::consts::PI * 440.0 * i as f32) / 48_000.0).sin();
                [v, v]
            })
            .collect();
        crate::export::write_wav_pcm16(&scratch, &samples, 48_000, 2).unwrap();
        let target = dir.join("single.flac");
        let response: serde_json::Value = serde_json::from_str(
            &core.encode_single_export_json(
                "FLAC",
                0,
                &scratch.to_string_lossy(),
                &target.to_string_lossy(),
            ),
        )
        .unwrap();
        if HirariCore::export_queue_ffmpeg_available() {
            assert_eq!(response["ok"], true, "encode: {response}");
            assert_eq!(&std::fs::read(&target).unwrap()[0..4], b"fLaC");
            let (decoded, rate, channels) = decode_file(&target);
            assert!(!decoded.is_empty() && rate == 48_000.0 && channels == 2);
            assert!(!scratch.exists(), "scratch must be consumed on success");
        } else {
            assert_eq!(response["code"], "ffmpeg_unavailable");
            assert!(!target.exists());
            assert!(!scratch.exists(), "scratch must be consumed on gate failure");
        }
        // WAV never reaches the encoder.
        let wav_response: serde_json::Value = serde_json::from_str(
            &core.encode_single_export_json(
                "WAV",
                0,
                &scratch.to_string_lossy(),
                &target.to_string_lossy(),
            ),
        )
        .unwrap();
        assert_eq!(wav_response["code"], "invalid_export_codec");
    }

    #[test]
    fn encode_single_export_encodes_aiff_and_aac_and_consumes_scratch() {
        // Batch 564: the single-export AIFF (native writer) and
        // AAC (ffmpeg) paths round-trip like the FLAC path
        // pinned above: header structure, decodability, and
        // scratch consumption on both success and gate failure.
        let _guard = crate::tests::native_engine_test_guard();
        let core = core_with_project();
        let dir = queue_dir();
        let write_scratch = |dir: &std::path::Path| {
            let scratch = dir.join("scratch.wav");
            let samples: Vec<f32> = (0..48_000)
                .flat_map(|i| {
                    let v = 0.25
                        * ((2.0 * std::f32::consts::PI * 440.0 * i as f32) / 48_000.0).sin();
                    [v, v]
                })
                .collect();
            crate::export::write_wav_pcm16(&scratch, &samples, 48_000, 2).unwrap();
            scratch
        };

        // AIFF: native writer, never ffmpeg-gated. Structural
        // header checks (the shared decode helper misprobes
        // this writer's AIFF as RIFF, as in the queue test).
        let scratch = write_scratch(&dir);
        let target = dir.join("single.aiff");
        let response: serde_json::Value = serde_json::from_str(
            &core.encode_single_export_json(
                "AIFF",
                0,
                &scratch.to_string_lossy(),
                &target.to_string_lossy(),
            ),
        )
        .unwrap();
        assert_eq!(response["ok"], true, "AIFF encode: {response}");
        let bytes = std::fs::read(&target).unwrap();
        assert_eq!(&bytes[0..4], b"FORM");
        assert_eq!(&bytes[8..12], b"AIFF");
        assert_eq!(&bytes[12..16], b"COMM");
        assert_eq!(u16::from_be_bytes([bytes[20], bytes[21]]), 2);
        assert_eq!(u16::from_be_bytes([bytes[26], bytes[27]]), 16);
        assert!(!scratch.exists(), "scratch must be consumed on success");

        // AAC: ffmpeg-backed; gates explicitly when absent.
        let scratch = write_scratch(&dir);
        let target = dir.join("single.m4a");
        let response: serde_json::Value = serde_json::from_str(
            &core.encode_single_export_json(
                "AAC",
                256,
                &scratch.to_string_lossy(),
                &target.to_string_lossy(),
            ),
        )
        .unwrap();
        if HirariCore::export_queue_ffmpeg_available() {
            assert_eq!(response["ok"], true, "AAC encode: {response}");
            let bytes = std::fs::read(&target).unwrap();
            assert_eq!(&bytes[4..8], b"ftyp");
            let (decoded, rate, channels) = decode_file(&target);
            assert!(!decoded.is_empty() && rate == 48_000.0 && channels == 2);
            assert!(!scratch.exists(), "scratch must be consumed on success");
        } else {
            assert_eq!(response["code"], "ffmpeg_unavailable");
            assert!(!target.exists());
            assert!(!scratch.exists(), "scratch must be consumed on gate failure");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn export_queue_start_next_rejects_bad_directory_and_gates_flac_without_ffmpeg() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = core_with_project();
        let dir = queue_dir();
        enqueue(&core, "lossy-ish", "FLAC");

        let missing = dir.join("missing");
        let response: serde_json::Value = serde_json::from_str(
            &core.start_next_export_queue_job_json(&missing.to_string_lossy()),
        )
        .unwrap();
        assert_eq!(response["ok"], false);
        assert_eq!(response["code"], "invalid_export_directory");

        let response: serde_json::Value =
            serde_json::from_str(&core.start_next_export_queue_job_json(&dir.to_string_lossy()))
                .unwrap();
        if HirariCore::export_queue_ffmpeg_available() {
            // ffmpeg present: the FLAC job starts on the bounce worker
            // with a .flac destination (bounce itself goes to scratch).
            assert_eq!(response["ok"], true, "start: {response}");
            assert_eq!(response["started"], true);
            assert!(
                response["destination"]
                    .as_str()
                    .unwrap()
                    .ends_with(".flac"),
                "FLAC destination: {response}"
            );
            assert_eq!(queued_names(&core), ["lossy-ish"]);
            wait_for_bounce_done(&core);
            let settled: serde_json::Value =
                serde_json::from_str(&core.finish_export_queue_job_json("lossy-ish", "completed", None))
                    .unwrap();
            assert_eq!(settled["removed"], true, "settled: {settled}");
            assert_eq!(settled["encoded"], true);
            let produced = dir.join("lossy-ish.flac");
            assert_eq!(&std::fs::read(&produced).unwrap()[0..4], b"fLaC");
            let (samples, rate, channels) = decode_file(&produced);
            assert!(!samples.is_empty() && rate > 0.0 && channels >= 1);
            // Scratch WAV is gone: only the published FLAC remains.
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        } else {
            assert_eq!(response["ok"], false);
            assert_eq!(response["code"], "ffmpeg_unavailable");
            assert!(
                response["error"].as_str().unwrap().contains("ffmpeg"),
                "gate feedback must name ffmpeg: {response}"
            );
            // Pre-start validation keeps the job queued and stamps the error.
            assert_eq!(queued_names(&core), ["lossy-ish"]);
            let snapshot: serde_json::Value =
                serde_json::from_str(&core.export_queue_snapshot_json()).unwrap();
            assert!(
                snapshot["last_error"].as_str().unwrap().contains("ffmpeg"),
                "last_error must name ffmpeg: {snapshot}"
            );
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn export_queue_async_aiff_job_encodes_to_aiff_file() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = core_with_project();
        let dir = queue_dir();
        enqueue(&core, "aiff mix", "AIFF");

        let response: serde_json::Value =
            serde_json::from_str(&core.start_next_export_queue_job_json(&dir.to_string_lossy()))
                .unwrap();
        assert_eq!(response["ok"], true, "start: {response}");
        assert_eq!(response["started"], true);
        assert!(
            response["destination"]
                .as_str()
                .unwrap()
                .ends_with("aiff_mix.aiff"),
            "AIFF destination: {response}"
        );
        wait_for_bounce_done(&core);
        let settled: serde_json::Value =
            serde_json::from_str(&core.finish_export_queue_job_json("aiff mix", "completed", None))
                .unwrap();
        assert_eq!(settled["removed"], true, "settled: {settled}");
        assert_eq!(settled["encoded"], true);
        let produced = dir.join("aiff_mix.aiff");
        let bytes = std::fs::read(&produced).unwrap();
        assert_eq!(&bytes[0..4], b"FORM");
        assert_eq!(&bytes[8..12], b"AIFF");
        assert_eq!(&bytes[12..16], b"COMM");
        // PCM16 stereo COMM + an SSND chunk carrying the render. (The
        // shared symphonia decode helper misprobes this writer's AIFF
        // as RIFF; ffprobe reads the same file fine, so structural
        // header checks are the assertion here.)
        assert_eq!(u16::from_be_bytes([bytes[20], bytes[21]]), 2);
        assert_eq!(u16::from_be_bytes([bytes[26], bytes[27]]), 16);
        let ssnd = bytes.windows(4).position(|chunk| chunk == b"SSND").unwrap();
        assert!(bytes.len() > ssnd + 16, "SSND must carry samples");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn export_queue_async_mp3_job_encodes_to_mp3_file() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = core_with_project();
        let dir = queue_dir();
        enqueue_with_bitrate(&core, "mp3 mix", "MP3", 320);

        let response: serde_json::Value =
            serde_json::from_str(&core.start_next_export_queue_job_json(&dir.to_string_lossy()))
                .unwrap();
        if !HirariCore::export_queue_ffmpeg_available() {
            assert_eq!(response["ok"], false);
            assert_eq!(response["code"], "ffmpeg_unavailable");
            assert_eq!(queued_names(&core), ["mp3 mix"]);
            std::fs::remove_dir_all(&dir).unwrap();
            return;
        }
        assert_eq!(response["ok"], true, "start: {response}");
        assert!(
            response["destination"]
                .as_str()
                .unwrap()
                .ends_with("mp3_mix.mp3"),
            "MP3 destination: {response}"
        );
        wait_for_bounce_done(&core);
        let settled: serde_json::Value =
            serde_json::from_str(&core.finish_export_queue_job_json("mp3 mix", "completed", None))
                .unwrap();
        assert_eq!(settled["removed"], true, "settled: {settled}");
        let produced = dir.join("mp3_mix.mp3");
        let bytes = std::fs::read(&produced).unwrap();
        assert!(bytes.len() > 100, "MP3 must contain encoded frames");
        let (samples, rate, channels) = decode_file(&produced);
        assert!(!samples.is_empty() && rate > 0.0 && channels >= 1);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn export_queue_sync_mp3_normalize_records_loudness_outcome() {
        // Batch 441: the synchronous executor used to discard the
        // encode's loudness outcome; it now records it per job in
        // the response's `loudness` array (batch 427 document
        // shape), so CLI consumers can honest-caption.
        let _guard = crate::tests::native_engine_test_guard();
        let core = core_with_project();
        let dir = queue_dir();
        if !HirariCore::export_queue_ffmpeg_available() {
            std::fs::remove_dir_all(&dir).unwrap();
            return;
        }
        let job = crate::export::ExportJob {
            name: "mp3 norm".to_owned(),
            codec: crate::export::Codec::MP3,
            bit_depth: 16,
            sample_rate: 48_000,
            normalize: true,
            lufs_target: -18.0,
            bitrate_kbps: 192,
        };
        core.enqueue_export_job_json(&serde_json::to_string(&job).unwrap());
        let response: serde_json::Value =
            serde_json::from_str(&core.execute_export_queue_json(&dir.to_string_lossy())).unwrap();
        assert_eq!(response["ok"], true, "execute: {response}");
        let loudness = response["loudness"].as_array().expect("loudness array");
        assert_eq!(loudness.len(), 1, "normalized job must record: {response}");
        assert_eq!(loudness[0]["name"], "mp3 norm");
        let doc = &loudness[0]["loudness"];
        assert!(doc["applied_db"].is_number(), "applied_db: {doc}");
        assert_eq!(doc["target_lufs"], -18.0);
        assert!(doc["ceiling_dbtp"].is_number());
        assert!(dir.join("mp3_norm.mp3").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn export_queue_sync_aac_and_flac_jobs_encode_with_codec_extensions() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = core_with_project();
        let dir = queue_dir();
        enqueue_with_bitrate(&core, "aac mix", "AAC", 256);

        let response: serde_json::Value =
            serde_json::from_str(&core.execute_export_queue_json(&dir.to_string_lossy())).unwrap();
        if !HirariCore::export_queue_ffmpeg_available() {
            assert_eq!(response["ok"], false, "sync: {response}");
            assert_eq!(response["code"], "ffmpeg_unavailable");
            assert!(response["error"].as_str().unwrap().contains("ffmpeg"));
            // Sync executor stays transactional: nothing drained.
            assert_eq!(queued_names(&core), ["aac mix"]);
            std::fs::remove_dir_all(&dir).unwrap();
            return;
        }
        assert_eq!(response["ok"], true, "sync: {response}");
        let completed = response["completed"].as_array().unwrap();
        assert_eq!(completed.len(), 1);
        assert!(
            completed[0].as_str().unwrap().ends_with("aac_mix.m4a"),
            "AAC completion path: {response}"
        );
        let produced = dir.join("aac_mix.m4a");
        let bytes = std::fs::read(&produced).unwrap();
        assert_eq!(&bytes[4..8], b"ftyp");
        let (samples, rate, channels) = decode_file(&produced);
        assert!(!samples.is_empty() && rate > 0.0 && channels >= 1);
        assert!(queued_names(&core).is_empty());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn export_queue_old_job_json_without_bitrate_defaults_and_lossy_rejects() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = core_with_project();
        // Legacy WAV job JSON (no bitrate_kbps) still enqueues.
        enqueue(&core, "legacy wav", "WAV");
        // MP3 with no bitrate (defaults to 0) is rejected at enqueue.
        let response: serde_json::Value =
            serde_json::from_str(&core.enqueue_export_job_json(&job("legacy mp3", "MP3"))).unwrap();
        assert_eq!(response["ok"], false, "MP3 without bitrate: {response}");
        assert_eq!(queued_names(&core), ["legacy wav"]);
        let snapshot: serde_json::Value =
            serde_json::from_str(&core.export_queue_snapshot_json()).unwrap();
        assert_eq!(snapshot["jobs"][0]["bitrate_kbps"], 0);
    }
}
