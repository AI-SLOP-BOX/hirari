use super::*;
use std::ffi::c_void;

fn message_events(messages: &[&[u8]]) -> Vec<[u8; 3]> {
    messages
        .iter()
        .map(|message| {
            let mut padded = [0u8; 3];
            padded[..message.len()].copy_from_slice(message);
            padded
        })
        .collect()
}

fn send(manager: *mut c_void, messages: &[&[u8]]) -> usize {
    let mut routed = 0;
    for message in messages {
        let data = message_events(&[message]);
        if unsafe { hirari_mpe_manager_process_message(manager, data[0].as_ptr(), message.len()) } {
            routed += 1;
        }
    }
    routed
}

fn snapshot(manager: *mut c_void, channel: u32) -> Option<MpeVoiceSnapshot> {
    let mut voices = [MpeVoiceSnapshot::default(); MPE_MEMBER_VOICES];
    let count =
        unsafe { hirari_mpe_manager_copy_voices(manager, voices.as_mut_ptr(), voices.len()) };
    voices[..count]
        .iter()
        .copied()
        .find(|voice| voice.channel == channel)
}

#[test]
fn member_channel_messages_route_one_voice_with_its_expression() {
    let manager = hirari_mpe_manager_create();
    assert!(unsafe { hirari_mpe_manager_set_enabled(manager, true) });
    assert!(unsafe { hirari_mpe_manager_enabled(manager) });
    assert!(unsafe { hirari_mpe_manager_audit(manager) });

    // Master-channel notes and non-member notes are not MPE member voices.
    assert_eq!(send(manager, &[&[0x90, 60, 100], &[0x8f, 60, 0]]), 0);
    assert_eq!(send(manager, &[&[0x91, 60, 100]]), 1);
    assert_eq!(unsafe { hirari_mpe_manager_voice_count(manager) }, 1);
    assert_eq!(
        unsafe { hirari_mpe_manager_note_for_channel(manager, 2) },
        60
    );
    assert_eq!(
        unsafe { hirari_mpe_manager_note_for_channel(manager, 3) },
        -1
    );
    assert_eq!(
        unsafe { hirari_mpe_manager_note_for_channel(manager, 1) },
        -1
    );

    // Pressure, poly pressure, timbre (CC 74) and per-note bend land on the
    // one voice that owns channel 2; the master channel does not touch it.
    assert_eq!(
        send(
            manager,
            &[
                &[0xa1, 60, 64],
                &[0xd1, 127],
                &[0xb1, 74, 127],
                &[0xe1, 0x00, 0x60],
            ]
        ),
        4
    );
    let voice = snapshot(manager, 2).expect("channel 2 voice must be sounding");
    assert_eq!(voice.note, 60);
    assert_eq!(voice.active, 1);
    assert_eq!(voice.pressure, 1.0);
    assert_eq!(voice.timbre, 1.0);
    // Bend 0x3000 (MSB 0x60) = 12288 -> (12288 - 8192) / 8192 = 0.5 exactly.
    assert_eq!(voice.pitch_bend, 0.5);
    assert_eq!(voice.pitch_bend_range_semitones, 48.0);
    // 0.5 * 48 = 24 semitones: two octaves up.
    let multiplier = unsafe { hirari_mpe_manager_frequency_multiplier(manager, 2) };
    assert!(
        (multiplier - 4.0).abs() < 1.0e-12,
        "multiplier {multiplier}"
    );
    assert_eq!(
        unsafe { hirari_mpe_manager_frequency_multiplier(manager, 3) },
        1.0
    );
    assert!(unsafe { hirari_mpe_manager_audit(manager) });

    // A stale note-off for another pitch leaves the voice sounding; the
    // matching note-off releases it and clears its expression.
    assert_eq!(send(manager, &[&[0x81, 61, 0]]), 0);
    assert_eq!(unsafe { hirari_mpe_manager_voice_count(manager) }, 1);
    assert_eq!(send(manager, &[&[0x81, 60, 0]]), 1);
    assert_eq!(unsafe { hirari_mpe_manager_voice_count(manager) }, 0);
    assert_eq!(
        unsafe { hirari_mpe_manager_note_for_channel(manager, 2) },
        -1
    );
    assert_eq!(
        unsafe { hirari_mpe_manager_frequency_multiplier(manager, 2) },
        1.0
    );
    assert!(unsafe { hirari_mpe_manager_audit(manager) });
    unsafe { hirari_mpe_manager_destroy(manager) };
}

#[test]
fn master_channel_bend_moves_every_member_voice() {
    let manager = hirari_mpe_manager_create();
    assert!(unsafe { hirari_mpe_manager_set_enabled(manager, true) });
    assert_eq!(send(manager, &[&[0x91, 60, 100], &[0x94, 67, 100]]), 2);
    // Master bend 0x3000 (MSB 0x60) -> +0.5; +1 semitone at the master's
    // default 2-semitone range reaches both voices.
    assert_eq!(send(manager, &[&[0xe0, 0x00, 0x60]]), 1);
    let expected = 2.0f64.powf(1.0 / 12.0);
    for channel in [2u32, 5] {
        let multiplier = unsafe { hirari_mpe_manager_frequency_multiplier(manager, channel) };
        assert!(
            (multiplier - expected).abs() < 1.0e-9,
            "{channel}: {multiplier}"
        );
    }
    // Centre bend restores both voices.
    assert_eq!(send(manager, &[&[0xe0, 0x00, 0x40]]), 1);
    for channel in [2u32, 5] {
        assert_eq!(
            unsafe { hirari_mpe_manager_frequency_multiplier(manager, channel) },
            1.0
        );
    }
    assert!(unsafe { hirari_mpe_manager_audit(manager) });
    unsafe { hirari_mpe_manager_destroy(manager) };
}

#[test]
fn rpn_zero_sets_per_note_and_master_sensitivities() {
    let manager = hirari_mpe_manager_create();
    assert!(unsafe { hirari_mpe_manager_set_enabled(manager, true) });
    assert_eq!(send(manager, &[&[0x91, 60, 100]]), 1);
    // RPN 0 on channel 2: two semitones per note.
    assert_eq!(
        send(manager, &[&[0xb1, 101, 0], &[0xb1, 100, 0], &[0xb1, 6, 2]]),
        3
    );
    let voice = snapshot(manager, 2).expect("voice must still sound");
    assert_eq!(voice.pitch_bend_range_semitones, 2.0);
    // Bend 0x1000 (MSB 0x20) = 4096 -> -0.5 -> -1 semitone.
    assert_eq!(send(manager, &[&[0xe1, 0x00, 0x20]]), 1);
    let multiplier = unsafe { hirari_mpe_manager_frequency_multiplier(manager, 2) };
    assert!(
        (multiplier - 2.0f64.powf(-1.0 / 12.0)).abs() < 1.0e-12,
        "multiplier {multiplier}"
    );
    // The range is a channel setting: the next note on channel 2 keeps it.
    assert_eq!(send(manager, &[&[0x81, 60, 0], &[0x91, 62, 100]]), 2);
    let voice = snapshot(manager, 2).expect("retriggered voice must sound");
    assert_eq!(voice.note, 62);
    assert_eq!(voice.pitch_bend_range_semitones, 2.0);
    assert_eq!(voice.pitch_bend, 0.0);

    // A different RPN addressed does not change the sensitivity.
    assert_eq!(
        send(manager, &[&[0xb1, 101, 1], &[0xb1, 100, 0], &[0xb1, 6, 24]]),
        2
    );
    let voice = snapshot(manager, 2).expect("voice must still sound");
    assert_eq!(voice.pitch_bend_range_semitones, 2.0);

    // Master RPN 0: twelve semitones for the zone-wide bend.
    assert_eq!(
        send(manager, &[&[0xb0, 101, 0], &[0xb0, 100, 0], &[0xb0, 6, 12]]),
        3
    );
    assert_eq!(
        send(manager, &[&[0xe1, 0x00, 0x20], &[0xe0, 0x00, 0x20]]),
        2
    );
    // Per-note -1 semitone plus master -6 semitones: -7 semitones.
    let multiplier = unsafe { hirari_mpe_manager_frequency_multiplier(manager, 2) };
    assert!(
        (multiplier - 2.0f64.powf(-7.0 / 12.0)).abs() < 1.0e-12,
        "multiplier {multiplier}"
    );
    // RPN 0 fine sensitivity (CC 38, tenths of a semitone): the member
    // channel keeps its bend (-0.5) on a 2.50 semitone range (-1.25), while
    // the master bend (-0.5) reaches 6.25 semitones on a 12.50 range.
    assert_eq!(
        send(
            manager,
            &[
                &[0xb1, 101, 0],
                &[0xb1, 100, 0],
                &[0xb1, 6, 2],
                &[0xb1, 38, 50],
                &[0xb0, 38, 50],
            ]
        ),
        5
    );
    let voice = snapshot(manager, 2).expect("voice must still sound");
    assert_eq!(voice.pitch_bend_range_semitones, 2.5);
    let multiplier = unsafe { hirari_mpe_manager_frequency_multiplier(manager, 2) };
    assert!(
        (multiplier - 2.0f64.powf(-7.5 / 12.0)).abs() < 1.0e-12,
        "multiplier {multiplier}"
    );
    // Data entry MSB clears the fine part: 96 semitones is the ceiling, and
    // cents above it stay capped at 96.
    assert_eq!(
        send(
            manager,
            &[&[0xb1, 6, 127], &[0xb1, 38, 99], &[0xb1, 38, 127],]
        ),
        3
    );
    let voice = snapshot(manager, 2).expect("voice must still sound");
    assert_eq!(voice.pitch_bend_range_semitones, 96.0);

    // The sensitivity saturates at the MPE ceiling of 96 semitones.
    assert_eq!(
        send(
            manager,
            &[&[0xb0, 101, 0], &[0xb0, 100, 0], &[0xb0, 6, 127]]
        ),
        3
    );
    assert_eq!(
        unsafe { hirari_mpe_manager_copy_voices(manager, std::ptr::null_mut(), 0) },
        0
    );
    assert!(unsafe { hirari_mpe_manager_audit(manager) });
    unsafe { hirari_mpe_manager_destroy(manager) };
}

#[test]
fn note_pitch_bend_range_setter_gates_the_member_channel() {
    let manager = hirari_mpe_manager_create();
    assert!(unsafe { hirari_mpe_manager_set_enabled(manager, true) });
    assert_eq!(send(manager, &[&[0x91, 60, 100]]), 1);
    assert_eq!(
        unsafe { hirari_mpe_manager_pitch_bend_range(manager, 2) },
        48.0
    );
    assert_eq!(
        unsafe { hirari_mpe_manager_pitch_bend_range(manager, 3) },
        48.0
    );
    for rejected in [f32::NAN, -1.0, 96.5] {
        assert!(!unsafe { hirari_mpe_manager_set_note_pitch_bend_range(manager, 2, rejected) });
        assert_eq!(
            unsafe { hirari_mpe_manager_pitch_bend_range(manager, 2) },
            48.0
        );
    }
    assert!(!unsafe { hirari_mpe_manager_set_note_pitch_bend_range(manager, 1, 12.0) });
    assert!(!unsafe { hirari_mpe_manager_set_note_pitch_bend_range(manager, 17, 12.0) });
    assert!(unsafe { hirari_mpe_manager_set_note_pitch_bend_range(manager, 2, 12.0) });
    assert_eq!(
        unsafe { hirari_mpe_manager_pitch_bend_range(manager, 2) },
        12.0
    );
    assert_eq!(
        unsafe { hirari_mpe_manager_pitch_bend_range(manager, 3) },
        48.0
    );
    // The shorter range changes the note bend multiplier: -0.5 * 12 = -6.
    assert_eq!(send(manager, &[&[0xe1, 0x00, 0x20]]), 1);
    let multiplier = unsafe { hirari_mpe_manager_frequency_multiplier(manager, 2) };
    assert!((multiplier - 2.0f64.powf(-6.0 / 12.0)).abs() < 1.0e-12);
    assert!(unsafe { hirari_mpe_manager_audit(manager) });
    unsafe { hirari_mpe_manager_destroy(manager) };
}

#[test]
fn master_channel_timbre_adds_to_the_member_timbre() {
    let manager = hirari_mpe_manager_create();
    assert!(unsafe { hirari_mpe_manager_set_enabled(manager, true) });
    assert_eq!(send(manager, &[&[0x91, 60, 100], &[0xb1, 74, 32]]), 2);
    let voice = snapshot(manager, 2).expect("voice must sound");
    assert!((voice.timbre - 32.0 / 127.0).abs() < 1.0e-6);
    // CC 74 on the master sets the zone-wide timbre added to every
    // member note's own timbre.
    assert_eq!(send(manager, &[&[0xb0, 74, 64]]), 1);
    let voice = snapshot(manager, 2).expect("voice must sound");
    assert!(
        (voice.timbre - (32.0 + 64.0) / 127.0).abs() < 1.0e-6,
        "timbre {}",
        voice.timbre
    );
    assert!(unsafe { hirari_mpe_manager_audit(manager) });
    // Reset all controllers on the master clears both timbres and restores
    // the default ranges.
    assert_eq!(send(manager, &[&[0xb0, 121, 0]]), 1);
    let voice = snapshot(manager, 2).expect("voice must sound");
    assert_eq!(voice.timbre, 0.0);
    assert_eq!(voice.pitch_bend_range_semitones, 48.0);
    assert!(unsafe { hirari_mpe_manager_audit(manager) });
    // The summed timbre saturates at 1.0.
    assert_eq!(send(manager, &[&[0xb0, 74, 127], &[0xb1, 74, 64]]), 2);
    let voice = snapshot(manager, 2).expect("voice must sound");
    assert_eq!(voice.timbre, 1.0);
    // Disabling clears the zone timbre with the voices.
    assert!(unsafe { hirari_mpe_manager_set_enabled(manager, false) });
    assert!(unsafe { hirari_mpe_manager_set_enabled(manager, true) });
    assert_eq!(send(manager, &[&[0x91, 60, 100]]), 1);
    let voice = snapshot(manager, 2).expect("voice must sound");
    assert_eq!(voice.timbre, 0.0);
    assert!(unsafe { hirari_mpe_manager_audit(manager) });
    unsafe { hirari_mpe_manager_destroy(manager) };
}

#[test]
fn master_timbre_setter_gates_the_zone_offset() {
    let manager = hirari_mpe_manager_create();
    assert!(unsafe { hirari_mpe_manager_set_enabled(manager, true) });
    assert_eq!(unsafe { hirari_mpe_manager_master_timbre(manager) }, 0.0);
    assert_eq!(send(manager, &[&[0x91, 60, 100], &[0xb1, 74, 64]]), 2);
    for rejected in [f32::NAN, -0.1, 1.1] {
        assert!(!unsafe { hirari_mpe_manager_set_master_timbre(manager, rejected) });
        assert_eq!(unsafe { hirari_mpe_manager_master_timbre(manager) }, 0.0);
        let voice = snapshot(manager, 2).expect("voice must sound");
        assert!((voice.timbre - 64.0 / 127.0).abs() < 1.0e-6);
    }
    assert!(unsafe { hirari_mpe_manager_set_master_timbre(manager, 0.25) });
    assert_eq!(unsafe { hirari_mpe_manager_master_timbre(manager) }, 0.25);
    let voice = snapshot(manager, 2).expect("voice must sound");
    assert!(
        (voice.timbre - f32::min(0.25 + 64.0 / 127.0, 1.0)).abs() < 1.0e-6,
        "timbre {}",
        voice.timbre
    );
    // The zone offset saturates the sounding voice's timbre at 1.0; a
    // master CC 74 message replaces the offset with its own value.
    assert!(unsafe { hirari_mpe_manager_set_master_timbre(manager, 0.75) });
    assert_eq!(send(manager, &[&[0xb1, 74, 127]]), 1);
    let voice = snapshot(manager, 2).expect("voice must sound");
    assert_eq!(voice.timbre, 1.0);
    assert_eq!(send(manager, &[&[0xb0, 74, 64]]), 1);
    assert_eq!(
        unsafe { hirari_mpe_manager_master_timbre(manager) },
        64.0 / 127.0
    );
    assert!(unsafe { hirari_mpe_manager_audit(manager) });
    // Disabling clears the offset with the voices, and reset clears a
    // freshly set offset in place.
    assert!(unsafe { hirari_mpe_manager_set_enabled(manager, false) });
    assert_eq!(unsafe { hirari_mpe_manager_master_timbre(manager) }, 0.0);
    assert!(unsafe { hirari_mpe_manager_set_enabled(manager, true) });
    assert!(unsafe { hirari_mpe_manager_set_master_timbre(manager, 0.5) });
    assert_eq!(unsafe { hirari_mpe_manager_master_timbre(manager) }, 0.5);
    unsafe { hirari_mpe_manager_reset(manager) };
    assert_eq!(unsafe { hirari_mpe_manager_master_timbre(manager) }, 0.0);
    unsafe { hirari_mpe_manager_destroy(manager) };
}

#[test]
fn master_range_setter_and_readouts_feed_the_voice_bend() {
    let manager = hirari_mpe_manager_create();
    assert!(unsafe { hirari_mpe_manager_set_enabled(manager, true) });
    assert_eq!(
        unsafe { hirari_mpe_manager_master_pitch_bend_range(manager) },
        2.0
    );
    assert_eq!(
        unsafe { hirari_mpe_manager_pitch_bend_range(manager, 2) },
        48.0
    );
    assert_eq!(
        unsafe { hirari_mpe_manager_pitch_bend_range(manager, 1) },
        0.0
    );
    assert_eq!(
        unsafe { hirari_mpe_manager_pitch_bend_range(manager, 17) },
        0.0
    );
    for rejected in [f32::NAN, -1.0, 96.5] {
        assert!(!unsafe { hirari_mpe_manager_set_master_pitch_bend_range(manager, rejected) });
        assert_eq!(
            unsafe { hirari_mpe_manager_master_pitch_bend_range(manager) },
            2.0
        );
    }
    assert!(unsafe { hirari_mpe_manager_set_master_pitch_bend_range(manager, 6.0) });
    assert_eq!(
        unsafe { hirari_mpe_manager_master_pitch_bend_range(manager) },
        6.0
    );
    // Member bend -0.5 (-24 semitones) plus master +0.5 * 6 (+3 semitones).
    assert_eq!(
        send(
            manager,
            &[&[0x91, 60, 100], &[0xe1, 0x00, 0x20], &[0xe0, 0x00, 0x60],]
        ),
        3
    );
    let multiplier = unsafe { hirari_mpe_manager_frequency_multiplier(manager, 2) };
    assert!(
        (multiplier - 2.0f64.powf(-21.0 / 12.0)).abs() < 1.0e-12,
        "multiplier {multiplier}"
    );
    // RPN 0 on the master replaces its range (and clears the fine cents).
    assert_eq!(
        send(manager, &[&[0xb0, 101, 0], &[0xb0, 100, 0], &[0xb0, 6, 12]]),
        3
    );
    assert_eq!(
        unsafe { hirari_mpe_manager_master_pitch_bend_range(manager) },
        12.0
    );
    assert_eq!(
        unsafe { hirari_mpe_manager_pitch_bend_range(manager, 2) },
        48.0
    );
    assert!(unsafe { hirari_mpe_manager_audit(manager) });
    unsafe { hirari_mpe_manager_destroy(manager) };
}

#[test]
fn channel_utilities_release_reset_and_disabling_clears_voices() {
    let manager = hirari_mpe_manager_create();
    // While disabled, nothing routes and every readout is neutral.
    assert_eq!(send(manager, &[&[0x91, 60, 100]]), 0);
    assert!(!unsafe { hirari_mpe_manager_enabled(manager) });
    assert_eq!(unsafe { hirari_mpe_manager_voice_count(manager) }, 0);
    assert_eq!(
        unsafe { hirari_mpe_manager_note_for_channel(manager, 2) },
        -1
    );
    assert_eq!(
        unsafe { hirari_mpe_manager_frequency_multiplier(manager, 2) },
        1.0
    );

    assert!(unsafe { hirari_mpe_manager_set_enabled(manager, true) });
    assert_eq!(
        send(
            manager,
            &[
                &[0x91, 60, 100],
                &[0x94, 67, 100],
                &[0xb1, 101, 0],
                &[0xb1, 100, 0],
                &[0xb1, 6, 2],
            ]
        ),
        5
    );
    // All notes off releases every voice but keeps the channel sensitivity.
    assert_eq!(send(manager, &[&[0xb0, 123, 0]]), 1);
    assert_eq!(unsafe { hirari_mpe_manager_voice_count(manager) }, 0);
    assert_eq!(send(manager, &[&[0x91, 60, 100]]), 1);
    assert_eq!(
        snapshot(manager, 2)
            .expect("voice must sound")
            .pitch_bend_range_semitones,
        2.0
    );
    // Disabling releases voices and keeps the sensitivity.
    assert!(unsafe { hirari_mpe_manager_set_enabled(manager, false) });
    assert_eq!(unsafe { hirari_mpe_manager_voice_count(manager) }, 0);
    assert!(unsafe { hirari_mpe_manager_set_enabled(manager, true) });
    assert_eq!(send(manager, &[&[0x91, 60, 100]]), 1);
    assert_eq!(
        snapshot(manager, 2)
            .expect("voice must sound")
            .pitch_bend_range_semitones,
        2.0
    );
    // Reset all controllers clears expression and restores default ranges.
    assert_eq!(send(manager, &[&[0xe1, 0x00, 0x30], &[0xb0, 121, 0]]), 2);
    let voice = snapshot(manager, 2).expect("voice must still sound");
    assert_eq!(voice.pitch_bend, 0.0);
    assert_eq!(voice.pitch_bend_range_semitones, 48.0);

    // Reset clears voices, ranges and enable in place: the handle stays valid.
    unsafe { hirari_mpe_manager_reset(manager) };
    assert!(!unsafe { hirari_mpe_manager_enabled(manager) });
    assert_eq!(unsafe { hirari_mpe_manager_voice_count(manager) }, 0);
    assert!(unsafe { hirari_mpe_manager_audit(manager) });
    assert!(unsafe { hirari_mpe_manager_set_enabled(manager, true) });
    assert_eq!(send(manager, &[&[0x91, 64, 100]]), 1);
    assert_eq!(
        unsafe { hirari_mpe_manager_note_for_channel(manager, 2) },
        64
    );

    // Malformed input is ignored without poisoning the state.
    for message in [&[][..], &[0x91][..], &[0x91, 60][..], &[0xb1, 74][..]] {
        let data = message_events(&[message]);
        assert!(!unsafe {
            hirari_mpe_manager_process_message(manager, data[0].as_ptr(), message.len())
        });
    }
    assert!(!unsafe { hirari_mpe_manager_process_message(manager, std::ptr::null(), 3) });
    assert!(unsafe { hirari_mpe_manager_audit(manager) });
    unsafe { hirari_mpe_manager_destroy(manager) };

    // Null handles report neutral values rather than panicking.
    assert!(!unsafe { hirari_mpe_manager_audit(std::ptr::null()) });
    assert_eq!(
        unsafe { hirari_mpe_manager_voice_count(std::ptr::null()) },
        0
    );
    assert_eq!(
        unsafe { hirari_mpe_manager_note_for_channel(std::ptr::null(), 2) },
        -1
    );
    assert_eq!(
        unsafe { hirari_mpe_manager_frequency_multiplier(std::ptr::null(), 2) },
        1.0
    );
    assert!(!unsafe { hirari_mpe_manager_set_enabled(std::ptr::null_mut(), true) });
    unsafe { hirari_mpe_manager_reset(std::ptr::null_mut()) };
    unsafe { hirari_mpe_manager_destroy(std::ptr::null_mut()) };
}
