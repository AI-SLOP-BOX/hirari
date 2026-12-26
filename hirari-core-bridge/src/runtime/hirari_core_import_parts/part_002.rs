

impl HirariCore {


    fn tempo_map_matches(&self, expected: &[crate::project_contracts::TempoEventContract]) -> bool {
        let packed = self.tempo_read_events();
        if !packed.len().is_multiple_of(3) {
            return false;
        }
        let actual = packed
            .as_chunks::<3>()
            .0
            .iter()
            .map(|event| (event[0], event[1], event[2] != 0.0))
            .collect::<Vec<_>>();
        // A file whose first tempo event is above beat 0 keeps the
        // project's beat-0 event, so allow exactly that one extra.
        let first_beat = expected.first().map(|event| event.beat).unwrap_or(0.0);
        let allowance = usize::from(first_beat > 0.0);
        if actual.len() > expected.len().saturating_add(allowance) {
            return false;
        }
        expected.iter().all(|event| {
            actual.iter().any(|(beat, bpm, ramp)| {
                (beat - event.beat).abs() < 1.0e-3
                    && (bpm - event.bpm).abs() < 1.0e-2
                    && *ramp == event.ramp
            })
        })
    }

    /// Signature-map counterpart of [`Self::replace_tempo_map`]: the
    /// whole list is cleared and rewritten as one recorded action, so
    /// undo restores the prior signatures (an empty prior list restores
    /// by clearing back to the map's default signature).
    fn replace_signature_map(
        &self,
        map: &[crate::project_contracts::TimeSignatureEventContract],
    ) -> bool {
        let Some(h) = self.import_tempo_handles() else {
            return false;
        };
        if !h.sample_rate.is_finite() || h.sample_rate <= 0.0 {
            return false;
        }
        fn apply_signatures(h: EditHandles, signatures: &[SignatureEvent]) {
            // Replay must pass the map's CURRENT recorded rate, not the
            // `h.sample_rate` captured at import time: after a sample-rate
            // switch rescales the map, the captured rate is stale, and the
            // FFI mutator would convert beats at that stale rate (wrong
            // anchors) AND store it as the map's rate authority,
            // re-poisoning every later rescale (round-23 audit, cf. the
            // tempo-module `apply_signature`). Beats are rate-independent,
            // so no sample-position conversion is needed here -- the FFI
            // converts beat -> sample at the passed rate. The initial
            // application and the abort restore below go through this same
            // helper, where the replay rate coincides with the live rate
            // (or the map's recorded authority when one exists).
            let rate = replay_sample_rate(h);
            unsafe {
                crate::tempo::hirari_tempo_map_clear_time_signatures(h.tempo);
                for event in signatures {
                    crate::tempo::hirari_tempo_map_add_time_signature(
                        h.tempo,
                        event.beat,
                        event.numerator,
                        event.denominator,
                        rate,
                    );
                }
            }
        }
        let before = read_signatures(h.tempo);
        let mut after: Vec<SignatureEvent> = map
            .iter()
            .map(|event| SignatureEvent {
                sample_pos: 0,
                numerator: event.numerator,
                denominator: event.denominator,
                beat: event.beat,
            })
            .collect();
        after.sort_by(|left, right| left.beat.total_cmp(&right.beat));
        after.dedup_by(|later, earlier| {
            if beat_notes_match(later.beat, earlier.beat) {
                *earlier = *later;
                true
            } else {
                false
            }
        });
        if after.is_empty()
            || after.iter().any(|event| {
                !event.beat.is_finite()
                    || event.beat < 0.0
                    || event.numerator == 0
                    || event.numerator > 32
                    || !matches!(event.denominator, 1 | 2 | 4 | 8 | 16 | 32)
            })
        {
            return false;
        }
        apply_signatures(h, &after);
        let undo_record = before.clone();
        if record_applied_action(
            h,
            "Import Time Signature Map".to_owned(),
            move || apply_signatures(h, &undo_record),
            move || apply_signatures(h, &after),
            false,
        ) {
            return true;
        }
        // Applied but unrecorded: restore the prior list by hand so the
        // caller's transaction abort sees a clean map.
        apply_signatures(h, &before);
        false
    }

    fn signature_map_matches(
        &self,
        expected: &[crate::project_contracts::TimeSignatureEventContract],
    ) -> bool {
        let packed = self.tempo_read_signatures();
        if !packed.len().is_multiple_of(3) {
            return false;
        }
        let actual = packed
            .as_chunks::<3>()
            .0
            .iter()
            .map(|event| (event[0], event[1], event[2]))
            .collect::<Vec<_>>();
        let first_beat = expected.first().map(|event| event.beat).unwrap_or(0.0);
        let allowance = usize::from(first_beat > 0.0);
        if actual.len() > expected.len().saturating_add(allowance) {
            return false;
        }
        expected.iter().all(|event| {
            actual.iter().any(|(beat, numerator, denominator)| {
                (beat - event.beat).abs() < 1.0e-3
                    && *numerator == f64::from(event.numerator)
                    && *denominator == f64::from(event.denominator)
            })
        })
    }

}
