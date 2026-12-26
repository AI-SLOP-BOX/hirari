

#[test]
fn project_end_freeze_uses_the_larger_of_last_region_and_two_blocks() {
    let fixture = TrackFreezeEngine::new();
    // A freshly installed region table is empty, so the two-block round trip
    // decides the length.
    let mut project_end = u64::MAX;
    assert!(unsafe {
        crate::region_store::hirari_region_store_project_end(
            fixture.session().track(),
            &mut project_end,
        )
    });
    assert_eq!(project_end, 0);
    assert!(unsafe {
        crate::track_freeze_host::hirari_track_freeze_to_project_end(
            fixture.host(),
            fixture.track,
            44_100,
        )
    });
    assert_eq!(
        fixture.total_samples(),
        u64::from(fixture.block_size().max(1)) * 2
    );
    assert_eq!(fixture.sample_rate(), 44_100);

    // A region that reaches past the fallback wins, because freezing to project
    // end is meant to cover the whole take.
    let source = fixture.artifact("project-end");
    write_test_tone_wav(&source, 48_000, 4_800);
    assert!(fixture
        .engine()
        .add_region(fixture.track, source.to_str().unwrap(), 0.0));

    let mut region_end = 0_u64;
    assert!(unsafe {
        crate::region_store::hirari_region_store_project_end(
            fixture.session().track(),
            &mut region_end,
        )
    });
    assert!(region_end > u64::from(fixture.block_size()) * 2);
    assert!(unsafe {
        crate::track_freeze_host::hirari_track_unfreeze(fixture.host(), fixture.track)
    });
    assert!(unsafe {
        crate::track_freeze_host::hirari_track_freeze_to_project_end(
            fixture.host(),
            fixture.track,
            44_100,
        )
    });
    // A non-empty project also captures the processor tail beyond the last
    // region so releases are flushed into the frozen snapshot.
    assert_eq!(
        fixture.total_samples(),
        region_end + 44_100 * crate::track_freeze_host::FREEZE_TAIL_SECONDS
    );
}

#[test]
fn freezing_a_file_region_renders_its_audio_into_the_snapshot() {
    // The offline loop walks the track's real graph, so the published snapshot
    // carries the take rather than the silence an unprepared render would give.
    let fixture = TrackFreezeEngine::new();
    let source = fixture.artifact("take");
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
    let process_block = |export_pre_insert| {
        runtime.stage(128, 120.0, true);
        let routed = [0.05; 128];
        assert!(runtime.add_input(routed.as_ptr(), routed.as_ptr(), 128));
        runtime.process_accumulated(128, 256, export_pre_insert);
    };
    let pre_insert = || {
        let tap = runtime.pre_insert(128).unwrap();
        unsafe {
            (
                std::slice::from_raw_parts(tap.left, 128).to_vec(),
                std::slice::from_raw_parts(tap.right, 128).to_vec(),
            )
        }
    };
    assert!(fixture.engine().set_track_volume(fixture.track, 1.0));
    unsafe { crate::channel_strip::hirari_channel_strip_reset(strip) };
    process_block(false);
    let live_pre_insert = pre_insert();
    assert!(live_pre_insert.0.iter().any(|sample| sample.abs() > 0.1));

    assert!(fixture.engine().set_track_mute(fixture.track, true));
    assert!(freeze(fixture.host(), fixture.track, 4_800, 48_000));
    let peak = (0..4_800_u32).fold(0.0f32, |peak, index| {
        peak.max(fixture.current_sample(0, index).abs())
            .max(fixture.current_sample(1, index).abs())
    });
    assert!(peak > 0.01, "the freeze render must be audible (peak {peak})");
    assert!(fixture.engine().set_track_mute(fixture.track, false));
    assert!(fixture.is_frozen());

    // Replay the cached audio through the same mixer path used by the graph,
    // and change the strip without re-rendering the track.
    let tap_peak = |tap: crate::track_runtime::Tap| {
        let left = unsafe { std::slice::from_raw_parts(tap.left, 128) };
        left.iter().fold(0.0_f32, |peak, sample| peak.max(sample.abs()))
    };
    assert!(fixture.engine().set_track_volume(fixture.track, 1.0));
    unsafe { crate::channel_strip::hirari_channel_strip_reset(strip) };
    process_block(false);
    let unity = tap_peak(runtime.work(128).unwrap());
    assert!(unity > 0.01);
    assert!(tap_peak(runtime.send_pre(128).unwrap()) > 0.01);
    assert_eq!(tap_peak(runtime.pre_insert(128).unwrap()), 0.0);
    process_block(true);
    assert_eq!(pre_insert(), live_pre_insert);

    let gate = fixture.engine().get_core().handle(crate::engine_session::H_SIDECHAIN_ENGINE);
    runtime.set_sidechain_gate(gate);
    assert!(unsafe {
        crate::sidechain_manager::hirari_sidechain_engine_register_silent_link(
            gate, fixture.track + 1, 0, fixture.track, 128, 48_000, 1, 1.0, 0,
        )
    });
    process_block(false);
    assert_eq!(pre_insert(), live_pre_insert);

    assert!(fixture.engine().set_track_volume(fixture.track, 0.25));
    assert!(fixture.is_frozen());
    unsafe { crate::channel_strip::hirari_channel_strip_reset(strip) };
    process_block(false);
    assert!((tap_peak(runtime.work(128).unwrap()) - unity * 0.25).abs() < 1e-5);
    assert!((tap_peak(runtime.send_post(128).unwrap()) - unity * 0.25).abs() < 1e-5);
    assert!(tap_peak(runtime.send_pre(128).unwrap()) > 0.01);

    assert!(fixture.engine().set_track_pan(fixture.track, 1.0));
    assert!(fixture.engine().set_track_solo(fixture.track, true));
    assert!(fixture.is_frozen());
    unsafe { crate::channel_strip::hirari_channel_strip_reset(strip) };
    process_block(false);
    let work = runtime.work(128).unwrap();
    assert!(unsafe { std::slice::from_raw_parts(work.right, 128) }
        .iter()
        .any(|sample| sample.abs() > 0.01));
    assert!(tap_peak(work) < 1e-5);

    assert!(fixture.engine().set_track_mute(fixture.track, true));
    assert!(fixture.is_frozen());
    process_block(false);
    assert_eq!(tap_peak(runtime.work(128).unwrap()), 0.0);
    assert_eq!(tap_peak(runtime.send_pre(128).unwrap()), 0.0);
    assert_eq!(tap_peak(runtime.send_post(128).unwrap()), 0.0);
    assert_eq!(tap_peak(runtime.pre_insert(128).unwrap()), 0.0);

    assert!(fixture.engine().set_track_mute(fixture.track, false));
    assert!(fixture.engine().set_track_pan(fixture.track, 0.0));
    assert!(fixture.engine().set_automation_data(fixture.track, 0, vec![0.0, 0.0, 0.0]));
    assert!(fixture.is_frozen());
    process_block(false);
    assert!(tap_peak(runtime.send_pre(128).unwrap()) > 0.01);
    assert_eq!(tap_peak(runtime.send_post(128).unwrap()), 0.0);
}

#[test]
fn freezing_a_midi_instrument_renders_its_own_notes_and_release_tail() {
    use crate::midi_note_edit::{hirari_midi_snapshot_store_publish, ScheduledMidiNoteFfi};

    let mut fixture = TrackFreezeEngine::new();
    let other_track = fixture.engine().add_track(1);
    fixture.track = fixture.engine().add_track(1);
    let rate = fixture.engine().get_sample_rate() as u32;
    let start = u64::from(rate) / 2;
    let end = u64::from(rate);
    let notes = [
        ScheduledMidiNoteFfi {
            track_id: other_track,
            pitch: 54,
            velocity: 100,
            length_samples: end * 6,
            probability: 100,
            ..Default::default()
        },
        ScheduledMidiNoteFfi {
            track_id: fixture.track,
            pitch: 69,
            velocity: 110,
            start_sample: start,
            length_samples: end - start,
            probability: 100,
            ..Default::default()
        },
    ];
    let store = fixture.engine().get_core().midi_snapshot_store() as *mut _;
    assert!(unsafe { hirari_midi_snapshot_store_publish(store, notes.as_ptr(), notes.len()) });
    assert!(fixture.engine().freeze_track_to_project_end(fixture.track, rate));
    assert_eq!(fixture.total_samples(), end + u64::from(rate) * crate::track_freeze_host::FREEZE_TAIL_SECONDS);
    let peak = |range: std::ops::Range<u64>| {
        range.map(|i| fixture.current_sample(0, i as u32).abs()).fold(0.0_f32, f32::max)
    };
    assert_eq!(peak(0..start), 0.0);
    assert!(peak(start..end) > 0.01);
    assert!(peak(end..end + 1024) > 0.001);
    assert_eq!(peak(fixture.total_samples() - 512..fixture.total_samples()), 0.0);
}

/// Copies the gate tap the sandbox submit path reads for
/// `(destination, plugin 0)` — the exact signal a sidechain-driven insert
/// consumes during the freeze render.
fn staged_sidechain_tap(gate: *mut std::ffi::c_void, destination: u32) -> Vec<f32> {
    let mut left = vec![0.0f32; 1024];
    let mut right = vec![0.0f32; 1024];
    let mut metadata = [0u64; 6];
    let copied = unsafe {
        crate::sidechain_manager::hirari_sidechain_engine_copy_link(
            gate,
            destination,
            0,
            left.as_mut_ptr(),
            right.as_mut_ptr(),
            1024,
            metadata.as_mut_ptr(),
        )
    };
    assert_eq!(copied, 1024, "one published chunk per freeze block");
    left
}

#[test]
fn freezing_a_sidechain_fed_track_stages_source_taps_over_the_offline_window() {
    // The offline loop must publish each chunk's source tap before the
    // target processes it, in timeline order — never the stale tap the
    // last live block left behind. The gate is poisoned with a loud
    // constant first: any chunk that reads it instead of staging the
    // source fails the envelope assertions below.
    let mut fixture = TrackFreezeEngine::new();
    let source = fixture.engine().add_track(0);
    fixture.track = fixture.engine().add_track(0);
    let target = fixture.track;
    // The fixture engine's device rate is process state other tests may
    // have set; write and freeze at that rate so the pulse windows land
    // on the asserted chunk boundaries at any rate.
    let rate = fixture.engine().get_sample_rate() as u32;
    assert!(rate > 0);
    let pulses = fixture.artifact("sidechain-pulses");
    write_pulse_wav(
        &pulses,
        rate,
        8192,
        &[(2048, 4096, 0.9), (6144, 8192, 0.9)],
    );
    assert!(fixture.engine().add_region(source, pulses.to_str().unwrap(), 0.0));
    let program = fixture.artifact("sidechain-program");
    write_pulse_wav(&program, rate, 8192, &[(0, 8192, 0.5)]);
    assert!(fixture.engine().add_region(target, program.to_str().unwrap(), 0.0));
    assert!(fixture.engine().set_sidechain_link(source, target, 0, 1, true));
    assert!(fixture.engine().has_sidechain_link(source, target, 0));

    let gate = fixture.engine().get_core().handle(crate::engine_session::H_SIDECHAIN_ENGINE);
    let poison = vec![0.99f32; 128];
    assert!(unsafe {
        crate::sidechain_manager::hirari_sidechain_engine_register_link(
            gate, target, 0, source,
            poison.as_ptr(), poison.as_ptr(), 128, rate, 1, 1.0, 1,
        )
    });

    // Freeze once per chunk boundary and collect the tap published by the
    // final chunk: the stitched envelope is the detector signal the
    // target's chain saw, window by window, in timeline order.
    let mut envelope = Vec::with_capacity(8192);
    for end in (1024..=8192u64).step_by(1024) {
        if fixture.is_frozen() {
            assert!(unsafe {
                crate::track_freeze_host::hirari_track_unfreeze(fixture.host(), target)
            });
        }
        assert!(freeze(fixture.host(), target, end, rate), "freeze to {end}");
        envelope.extend(staged_sidechain_tap(gate, target));
    }
    assert_eq!(envelope.len(), 8192);
    let mean_abs = |window: &[f32]| {
        window.iter().map(|sample| sample.abs()).sum::<f32>() / window.len() as f32
    };
    for chunk in 0..8 {
        let window = &envelope[chunk * 1024..(chunk + 1) * 1024];
        if (2..4).contains(&chunk) || (6..8).contains(&chunk) {
            assert!(
                mean_abs(window) > 0.8,
                "pulse chunk {chunk} must stage the source signal, got {}",
                mean_abs(window)
            );
            assert!(
                window.iter().all(|sample| sample.abs() < 0.95),
                "pulse chunk {chunk} must not replay the poisoned stale tap"
            );
        } else {
            assert_eq!(
                mean_abs(window),
                0.0,
                "silent chunk {chunk} must stage silence, not a stale tap"
            );
        }
    }

    // Synthetic ducking consumer at the delivery seam: the staged
    // envelope drives the sidechain compressor kernel the sandbox
    // adapters feed. Pulse windows duck the constant program; a silent
    // control sidechain leaves it untouched.
    let rms = |window: &[f32]| {
        (window.iter().map(|sample| sample * sample).sum::<f32>() / window.len() as f32).sqrt()
    };
    let mut ducked = vec![0.5f32; 8192];
    let mut ducked_right = vec![0.5f32; 8192];
    let mut compressor =
        crate::sidechain_compressor::SidechainCompressorEngine::new(f64::from(rate));
    compressor.set_params(0.1, 10.0, 0.1, 20.0);
    compressor.process(&mut ducked, &mut ducked_right, Some((&envelope, &envelope)));
    assert!(compressor.current_gain < 1.0, "pulses must engage gain reduction");
    let silent_window = rms(&ducked[1024..2048]);
    let pulse_window = rms(&ducked[3072..4096]);
    assert!(
        pulse_window < silent_window * 0.6,
        "frozen detector must duck inside pulses: pulse {pulse_window} vs silent {silent_window}"
    );

    let silence = vec![0.0f32; 8192];
    let mut control = vec![0.5f32; 8192];
    let mut control_right = vec![0.5f32; 8192];
    let mut control_compressor =
        crate::sidechain_compressor::SidechainCompressorEngine::new(f64::from(rate));
    control_compressor.set_params(0.1, 10.0, 0.1, 20.0);
    control_compressor.process(&mut control, &mut control_right, Some((&silence, &silence)));
    assert!(
        (rms(&control[3072..4096]) - 0.5).abs() < 1e-4,
        "a silent sidechain control must not reduce the program"
    );
    assert!(
        pulse_window < rms(&control[3072..4096]) * 0.6,
        "ducking is measured against the silent control"
    );

    // The target capture itself is the dry chain output, unchanged by
    // staging: constant 0.5 program throughout.
    let peak = (0..8192_u32)
        .map(|i| fixture.current_sample(0, i).abs())
        .fold(0.0f32, f32::max);
    assert!((0.49..=0.51).contains(&peak), "target program peak {peak}");
}

#[test]
fn freezing_stages_midi_sidechain_sources() {
    use crate::midi_note_edit::{hirari_midi_snapshot_store_publish, ScheduledMidiNoteFfi};

    let mut fixture = TrackFreezeEngine::new();
    let source = fixture.engine().add_track(1);
    fixture.track = fixture.engine().add_track(0);
    let target = fixture.track;
    let rate = fixture.engine().get_sample_rate() as u32;
    assert!(rate > 0);
    let program = fixture.artifact("midi-sidechain-program");
    write_pulse_wav(&program, rate, 4096, &[(0, 4096, 0.5)]);
    assert!(fixture.engine().add_region(target, program.to_str().unwrap(), 0.0));
    let notes = [ScheduledMidiNoteFfi {
        track_id: source,
        pitch: 69,
        velocity: 110,
        start_sample: 2048,
        length_samples: 2048,
        probability: 100,
        ..Default::default()
    }];
    let store = fixture.engine().get_core().midi_snapshot_store() as *mut _;
    assert!(unsafe { hirari_midi_snapshot_store_publish(store, notes.as_ptr(), notes.len()) });
    // Pre-FX tap: the tap a link consumer reads before the source's inserts.
    assert!(fixture.engine().set_sidechain_link(source, target, 0, 0, true));

    let gate = fixture.engine().get_core().handle(crate::engine_session::H_SIDECHAIN_ENGINE);
    // A freeze ending before the note stages a silent detector chunk.
    assert!(freeze(fixture.host(), target, 2048, rate));
    let silent_tap = staged_sidechain_tap(gate, target);
    assert!(
        silent_tap.iter().all(|sample| *sample == 0.0),
        "pre-note chunks stage silence"
    );
    assert!(unsafe { crate::track_freeze_host::hirari_track_unfreeze(fixture.host(), target) });
    // A freeze covering the note stages the built-in instrument's audio.
    assert!(freeze(fixture.host(), target, 4096, rate));
    let tap = staged_sidechain_tap(gate, target);
    let peak = tap.iter().fold(0.0f32, |peak, sample| peak.max(sample.abs()));
    assert!(peak > 0.001, "the note window must stage instrument audio (peak {peak})");
}

#[test]
fn freezing_a_sidechain_source_fed_by_a_send_stages_the_routed_content() {
    // A -(pre-fader send)-> S(bus, silent own signal) -(detector)-> T.
    // The staged detector envelope for T must follow A's pulses even
    // though S itself contributes nothing: the send into S is
    // accumulated offline in the same chunk cadence. With the send
    // disabled the same source stages silence (unrouted unchanged).
    let mut fixture = TrackFreezeEngine::new();
    let feeder = fixture.engine().add_track(0);
    let source = fixture.engine().add_track(3);
    fixture.track = fixture.engine().add_track(0);
    let target = fixture.track;
    let rate = fixture.engine().get_sample_rate() as u32;
    assert!(rate > 0);
    let pulses = fixture.artifact("routed-sidechain-pulses");
    write_pulse_wav(
        &pulses,
        rate,
        8192,
        &[(2048, 4096, 0.9), (6144, 8192, 0.9)],
    );
    assert!(fixture.engine().add_region(feeder, pulses.to_str().unwrap(), 0.0));
    let program = fixture.artifact("routed-sidechain-program");
    write_pulse_wav(&program, rate, 8192, &[(0, 8192, 0.5)]);
    assert!(fixture.engine().add_region(target, program.to_str().unwrap(), 0.0));
    assert!(
        fixture.engine().set_send_route(feeder, source, 1.0, true, true),
        "pre-fader send into the bus source"
    );
    assert!(fixture.engine().set_sidechain_link(source, target, 0, 1, true));
    assert!(fixture.engine().has_sidechain_link(source, target, 0));

    let gate = fixture.engine().get_core().handle(crate::engine_session::H_SIDECHAIN_ENGINE);
    let mut envelope = Vec::with_capacity(8192);
    for end in (1024..=8192u64).step_by(1024) {
        if fixture.is_frozen() {
            assert!(unsafe {
                crate::track_freeze_host::hirari_track_unfreeze(fixture.host(), target)
            });
        }
        assert!(freeze(fixture.host(), target, end, rate), "freeze to {end}");
        envelope.extend(staged_sidechain_tap(gate, target));
    }
    assert_eq!(envelope.len(), 8192);
    let mean_abs = |window: &[f32]| {
        window.iter().map(|sample| sample.abs()).sum::<f32>() / window.len() as f32
    };
    for chunk in 0..8 {
        let window = &envelope[chunk * 1024..(chunk + 1) * 1024];
        if (2..4).contains(&chunk) || (6..8).contains(&chunk) {
            assert!(
                mean_abs(window) > 0.5,
                "routed pulse chunk {chunk} must stage the send into S, got {}",
                mean_abs(window)
            );
        } else {
            assert_eq!(
                mean_abs(window),
                0.0,
                "silent chunk {chunk} must stage silence (S has no own signal)"
            );
        }
    }

    // The routed envelope ducks a constant program at the delivery seam,
    // following the feeder's pulses window by window.
    let rms = |window: &[f32]| {
        (window.iter().map(|sample| sample * sample).sum::<f32>() / window.len() as f32).sqrt()
    };
    let mut ducked = vec![0.5f32; 8192];
    let mut ducked_right = vec![0.5f32; 8192];
    let mut compressor =
        crate::sidechain_compressor::SidechainCompressorEngine::new(f64::from(rate));
    compressor.set_params(0.1, 10.0, 0.1, 20.0);
    compressor.process(&mut ducked, &mut ducked_right, Some((&envelope, &envelope)));
    assert!(
        rms(&ducked[3072..4096]) < rms(&ducked[1024..2048]) * 0.6,
        "routed pulses must duck inside their windows: pulse {} vs silent {}",
        rms(&ducked[3072..4096]),
        rms(&ducked[1024..2048])
    );

    // Unrouted source unchanged: disabling the send leaves S silent, so
    // the staged tap is silence even where A pulses.
    assert!(unsafe {
        crate::track_freeze_host::hirari_track_unfreeze(fixture.host(), target)
    });
    assert!(fixture.engine().set_send_route(feeder, source, 0.0, true, false));
    assert!(freeze(fixture.host(), target, 4096, rate));
    let unrouted = staged_sidechain_tap(gate, target);
    assert!(
        unrouted.iter().all(|sample| *sample == 0.0),
        "without the send the source stages its own silence"
    );
}

#[test]
fn freezing_a_send_fed_sidechain_source_applies_the_live_send_pdc_delay() {
    // Feeder -(pre-fader send, live PDC delay D)-> S(bus, silent own signal)
    // -(detector)-> T. Live, the send tap reaches S delayed by D, so the
    // staged detector envelope must lag the feeder's pulses by exactly D.
    // The freeze-local kernel seeded from the live link reproduces that
    // shift against a zero-delay control freeze, and the live kernel state
    // stays byte-identical across both freezes (freeze never advances it).
    let mut fixture = TrackFreezeEngine::new();
    let feeder = fixture.engine().add_track(0);
    let source = fixture.engine().add_track(3);
    fixture.track = fixture.engine().add_track(0);
    let target = fixture.track;
    let rate = fixture.engine().get_sample_rate() as u32;
    assert!(rate > 0);
    let pulses = fixture.artifact("pdc-send-pulses");
    write_pulse_wav(&pulses, rate, 8192, &[(2048, 4096, 0.9)]);
    assert!(fixture.engine().add_region(feeder, pulses.to_str().unwrap(), 0.0));
    let program = fixture.artifact("pdc-send-program");
    write_pulse_wav(&program, rate, 8192, &[(0, 8192, 0.5)]);
    assert!(fixture.engine().add_region(target, program.to_str().unwrap(), 0.0));
    assert!(
        fixture.engine().set_send_route(feeder, source, 1.0, true, true),
        "pre-fader send into the bus source"
    );
    assert!(fixture.engine().set_sidechain_link(source, target, 0, 1, true));
    assert!(fixture.engine().has_sidechain_link(source, target, 0));

    let gate = fixture.engine().get_core().handle(crate::engine_session::H_SIDECHAIN_ENGINE);
    let routing = fixture.engine().get_core().handle(crate::engine_session::H_ROUTING);
    const DELAY: usize = 300;
    assert!(unsafe {
        crate::routing_engine_core::hirari_routing_engine_set_send_pdc(
            routing,
            feeder,
            source,
            DELAY as u32,
        )
    });
    let live_before = unsafe {
        crate::routing_engine_core::hirari_routing_engine_send_pdc_snapshot(
            routing, feeder, source,
        )
    }
    .expect("live send kernel slot");
    assert_eq!(live_before.requested, DELAY as u32);

    let collect_envelope = |fixture: &TrackFreezeEngine| -> Vec<f32> {
        let mut envelope = Vec::with_capacity(8192);
        for end in (1024..=8192u64).step_by(1024) {
            if fixture.is_frozen() {
                assert!(unsafe {
                    crate::track_freeze_host::hirari_track_unfreeze(fixture.host(), target)
                });
            }
            assert!(freeze(fixture.host(), target, end, rate), "freeze to {end}");
            envelope.extend(staged_sidechain_tap(gate, target));
        }
        assert_eq!(envelope.len(), 8192);
        envelope
    };

    let delayed = collect_envelope(&fixture);
    let live_after = unsafe {
        crate::routing_engine_core::hirari_routing_engine_send_pdc_snapshot(
            routing, feeder, source,
        )
    }
    .expect("live send kernel slot");
    assert_eq!(
        live_before, live_after,
        "freeze must not advance or mutate the live send-PDC history"
    );

    // Zero-delay control: same graph, PDC request zeroed (slot retained).
    assert!(unsafe {
        crate::routing_engine_core::hirari_routing_engine_set_send_pdc(
            routing, feeder, source, 0,
        )
    });
    let control = collect_envelope(&fixture);

    // The delayed envelope is the control envelope shifted by exactly D:
    // silence through the pulse start plus D, then sample-equal content.
    assert!(
        delayed[..2048 + DELAY].iter().all(|sample| *sample == 0.0),
        "no staged signal may arrive before the compensated delay"
    );
    assert!(
        control[..2048].iter().all(|sample| *sample == 0.0),
        "control stages the pulse at its undelayed position"
    );
    for t in DELAY..8192 {
        assert!(
            (delayed[t] - control[t - DELAY]).abs() <= 1.0e-6,
            "envelope at {t} must equal the control shifted by {DELAY}: {} vs {}",
            delayed[t],
            control[t - DELAY]
        );
    }
    let mean_abs = |window: &[f32]| {
        window.iter().map(|sample| sample.abs()).sum::<f32>() / window.len() as f32
    };
    assert!(
        mean_abs(&delayed[2048 + DELAY..4096 + DELAY]) > 0.5,
        "the compensated pulse must stage inside its shifted window"
    );
}

#[test]
fn freezing_a_sidechain_source_fed_by_a_route_stages_the_routed_content() {
    // A -(normal route)-> S(silent own signal) -(detector)-> T: the route
    // contribution (A's post-fader work at the route gain) is accumulated
    // into S's work buffer before S processes, so S's published tap
    // carries A's constant pulse.
    let mut fixture = TrackFreezeEngine::new();
    let feeder = fixture.engine().add_track(0);
    let source = fixture.engine().add_track(0);
    fixture.track = fixture.engine().add_track(0);
    let target = fixture.track;
    let rate = fixture.engine().get_sample_rate() as u32;
    assert!(rate > 0);
    let pulses = fixture.artifact("route-fed-pulses");
    write_pulse_wav(&pulses, rate, 4096, &[(0, 4096, 0.9)]);
    assert!(fixture.engine().add_region(feeder, pulses.to_str().unwrap(), 0.0));
    let program = fixture.artifact("route-fed-program");
    write_pulse_wav(&program, rate, 4096, &[(0, 4096, 0.5)]);
    assert!(fixture.engine().add_region(target, program.to_str().unwrap(), 0.0));
    assert!(
        fixture.engine().set_route_gain(feeder, source, 1.0, true),
        "normal route into the source"
    );
    assert!(fixture.engine().set_sidechain_link(source, target, 0, 2, true));

    let gate = fixture.engine().get_core().handle(crate::engine_session::H_SIDECHAIN_ENGINE);
    assert!(freeze(fixture.host(), target, 4096, rate));
    let tap = staged_sidechain_tap(gate, target);
    let mean_abs = tap.iter().map(|sample| sample.abs()).sum::<f32>() / tap.len() as f32;
    // Post-fader work tap: the feeder's strip shapes the 0.9 pulse, so
    // assert a clearly staged signal (silence would be exactly 0).
    assert!(
        mean_abs > 0.35,
        "the routed source tap must carry the feeder pulse, got {mean_abs}"
    );
}

#[test]
fn freezing_a_sidechain_source_fed_through_a_contributor_stages_both_levels() {
    // A -(pre-fader send)-> M(bus, silent) -(normal route)-> S(bus, silent)
    // -(detector)-> T. The routed closure is transitive: M is a routed
    // contributor of the detector source S, and A is a routed contributor
    // of M, so the staged walk must render A, then M, then S in one
    // sub-chunk cadence and S's published tap must carry A's pulse even
    // though neither M nor S contributes any signal of its own. This also
    // exercises the route-into-bus fanout (M's post-fader work summed at
    // the route gain into S's pre-FX stage, read over S's work buffer at
    // its step) on top of the send-into-bus accumulation at M.
    let mut fixture = TrackFreezeEngine::new();
    let feeder = fixture.engine().add_track(0);
    let middle = fixture.engine().add_track(3);
    let source = fixture.engine().add_track(3);
    fixture.track = fixture.engine().add_track(0);
    let target = fixture.track;
    let rate = fixture.engine().get_sample_rate() as u32;
    assert!(rate > 0);
    let pulses = fixture.artifact("two-level-fed-pulses");
    write_pulse_wav(&pulses, rate, 4096, &[(0, 4096, 0.9)]);
    assert!(fixture.engine().add_region(feeder, pulses.to_str().unwrap(), 0.0));
    let program = fixture.artifact("two-level-fed-program");
    write_pulse_wav(&program, rate, 4096, &[(0, 4096, 0.5)]);
    assert!(fixture.engine().add_region(target, program.to_str().unwrap(), 0.0));
    assert!(
        fixture.engine().set_send_route(feeder, middle, 1.0, true, true),
        "pre-fader send into the middle bus"
    );
    assert!(
        fixture.engine().set_route_gain(middle, source, 1.0, true),
        "normal route from the middle bus into the source bus"
    );
    assert!(fixture.engine().set_sidechain_link(source, target, 0, 2, true));

    let gate = fixture.engine().get_core().handle(crate::engine_session::H_SIDECHAIN_ENGINE);
    assert!(freeze(fixture.host(), target, 4096, rate));
    let tap = staged_sidechain_tap(gate, target);
    let mean_abs = tap.iter().map(|sample| sample.abs()).sum::<f32>() / tap.len() as f32;
    // Both bus stages pass the pulse through their (unity, no-insert)
    // chains, so assert a clearly staged signal at the second level:
    // breaking either accumulation level stages silence instead.
    assert!(
        mean_abs > 0.35,
        "the two-level routed source tap must carry the feeder pulse, got {mean_abs}"
    );
}

#[test]
fn freezing_with_a_routed_cycle_in_the_sidechain_closure_still_completes() {
    // bus_a -> bus_b (send) plus gate-only detector links both ways form
    // a cycle in the combined closure of the detector source bus_b. The
    // staged walk is bounded by its visited set: the freeze must complete
    // (back-edge contributions contribute nothing) rather than hang or
    // drop the target capture.
    let mut fixture = TrackFreezeEngine::new();
    let bus_a = fixture.engine().add_track(3);
    let bus_b = fixture.engine().add_track(3);
    fixture.track = fixture.engine().add_track(0);
    let target = fixture.track;
    let rate = fixture.engine().get_sample_rate() as u32;
    assert!(rate > 0);
    let program = fixture.artifact("cycle-program");
    write_pulse_wav(&program, rate, 4096, &[(0, 4096, 0.5)]);
    assert!(fixture.engine().add_region(target, program.to_str().unwrap(), 0.0));
    assert!(fixture.engine().set_send_route(bus_a, bus_b, 1.0, true, true));
    assert!(fixture.engine().set_sidechain_link(bus_b, target, 0, 2, true));

    let gate = fixture.engine().get_core().handle(crate::engine_session::H_SIDECHAIN_ENGINE);
    // The edit host refuses a second send closing the cycle, so register
    // the back detector links directly in the gate (the stale-tap cycle
    // the 343 staging already had to survive): bus_b reads bus_a and
    // bus_a reads bus_b. The closure BFS is visited-bounded regardless.
    let silent = vec![0.0f32; 128];
    assert!(unsafe {
        crate::sidechain_manager::hirari_sidechain_engine_register_link(
            gate, bus_b, 0, bus_a,
            silent.as_ptr(), silent.as_ptr(), 128, rate, 1, 1.0, 2,
        )
    });
    assert!(unsafe {
        crate::sidechain_manager::hirari_sidechain_engine_register_link(
            gate, bus_a, 0, bus_b,
            silent.as_ptr(), silent.as_ptr(), 128, rate, 1, 1.0, 2,
        )
    });
    assert!(
        freeze(fixture.host(), target, 4096, rate),
        "a routed cycle must not hang the freeze"
    );
    // The target capture is its own program, unaffected by the cycle.
    let peak = (0..4096_u32)
        .map(|i| fixture.current_sample(0, i).abs())
        .fold(0.0f32, f32::max);
    assert!((0.49..=0.51).contains(&peak), "target program peak {peak}");
    // The detector tap was still published for the final chunk.
    let tap = staged_sidechain_tap(gate, target);
    assert_eq!(tap.len(), 1024);
}
