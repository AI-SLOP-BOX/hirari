

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn converts_clock_and_validates_timecode() {
        assert_eq!(midi_clock_ticks_to_beats(48), 2.0);
        let tc = Timecode {
            hours: 1,
            minutes: 2,
            seconds: 3,
            frames: 12,
            fps: 30,
        };
        assert!(tc.validate().is_ok());
        assert_eq!(tc.frame_index(), 111702);
        assert_eq!(tc.drop_frame_index().unwrap(), 111590);
        assert!(Timecode { frames: 30, ..tc }.validate().is_err());
        let restored = Timecode::from_frame_index(tc.frame_index(), 30).unwrap();
        assert_eq!(restored, tc);
        // from_drop_frame_index now yields a true DF timecode (fps=29)
        // with the same labels; fps=30 non-drop above is unchanged.
        assert_eq!(
            Timecode::from_drop_frame_index(tc.drop_frame_index().unwrap()).unwrap(),
            Timecode { fps: 29, ..tc }
        );
        assert_eq!(tc.mtc_quarter_frame(0).unwrap(), 12);
        assert!(tc.mtc_quarter_frame(8).is_err());
        let mut decoder = MtcDecoder::default();
        let mut decoded = None;
        for part in 0..8 {
            decoded = decoder.push(tc.mtc_quarter_frame(part).unwrap()).unwrap();
        }
        assert_eq!(decoded, Some(tc));
    }
    #[test]
    fn decodes_mmc_transport_commands() {
        assert_eq!(
            decode_mmc(&[0xf0, 0x7f, 0x7f, 0x06, 0x02, 0xf7]),
            Some(MmcCommand::Play)
        );
        assert_eq!(
            decode_mmc(&[0xf0, 0x7f, 0x7f, 0x06, 0x01, 0xf7]),
            Some(MmcCommand::Stop)
        );
        assert_eq!(decode_mmc(&[0xf0, 0x7f, 0x7f, 0x01, 0x02, 0xf7]), None);
        assert_eq!(decode_mmc(&[0xf0, 0x7f, 0x80, 0x06, 0x02, 0xf7]), None);
        assert_eq!(
            decode_mmc(&[0xf0, 0x7f, 0x7f, 0x06, 0x02, 0xf7, 0x00]),
            None
        );
    }

    #[test]
    fn mmc_locate_round_trips_project_cursor_position() {
        let timecode = Timecode {
            hours: 1,
            minutes: 2,
            seconds: 3,
            frames: 12,
            fps: 30,
        };
        let packet = encode_mmc_locate(7, timecode, 25).unwrap();
        assert_eq!(decode_mmc_locate(&packet), Some((7, timecode, 25)));
        assert!(encode_mmc_locate(128, timecode, 0).is_none());
        assert!(encode_mmc_locate(7, timecode, 100).is_none());
    }

    #[test]
    fn routes_mtc_full_frame_and_quarter_frames_to_enabled_ports() {
        let router = MtcOutputRouter {
            destinations: vec![
                MtcDestination {
                    port_id: 9,
                    enabled: true,
                },
                MtcDestination {
                    port_id: 3,
                    enabled: false,
                },
                MtcDestination {
                    port_id: 7,
                    enabled: true,
                },
            ],
            device_id: 0x7f,
            follows_project_time: true,
        };
        let timecode = Timecode {
            hours: 1,
            minutes: 2,
            seconds: 3,
            frames: 12,
            fps: 25,
        };
        let locate = router.locate_messages(timecode).unwrap();
        assert_eq!(
            locate.iter().map(|(port, _)| *port).collect::<Vec<_>>(),
            vec![7, 9]
        );
        assert!(locate
            .iter()
            .all(|(_, bytes)| bytes == &vec![0xf0, 0x7f, 0x7f, 0x01, 0x01, 0x21, 2, 3, 12, 0xf7]));
        assert_eq!(
            router.quarter_frame_messages(timecode, 0).unwrap(),
            vec![(7, [0xf1, 12]), (9, [0xf1, 12])]
        );
        assert!(router.quarter_frame_messages(timecode, 8).is_err());
        assert!(router.validate());
    }

    #[test]
    fn drop_frame_labels_round_trip_and_index_is_continuous() {
        // 00:00:59;29 -> 00:01:00;02 is one real frame (nominal +3).
        let before = Timecode {
            hours: 0,
            minutes: 0,
            seconds: 59,
            frames: 29,
            fps: 29,
        };
        let after = Timecode {
            hours: 0,
            minutes: 1,
            seconds: 0,
            frames: 2,
            fps: 29,
        };
        assert!(before.validate().is_ok() && after.validate().is_ok());
        assert!(before.is_drop_frame() && after.is_drop_frame());
        assert!(!Timecode { fps: 30, ..after }.is_drop_frame());
        assert_eq!(before.frame_index(), 1_799);
        assert_eq!(after.frame_index(), 1_800);
        assert_eq!(after.continuity_index() - before.continuity_index(), 1);
        assert_eq!(before.drop_frame_index().unwrap(), before.frame_index());
        assert_eq!(after.drop_frame_index().unwrap(), after.frame_index());
        // No drop at the ten-minute boundary: 00:09:59;29 -> 00:10:00;00.
        let nine = Timecode { minutes: 9, ..before };
        let ten = Timecode {
            minutes: 10,
            seconds: 0,
            frames: 0,
            fps: 29,
            ..before
        };
        assert_eq!(ten.frame_index() - nine.frame_index(), 1);
        assert_eq!(Timecode::from_frame_index(ten.frame_index(), 29).unwrap(), ten);
        assert_eq!(
            Timecode::from_drop_frame_index(ten.frame_index()).unwrap(),
            ten
        );
        assert_eq!(
            Timecode::from_drop_frame_index(after.frame_index()).unwrap(),
            after
        );
        // Effective rate is true 29.97; 25/30 are untouched.
        assert!((after.effective_frame_rate() - 30_000.0 / 1_001.0).abs() < 1e-12);
        assert_eq!(Timecode { fps: 30, ..after }.effective_frame_rate(), 30.0);
        assert_eq!(Timecode { fps: 25, ..after }.effective_frame_rate(), 25.0);
        // Non-drop 30 keeps its nominal index (byte-identical behaviour).
        let plain30 = Timecode { fps: 30, ..after };
        assert_eq!(plain30.frame_index(), 1_802);
    }

    #[test]
    fn drop_frame_encoder_round_trips_quarter_and_full_frame() {
        let tc = Timecode {
            hours: 1,
            minutes: 2,
            seconds: 3,
            frames: 12,
            fps: 29,
        };
        // Quarter-frame: fps_code(29)=3 in bits 1..2 of part 7
        // (hours=1 contributes no high bit): 0x70 | (3 << 1).
        assert_eq!(tc.mtc_quarter_frame(7).unwrap(), 0x76);
        let mut decoder = MtcDecoder::default();
        let mut decoded = None;
        for part in 0..8 {
            decoded = decoder.push(tc.mtc_quarter_frame(part).unwrap()).unwrap();
        }
        assert_eq!(decoded, Some(tc));
        // Full frame: rate code 3 in bits 5..6 of the hours byte.
        let full = tc.mtc_full_frame(0x7f).unwrap();
        assert_eq!((full[5] >> 5) & 0x03, 3);
        assert_eq!(full[5] & 0x1f, tc.hours);
        // 25/30 encodings are byte-identical to before the DF fix.
        let tc30 = Timecode { fps: 30, ..tc };
        assert_eq!(tc30.mtc_quarter_frame(7).unwrap(), 0x74);
        assert_eq!((tc30.mtc_full_frame(0x7f).unwrap()[5] >> 5) & 0x03, 2);
        let tc25 = Timecode { fps: 25, ..tc };
        assert_eq!(tc25.mtc_quarter_frame(7).unwrap(), 0x72);
        assert_eq!(tc25.mtc_full_frame(0x7f).unwrap()[5], 0x21);
    }

    #[test]
    fn drop_frame_validate_rejects_nonexistent_labels() {
        let df = |hours: u8, minutes: u8, seconds: u8, frames: u8| Timecode {
            hours,
            minutes,
            seconds,
            frames,
            fps: 29,
        };
        // Valid across minute boundaries: last frame before a drop,
        // first label after a drop, and `;00`/`;01` at ten-minute
        // boundaries (including inside a later hour) where no drop is.
        for tc in [
            df(0, 0, 59, 29),
            df(0, 1, 0, 2),
            df(0, 10, 0, 0),
            df(0, 10, 0, 1),
            df(1, 10, 0, 0),
            df(0, 0, 0, 0),
            df(0, 0, 0, 1),
            df(0, 9, 59, 29),
            df(0, 1, 1, 0),
            df(0, 1, 1, 1),
        ] {
            assert!(tc.validate().is_ok(), "expected valid: {tc:?}");
        }
        // Nonexistent: `;00`/`;01` at second 0 of a dropped minute.
        for tc in [
            df(0, 1, 0, 0),
            df(0, 1, 0, 1),
            df(0, 9, 0, 1),
            df(0, 9, 0, 0),
            df(1, 1, 0, 0),
            df(0, 59, 0, 1),
        ] {
            assert!(tc.validate().is_err(), "expected invalid: {tc:?}");
        }
        // Those invalid labels are exactly the colliding ones: the
        // DF-corrected index of `00:01:00;00`/`;01` equals the valid
        // `00:00:59;28`/`;29` indexes respectively.
        assert_eq!(df(0, 1, 0, 0).frame_index(), df(0, 0, 59, 28).frame_index());
        assert_eq!(df(0, 1, 0, 1).frame_index(), df(0, 0, 59, 29).frame_index());
        assert_eq!(df(0, 1, 0, 0).continuity_index(), 1_798);
        // Non-drop rates keep `;00`/`;01` at every minute boundary.
        assert!(Timecode { fps: 30, ..df(0, 1, 0, 0) }.validate().is_ok());
        assert!(Timecode { fps: 30, ..df(0, 1, 0, 1) }.validate().is_ok());
        assert!(Timecode { fps: 25, ..df(0, 1, 0, 1) }.validate().is_ok());
        assert!(Timecode { fps: 24, ..df(0, 1, 0, 0) }.validate().is_ok());
    }

    #[test]
    fn encoders_refuse_unknown_fps_and_invalid_drop_frame_labels() {
        // `fps` stays a generic label rate in `validate()` (manual
        // JSON MTC and `from_frame_index` support rates beyond the
        // wire domain; see the index round-trip below), but no
        // encoder may emit a rate that has no MTC wire code.
        let tc48 = Timecode {
            hours: 1,
            minutes: 2,
            seconds: 3,
            frames: 12,
            fps: 48,
        };
        assert!(tc48.validate().is_ok());
        assert_eq!(Timecode::from_frame_index(178_716, 48).unwrap(), tc48);
        for part in 0..8 {
            assert!(tc48.mtc_quarter_frame(part).is_err(), "part {part}");
        }
        assert!(tc48.mtc_full_frame(0x7f).is_err());
        assert!(encode_mmc_locate(7, tc48, 0).is_none());
        let router = MtcOutputRouter {
            destinations: vec![MtcDestination {
                port_id: 7,
                enabled: true,
            }],
            device_id: 0x7f,
            follows_project_time: true,
        };
        assert!(router.locate_messages(tc48).is_err());
        assert!(router.quarter_frame_messages(tc48, 0).is_err());
        assert!(router.quarter_frame_messages(tc48, 7).is_err());
        // fps=0 was already invalid at the label level.
        let tc0 = Timecode { fps: 0, ..tc48 };
        assert!(tc0.validate().is_err());
        assert!(tc0.mtc_full_frame(0x7f).is_err());

        // Nonexistent DF labels are refused by every emit path too
        // (via `validate()`), while the next valid label still emits.
        let bad_df = Timecode {
            hours: 0,
            minutes: 1,
            seconds: 0,
            frames: 0,
            fps: 29,
        };
        for part in 0..8 {
            assert!(bad_df.mtc_quarter_frame(part).is_err(), "part {part}");
        }
        assert!(bad_df.mtc_full_frame(0x7f).is_err());
        assert!(encode_mmc_locate(7, bad_df, 0).is_none());
        assert!(router.locate_messages(bad_df).is_err());
        assert!(router.quarter_frame_messages(bad_df, 0).is_err());
        let good_df = Timecode {
            frames: 2,
            ..bad_df
        };
        assert!(good_df.mtc_quarter_frame(7).is_ok());
        assert_eq!(good_df.mtc_full_frame(0x7f).unwrap()[5] >> 5, 3);
    }

    #[test]
    fn generic_frame_rates_follow_the_shared_timeline_range() {
        // Generic label rates admit the same 1..=240 frame-rate range
        // as the timeline contract, at both entry points: a rate the
        // manual JSON boundary validates must also be reconstructible
        // from its frame index (and vice versa), so the label domain
        // round-trips instead of stopping at an arbitrary 120.
        for fps in [48u8, 120, 121, 240] {
            let tc = Timecode {
                hours: 1,
                minutes: 2,
                seconds: 3,
                frames: 12,
                fps,
            };
            assert!(tc.validate().is_ok(), "fps {fps} must stay admitted");
            let index = (((1u64 * 60 + 2) * 60 + 3) * u64::from(fps)) + 12;
            assert_eq!(tc.frame_index(), index, "fps {fps}");
            assert_eq!(
                Timecode::from_frame_index(index, fps).unwrap(),
                tc,
                "fps {fps} must round-trip through its frame index"
            );
        }
        // Outside the shared range both entry points refuse, leaving
        // the previous in-range behaviour (including fps=120) intact.
        for fps in [0u8, 241, 255] {
            assert!(
                Timecode::from_frame_index(0, fps).is_err(),
                "fps {fps} must be refused by from_frame_index"
            );
            let tc = Timecode {
                hours: 1,
                minutes: 2,
                seconds: 3,
                frames: 12,
                fps,
            };
            assert!(tc.validate().is_err(), "fps {fps} must be refused by validate");
        }
        // The generic range is still not the wire domain: a 240 fps
        // label is valid timecode but has no MTC wire code to emit.
        let tc240 = Timecode {
            hours: 1,
            minutes: 2,
            seconds: 3,
            frames: 12,
            fps: 240,
        };
        assert_eq!(tc240.effective_frame_rate(), 240.0);
        assert!(tc240.mtc_quarter_frame(0).is_err());
        assert!(tc240.mtc_full_frame(0x7f).is_err());
    }

    #[test]
    fn wire_decoder_rejects_invalid_drop_frame_labels_and_recovers() {
        // Raw quarter-frame bytes for a label encoder cannot produce.
        fn raw(frames: u8, seconds: u8, minutes: u8, hours: u8, rate_code: u8) -> [u8; 8] {
            let nibbles = [
                frames & 0x0f,
                (frames >> 4) & 0x0f,
                seconds & 0x0f,
                (seconds >> 4) & 0x0f,
                minutes & 0x0f,
                (minutes >> 4) & 0x0f,
                hours & 0x0f,
                ((hours >> 4) & 0x01) | (rate_code << 1),
            ];
            let mut bytes = [0u8; 8];
            for (part, nibble) in nibbles.iter().enumerate() {
                bytes[part] = ((part as u8) << 4) | nibble;
            }
            bytes
        }
        // Code 3 (drop-frame) `00:01:00;00` and `00:01:00;01` assemble
        // cleanly through part 6 but the completed frame is rejected
        // (the existing invalid-frame path), leaving no partials.
        for frames in [0u8, 1] {
            let mut decoder = MtcDecoder::default();
            let bytes = raw(frames, 0, 1, 0, 3);
            for part in 0..7 {
                assert_eq!(decoder.push(bytes[part as usize]).unwrap(), None);
            }
            assert!(decoder.push(bytes[7]).is_err(), "frames {frames}");
            assert_eq!(decoder.received_parts(), 0);
        }
        // Recovery: the next valid DF frame `00:01:00;02` decodes.
        let valid = Timecode {
            hours: 0,
            minutes: 1,
            seconds: 0,
            frames: 2,
            fps: 29,
        };
        let mut decoder = MtcDecoder::default();
        let mut decoded = None;
        for byte in raw(2, 0, 1, 0, 3) {
            decoded = decoder.push(byte).unwrap();
        }
        assert_eq!(decoded, Some(valid));
        // Valid DF round-trip through the encoder is unchanged.
        let mut decoder = MtcDecoder::default();
        let mut decoded = None;
        for part in 0..8 {
            decoded = decoder.push(valid.mtc_quarter_frame(part).unwrap()).unwrap();
        }
        assert_eq!(decoded, Some(valid));
    }
}
