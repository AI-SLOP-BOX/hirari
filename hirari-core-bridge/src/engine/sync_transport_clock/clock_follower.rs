
    use super::*;

    fn clock_follower() -> ExternalSyncFollower {
        ExternalSyncFollower::new(SyncSource::MidiPort(1), SyncProtocol::MidiClock, true)
    }

    fn mtc_settings(fps: u8, lock_frames: u16) -> SyncProjectSettings {
        SyncProjectSettings {
            source: SyncSource::MidiPort(1),
            protocol: SyncProtocol::Mtc,
            enabled: true,
            timecode: TimecodeLockPreferences {
                lock_frames,
                drop_out_frames: 10,
                inhibit_restart_ms: 500,
                auto_detect_frame_rate: false,
                project_fps: fps,
            },
            midi_clock: MidiClockPreferences {
                follows_project_position: false,
                always_send_start: false,
                send_clock_in_stop: false,
            },
            midi_destinations: vec![],
            mmc_device_id: 0x7f,
        }
    }

    fn feed_mtc_tc(
        follower: &mut ExternalSyncFollower,
        tc: Timecode,
        start_us: u64,
    ) -> Vec<ExternalSyncFeedEvent> {
        let mut events = Vec::new();
        for part in 0..8u8 {
            let data = tc.mtc_quarter_frame(part).unwrap();
            events.extend(follower.feed(&[0xf1, data], start_us + u64::from(part) * 1_000));
        }
        events
    }

    #[test]
    fn clock_ticks_advance_one_24th_beat_and_lock_at_fixed_tempo() {
        let mut follower = clock_follower();
        assert_eq!(
            follower.feed(&[0xfa], 0),
            vec![ExternalSyncFeedEvent::Started]
        );
        assert_eq!(
            follower.feed(&[0xf8], 20_833),
            vec![ExternalSyncFeedEvent::ClockTick]
        );
        let after_first = follower.snapshot();
        assert!((after_first.beat - 1.0 / 24.0).abs() < 1e-9);
        assert!(!after_first.locked);
        // Transport position stays gated until lock, position still tracked.
        assert!(follower.transport_position(48_000.0, 120.0).is_none());
        let mut last_us = 20_833u64;
        for _ in 1..48 {
            last_us += 20_833;
            follower.feed(&[0xf8], last_us);
        }
        let snapshot = follower.snapshot();
        assert_eq!(snapshot.clock_ticks, 48);
        assert!((snapshot.beat - 2.0).abs() < 1e-9, "beat {}", snapshot.beat);
        assert!(snapshot.locked);
        assert!(snapshot.running);
        assert!((snapshot.bpm.unwrap() - 120.0).abs() < 0.1);
        let position = follower.transport_position(48_000.0, 120.0).unwrap();
        assert_eq!(position.samples, 48_000);
        assert_eq!(position.bpm, snapshot.bpm);
        assert_eq!(position.timecode, None);
    }

    #[test]
    fn start_resets_continue_keeps_beat_and_stop_halts_ticks() {
        let mut follower = clock_follower();
        follower.feed(&[0xfa], 0);
        for index in 1..=24u64 {
            follower.feed(&[0xf8], index * 20_833);
        }
        assert!(follower.snapshot().locked);
        assert_eq!(
            follower.feed(&[0xfb], 600_000),
            vec![ExternalSyncFeedEvent::Continued]
        );
        let continued = follower.snapshot();
        assert!((continued.beat - 1.0).abs() < 1e-9);
        assert!(!continued.locked, "continue resets timing until relock");
        assert_eq!(
            follower.feed(&[0xfc], 700_000),
            vec![ExternalSyncFeedEvent::Stopped]
        );
        let stopped = follower.snapshot();
        assert!(!stopped.running && !stopped.locked);
        assert!(follower.feed(&[0xf8], 720_833).is_empty());
        assert_eq!(follower.snapshot().beat, stopped.beat);
        assert!(follower.transport_position(48_000.0, 120.0).is_none());
        follower.feed(&[0xfa], 800_000);
        assert_eq!(follower.snapshot().beat, 0.0);
        assert_eq!(follower.snapshot().clock_ticks, 0);
    }

    #[test]
    fn song_position_sets_beat_with_realtime_interleaved() {
        let mut follower = clock_follower();
        follower.feed(&[0xfa], 0);
        // 8 sixteenth notes = 2 beats; a clock tick between SPP bytes is
        // legal realtime interleave and must not corrupt the SPP value.
        let events = follower.feed(&[0xf2, 8, 0xf8, 0], 20_833);
        assert_eq!(
            events,
            vec![
                ExternalSyncFeedEvent::ClockTick,
                ExternalSyncFeedEvent::SongPosition
            ]
        );
        assert_eq!(follower.snapshot().beat, 2.0);
        assert_eq!(follower.snapshot().clock_ticks, 1);
    }

    #[test]
    fn spp_while_locked_jumps_position_and_preserves_lock() {
        let mut follower = clock_follower();
        follower.feed(&[0xfa], 0);
        for index in 1..=48u64 {
            follower.feed(&[0xf8], index * 20_833);
        }
        let locked = follower.snapshot();
        assert!(locked.locked && locked.running);
        assert!((locked.beat - 2.0).abs() < 1e-9, "beat {}", locked.beat);
        assert_eq!(
            follower.transport_position(48_000.0, 120.0).unwrap().samples,
            48_000
        );
        // SPP to beat 8 (32 sixteenth notes) mid-stream: the chase
        // repositions immediately and timing/lock are preserved (the
        // clock itself never paused), so position jumps sample-exactly.
        assert_eq!(
            follower.feed(&[0xf2, 32, 0], 48 * 20_833 + 1_000),
            vec![ExternalSyncFeedEvent::SongPosition]
        );
        let jumped = follower.snapshot();
        assert_eq!(jumped.beat, 8.0);
        assert!(jumped.locked && jumped.running);
        assert!((jumped.bpm.unwrap() - 120.0).abs() < 0.1);
        assert_eq!(jumped.clock_ticks, 48);
        let position = follower.transport_position(48_000.0, 120.0).unwrap();
        assert_eq!(position.samples, 192_000); // 8.0 beats * 48_000 * 60 / 120
        assert_eq!(position.beat, Some(8.0));
        // Clock continues from the new beat, still locked.
        follower.feed(&[0xf8], 49 * 20_833);
        let advanced = follower.snapshot();
        assert!(advanced.locked);
        assert!((advanced.beat - (8.0 + 1.0 / 24.0)).abs() < 1e-9);
        let samples = follower
            .transport_position(48_000.0, 120.0)
            .unwrap()
            .samples;
        assert!((192_000..=193_001).contains(&samples), "samples {samples}");
    }

    #[test]
    fn spp_before_start_is_kept_and_position_gated_until_lock() {
        let mut follower = clock_follower();
        // SPP to beat 8 before any Start (the common song-start
        // locate): beat is set, but the follower is neither running
        // nor locked, so no transport position is published yet.
        assert_eq!(
            follower.feed(&[0xf2, 32, 0], 0),
            vec![ExternalSyncFeedEvent::SongPosition]
        );
        let armed = follower.snapshot();
        assert_eq!(armed.beat, 8.0);
        assert!(!armed.running && !armed.locked);
        assert!(follower.transport_position(48_000.0, 120.0).is_none());
        // Start right after SPP starts AT the SPP beat (not beat 0),
        // with timing reset like any fresh start: position stays
        // gated until 24 pulses relock.
        assert_eq!(
            follower.feed(&[0xfa], 1_000),
            vec![ExternalSyncFeedEvent::Started]
        );
        let started = follower.snapshot();
        assert_eq!(started.beat, 8.0);
        assert!(started.running && !started.locked);
        assert!(follower.transport_position(48_000.0, 120.0).is_none());
        for index in 1..=23u64 {
            follower.feed(&[0xf8], 1_000 + index * 20_833);
        }
        let acquiring = follower.snapshot();
        assert!(!acquiring.locked);
        assert!((acquiring.beat - (8.0 + 23.0 / 24.0)).abs() < 1e-9);
        assert!(follower.transport_position(48_000.0, 120.0).is_none());
        follower.feed(&[0xf8], 1_000 + 24 * 20_833);
        let locked = follower.snapshot();
        assert!(locked.locked && locked.running);
        assert!((locked.beat - 9.0).abs() < 1e-9, "beat {}", locked.beat);
        let samples = follower
            .transport_position(48_000.0, 120.0)
            .unwrap()
            .samples;
        assert!((215_999..=216_001).contains(&samples), "samples {samples}");
    }

    #[test]
    fn spp_interleaved_with_ticks_while_locked_keeps_lock_and_timing() {
        let mut follower = clock_follower();
        follower.feed(&[0xfa], 0);
        for index in 1..=48u64 {
            follower.feed(&[0xf8], index * 20_833);
        }
        assert!(follower.snapshot().locked);
        // A realtime tick between the SPP data bytes is legal
        // interleave: it counts toward timing, then SPP seeks to
        // exactly beat 8 without disturbing lock or smoothed tempo.
        let events = follower.feed(&[0xf2, 32, 0xf8, 0], 49 * 20_833);
        assert_eq!(
            events,
            vec![
                ExternalSyncFeedEvent::ClockTick,
                ExternalSyncFeedEvent::SongPosition
            ]
        );
        let jumped = follower.snapshot();
        assert_eq!(jumped.beat, 8.0);
        assert!(jumped.locked && jumped.running);
        assert!((jumped.bpm.unwrap() - 120.0).abs() < 0.1);
        assert_eq!(
            follower.transport_position(48_000.0, 120.0).unwrap().samples,
            192_000
        );
        for index in 50..=73u64 {
            follower.feed(&[0xf8], index * 20_833);
        }
        let continued = follower.snapshot();
        assert!(continued.locked && continued.running);
        assert!((continued.beat - 9.0).abs() < 1e-9, "beat {}", continued.beat);
        let samples = follower
            .transport_position(48_000.0, 120.0)
            .unwrap()
            .samples;
        assert!((215_999..=216_001).contains(&samples), "samples {samples}");
    }

    #[test]
    fn start_without_spp_after_stop_still_restarts_at_beat_zero() {
        let mut follower = clock_follower();
        follower.feed(&[0xfa], 0);
        for index in 1..=48u64 {
            follower.feed(&[0xf8], index * 20_833);
        }
        assert!(follower.snapshot().locked);
        // An SPP jump while running applies immediately but does not
        // arm the next Start: Stop + Start restarts at beat 0.
        follower.feed(&[0xf2, 32, 0], 49 * 20_833);
        assert_eq!(follower.snapshot().beat, 8.0);
        follower.feed(&[0xfc], 50 * 20_833);
        follower.feed(&[0xfa], 51 * 20_833);
        let restarted = follower.snapshot();
        assert_eq!(restarted.beat, 0.0);
        assert_eq!(restarted.clock_ticks, 0);
        assert!(restarted.running && !restarted.locked);
        // SPP while stopped arms the next Start, but an intervening
        // Stop disarms it: the following Start is again from beat 0
        // (the beat retained across Stop is not a pending locate).
        follower.feed(&[0xfc], 52 * 20_833);
        follower.feed(&[0xf2, 32, 0], 53 * 20_833);
        assert_eq!(follower.snapshot().beat, 8.0);
        follower.feed(&[0xfc], 54 * 20_833);
        follower.feed(&[0xfa], 55 * 20_833);
        assert_eq!(follower.snapshot().beat, 0.0);
    }

    #[test]
    fn mmc_locate_disarms_spp_arm_in_clock_mode() {
        let mut follower = clock_follower();
        follower.configure_with_mmc_device_id(
            SyncSource::MidiPort(1),
            SyncProtocol::MidiClock,
            true,
            7,
        );
        // Stopped -> SPP to beat 8 arms the next Start.
        follower.feed(&[0xfc], 0);
        assert_eq!(
            follower.feed(&[0xf2, 32, 0], 1_000),
            vec![ExternalSyncFeedEvent::SongPosition]
        );
        assert_eq!(follower.snapshot().beat, 8.0);
        let tc = Timecode {
            hours: 1,
            minutes: 2,
            seconds: 3,
            frames: 12,
            fps: 30,
        };
        // A Locate for another device is ignored entirely: no event,
        // no timecode, and no disarm (only accepted commands apply).
        let wrong_locate = encode_mmc_locate(8, tc, 0).unwrap();
        assert!(follower.feed(&wrong_locate, 2_000).is_empty());
        assert_eq!(follower.snapshot().timecode, None);
        // The accepted Locate records its timecode but, in clock mode,
        // does not seek the beat; as the latest reposition command it
        // disarms the stale SPP arm.
        let locate = encode_mmc_locate(7, tc, 0).unwrap();
        assert_eq!(
            follower.feed(&locate, 3_000),
            vec![ExternalSyncFeedEvent::MmcLocate(tc)]
        );
        let located = follower.snapshot();
        assert_eq!(located.timecode, Some(tc));
        assert_eq!(located.beat, 8.0, "clock-mode locate does not move beat");
        assert!(!located.running);
        // Start now begins at beat 0, not at the superseded SPP beat.
        assert_eq!(
            follower.feed(&[0xfa], 4_000),
            vec![ExternalSyncFeedEvent::Started]
        );
        let started = follower.snapshot();
        assert_eq!(started.beat, 0.0);
        assert_eq!(started.clock_ticks, 0);
        assert!(started.running && !started.locked);
        // A fresh SPP after the Locate re-arms normally.
        follower.feed(&[0xfc], 5_000);
        follower.feed(&[0xf2, 32, 0], 6_000);
        follower.feed(&[0xfa], 7_000);
        assert_eq!(follower.snapshot().beat, 8.0);
    }

    #[test]
    fn spp_arm_expires_after_two_second_poll_timeout_in_clock_mode() {
        // Within the window (exactly 2 s is not > 2 s) the arm survives
        // a poll: Start still begins at the SPP beat.
        let mut fresh = clock_follower();
        fresh.feed(&[0xf2, 32, 0], 0);
        assert!(!fresh.poll_timeout(2_000_000));
        fresh.feed(&[0xfa], 2_000_000);
        assert_eq!(fresh.snapshot().beat, 8.0);
        // Past the window the arm expires. Expiry alone reports false
        // (the follower was stopped, so nothing running was dropped);
        // the seeked beat remains in the snapshot, but the pending
        // locate is gone, so Start restarts at beat 0.
        let mut stale = clock_follower();
        stale.feed(&[0xf2, 32, 0], 0);
        assert!(!stale.poll_timeout(2_000_001));
        let expired = stale.snapshot();
        assert_eq!(expired.beat, 8.0);
        assert!(!expired.running && !expired.locked);
        stale.feed(&[0xfa], 2_000_002);
        assert_eq!(stale.snapshot().beat, 0.0);
    }

    #[test]
    fn spp_arm_expires_at_start_without_any_poll_timeout() {
        // Freeze/load simulation: NO `poll_timeout` calls at all (the
        // engine poll early-returns there); only feed timestamps
        // advance. Exactly 2 s is not > 2 s, so a within-window Start
        // still honors the arm and begins at the SPP beat.
        let mut fresh = clock_follower();
        fresh.feed(&[0xf2, 32, 0], 0);
        assert_eq!(
            fresh.feed(&[0xfa], 2_000_000),
            vec![ExternalSyncFeedEvent::Started]
        );
        let fresh_started = fresh.snapshot();
        assert_eq!(fresh_started.beat, 8.0);
        assert!(fresh_started.running && !fresh_started.locked);
        // Past the window the arm is expired at the consume site:
        // Start treats it as unarmed and resets the beat to 0, even
        // though no poll ever expired it. The seeked beat is still
        // visible before Start (expiry clears only the flag).
        let mut stale = clock_follower();
        stale.feed(&[0xf2, 32, 0], 0);
        assert_eq!(stale.snapshot().beat, 8.0);
        // A stopped clock tick is ignored, but its timestamp shows
        // feed time advancing >2 s past the arm with no poll in between.
        assert!(stale.feed(&[0xf8], 3_000_000).is_empty());
        assert_eq!(stale.snapshot().beat, 8.0);
        assert_eq!(
            stale.feed(&[0xfa], 3_000_001),
            vec![ExternalSyncFeedEvent::Started]
        );
        let stale_started = stale.snapshot();
        assert_eq!(stale_started.beat, 0.0);
        assert_eq!(stale_started.clock_ticks, 0);
        assert!(stale_started.running && !stale_started.locked);
    }

    #[test]
    fn continue_and_mmc_play_with_expired_arm_preserve_beat() {
        // Declared current Continue semantics: Continue preserves the
        // SPP-seeked beat via `continue_playback` with or without an
        // arm, so expiry does NOT reset it (unlike Start). A stale
        // arm only loses its flag, so a later plain Start restarts
        // at 0 — exactly as any Continue already disarmed it.
        let mut continued = clock_follower();
        continued.feed(&[0xf2, 32, 0], 0);
        assert_eq!(
            continued.feed(&[0xfb], 3_000_000),
            vec![ExternalSyncFeedEvent::Continued]
        );
        let continued_snap = continued.snapshot();
        assert_eq!(continued_snap.beat, 8.0);
        assert!(continued_snap.running && !continued_snap.locked);
        assert_eq!(
            continued.feed(&[0xfa], 3_100_000),
            vec![ExternalSyncFeedEvent::Started]
        );
        assert_eq!(continued.snapshot().beat, 0.0);
        // MMC Play takes the same `continue_playback` path, so it
        // likewise preserves the beat on an expired arm (and on a
        // fresh one); expiry changes nothing observable there.
        let play = encode_mmc(0x7f, MmcCommand::Play).unwrap();
        let mut stale_mmc = clock_follower();
        stale_mmc.feed(&[0xf2, 32, 0], 0);
        assert_eq!(
            stale_mmc.feed(&play, 3_000_000),
            vec![ExternalSyncFeedEvent::Mmc(MmcCommand::Play)]
        );
        assert_eq!(stale_mmc.snapshot().beat, 8.0);
        assert!(stale_mmc.snapshot().running);
        let mut fresh_mmc = clock_follower();
        fresh_mmc.feed(&[0xf2, 32, 0], 0);
        assert_eq!(
            fresh_mmc.feed(&play, 1_000),
            vec![ExternalSyncFeedEvent::Mmc(MmcCommand::Play)]
        );
        assert_eq!(fresh_mmc.snapshot().beat, 8.0);
        assert!(fresh_mmc.snapshot().running);
    }

    #[test]
    fn mmc_locate_sets_position_in_mtc_mode() {
        // Unchanged by the clock-mode disarm: in MTC mode the locate
        // timecode drives the assembled/locked position.
        let mut follower =
            ExternalSyncFollower::from_settings(&mtc_settings(30, 1)).unwrap();
        let tc = Timecode {
            hours: 1,
            minutes: 2,
            seconds: 3,
            frames: 12,
            fps: 30,
        };
        let locate = encode_mmc_locate(0x7f, tc, 0).unwrap();
        assert_eq!(
            follower.feed(&locate, 0),
            vec![ExternalSyncFeedEvent::MmcLocate(tc)]
        );
        let snapshot = follower.snapshot();
        assert_eq!(snapshot.timecode, Some(tc));
        assert_eq!(snapshot.beat, 0.0);
        assert!(snapshot.running && snapshot.locked, "{snapshot:?}");
        let position = follower.transport_position(48_000.0, 120.0).unwrap();
        assert_eq!(position.timecode, Some(tc));
        assert_eq!(
            position.samples,
            (tc.frame_index() as f64 * 48_000.0 / 30.0).round() as u64
        );
        assert_eq!(position.beat, None);
    }

    #[test]
    fn spp_in_mtc_mode_does_not_move_clock_beat() {
        // MTC-mode SPP behavior is unchanged: SPP is a MIDI Clock
        // locate and never feeds the clock follower/timecode here.
        let mut follower =
            ExternalSyncFollower::from_settings(&mtc_settings(30, 1)).unwrap();
        assert!(follower.feed(&[0xf2, 32, 0], 0).is_empty());
        let snapshot = follower.snapshot();
        assert_eq!(snapshot.beat, 0.0);
        assert_eq!(snapshot.timecode, None);
        assert!(!snapshot.running && !snapshot.locked);
    }

    #[test]
    fn mtc_quarter_frames_assemble_and_lock_after_one_frame() {
        let settings = mtc_settings(25, 1);
        let mut follower = ExternalSyncFollower::from_settings(&settings).unwrap();
        let tc = Timecode {
            hours: 1,
            minutes: 2,
            seconds: 3,
            frames: 12,
            fps: 25,
        };
        for part in 0..7u8 {
            let data = tc.mtc_quarter_frame(part).unwrap();
            let events = follower.feed(&[0xf1, data], u64::from(part) * 1_000);
            assert_eq!(
                events,
                vec![ExternalSyncFeedEvent::MtcQuarterFrame { part }]
            );
            assert_eq!(follower.snapshot().timecode, None);
        }
        let events = feed_mtc_tc(&mut follower, tc, 0);
        assert!(events.contains(&ExternalSyncFeedEvent::MtcTimecode(tc)));
        let snapshot = follower.snapshot();
        assert_eq!(snapshot.timecode, Some(tc));
        assert!(snapshot.locked && snapshot.running);
        let position = follower.transport_position(48_000.0, 120.0).unwrap();
        assert_eq!(position.timecode, Some(tc));
        assert_eq!(
            position.samples,
            (tc.frame_index() as f64 * 48_000.0 / 25.0).round() as u64
        );
        assert_eq!(position.beat, None);
    }

    #[test]
    fn mtc_assembly_survives_interleaved_clock_and_waits_for_lock_frames() {
        let mut follower =
            ExternalSyncFollower::from_settings(&mtc_settings(30, 16)).unwrap();
        let tc = Timecode {
            hours: 0,
            minutes: 0,
            seconds: 1,
            frames: 0,
            fps: 30,
        };
        for part in 0..8u8 {
            let data = tc.mtc_quarter_frame(part).unwrap();
            follower.feed(&[0xf8], u64::from(part) * 5_000);
            follower.feed(&[0xf1, data], u64::from(part) * 5_000 + 1_000);
        }
        let snapshot = follower.snapshot();
        assert_eq!(snapshot.timecode, Some(tc));
        assert!(!snapshot.locked, "one frame is below the 16-frame lock");
        assert!(follower.transport_position(48_000.0, 120.0).is_none());
    }

    #[test]
    fn mmc_play_stop_locate_and_standalone_f7() {
        let mut follower = clock_follower();
        follower.feed(&[0xfa], 0);
        for index in 1..=24u64 {
            follower.feed(&[0xf8], index * 20_833);
        }
        let play = encode_mmc(0x7f, MmcCommand::Play).unwrap();
        assert_eq!(
            follower.feed(&play, 600_000),
            vec![ExternalSyncFeedEvent::Mmc(MmcCommand::Play)]
        );
        assert!(follower.snapshot().running);
        // Standalone 0xF7 outside SysEx is ignored, not a terminator/reset.
        assert!(follower.feed(&[0xf7], 610_000).is_empty());
        assert!(follower.snapshot().running);
        let locate_tc = Timecode {
            hours: 1,
            minutes: 2,
            seconds: 3,
            frames: 12,
            fps: 30,
        };
        let locate = encode_mmc_locate(7, locate_tc, 25).unwrap();
        assert_eq!(
            follower.feed(&locate, 620_000),
            vec![ExternalSyncFeedEvent::MmcLocate(locate_tc)]
        );
        assert_eq!(follower.snapshot().timecode, Some(locate_tc));
        let stop = encode_mmc(0x7f, MmcCommand::Stop).unwrap();
        follower.feed(&stop, 630_000);
        let snapshot = follower.snapshot();
        assert!(!snapshot.running && !snapshot.locked);
        assert!(follower.feed(&[0xf8], 650_833).is_empty());
    }

    #[test]
    fn sysex_aborted_by_status_byte_never_decodes_partial_mmc() {
        let mut follower = clock_follower();
        // A note-on status aborts the partial SysEx; the trailing bytes
        // are ordinary note/stray data, never a completed MMC Play.
        let events = follower.feed(&[0xf0, 0x7f, 0x7f, 0x06, 0x90, 60, 100, 0x02, 0xf7], 0);
        assert!(events.is_empty(), "{events:?}");
        assert!(!follower.snapshot().running);
        // But a realtime clock tick inside SysEx is legal interleave and
        // must not abort it: this MMC Play still decodes.
        follower.feed(&[0xfa], 0);
        let events = follower.feed(&[0xf0, 0x7f, 0xf8, 0x7f, 0x06, 0x02, 0xf7], 20_833);
        assert_eq!(
            events,
            vec![
                ExternalSyncFeedEvent::ClockTick,
                ExternalSyncFeedEvent::Mmc(MmcCommand::Play)
            ]
        );
        assert!(follower.snapshot().running);
    }

    #[test]
    fn non_sync_bytes_are_ignored() {
        let mut follower = clock_follower();
        for packet in [
            &[0x90, 60, 100][..],
            &[0x80, 60, 0][..],
            &[0xb0, 7, 127][..],
            &[0xe0, 0x00, 0x40][..],
            &[0xf3, 3][..],
            &[0xf6][..],
            &[0xfe][..],
            &[0xff][..],
            &[0xf4][..],
            &[0x3c][..],
        ] {
            assert!(follower.feed(packet, 1_000).is_empty(), "{packet:02x?}");
        }
        let snapshot = follower.snapshot();
        assert_eq!(snapshot.beat, 0.0);
        assert_eq!(snapshot.timecode, None);
        assert!(!snapshot.running && !snapshot.locked);
    }

    #[test]
    fn disabled_follower_ignores_everything_until_configured() {
        let mut follower = ExternalSyncFollower::default();
        assert!(follower.feed(&[0xfa], 0).is_empty());
        assert!(follower.feed(&[0xf8], 20_833).is_empty());
        assert_eq!(follower.snapshot().beat, 0.0);
        follower.configure(SyncSource::MidiPort(1), SyncProtocol::MidiClock, true);
        follower.feed(&[0xfa], 0);
        follower.feed(&[0xf8], 20_833);
        assert!((follower.snapshot().beat - 1.0 / 24.0).abs() < 1e-9);
        follower.configure(SyncSource::MidiPort(1), SyncProtocol::MidiClock, false);
        assert!(follower.feed(&[0xf8], 41_666).is_empty());
        assert!(!follower.snapshot().running);
    }

    #[test]
    fn clock_timeout_drops_lock_and_running() {
        let mut follower = clock_follower();
        follower.feed(&[0xfa], 0);
        for index in 1..=24u64 {
            follower.feed(&[0xf8], index * 20_833);
        }
        assert!(follower.snapshot().locked);
        assert!(!follower.poll_timeout(24 * 20_833 + 1_000_000));
        assert!(follower.poll_timeout(24 * 20_833 + 3_000_000));
        let snapshot = follower.snapshot();
        assert!(!snapshot.running && !snapshot.locked);
        assert!(follower.transport_position(48_000.0, 120.0).is_none());
    }

    #[test]
    fn from_settings_rejects_invalid_sync_settings() {
        let mut settings = mtc_settings(30, 1);
        settings.mmc_device_id = 200;
        assert!(ExternalSyncFollower::from_settings(&settings).is_none());
    }

    #[test]
    fn host_global_seam_feeds_and_resets() {
        let _guard = crate::tests::native_engine_test_guard();
        reset_host_external_sync();
        assert!(!host_external_sync_snapshot().enabled);
        feed_external_sync_from_host(&[0xfa], 0);
        assert_eq!(host_external_sync_snapshot().beat, 0.0);
        configure_host_external_sync(SyncSource::MidiPort(1), SyncProtocol::MidiClock, true, 0x7f, TimecodeLockPreferences::default());
        feed_external_sync_from_host(&[0xfa], 0);
        for index in 1..=24u64 {
            feed_external_sync_from_host(&[0xf8], index * 20_833);
        }
        let snapshot = host_external_sync_snapshot();
        assert!(snapshot.enabled && snapshot.locked && snapshot.running);
        assert!((snapshot.beat - 1.0).abs() < 1e-9);
        reset_host_external_sync();
        assert!(!host_external_sync_snapshot().enabled);
    }

    #[test]
    fn host_wrappers_match_direct_follower_clock_position_and_timeout() {
        let _guard = crate::tests::native_engine_test_guard();
        reset_host_external_sync();
        configure_host_external_sync(SyncSource::MidiPort(1), SyncProtocol::MidiClock, true, 0x7f, TimecodeLockPreferences::default());
        let mut direct = clock_follower();
        direct.feed(&[0xfa], 0);
        feed_external_sync_from_host(&[0xfa], 0);
        // Below the 24-pulse lock both report no position, identically.
        for index in 1..=23u64 {
            direct.feed(&[0xf8], index * 20_833);
            feed_external_sync_from_host(&[0xf8], index * 20_833);
        }
        assert_eq!(
            host_transport_position(48_000.0, 120.0),
            direct.transport_position(48_000.0, 120.0)
        );
        assert!(host_transport_position(48_000.0, 120.0).is_none());
        assert_eq!(host_external_sync_snapshot(), direct.snapshot());
        direct.feed(&[0xf8], 24 * 20_833);
        feed_external_sync_from_host(&[0xf8], 24 * 20_833);
        for index in 25..=48u64 {
            direct.feed(&[0xf8], index * 20_833);
            feed_external_sync_from_host(&[0xf8], index * 20_833);
        }
        assert_eq!(
            host_transport_position(48_000.0, 120.0),
            direct.transport_position(48_000.0, 120.0)
        );
        assert_eq!(
            host_transport_position(48_000.0, 120.0).unwrap().samples,
            48_000
        );
        assert_eq!(host_external_sync_snapshot(), direct.snapshot());
        // Invalid rates reject identically through both doors.
        for (sample_rate, bpm) in [(0.0, 120.0), (48_000.0, 0.0), (f64::NAN, 120.0), (48_000.0, f64::NAN)] {
            assert_eq!(
                host_transport_position(sample_rate, bpm),
                direct.transport_position(sample_rate, bpm),
                "sample_rate={sample_rate} bpm={bpm}"
            );
            assert!(host_transport_position(sample_rate, bpm).is_none());
        }
        // Timeout transitions are identical: quiet inside the 2 s
        // window, drops running/lock past it.
        let last_us = 48 * 20_833;
        assert_eq!(
            host_poll_external_sync_timeout(last_us + 1_000_000),
            direct.poll_timeout(last_us + 1_000_000)
        );
        assert!(!host_poll_external_sync_timeout(last_us + 1_000_000));
        assert_eq!(
            host_poll_external_sync_timeout(last_us + 3_000_000),
            direct.poll_timeout(last_us + 3_000_000)
        );
        assert!(host_external_sync_snapshot().enabled);
        assert!(!host_external_sync_snapshot().running);
        assert!(!host_external_sync_snapshot().locked);
        assert_eq!(host_transport_position(48_000.0, 120.0), None);
        assert_eq!(host_external_sync_snapshot(), direct.snapshot());
        reset_host_external_sync();
    }

    #[test]
    fn host_poll_timeout_unlocks_stale_clock_lock_via_wrapper() {
        let _guard = crate::tests::native_engine_test_guard();
        reset_host_external_sync();
        configure_host_external_sync(SyncSource::MidiPort(1), SyncProtocol::MidiClock, true, 0x7f, TimecodeLockPreferences::default());
        feed_external_sync_from_host(&[0xfa], 0);
        for index in 1..=24u64 {
            feed_external_sync_from_host(&[0xf8], index * 20_833);
        }
        let locked = host_external_sync_snapshot();
        assert!(locked.enabled && locked.running && locked.locked);
        assert!(host_transport_position(48_000.0, 120.0).is_some());
        let last_us = 24 * 20_833;
        assert!(!host_poll_external_sync_timeout(last_us + 1_000_000));
        assert!(host_external_sync_snapshot().locked);
        assert!(host_poll_external_sync_timeout(last_us + 3_000_000));
        let stale = host_external_sync_snapshot();
        assert!(stale.enabled && !stale.running && !stale.locked, "{stale:?}");
        assert_eq!(host_transport_position(48_000.0, 120.0), None);
        // Already timed out: a second poll is a quiet no-op.
        assert!(!host_poll_external_sync_timeout(last_us + 4_000_000));
        reset_host_external_sync();
    }
