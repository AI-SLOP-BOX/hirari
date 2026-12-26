

#[test]
fn freeze_without_a_sidechain_link_captures_the_target_unchanged() {
    let mut fixture = TrackFreezeEngine::new();
    let source = fixture.engine().add_track(0);
    fixture.track = fixture.engine().add_track(0);
    let target = fixture.track;
    let rate = fixture.engine().get_sample_rate() as u32;
    assert!(rate > 0);
    let pulses = fixture.artifact("plain-pulses");
    write_pulse_wav(&pulses, rate, 4096, &[(0, 4096, 0.9)]);
    assert!(fixture.engine().add_region(source, pulses.to_str().unwrap(), 0.0));
    let program = fixture.artifact("plain-program");
    write_pulse_wav(&program, rate, 4096, &[(0, 4096, 0.5)]);
    assert!(fixture.engine().add_region(target, program.to_str().unwrap(), 0.0));

    assert!(freeze(fixture.host(), target, 4096, rate));
    let without_link: Vec<f32> = (0..4096_u32).map(|i| fixture.current_sample(0, i)).collect();
    let gate = fixture.engine().get_core().handle(crate::engine_session::H_SIDECHAIN_ENGINE);
    let mut left = [0.0f32; 16];
    let mut right = [0.0f32; 16];
    let mut metadata = [0u64; 6];
    assert_eq!(
        unsafe {
            crate::sidechain_manager::hirari_sidechain_engine_copy_link(
                gate, target, 0,
                left.as_mut_ptr(), right.as_mut_ptr(), 16, metadata.as_mut_ptr(),
            )
        },
        0,
        "no link means no staged tap"
    );

    assert!(unsafe { crate::track_freeze_host::hirari_track_unfreeze(fixture.host(), target) });
    // With the link staged, the target capture is byte-identical: staging
    // publishes detector taps, it never alters the target's own signal.
    assert!(fixture.engine().set_sidechain_link(source, target, 0, 2, true));
    assert!(freeze(fixture.host(), target, 4096, rate));
    let with_link: Vec<f32> = (0..4096_u32).map(|i| fixture.current_sample(0, i)).collect();
    assert_eq!(without_link, with_link);
    let tap = staged_sidechain_tap(gate, target);
    let mean_abs = tap.iter().map(|sample| sample.abs()).sum::<f32>() / tap.len() as f32;
    // PostFader tap: the strip gain shapes the 0.9 pulse, so assert a
    // clearly staged signal rather than the raw region amplitude.
    assert!(mean_abs > 0.25, "the linked freeze staged the source tap (mean {mean_abs})");
}

#[test]
fn midi_edits_undo_and_redo_invalidate_only_the_changed_track_freeze() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new_offline().unwrap();
    let first = core.add_midi_track();
    let second = core.add_midi_track();
    assert_ne!(first, second);
    let rate = core.get_sample_rate() as u32;
    let engine = core.engine_opt().unwrap();
    core.set_midi_note(first, 60, 100, 0, 2048);
    core.set_midi_note(second, 67, 100, 0, 2048);
    assert!(engine.freeze_track(first, 4096, rate));
    assert!(engine.freeze_track(second, 4096, rate));

    core.set_midi_note(first, 60, 100, 0, 2048);
    assert!(engine.is_track_frozen(first), "an unchanged note keeps the cache");
    core.set_midi_note(first, 60, 90, 0, 2048);
    assert!(!engine.is_track_frozen(first));
    assert!(engine.is_track_frozen(second));

    assert!(engine.freeze_track(first, 4096, rate));
    core.undo();
    assert!(!engine.is_track_frozen(first));
    assert!(engine.is_track_frozen(second));

    assert!(engine.freeze_track(first, 4096, rate));
    core.redo();
    assert!(!engine.is_track_frozen(first));
    assert!(engine.is_track_frozen(second));
}

#[test]
fn unfreezing_during_playback_chases_only_the_released_track() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new_offline().unwrap();
    let thawed = core.add_midi_track();
    let continuous = core.add_midi_track();
    let rate = core.get_sample_rate();
    let driver = core.engine_opt().unwrap();
    let engine = driver.get_core();
    for id in [thawed, continuous] {
        core.set_midi_note(id, 69, 100, 0, rate as u64);
    }
    assert!(driver.freeze_track(thawed, rate as u64, rate as u32));

    let runtime = |track| {
        let session = crate::track_session::TrackSession::open(engine.host(), track).unwrap();
        crate::track_runtime::runtime(session.runtime()).unwrap()
    };
    let live = runtime(thawed);
    let uninterrupted = runtime(continuous);
    const FRAMES: usize = 512;
    let run_block = || {
        let mut left = [0.0; FRAMES];
        let mut right = [0.0; FRAMES];
        let mut buffers = [left.as_mut_ptr(), right.as_mut_ptr()];
        unsafe { engine.process_block_direct(buffers.as_mut_ptr(), 2, FRAMES as u32) };
    };
    unsafe { crate::engine_block_host::hirari_engine_block_set_playing(engine.block(), 1) };
    run_block();
    run_block();
    let tap = uninterrupted.work(FRAMES as u32).unwrap();
    let (penultimate, last) = unsafe { (*tap.left.add(FRAMES - 2), *tap.left.add(FRAMES - 1)) };
    let expected_next = 2.0 * (std::f64::consts::TAU * 440.0 / rate).cos() * f64::from(last)
        - f64::from(penultimate);

    assert!(core.unfreeze_track(thawed));
    run_block();
    let tap = live.work(FRAMES as u32).unwrap();
    assert!(unsafe { std::slice::from_raw_parts(tap.left, FRAMES) }
        .iter().any(|sample| sample.abs() > 0.01));
    let next = unsafe { *uninterrupted.work(FRAMES as u32).unwrap().left };
    assert!((f64::from(next) - expected_next).abs() < 1e-5,
        "the other instrument's sustained note must keep its phase");
    assert_eq!(core.get_playhead(), (3 * FRAMES) as u64);
    assert!(core.try_set_playing(false));
}

#[test]
fn a_disk_freeze_writes_an_artifact_and_restore_reads_that_artifact_back() {
    let fixture = TrackFreezeEngine::new();
    let host = fixture.host();
    let artifact = fixture.artifact("freeze");
    let path = artifact.to_string_lossy().into_owned();
    assert!(unsafe {
        crate::track_freeze_host::hirari_track_freeze_to_file(
            host,
            fixture.track,
            path.as_ptr().cast::<u8>(),
            path.len(),
            2_048,
            48_000,
        )
    });
    let written = std::fs::read(&artifact).expect("the freeze writes its artifact");
    assert_eq!(&written[0..4], b"RIFF");
    assert_eq!(&written[8..12], b"WAVE");
    // Two float32 channels of the rendered length, plus the WAV header.
    assert!(written.len() >= 44 + 2_048 * 2 * std::mem::size_of::<f32>());
    assert_eq!(fixture.cache_path(), path.as_bytes());
    assert!(fixture.is_frozen());

    // Restoring re-publishes the bytes from disk rather than re-rendering, so
    // the recorded path survives and the same length is visible to the callback.
    assert!(unsafe {
        crate::track_freeze_host::hirari_track_restore_freeze(
            host,
            fixture.track,
            path.as_ptr().cast::<u8>(),
            path.len(),
            2_048,
            48_000,
        )
    });
    assert!(fixture.is_frozen());
    assert_eq!(fixture.total_samples(), 2_048);
    assert_eq!(fixture.cache_path(), path.as_bytes());

    // A reader-only artifact at the wrong rate is refused and leaves the
    // previous freeze untouched.
    assert!(!unsafe {
        crate::track_freeze_host::hirari_track_restore_freeze(
            host,
            fixture.track,
            path.as_ptr().cast::<u8>(),
            path.len(),
            2_048,
            44_100,
        )
    });
    assert_eq!(fixture.sample_rate(), 48_000);
}

#[test]
fn a_failed_disk_freeze_leaves_no_orphan_artifact() {
    let fixture = TrackFreezeEngine::new();
    // A path in a directory that does not exist cannot be written, so the
    // render is abandoned before publication.
    let missing = fixture.dir.join("absent").join("take.wav");
    let path = missing.to_string_lossy().into_owned();
    assert!(!unsafe {
        crate::track_freeze_host::hirari_track_freeze_to_file(
            fixture.host(),
            fixture.track,
            path.as_ptr().cast::<u8>(),
            path.len(),
            2_048,
            48_000,
        )
    });
    assert!(!fixture.is_frozen());
    assert!(!missing.exists());
    assert_eq!(fixture.retained(), 0);
}

#[test]
fn checked_is_frozen_distinguishes_missing_session_from_unfrozen() {
    // Round-35 P3: the checked probe returns None when the track
    // session cannot be opened (unknown track), Some(false) for a
    // real unfrozen track — the sync classifier's no-evidence case
    // must be reachable, unlike the collapsing bool FFI.
    // (No outer native_engine_test_guard: the fixture takes and holds
    // it — taking it here too would self-deadlock.)
    let fixture = TrackFreezeEngine::new();
    let host = fixture.host();
    assert_eq!(
        unsafe { crate::track_freeze_host::hirari_track_is_frozen_checked(host, fixture.track) },
        Some(false),
        "a real unfrozen track probes Some(false)"
    );
    assert_eq!(
        unsafe { crate::track_freeze_host::hirari_track_is_frozen_checked(host, 999_999) },
        None,
        "an unknown track has no session to probe: None, not a false verdict"
    );
    // The bool FFI keeps its historical collapse for external callers.
    assert!(!unsafe {
        crate::track_freeze_host::hirari_track_is_frozen(host, 999_999)
    });
}

#[test]
fn cancel_during_freeze_write_preserves_preexisting_artifact() {
    // Host-level companion to the worker mid-write cancel test: the
    // artifact path is pre-populated with a complete earlier file, and
    // the cancel lands inside the write loop (progress >= 86 is only
    // reachable there — the offline render publishes at most 85). The
    // streaming writer writes a temp sibling and renames over the
    // artifact only on completion, so a mid-write cancel never
    // replaced the pre-existing file — the `!streamed` branch must
    // leave it byte-identical (an existing snapshot may reference it)
    // while the writer's own temp/lock cleanup still runs. Only a
    // file THIS stream created (post-rename sync failure) is removed;
    // that case is covered by the worker test's unique-directory
    // cleanup assertion.
    let fixture = TrackFreezeEngine::new();
    let rate = fixture.engine().get_sample_rate() as u32;
    assert!(rate > 0);
    let source = fixture.artifact("write-cancel-take");
    write_test_tone_wav(&source, rate, rate * 20);
    assert!(fixture.engine().add_region(fixture.track, source.to_str().unwrap(), 0.0));
    let artifact_dir = fixture.dir.join("render-cancelled-write");
    std::fs::create_dir_all(&artifact_dir).unwrap();
    let artifact = artifact_dir.join("Freeze.wav");
    std::fs::write(&artifact, b"partial").unwrap();
    let artifact_path = artifact.to_string_lossy().into_owned();

    let progress = std::sync::Arc::new(crate::track_freeze_host::FreezeProgress::default());
    let thread_progress = progress.clone();
    let host = fixture.host() as usize;
    let track = fixture.track;
    let freeze_thread = std::thread::spawn(move || unsafe {
        crate::track_freeze_host::freeze_project_end_to_file(
            host as *mut std::ffi::c_void,
            track,
            rate,
            0,
            &artifact_path,
            false,
            Some(&thread_progress),
        )
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while progress.percent() < 86 {
        assert!(
            std::time::Instant::now() < deadline,
            "freeze never reached its write phase"
        );
        std::thread::yield_now();
    }
    assert!(progress.cancel());
    assert!(!freeze_thread.join().unwrap(), "a mid-write cancel must fail the freeze");
    assert!(!fixture.is_frozen());
    assert_eq!(
        std::fs::read(&artifact).expect("pre-existing artifact must survive"),
        b"partial",
        "a cancelled stream never renamed over the pre-existing artifact"
    );
    assert_eq!(
        std::fs::read_dir(&artifact_dir).unwrap().count(),
        1,
        "no stream temp or lock file may remain beside the preserved artifact"
    );
    // With the preserved file removed by its owner, the worker's
    // non-recursive `remove_dir` cleanup succeeds on the empty
    // directory — no writer debris strands it.
    std::fs::remove_file(&artifact).unwrap();
    std::fs::remove_dir(&artifact_dir).unwrap();

    // A retry to the same artifact succeeds clean.
    std::fs::create_dir_all(&artifact_dir).unwrap();
    let retry_path = artifact.to_string_lossy().into_owned();
    assert!(unsafe {
        crate::track_freeze_host::freeze_project_end_to_file(
            fixture.host(),
            fixture.track,
            rate,
            0,
            &retry_path,
            false,
            None,
        )
    });
    assert!(fixture.is_frozen());
    let written = std::fs::read(&artifact).expect("retry freeze writes its artifact");
    assert_eq!(&written[0..4], b"RIFF");
}

#[test]
fn the_cache_path_records_only_for_a_live_freeze() {
    let fixture = TrackFreezeEngine::new();
    let host = fixture.host();
    let path = b"cache/take.wav";
    // Nothing is published yet, so there is nothing to annotate.
    assert!(!unsafe {
        crate::track_freeze_host::hirari_track_set_freeze_cache_path(
            host,
            fixture.track,
            path.as_ptr(),
            path.len(),
        )
    });
    assert!(freeze(host, fixture.track, 512, 48_000));
    assert!(unsafe {
        crate::track_freeze_host::hirari_track_set_freeze_cache_path(
            host,
            fixture.track,
            path.as_ptr(),
            path.len(),
        )
    });
    assert_eq!(fixture.cache_path(), path.to_vec());
    assert!(!unsafe {
        crate::track_freeze_host::hirari_track_set_freeze_cache_path(host, fixture.track, path.as_ptr(), 0)
    });
    assert_eq!(fixture.cache_path(), path.to_vec());
}

#[test]
fn repeated_freezes_retire_down_to_the_current_render() {
    let fixture = TrackFreezeEngine::new();
    let host = fixture.host();
    for total in [512_u64, 1_024, 2_048] {
        assert!(freeze(host, fixture.track, total, 48_000));
        assert_eq!(fixture.total_samples(), total);
        assert_eq!(fixture.retained(), 1);
    }
    assert!(fixture.is_frozen());
}

#[test]
fn the_audio_block_copies_the_published_snapshot() {
    // The contract the realtime path depends on: a snapshot published off the
    // audio thread is what `Track::process` copies, bypassing the live
    // region/effect graph entirely.
    let fixture = TrackFreezeEngine::new();
    // A session holds the engine's tracks lock, and every freeze entry below
    // takes its own, so only the handles are carried out of this scope.
    let (frozen, runtime) = {
        let session = fixture.session();
        (session.frozen(), session.runtime())
    };
    let rendered = storage(2, 8);
    for index in 0..8_u32 {
        unsafe {
            *crate::audio_buffer_ops::hirari_audio_buffer_storage_write_pointer(rendered, 0)
                .add(index as usize) = index as f32 + 1.0;
            *crate::audio_buffer_ops::hirari_audio_buffer_storage_write_pointer(rendered, 1)
                .add(index as usize) = 100.0 + index as f32;
        }
    }
    assert!(unsafe {
        crate::track_frozen_store::hirari_track_frozen_store_publish(
            frozen,
            rendered,
            2,
            8,
            8,
            48_000,
            11,
            13,
            std::ptr::null(),
            0,
        )
    });
    assert!(fixture.is_frozen());

    let block = storage(2, 8);
    unsafe {
        crate::audio_buffer_ops::hirari_audio_buffer_storage_clear(block, 0, 8);
        crate::track_runtime::hirari_track_process_block(runtime, block, 8, 0, 1);
    }
    let read = |channel: u32, index: u32| -> f32 {
        unsafe {
            *crate::audio_buffer_ops::hirari_audio_buffer_storage_read_pointer(block, channel, 0)
                .add(index as usize)
        }
    };
    assert_eq!(read(0, 0), 1.0);
    assert_eq!(read(0, 7), 8.0);
    assert_eq!(read(1, 0), 100.0);
    assert_eq!(read(1, 7), 107.0);
    // Playback past the snapshot is silent rather than a wrap-around read.
    unsafe {
        crate::track_runtime::hirari_track_process_block(runtime, block, 8, 8_000, 1);
    }
    assert_eq!(read(0, 0), 0.0);
    assert_eq!(read(1, 7), 0.0);

    unsafe {
        crate::audio_buffer_ops::hirari_audio_buffer_storage_destroy(block);
        crate::track_frozen_store::hirari_track_frozen_store_clear(frozen);
        assert!(!fixture.is_frozen());
        assert_eq!(
            crate::track_frozen_store::hirari_track_frozen_store_retained_count(frozen),
            1
        );
        crate::track_frozen_store::hirari_track_frozen_store_retire(frozen);
    }
    assert_eq!(
        unsafe { crate::track_frozen_store::hirari_track_frozen_store_retained_count(frozen) },
        0
    );
}

#[test]
fn freeze_tail_parameter_controls_snapshot_length() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new_offline().unwrap();
    let track = core.add_midi_track();
    assert_ne!(track, 0);
    core.set_midi_note(track, 69, 100, 0, 44_100);
    let parent =
        std::env::temp_dir().join(format!("hirari-freeze-tail-{}", std::process::id()));
    std::fs::create_dir_all(&parent).unwrap();
    let project = parent.join("Session.hirari").to_string_lossy().into_owned();
    let engine = core.engine_opt().unwrap().get_core();
    let frozen_frames = |track: u32| {
        let session = crate::track_session::TrackSession::open(engine.host(), track).unwrap();
        unsafe {
            crate::track_frozen_store::hirari_track_frozen_store_total_samples(session.frozen())
        }
    };
    let freeze_and_poll = |tail_seconds: u64| {
        core.start_track_freeze(track, Some(project.clone()), tail_seconds, false)
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            if let Some(result) = core.poll_track_freeze() {
                result.unwrap();
                break;
            }
            assert!(std::time::Instant::now() < deadline, "freeze worker did not finish");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        frozen_frames(track)
    };

    // Zero tail: the snapshot ends exactly at the note/project end.
    assert_eq!(freeze_and_poll(0), 44_100);
    assert!(core.unfreeze_track(track));
    // A 3s tail extends the snapshot by exactly 3 seconds of frames.
    let rate = core.get_sample_rate() as u64;
    assert!(rate > 0);
    assert_eq!(freeze_and_poll(3), 44_100 + 3 * rate);
    assert!(core.unfreeze_track(track));
    std::fs::remove_dir_all(parent).unwrap();
}

#[test]
fn range_freeze_pads_silence_before_start_and_ends_at_end_plus_tail() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new_offline().unwrap();
    let track = core.add_midi_track();
    assert_ne!(track, 0);
    // The note covers [0, 44100): a full freeze would carry its audio
    // through the first half, so silence there proves the range gate.
    core.set_midi_note(track, 69, 100, 0, 44_100);
    let parent =
        std::env::temp_dir().join(format!("hirari-freeze-range-{}", std::process::id()));
    std::fs::create_dir_all(&parent).unwrap();
    let project = parent.join("Session.hirari").to_string_lossy().into_owned();
    let engine = core.engine_opt().unwrap().get_core();
    let snapshot_left = || {
        let session = crate::track_session::TrackSession::open(engine.host(), track).unwrap();
        unsafe {
            let store = session.frozen();
            let audio = crate::track_frozen_store::hirari_track_frozen_store_current(store);
            assert!(!audio.is_null());
            let frames =
                crate::track_frozen_store::hirari_track_frozen_store_total_samples(store)
                    as usize;
            let left =
                crate::audio_buffer_ops::hirari_audio_buffer_storage_read_pointer(audio, 0, 0);
            std::slice::from_raw_parts(left, frames).to_vec()
        }
    };
    let freeze_range_and_poll = |start: u64, end: u64, tail_seconds: u64| {
        core.start_track_freeze_range(
            track,
            Some(project.clone()),
            start,
            end,
            tail_seconds,
            false,
        )
        .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            if let Some(result) = core.poll_track_freeze() {
                result.unwrap();
                break;
            }
            assert!(std::time::Instant::now() < deadline, "freeze worker did not finish");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        snapshot_left()
    };

    // Empty/inverted ranges are refused before any worker is parked.
    assert!(core
        .start_track_freeze_range(track, Some(project.clone()), 44_100, 44_100, 0, false)
        .is_err());
    assert!(core
        .start_track_freeze_range(track, Some(project.clone()), 44_100, 1, 0, false)
        .is_err());
    assert_eq!(core.track_freeze_progress(), None);

    // Zero tail: snapshot length is exactly the range end; the first half
    // (inside the note, but before the range) is gated silence, the range
    // itself carries the note.
    let frozen = freeze_range_and_poll(22_050, 44_100, 0);
    assert_eq!(frozen.len(), 44_100);
    assert!(
        frozen[..22_050].iter().all(|sample| *sample == 0.0),
        "samples before the range start must be silent"
    );
    assert!(
        frozen[22_050..].iter().any(|sample| sample.abs() > 0.001),
        "the range must contain the note audio"
    );
    assert!(core.unfreeze_track(track));

    // A 1 s tail extends the padded snapshot past the range end only.
    let rate = core.get_sample_rate() as u64;
    assert!(rate > 0);
    let tailed = freeze_range_and_poll(22_050, 44_100, 1);
    assert_eq!(tailed.len() as u64, 44_100 + rate);
    assert!(tailed[..22_050].iter().all(|sample| *sample == 0.0));
    assert!(core.unfreeze_track(track));
    std::fs::remove_dir_all(parent).unwrap();
}

#[test]
fn wet_freeze_bakes_the_strip_and_playback_does_not_reapply_it() {
    // Freeze DRY is the historical pre-strip capture (live strip applies
    // on playback); freeze WET captures post-strip and playback skips
    // the strip. See `track_freeze_host` for the exact tap points.
    let fixture = TrackFreezeEngine::new();
    // Finalize applies the process-global VCA manager keyed by track id,
    // and earlier tests leave assignments behind for reused ids. Clear
    // it so the baked ratio below is exactly the strip's; the fixture
    // holds the engine guard, so no guarded test can interleave.
    crate::realtime_vca_manager::hirari_vca_clear();
    let source = fixture.artifact("wet-take");
    write_test_tone_wav(&source, 48_000, 4_800);
    assert!(fixture
        .engine()
        .add_region(fixture.track, source.to_str().unwrap(), 0.0));
    let (runtime, strip) = {
        let session = fixture.session();
        (
            crate::track_runtime::runtime(session.runtime()).unwrap(),
            session.strip(),
        )
    };
    let is_wet = || unsafe {
        crate::track_frozen_store::hirari_track_frozen_store_is_wet(fixture.frozen())
    };
    let snapshot_peak = |range: std::ops::Range<u32>| {
        range.fold(0.0f32, |peak, index| {
            peak.max(fixture.current_sample(0, index).abs())
                .max(fixture.current_sample(1, index).abs())
        })
    };
    let freeze_to_file = |name: &str, wet: bool| {
        let artifact = fixture.artifact(name);
        let path = artifact.to_string_lossy().into_owned();
        assert!(unsafe {
            crate::track_freeze_host::freeze_project_end_to_file(
                fixture.host(),
                fixture.track,
                48_000,
                0,
                &path,
                wet,
                None,
            )
        });
        artifact
    };

    // Dry baseline at unity: pre-strip capture, unmarked store, and an
    // artifact of exactly the writer's historical bytes.
    assert!(fixture.engine().set_track_volume(fixture.track, 1.0));
    unsafe { crate::channel_strip::hirari_channel_strip_reset(strip) };
    let dry_artifact = freeze_to_file("wet-dry", false);
    assert!(fixture.is_frozen());
    assert!(!is_wet(), "dry snapshot must not be marked wet");
    // The region end is measured at the engine rate (44.1 kHz here), so
    // the snapshot length is whatever the dry project-end freeze chose;
    // the wet freeze must choose exactly the same length.
    let total = fixture.total_samples();
    assert!(total > 384, "snapshot must cover the playback segment");
    let dry_peak = snapshot_peak(0..total as u32);
    assert!(dry_peak > 0.01, "dry capture must be audible (peak {dry_peak})");
    assert!(!crate::track_freeze_host::freeze_artifact_is_wet(
        dry_artifact.to_string_lossy().as_bytes()
    ));
    let dry_bytes = std::fs::read(&dry_artifact).unwrap();
    assert!(unsafe { crate::track_freeze_host::hirari_track_unfreeze(fixture.host(), fixture.track) });

    // Wet capture at fader 0.25: the strip (0.25 gain, constant-power
    // centre pan sqrt(2)/2 per channel, unity EQ) is baked in, so the
    // snapshot peak drops by exactly that factor versus the dry unity
    // capture. Length is unchanged; the artifact gains only the wet
    // marker chunk.
    assert!(fixture.engine().set_track_volume(fixture.track, 0.25));
    unsafe { crate::channel_strip::hirari_channel_strip_reset(strip) };
    let wet_artifact = freeze_to_file("wet-wet", true);
    assert!(fixture.is_frozen());
    assert!(is_wet(), "wet snapshot must be marked wet in the store");
    assert_eq!(fixture.total_samples(), total);
    let wet_peak = snapshot_peak(0..total as u32);
    let expected = dry_peak * 0.25 * std::f32::consts::SQRT_2 / 2.0;
    assert!(
        (wet_peak / expected - 1.0).abs() < 0.05,
        "wet peak {wet_peak} must be the dry peak with the 0.25 strip baked in (expected ~{expected})"
    );
    assert!(crate::track_freeze_host::freeze_artifact_is_wet(
        wet_artifact.to_string_lossy().as_bytes()
    ));
    let wet_bytes = std::fs::read(&wet_artifact).unwrap();
    assert_eq!(
        wet_bytes.len(),
        dry_bytes.len() + 10,
        "wet artifact is the dry artifact plus the 10-byte marker chunk"
    );

    // Playback with the fader restored to unity must NOT re-apply the
    // strip: the work buffer carries the baked snapshot segment exactly,
    // and the send taps carry the same baked segment (not stale audio,
    // not a re-stripped copy). A re-applied centre pan alone would scale
    // the segment peak by sqrt(2)/2.
    assert!(fixture.engine().set_track_volume(fixture.track, 1.0));
    unsafe { crate::channel_strip::hirari_channel_strip_reset(strip) };
    let segment_peak = snapshot_peak(256..384);
    let tap_peak = |tap: crate::track_runtime::Tap| {
        let left = unsafe { std::slice::from_raw_parts(tap.left, 128) };
        let right = unsafe { std::slice::from_raw_parts(tap.right, 128) };
        left.iter()
            .chain(right.iter())
            .fold(0.0_f32, |peak, sample| peak.max(sample.abs()))
    };
    runtime.stage(128, 120.0, true);
    let routed = [0.05; 128];
    assert!(runtime.add_input(routed.as_ptr(), routed.as_ptr(), 128));
    runtime.process_accumulated(128, 256, false);
    let work_peak = tap_peak(runtime.work(128).unwrap());
    assert!(
        (work_peak - segment_peak).abs() < 1e-6,
        "wet playback must replay the baked segment verbatim (work {work_peak} vs snapshot {segment_peak})"
    );
    assert!((tap_peak(runtime.send_post(128).unwrap()) - segment_peak).abs() < 1e-6);
    assert!((tap_peak(runtime.send_pre(128).unwrap()) - segment_peak).abs() < 1e-6);

    // The marker survives the disk round trip the project load uses:
    // restoring the wet artifact republishes it as wet with identical
    // audio.
    assert!(unsafe { crate::track_freeze_host::hirari_track_unfreeze(fixture.host(), fixture.track) });
    assert!(!is_wet());
    let wet_path = wet_artifact.to_string_lossy().into_owned();
    assert!(unsafe {
        crate::track_freeze_host::hirari_track_restore_freeze(
            fixture.host(),
            fixture.track,
            wet_path.as_ptr(),
            wet_path.len(),
            total,
            48_000,
        )
    });
    assert!(is_wet(), "restored wet artifact must republish as wet");
    assert_eq!(fixture.total_samples(), total);
    assert_eq!(snapshot_peak(0..total as u32), wet_peak);
}
