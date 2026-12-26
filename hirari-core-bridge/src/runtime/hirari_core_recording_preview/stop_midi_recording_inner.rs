

impl HirariCore {
    fn stop_midi_recording_inner(
        &self,
        commit: bool,
    ) -> Result<(usize, Vec<u32>), (&'static str, String)> {
        self.stop_midi_recording_inner_quantized(commit, None)
            .map(|(committed, track_ids, _, _)| (committed, track_ids))
    }

    /// Stop with optional input quantize: `quantize` is
    /// `(grid_beats, strength)` in the piano-roll Q button's units.
    /// Invalid parameters are refused before the take is consumed, so
    /// the session stays active and the caller can retry unquantized.
    /// Valid parameters move the captured starts on the local take
    /// (see [`quantize_midi_recording_notes`]) before the one commit
    /// transaction — quantized takes are still a single undo step.
    /// Returns `(committed_notes, track_ids, quantized, passes)` where
    /// `passes` is the number of cycle passes elapsed (1 without a
    /// cycle); every pass lands in the same single commit transaction.
    fn stop_midi_recording_inner_quantized(
        &self,
        commit: bool,
        quantize: Option<(f32, f32)>,
    ) -> Result<(usize, Vec<u32>, bool, u64), (&'static str, String)> {
        let grid_quantize = match quantize {
            Some((grid_beats, strength)) if commit => {
                let invalid = || {
                    (
                        "midi_recording_quantize_invalid",
                        "MIDI input quantize needs a positive grid and strength in (0, 1]"
                            .to_owned(),
                    )
                };
                if !grid_beats.is_finite()
                    || grid_beats <= 0.0
                    || !strength.is_finite()
                    || strength <= 0.0
                    || strength > 1.0
                {
                    return Err(invalid());
                }
                let grid_samples = self.beats_to_samples(f64::from(grid_beats));
                if grid_samples == 0 {
                    return Err(invalid());
                }
                Some((grid_samples, strength))
            }
            _ => None,
        };
        // Capture whatever is still queued so the final notes played
        // before stop are not stranded in the host queue.
        self.poll_midi_recording();
        let (mut notes, note_passes, track_ids, passes) = {
            let mut slot = self.midi_recording_session.lock().map_err(|_| {
                (
                    "midi_recording_unavailable",
                    "MIDI recording session lock is poisoned".to_owned(),
                )
            })?;
            let Some(session) = slot.as_mut() else {
                return Err((
                    "midi_recording_inactive",
                    "No MIDI recording is active".to_owned(),
                ));
            };
            if !session.active {
                return Err((
                    "midi_recording_inactive",
                    "No MIDI recording is active".to_owned(),
                ));
            }
            session.active = false;
            session.auto_stop_requested = false;
            let stop_host_time = if session.synthetic_host_time {
                session.last_host_time
            } else {
                let now = self.midi_host_time_now();
                if now > 0 {
                    now
                } else {
                    session.last_host_time
                }
            };
            // A synthetic session stops at its last fed note packet's
            // elapsed time, not a recomputation from the raw host-time
            // floor: the floor can carry the live-clock seed (or a
            // foreign real-clock packet drained by the stop poll above)
            // far beyond the synthetic timeline.
            let stop_elapsed = if session.synthetic_host_time {
                session.last_elapsed_samples
            } else {
                session.elapsed_samples(self, stop_host_time)
            };
            let stop_absolute = session.start_sample.saturating_add(stop_elapsed);
            let passes = session.passes_elapsed_at(stop_absolute);
            session.finish_open_notes(stop_absolute);
            session.last_committed_notes = 0;
            session.last_committed_note_passes.clear();
            (
                std::mem::take(&mut session.notes),
                std::mem::take(&mut session.note_passes),
                session.track_ids.clone(),
                passes,
            )
        };
        if !commit || notes.is_empty() {
            return Ok((0, track_ids, false, passes));
        }
        if notes.iter().any(|note| note.validate().is_err()) {
            return Err((
                "midi_recording_notes_invalid",
                "Captured MIDI notes failed validation".to_owned(),
            ));
        }
        // Input quantize moves the local take before the single
        // commit transaction below, so the quantized take lands in
        // the same one undo step as an unquantized one.
        let quantized = match grid_quantize {
            Some((grid_samples, strength)) => {
                if !quantize_midi_recording_notes(&mut notes, grid_samples, strength) {
                    return Err((
                        "midi_recording_quantize_invalid",
                        "Captured MIDI notes could not be quantized".to_owned(),
                    ));
                }
                true
            }
            None => false,
        };
        for &track_id in &track_ids {
            let Some((track_type, locked, frozen, _record_armed)) =
                self.midi_recording_layout_track(track_id)
            else {
                return Err((
                    "midi_recording_track_changed",
                    format!("MIDI recording track {track_id} no longer exists"),
                ));
            };
            if !matches!(track_type.as_str(), "Midi" | "MIDI" | "Instrument") || locked || frozen
            {
                return Err((
                    "midi_recording_track_changed",
                    format!("MIDI recording track {track_id} changed during recording"),
                ));
            }
        }
        let committed = notes.len();
        // Index-aligned by construction (`push_completed` pushes both
        // vecs together; quantize above only moves starts). This is
        // the per-pass partition the MIDI lane-take registration
        // consumes here, before the folded publish below (batch 420):
        // multi-pass commits stamp each note with its pass's take id;
        // the takes themselves register after the commit lands.
        debug_assert_eq!(notes.len(), note_passes.len());
        let lane_plan = self.plan_midi_lane_takes(&notes, &note_passes);
        if let Some((_, mapping)) = &lane_plan {
            for (note, pass) in notes.iter_mut().zip(note_passes.iter()) {
                if let Some(take_id) = mapping.get(&(note.track_id, *pass)) {
                    note.take_id = *take_id;
                }
            }
        }
        // One undo step for the whole take, mirroring the
        // retrospective-insert commit: explicit transaction around a
        // single contract mutation.
        self.begin_undo_transaction("Record MIDI");
        let applied = self.mutate_midi_note_contracts(true, |existing| {
            existing.extend(notes.iter().cloned());
            true
        });
        if !applied {
            let _ = self.abort_undo_transaction();
            return Err((
                "midi_recording_commit_rejected",
                "MIDI recording notes were rejected".to_owned(),
            ));
        }
        if !self.end_undo_transaction() {
            let _ = self.abort_undo_transaction();
            return Err((
                "midi_recording_commit_rejected",
                "MIDI recording undo commit failed".to_owned(),
            ));
        }
        // Lane takes register after the commit lands (batch 420):
        // at the new native depth their comping-history entry bundles
        // with this recording's undo step, so one undo removes the
        // notes and their takes together. Registration failure only
        // warns — the notes stay committed (tagged with unregistered
        // ids, which the future comp filter treats as untagged).
        if let Some((takes, _)) = &lane_plan {
            if !self.register_midi_lane_takes(takes) {
                log::warn!(
                    "MIDI lane takes for committed cycle recording could not be registered; \
                     notes keep their take tags without registry entries"
                );
            }
        }
        if let Ok(mut slot) = self.midi_recording_session.lock() {
            if let Some(session) = slot.as_mut() {
                session.last_committed_notes = committed;
                session.last_committed_note_passes = note_passes;
            }
        }
        Ok((committed, track_ids, quantized, passes))
    }

    /// Stops the active MIDI recording. With `commit` the captured
    /// notes land on the armed track(s) as one undo step; an empty
    /// capture is a no-op success with no undo entry. Without
    /// `commit` the capture is discarded.
    pub fn stop_midi_recording(&self, commit: bool) -> bool {
        self.stop_midi_recording_inner(commit).is_ok()
    }

    /// Stops the active MIDI recording, quantizing the captured
    /// starts to `grid_beats` at `strength` (0, 1] inside the same
    /// single commit/undo step when `commit` is set. Invalid
    /// quantize parameters refuse before the take is consumed.
    pub fn stop_midi_recording_quantized(
        &self,
        commit: bool,
        grid_beats: f32,
        strength: f32,
    ) -> bool {
        self.stop_midi_recording_inner_quantized(commit, Some((grid_beats, strength)))
            .is_ok()
    }

    pub fn stop_midi_recording_quantized_diagnostic_json(
        &self,
        commit: bool,
        grid_beats: f32,
        strength: f32,
    ) -> String {
        match self.stop_midi_recording_inner_quantized(commit, Some((grid_beats, strength))) {
            Ok((committed_notes, track_ids, quantized, passes)) => serde_json::json!({
                "ok": true,
                "operation": "stop_midi_recording",
                "committed_notes": committed_notes,
                "discarded": !commit,
                "quantized": quantized,
                "passes": passes,
                "track_ids": track_ids,
            })
            .to_string(),
            Err((code, message)) => serde_json::json!({
                "ok": false,
                "code": code,
                "message": message,
                "retryable": false,
                "committed_notes": 0,
            })
            .to_string(),
        }
    }

    pub fn stop_midi_recording_diagnostic_json(&self, commit: bool) -> String {
        match self.stop_midi_recording_inner_quantized(commit, None) {
            Ok((committed_notes, track_ids, quantized, passes)) => serde_json::json!({
                "ok": true,
                "operation": "stop_midi_recording",
                "committed_notes": committed_notes,
                "discarded": !commit,
                "quantized": quantized,
                "passes": passes,
                "track_ids": track_ids,
            })
            .to_string(),
            Err((code, message)) => serde_json::json!({
                "ok": false,
                "code": code,
                "message": message,
                "retryable": false,
                "committed_notes": 0,
            })
            .to_string(),
        }
    }
}

#[cfg(test)]
mod recording_prepared_import_tests {
    use super::*;

    // `finish_prepared_recording` (via `keep_recovered_recording`) consumes
    // the prepared path with `take()` on a successful import, leaving
    // `path: None` behind. Re-importing that consumed value used to panic
    // on `expect`; it must now return an error instead. Constructing the
    // consumed state directly is the minimal fixture for that branch (the
    // native import-ticket path to status 1 is covered by the integration
    // recording workflow tests).
    #[test]
    fn punch_point_setter_validates_pair_and_diagnostic_reports() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        // A fresh core carries no punch points (legacy defaults).
        assert_eq!(core.punch_start_sample(), None);
        assert_eq!(core.punch_end_sample(), None);
        assert!(!core.is_punch_enabled());

        // An inverted or empty pair is refused without mutating state,
        // whether or not punch is being enabled.
        assert!(!core.set_punch_points(Some(9_600), Some(4_800), true));
        assert!(!core.set_punch_points(Some(4_800), Some(4_800), false));
        assert_eq!(core.punch_start_sample(), None);
        // An enabled punch needs both points.
        assert!(!core.set_punch_points(Some(4_800), None, true));
        assert!(!core.set_punch_points(None, Some(9_600), true));
        assert!(!core.is_punch_enabled());

        // A disabled punch may carry one draft point.
        assert!(core.set_punch_points(Some(4_800), None, false));
        assert_eq!(core.punch_start_sample(), Some(4_800));
        assert!(!core.is_punch_enabled());

        // The diagnostic twin reports the accepted state like the cycle one.
        let accepted: serde_json::Value = serde_json::from_str(
            &core.set_punch_points_diagnostic_json(Some(4_800), Some(9_600), true),
        )
        .unwrap();
        assert_eq!(accepted["ok"], true);
        assert_eq!(accepted["operation"], "set_punch_points");
        assert_eq!(accepted["enabled"], true);
        assert_eq!(accepted["start_sample"], 4_800);
        assert_eq!(accepted["end_sample"], 9_600);
        assert!(core.is_punch_enabled());

        let refused: serde_json::Value = serde_json::from_str(
            &core.set_punch_points_diagnostic_json(Some(9_600), Some(4_800), true),
        )
        .unwrap();
        assert_eq!(refused["ok"], false);
        assert_eq!(refused["code"], "invalid_punch_range");
        // The refusal left the accepted pair untouched.
        assert_eq!(core.punch_start_sample(), Some(4_800));
        assert_eq!(core.punch_end_sample(), Some(9_600));

        // The plain-sample twin mirrors `set_cycle_range`.
        assert!(core.set_punch_range(100, 200, false));
        assert_eq!(core.punch_start_sample(), Some(100));
        assert_eq!(core.punch_end_sample(), Some(200));
        assert!(!core.is_punch_enabled());

        // A new project clears the locators like the cycle range.
        core.new_project();
        assert_eq!(core.punch_start_sample(), None);
        assert_eq!(core.punch_end_sample(), None);
        assert!(!core.is_punch_enabled());
    }

    #[test]
    fn recording_import_prepared_without_file_returns_err_not_panic() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let prepared = PreparedRecordingRecovery {
            path: None,
            frames: 4096,
            managed_source: None,
        };
        let error = core
            .import_prepared_recording(prepared, 1)
            .expect_err("importing a consumed prepared recording must fail");
        assert!(
            error.to_string().contains("prepared recording has no file (already imported?)"),
            "unexpected error: {error}"
        );
    }
}

#[cfg(test)]
mod midi_recording_tests {
    include!("base_host_time.rs");
    include!("midi_cycle_two_passes_register_lane_takes_without_segments_or_playback.rs");
}
