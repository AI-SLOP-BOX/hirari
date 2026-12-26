

#[cfg(test)]
mod tests {
    use super::*;

    fn event(source: i32, host_time: u64, data: &[u8]) -> MidiInputEvent {
        MidiInputEvent {
            source,
            host_time,
            data: data.to_vec(),
        }
    }

    #[test]
    fn queue_bound_drops_incoming_and_counts() {
        let mut queue = VecDeque::new();
        let dropped = AtomicU64::new(0);
        for index in 0..MAX_QUEUED_EVENTS {
            push_bounded(
                &mut queue,
                &dropped,
                event(1, index as u64, &[0x90, 60, 100]),
            );
        }
        assert_eq!(queue.len(), MAX_QUEUED_EVENTS);
        assert_eq!(dropped.load(Ordering::Relaxed), 0);
        // Full queue: the incoming packet is dropped (macOS policy),
        // the queued head is untouched.
        push_bounded(&mut queue, &dropped, event(1, 9_999, &[0x80, 60, 0]));
        assert_eq!(queue.len(), MAX_QUEUED_EVENTS);
        assert_eq!(dropped.load(Ordering::Relaxed), 1);
        assert_eq!(queue.front().map(|front| front.host_time), Some(0));
        // Over-long packets are dropped and counted; empty ones are not.
        push_bounded(
            &mut queue,
            &dropped,
            event(1, 1, &vec![0xf0; MAX_PACKET_BYTES + 1]),
        );
        push_bounded(&mut queue, &dropped, event(1, 1, &[]));
        assert_eq!(dropped.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn poll_json_shape_round_trip() {
        let mut queue = VecDeque::new();
        push_bounded(
            &mut queue,
            &AtomicU64::new(0),
            event(258, 1_000, &[0x90, 0x3c, 0x5a]),
        );
        push_bounded(
            &mut queue,
            &AtomicU64::new(0),
            event(258, 1_250, &[0x80, 0x3c, 0x00]),
        );
        let json = poll_json_from_queue(&mut queue);
        assert!(queue.is_empty());
        assert_eq!(
            json,
            "[{\"source_unique_id\":258,\"host_time\":1000,\"data_hex\":\"903c5a\"},\
             {\"source_unique_id\":258,\"host_time\":1250,\"data_hex\":\"803c00\"}]"
        );
        let parsed: Vec<serde_json::Value> =
            serde_json::from_str(&json).expect("poll JSON must parse");
        assert_eq!(parsed[0]["source_unique_id"], 258);
        assert_eq!(parsed[0]["host_time"], 1000);
        assert_eq!(parsed[0]["data_hex"], "903c5a");
        assert_eq!(poll_json_from_queue(&mut queue), "[]");
    }

    #[test]
    fn decode_note_and_pressure_events() {
        assert_eq!(
            decode_seq_event(EVENT_NOTEON, 0, &note_data(9, 60, 90, 0), None),
            vec![vec![0x99, 60, 90]]
        );
        assert_eq!(
            decode_seq_event(EVENT_NOTEOFF, 0, &note_data(0, 60, 0, 40), None),
            vec![vec![0x80, 60, 40]]
        );
        assert_eq!(
            decode_seq_event(EVENT_NOTE, 0, &note_data(0, 60, 90, 0), None),
            vec![vec![0x90, 60, 90]]
        );
        assert_eq!(
            decode_seq_event(EVENT_KEYPRESS, 0, &note_data(2, 60, 33, 0), None),
            vec![vec![0xa2, 60, 33]]
        );
    }

    #[test]
    fn decode_controller_family() {
        assert_eq!(
            decode_seq_event(EVENT_CONTROLLER, 0, &ctrl_data(1, 7, 100), None),
            vec![vec![0xb1, 7, 100]]
        );
        assert_eq!(
            decode_seq_event(EVENT_PGMCHANGE, 0, &ctrl_data(3, 0, 42), None),
            vec![vec![0xc3, 42]]
        );
        assert_eq!(
            decode_seq_event(EVENT_CHANPRESS, 0, &ctrl_data(0, 0, 77), None),
            vec![vec![0xd0, 77]]
        );
        // 14-bit control: MSB on the controller, LSB on controller + 32.
        assert_eq!(
            decode_seq_event(EVENT_CONTROL14, 0, &ctrl_data(0, 1, (64 << 7) | 32), None),
            vec![vec![0xb0, 1, 64], vec![0xb0, 33, 32]]
        );
    }

    #[test]
    fn decode_pitchbend_centres_and_clamps() {
        assert_eq!(
            decode_seq_event(EVENT_PITCHBEND, 0, &ctrl_data(0, 0, 0), None),
            vec![vec![0xe0, 0x00, 0x40]]
        );
        assert_eq!(
            decode_seq_event(EVENT_PITCHBEND, 0, &ctrl_data(0, 0, 8191), None),
            vec![vec![0xe0, 0x7f, 0x7f]]
        );
        assert_eq!(
            decode_seq_event(EVENT_PITCHBEND, 0, &ctrl_data(0, 0, -8192), None),
            vec![vec![0xe0, 0x00, 0x00]]
        );
        assert_eq!(
            decode_seq_event(EVENT_PITCHBEND, 0, &ctrl_data(0, 0, 99_000), None),
            vec![vec![0xe0, 0x7f, 0x7f]]
        );
    }

    #[test]
    fn decode_system_and_sysex_events() {
        assert_eq!(
            decode_seq_event(EVENT_CLOCK, 0, &ctrl_data(0, 0, 0), None),
            vec![vec![0xf8]]
        );
        assert_eq!(
            decode_seq_event(EVENT_START, 0, &ctrl_data(0, 0, 0), None),
            vec![vec![0xfa]]
        );
        assert_eq!(
            decode_seq_event(EVENT_STOP, 0, &ctrl_data(0, 0, 0), None),
            vec![vec![0xfc]]
        );
        assert_eq!(
            decode_seq_event(EVENT_SYSEX, 0, &[0u8; 12], Some(&[0xf0, 0x7e, 0xf7])),
            vec![vec![0xf0, 0x7e, 0xf7]]
        );
        assert!(decode_seq_event(EVENT_SYSEX, 0, &[0u8; 12], None).is_empty());
        // Announce and unknown types never reach the queue.
        assert!(decode_seq_event(EVENT_CLIENT_START, 0, &[0u8; 12], None).is_empty());
        assert!(decode_seq_event(255, 0, &[0u8; 12], None).is_empty());
        // UMP packets are not converted (documented follow-up).
        assert!(
            decode_seq_event(EVENT_NOTEON, EVENT_FLAG_UMP, &note_data(0, 60, 90, 0), None)
                .is_empty()
        );
    }

    #[test]
    fn source_encoding_round_trips() {
        for (client, port) in [(0u8, 0u8), (14, 0), (128, 3), (254, 255)] {
            assert_eq!(decode_source(encode_source(client, port)), (client, port));
        }
        assert!(encode_source(254, 255) > 0);
    }

    #[test]
    fn monotonic_ns_conversion() {
        assert_eq!(monotonic_ns(0, 0), 0);
        assert_eq!(monotonic_ns(2, 500), 2_000_000_500);
        assert_eq!(monotonic_ns(-1, 500), 0);
        assert_eq!(monotonic_ns(2, -1), 0);
    }

    #[test]
    fn host_time_delta_rejects_invalid_inputs() {
        assert_eq!(
            hirari_core_midi_host_time_delta_samples(10, 10, 48_000.0),
            0
        );
        assert_eq!(hirari_core_midi_host_time_delta_samples(10, 5, 48_000.0), 0);
        assert_eq!(hirari_core_midi_host_time_delta_samples(0, 10, f64::NAN), 0);
        assert_eq!(hirari_core_midi_host_time_delta_samples(0, 10, 0.0), 0);
    }

    #[test]
    fn host_time_delta_converts_nanoseconds() {
        // One second of nanoseconds at 48 kHz is exactly 48000 frames.
        assert_eq!(
            hirari_core_midi_host_time_delta_samples(1_000_000_000, 2_000_000_000, 48_000.0),
            48_000
        );
        assert_eq!(
            hirari_core_midi_host_time_delta_samples(0, 500_000_000, 48_000.0),
            24_000
        );
        // Sub-sample deltas round to zero (macOS rounds half up the same way).
        assert_eq!(hirari_core_midi_host_time_delta_samples(0, 1, 48_000.0), 0);
    }

    #[test]
    fn host_time_now_is_not_zero() {
        assert!(hirari_core_midi_host_time_now() > 0);
    }

    #[test]
    fn encode_channel_messages() {
        let encoded = encode_seq_event(&[0x99, 60, 90]).expect("note-on must encode");
        assert_eq!(encoded.event_type, EVENT_NOTEON);
        assert_eq!(&encoded.data[0..4], &[9, 60, 90, 0]);

        // Note-off velocity lands in both note fields (the input decoder
        // reads the off-velocity field).
        let encoded = encode_seq_event(&[0x81, 60, 40]).expect("note-off must encode");
        assert_eq!(encoded.event_type, EVENT_NOTEOFF);
        assert_eq!(&encoded.data[0..4], &[1, 60, 40, 40]);

        let encoded = encode_seq_event(&[0xa2, 60, 33]).expect("key pressure must encode");
        assert_eq!(encoded.event_type, EVENT_KEYPRESS);
        assert_eq!(&encoded.data[0..3], &[2, 60, 33]);

        let encoded = encode_seq_event(&[0xb1, 7, 100]).expect("controller must encode");
        assert_eq!(encoded.event_type, EVENT_CONTROLLER);
        assert_eq!(encoded.data[0], 1);
        assert_eq!(ctrl_param(&encoded.data), 7);
        assert_eq!(ctrl_value(&encoded.data), 100);

        let encoded = encode_seq_event(&[0xc3, 42]).expect("program change must encode");
        assert_eq!(encoded.event_type, EVENT_PGMCHANGE);
        assert_eq!(ctrl_value(&encoded.data), 42);

        let encoded = encode_seq_event(&[0xd0, 77]).expect("channel pressure must encode");
        assert_eq!(encoded.event_type, EVENT_CHANPRESS);
        assert_eq!(ctrl_value(&encoded.data), 77);

        // Pitch bend is recentred from the 0..=0x3fff wheel encoding.
        for (bytes, value) in [
            (&[0xe0, 0x00, 0x40][..], 0),
            (&[0xe0, 0x7f, 0x7f][..], 8191),
            (&[0xe0, 0x00, 0x00][..], -8192),
        ] {
            let encoded = encode_seq_event(bytes).expect("pitch bend must encode");
            assert_eq!(encoded.event_type, EVENT_PITCHBEND);
            assert_eq!(ctrl_value(&encoded.data), value);
        }
    }

    #[test]
    fn encode_system_messages() {
        for (bytes, event_type) in [
            (&[0xf8][..], EVENT_CLOCK),
            (&[0xfa][..], EVENT_START),
            (&[0xfb][..], EVENT_CONTINUE),
            (&[0xfc][..], EVENT_STOP),
            (&[0xf6][..], EVENT_TUNE_REQUEST),
            (&[0xfe][..], EVENT_SENSING),
            (&[0xff][..], EVENT_RESET),
        ] {
            let encoded = encode_seq_event(bytes).expect("system realtime must encode");
            assert_eq!(encoded.event_type, event_type);
        }
        let encoded = encode_seq_event(&[0xf1, 5]).expect("quarter frame must encode");
        assert_eq!(encoded.event_type, EVENT_QFRAME);
        assert_eq!(ctrl_value(&encoded.data), 5);

        let encoded = encode_seq_event(&[0xf2, 0x01, 0x02]).expect("song position must encode");
        assert_eq!(encoded.event_type, EVENT_SONGPOS);
        assert_eq!(ctrl_value(&encoded.data), 1 | (2 << 7));

        let encoded = encode_seq_event(&[0xf3, 9]).expect("song select must encode");
        assert_eq!(encoded.event_type, EVENT_SONGSEL);
        assert_eq!(ctrl_value(&encoded.data), 9);
    }

    #[test]
    fn encode_sysex_and_build_event() {
        // MMC Play, as produced by the external-sync encoder.
        let sysex = [0xf0, 0x7f, 0x7f, 0x06, 0x02, 0xf7];
        let encoded = encode_seq_event(&sysex).expect("framed SysEx must encode");
        assert_eq!(encoded.event_type, EVENT_SYSEX);
        assert_eq!(
            u32::from_le_bytes(encoded.data[0..4].try_into().unwrap()),
            sysex.len() as u32
        );

        let dest = SeqAddr {
            client: 14,
            port: 2,
        };
        let event = build_seq_event(&encoded, 3, dest, sysex.as_ptr());
        assert_eq!(event.event_type, EVENT_SYSEX);
        assert_eq!(event.flags, EVENT_LENGTH_VARIABLE);
        assert_eq!(event.queue, QUEUE_DIRECT);
        assert_eq!(event.source.port, 3);
        assert_eq!(event.dest, dest);
        assert_eq!(
            u32::from_le_bytes(event.data[0..4].try_into().unwrap()),
            sysex.len() as u32
        );
        let ext_ptr =
            unsafe { (event.data.as_ptr().add(4) as *const usize).read_unaligned() };
        assert_eq!(ext_ptr, sysex.as_ptr() as usize);

        // Fixed events carry no variable-length flag or external pointer.
        let note = encode_seq_event(&[0x90, 60, 100]).expect("note-on must encode");
        let event = build_seq_event(&note, 3, dest, ptr::null());
        assert_eq!(event.flags, EVENT_LENGTH_FIXED);
        assert_eq!(event.queue, QUEUE_DIRECT);
        assert_eq!(&event.data[0..3], &[0, 60, 100]);
    }

    #[test]
    fn encode_rejects_unrepresentable_packets() {
        assert!(encode_seq_event(&[]).is_none());
        // Wrong lengths for the status byte.
        assert!(encode_seq_event(&[0x90, 60]).is_none());
        assert!(encode_seq_event(&[0x90, 60, 100, 0]).is_none());
        assert!(encode_seq_event(&[0xc0]).is_none());
        assert!(encode_seq_event(&[0xf8, 0]).is_none());
        // Data bytes must be 7-bit.
        assert!(encode_seq_event(&[0x90, 60, 0x80]).is_none());
        // Running status has no status byte to type the event.
        assert!(encode_seq_event(&[0x3c, 60, 100]).is_none());
        // Undefined system statuses.
        assert!(encode_seq_event(&[0xf4]).is_none());
        assert!(encode_seq_event(&[0xf7]).is_none());
        // SysEx framing: terminator required, interior must be 7-bit.
        assert!(encode_seq_event(&[0xf0, 0x7f]).is_none());
        assert!(encode_seq_event(&[0xf0, 0x80, 0xf7]).is_none());
    }

    #[test]
    fn encode_then_decode_round_trips() {
        let messages: [&[u8]; 11] = [
            &[0x90, 60, 0],
            &[0x80, 60, 40],
            &[0xa2, 60, 33],
            &[0xb1, 7, 100],
            &[0xc3, 42],
            &[0xd0, 77],
            &[0xe0, 0x00, 0x40],
            &[0xf1, 5],
            &[0xf2, 0x01, 0x02],
            &[0xf8],
            &[0xf0, 0x7f, 0x7f, 0x06, 0x02, 0xf7],
        ];
        for message in messages {
            let encoded = encode_seq_event(message).expect("test message must encode");
            let sysex = (encoded.event_type == EVENT_SYSEX).then_some(message);
            let decoded = decode_seq_event(encoded.event_type, 0, &encoded.data, sysex);
            assert_eq!(decoded, vec![message.to_vec()], "round trip: {message:02x?}");
        }
    }

    #[test]
    fn destination_decoding_matches_source_encoding() {
        for (client, port) in [(0u8, 0u8), (14, 0), (128, 3), (254, 255)] {
            assert_eq!(
                decode_destination(encode_source(client, port) as u32),
                Some(SeqAddr { client, port })
            );
        }
        assert_eq!(decode_destination(0x1_0000), None);
    }

    #[test]
    fn send_gate_rejects_invalid_packets_and_unknown_destinations() {
        // C ABI gates (mirror macOS): null, empty, and oversize packets.
        assert!(!unsafe { hirari_core_midi_send_message(0, ptr::null(), 3) });
        assert!(!unsafe {
            hirari_core_midi_send_message(0, [0x90, 60, 100].as_ptr(), 0)
        });
        let oversize = vec![0xf0u8; MAX_PACKET_BYTES + 1];
        assert!(!unsafe {
            hirari_core_midi_send_message(0, oversize.as_ptr(), oversize.len())
        });

        // Malformed packets never reach the device layer.
        assert!(!send_message_bytes(0, &[]));
        assert!(!send_message_bytes(0, &[0x90, 60]));

        // 254:254 is the reserved ALSA broadcast address, never a
        // writable destination port, so the send must fail with `false`
        // whether or not a sequencer device exists (headless degradation).
        let broadcast = encode_source(254, 254) as u32;
        assert!(!send_message_bytes(broadcast, &[0x90, 60, 100]));
        assert!(!send_message_bytes(
            broadcast,
            &[0xf0, 0x7f, 0x7f, 0x06, 0x02, 0xf7]
        ));
    }

    fn wait_thread_finished(state: &MidiInputState) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !state
            .thread
            .as_ref()
            .is_some_and(|thread| thread.is_finished())
        {
            assert!(
                std::time::Instant::now() < deadline,
                "stored thread never finished"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    fn local_input_state(thread: JoinHandle<()>) -> MidiInputState {
        MidiInputState {
            queue: VecDeque::new(),
            thread: Some(thread),
            stop: Some(Arc::new(AtomicBool::new(false))),
        }
    }

    /// A stub event thread that runs until `release` is set, so tests can
    /// keep a "running" thread (or a respawned one) alive deterministically.
    fn stub_thread(
        release: Arc<AtomicBool>,
    ) -> (JoinHandle<()>, Arc<AtomicBool>) {
        let thread = std::thread::spawn(move || {
            while !release.load(Ordering::Acquire) {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        });
        (thread, Arc::new(AtomicBool::new(false)))
    }

    fn release_and_join(state: &mut MidiInputState, release: &AtomicBool) {
        release.store(true, Ordering::Release);
        if let Some(thread) = state.thread.take() {
            let _ = thread.join();
        }
        state.stop.take();
    }

    #[test]
    fn finished_thread_is_retired_and_start_respawns() {
        let mut state = local_input_state(std::thread::spawn(|| {}));
        let finished_id = state.thread.as_ref().unwrap().thread().id();
        push_bounded(
            &mut state.queue,
            &AtomicU64::new(0),
            event(258, 1_000, &[0x90, 0x3c, 0x5a]),
        );
        wait_thread_finished(&state);

        let release = Arc::new(AtomicBool::new(false));
        let release_in_spawn = Arc::clone(&release);
        let spawns = Arc::new(AtomicU64::new(0));
        let spawns_in_spawn = Arc::clone(&spawns);
        assert!(start_input_locked(&mut state, move || {
            spawns_in_spawn.fetch_add(1, Ordering::SeqCst);
            Some(stub_thread(release_in_spawn))
        }));

        assert_eq!(spawns.load(Ordering::SeqCst), 1, "start must respawn once");
        let respawned_id = state.thread.as_ref().unwrap().thread().id();
        assert_ne!(respawned_id, finished_id, "finished thread was kept");
        assert!(state.stop.is_some());
        // Starting never clears the queue (only stop does).
        assert_eq!(state.queue.len(), 1);
        assert_eq!(
            poll_json_from_queue(&mut state.queue),
            "[{\"source_unique_id\":258,\"host_time\":1000,\"data_hex\":\"903c5a\"}]"
        );
        release_and_join(&mut state, &release);
    }

    #[test]
    fn panicked_thread_is_retired_and_a_failed_respawn_does_not_stick() {
        let mut state = local_input_state(std::thread::spawn(|| panic!("event thread died")));
        wait_thread_finished(&state);

        // The respawn attempt fails (no ALSA on this machine, say): the
        // finished thread must still be gone so the next start retries
        // instead of reporting the dead thread as running forever.
        assert!(!start_input_locked(&mut state, || None));
        assert!(state.thread.is_none());
        assert!(state.stop.is_none());

        let release = Arc::new(AtomicBool::new(false));
        let release_in_spawn = Arc::clone(&release);
        assert!(start_input_locked(&mut state, move || {
            Some(stub_thread(release_in_spawn))
        }));
        assert!(state.thread.is_some());
        release_and_join(&mut state, &release);
    }

    #[test]
    fn running_thread_is_kept_and_start_does_not_respawn() {
        let release = Arc::new(AtomicBool::new(false));
        let (thread, stop) = stub_thread(Arc::clone(&release));
        let running_id = thread.thread().id();
        let mut state = MidiInputState {
            queue: VecDeque::new(),
            thread: Some(thread),
            stop: Some(stop),
        };

        let spawns = Arc::new(AtomicU64::new(0));
        let spawns_in_spawn = Arc::clone(&spawns);
        assert!(start_input_locked(&mut state, move || {
            spawns_in_spawn.fetch_add(1, Ordering::SeqCst);
            None
        }));
        assert_eq!(spawns.load(Ordering::SeqCst), 0, "running thread must be kept");
        assert_eq!(
            state.thread.as_ref().unwrap().thread().id(),
            running_id
        );
        release_and_join(&mut state, &release);
    }

    #[test]
    fn start_input_retires_an_injected_finished_thread() {
        // The entry-point regression: a stored finished handle must never
        // make start_input report success with MIDI input dead. With no
        // sequencer available the start fails, but the stale handle is
        // cleared so a later start can respawn.
        let finished = std::thread::spawn(|| {});
        let finished_id = finished.thread().id();
        while !finished.is_finished() {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        {
            let mut state = lock_input();
            state.queue.clear();
            state.thread = Some(finished);
            state.stop = Some(Arc::new(AtomicBool::new(false)));
        }

        let started = hirari_core_midi_start_input();
        let stored_id = {
            let state = lock_input();
            state.thread.as_ref().map(|thread| thread.thread().id())
        };
        if started {
            assert_ne!(
                stored_id,
                Some(finished_id),
                "start reported success for the already-finished thread"
            );
        } else {
            assert_eq!(
                stored_id, None,
                "failed start must clear the finished thread so a retry can respawn"
            );
        }
        hirari_core_midi_stop_input();
    }
}
