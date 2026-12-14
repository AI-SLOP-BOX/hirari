impl HirariCore {
    pub fn push_midi_monitor_event(
        &self,
        timestamp: u64,
        status: u8,
        data1: u8,
        data2: u8,
    ) -> bool {
        if status & 0x80 == 0 || data1 > 127 || data2 > 127 {
            return false;
        }
        self.midi_monitor
            .lock()
            .map(|mut m| {
                m.push(crate::midi_monitor::MidiMonitorEvent {
                    timestamp,
                    status,
                    data1,
                    data2,
                })
            })
            .is_ok()
    }
    pub fn clear_midi_monitor(&self) {
        if let Ok(mut m) = self.midi_monitor.lock() {
            m.clear();
        }
    }
    pub fn midi_monitor_json(&self, count: usize) -> String {
        self.midi_monitor
            .lock()
            .map(|m| {
                serde_json::json!({"ok":true,"events":m.snapshot(count.min(4096))}).to_string()
            })
            .unwrap_or_else(|_| "{\"ok\":false}".to_owned())
    }
    /// Returns silent sample ranges without modifying the project or audio.
    pub fn detect_silence(&self, samples: &[f32], threshold: f32, min_length: usize) -> String {
        let ranges = crate::silence_detector::detect_silence(samples, threshold, min_length);
        serde_json::json!({
            "ok": true,
            "operation": "detect_silence",
            "threshold": threshold,
            "min_length": min_length,
            "ranges": ranges.into_iter().map(|range| serde_json::json!({"start": range.start, "length": range.length})).collect::<Vec<_>>(),
        }).to_string()
    }

    /// Adds a canonical chord-track event for composition and arrangement clients.
    pub fn add_chord_event(&self, tick: u64, root: u8, intervals: Vec<u8>, name: &str) -> bool {
        if name.trim().is_empty() || intervals.iter().any(|interval| *interval > 127) {
            return false;
        }
        let before = self
            .chord_track
            .lock()
            .map(|track| track.clone())
            .unwrap_or_default();
        let Ok(mut track) = self.chord_track.lock() else {
            return false;
        };
        track.push(crate::harmonic::ChordEvent {
            tick,
            root: root.min(127),
            intervals,
            name: name.chars().take(128).collect(),
        });
        track.sort_by_key(|event| event.tick);
        let after = track.clone();
        drop(track);
        self.record_chord_snapshot(before, after);
        true
    }

    /// Adds a chord-track event, replacing any event already at `tick`,
    /// as one chord-history entry (one undo step). Mirrors
    /// `HarmonicOrchestrator::try_add_chord` replace-at-tick semantics so
    /// re-adding at the playhead corrects the symbol instead of stacking
    /// a duplicate the follow lookup would resolve ambiguously.
    pub fn upsert_chord_event(&self, tick: u64, root: u8, intervals: Vec<u8>, name: &str) -> bool {
        if name.trim().is_empty() || intervals.iter().any(|interval| *interval > 127) {
            return false;
        }
        let Ok(mut track) = self.chord_track.lock() else {
            return false;
        };
        let before = track.clone();
        track.retain(|event| event.tick != tick);
        track.push(crate::harmonic::ChordEvent {
            tick,
            root: root.min(127),
            intervals,
            name: name.chars().take(128).collect(),
        });
        track.sort_by_key(|event| event.tick);
        let after = track.clone();
        drop(track);
        self.record_chord_snapshot(before, after);
        true
    }

    /// Moves the chord event at `old_tick` to `new_tick`, preserving its
    /// root/intervals/name, as one chord-history entry (one undo step).
    /// Moving onto an occupied tick replaces that event, mirroring
    /// `upsert_chord_event` replace-at-tick semantics. Returns false —
    /// without touching the track or history — when no event sits at
    /// `old_tick`; moving to the same tick is a true no-op.
    pub fn move_chord_event(&self, old_tick: u64, new_tick: u64) -> bool {
        let Ok(mut track) = self.chord_track.lock() else {
            return false;
        };
        let before = track.clone();
        let Some(position) = track.iter().position(|event| event.tick == old_tick) else {
            return false;
        };
        let mut moved = track.remove(position);
        moved.tick = new_tick;
        track.retain(|event| event.tick != new_tick);
        track.push(moved);
        track.sort_by_key(|event| event.tick);
        let after = track.clone();
        drop(track);
        self.record_chord_snapshot(before, after);
        true
    }

    /// Merges many chord events in one chord-history entry
    /// (batch 505, for MusicXML harmony import): upsert by tick
    /// (later events in the batch win same-tick ties), invalid
    /// rows (empty name, interval > 127) skipped. Returns false
    /// only on a poisoned lock.
    pub fn merge_chord_events(&self, events: Vec<crate::harmonic::ChordEvent>) -> bool {
        let Ok(mut track) = self.chord_track.lock() else {
            return false;
        };
        let before = track.clone();
        let mut incoming_ticks = std::collections::HashSet::new();
        let mut accepted: Vec<crate::harmonic::ChordEvent> = Vec::new();
        for event in events {
            if event.name.trim().is_empty() || event.intervals.iter().any(|i| *i > 127) {
                continue;
            }
            if !incoming_ticks.insert(event.tick) {
                accepted.retain(|existing| existing.tick != event.tick);
            }
            accepted.push(crate::harmonic::ChordEvent {
                tick: event.tick,
                root: event.root.min(127),
                intervals: event.intervals,
                name: event.name.chars().take(128).collect(),
            });
        }
        if accepted.is_empty() {
            return true;
        }
        track.retain(|event| !incoming_ticks.contains(&event.tick));
        track.extend(accepted);
        track.sort_by_key(|event| event.tick);
        let after = track.clone();
        drop(track);
        self.record_chord_snapshot(before, after);
        true
    }

    pub fn chord_track_json(&self) -> String {
        let track = self
            .chord_track
            .lock()
            .map(|events| events.clone())
            .unwrap_or_default();
        serde_json::to_string(&track).unwrap_or_else(|_| "[]".to_owned())
    }

    /// Trims the oldest chord-history entries down to `cap`. Chord
    /// entries are all stamped `depth_after: 0` and consumed one at a
    /// time by the depth-0 pop path, so — unlike markers — there is
    /// no bundled group to keep atomic and the oldest entries drain
    /// freely.
    fn trim_chord_history_to_cap(history: &mut Vec<crate::ChordHistoryEntry>, cap: usize) {
        if history.len() > cap {
            let excess = history.len() - cap;
            history.drain(..excess);
        }
    }

    fn record_chord_snapshot(
        &self,
        before: Vec<crate::harmonic::ChordEvent>,
        after: Vec<crate::harmonic::ChordEvent>,
    ) {
        if before == after {
            return;
        }
        // Bound the stack by the live undo-depth preference (the
        // native manager's cap: persisted `undo_max_depth` clamped to
        // 8..=1024, default 128 with no engine) so full-table
        // snapshots cannot accumulate without bound. Chord redo
        // needs no trim of its own: recording clears it, and it only
        // regrows by undo pops moving entries out of this capped
        // history, so it can never exceed the history it came from.
        let cap = self.undo_max_depth();
        // Poison parity (round-35 P3, mirroring batch 410 markers):
        // a poisoned history lock drops the snapshot WITHOUT
        // clearing redo.
        let recorded = if let Ok(mut history) = self.chord_history.lock() {
            history.push(crate::ChordHistoryEntry {
                depth_after: 0,
                before,
                after,
            });
            Self::trim_chord_history_to_cap(&mut history, cap);
            true
        } else {
            false
        };
        if !recorded {
            return;
        }
        if let Ok(mut redo) = self.chord_redo_history.lock() {
            redo.clear();
        }
    }

    pub fn remove_chord_events_range(&self, start_tick: u64, end_tick: u64) -> usize {
        let Ok(mut track) = self.chord_track.lock() else {
            return 0;
        };
        let before = track.clone();
        let old_len = track.len();
        track.retain(|event| event.tick < start_tick || event.tick > end_tick);
        let after = track.clone();
        drop(track);
        self.record_chord_snapshot(before, after);
        old_len.saturating_sub(
            self.chord_track
                .lock()
                .map(|track| track.len())
                .unwrap_or(old_len),
        )
    }

    pub fn clear_chord_track(&self) -> usize {
        let Ok(mut track) = self.chord_track.lock() else {
            return 0;
        };
        let before = track.clone();
        let removed = track.len();
        track.clear();
        let after = track.clone();
        drop(track);
        self.record_chord_snapshot(before, after);
        removed
    }

    // --- Chord-track follow (apply-on-demand, v1) ---
    //
    // A track opts in with `set_track_chord_follow`; the opt-in is
    // persisted on the document track (`ProjectTrack::follow_chord_track`,
    // skip-if-false) via the sorted mirror table below, overlaid at save
    // and restored with native-id remapping at load. Follow is NOT live
    // playback harmonization: nothing re-voices notes while the transport
    // runs. `apply_chord_follow_to_track` snaps the track's already
    // written notes onto the active chord, in one native undo step,
    // mirroring `apply_groove_to_track_midi`; `apply_chord_follow_to_midi_range`
    // snaps only the notes overlapping `[start_sample, end_sample)`,
    // mirroring `apply_groove_to_midi_range`.

    fn chord_follow_track_exists(&self, track_id: u32) -> bool {
        if track_id == 0 {
            return false;
        }
        let Ok(layout) =
            serde_json::from_str::<serde_json::Value>(&self.get_project_layout_json())
        else {
            return false;
        };
        layout.as_array().is_some_and(|tracks| {
            tracks.iter().any(|track| {
                track.get("id").and_then(serde_json::Value::as_u64)
                    == Some(u64::from(track_id))
            })
        })
    }

    pub fn chord_follow_tracks_json(&self) -> String {
        self.chord_follow_tracks
            .lock()
            .ok()
            .and_then(|rows| serde_json::to_string(&*rows).ok())
            .unwrap_or_else(|| "[]".to_owned())
    }

    /// Restores the follower table from document tracks at load/rollback
    /// time. Rows are canonicalized to sorted, unique, follow=true rows.
    pub fn restore_chord_follow_tracks_json(&self, snapshot: &str) -> bool {
        let Ok(mut rows) =
            serde_json::from_str::<Vec<crate::project_contracts::TrackChordFollowContract>>(
                snapshot,
            )
        else {
            return false;
        };
        if rows.len() > 4096 {
            return false;
        }
        let mut ids = HashSet::new();
        if rows
            .iter()
            .any(|row| row.validate().is_err() || !ids.insert(row.track_id))
        {
            return false;
        }
        rows.retain(|row| row.follow_chord_track);
        rows.sort_by_key(|row| row.track_id);
        let Ok(mut current) = self.chord_follow_tracks.lock() else {
            return false;
        };
        *current = rows;
        true
    }

    pub fn track_chord_follow(&self, track_id: u32) -> bool {
        self.chord_follow_tracks.lock().is_ok_and(|rows| {
            rows.iter()
                .any(|row| row.track_id == track_id && row.follow_chord_track)
        })
    }

    fn set_track_chord_follow_checked(
        &self,
        track_id: u32,
        follow: bool,
    ) -> Result<(), &'static str> {
        if track_id == 0 {
            return Err("invalid_track_id");
        }
        if !self.chord_follow_track_exists(track_id) {
            return Err("track_not_found");
        }
        let Ok(mut rows) = self.chord_follow_tracks.lock() else {
            return Err("chord_follow_state_unavailable");
        };
        rows.retain(|row| row.track_id != track_id);
        if follow {
            rows.push(crate::project_contracts::TrackChordFollowContract {
                track_id,
                follow_chord_track: true,
            });
            rows.sort_by_key(|row| row.track_id);
        }
        Ok(())
    }

    pub fn set_track_chord_follow(&self, track_id: u32, follow: bool) -> bool {
        self.set_track_chord_follow_checked(track_id, follow).is_ok()
    }

    pub fn set_track_chord_follow_diagnostic_json(
        &self,
        track_id: u32,
        follow: bool,
    ) -> String {
        match self.set_track_chord_follow_checked(track_id, follow) {
            Ok(()) => serde_json::json!({
                "ok": true,
                "operation": "set_track_chord_follow",
                "track_id": track_id,
                "follow_chord_track": follow,
            })
            .to_string(),
            Err(code) => serde_json::json!({
                "ok": false,
                "code": code,
                "retryable": false,
                "track_id": track_id,
            })
            .to_string(),
        }
    }

    fn apply_chord_follow_counts(
        &self,
        track_id: u32,
        range: Option<(u64, u64)>,
    ) -> Result<(usize, usize), &'static str> {
        if track_id == 0 {
            return Err("invalid_track_id");
        }
        if range.is_some_and(|(start, end)| start >= end) {
            return Err("invalid_chord_follow_range");
        }
        if !self.chord_follow_track_exists(track_id) {
            return Err("track_not_found");
        }
        let mut chords = self
            .chord_track
            .lock()
            .map_err(|_| "chord_track_unavailable")?
            .clone();
        if chords.is_empty() {
            return Err("no_chord_track_events");
        }
        chords.sort_by_key(|event| event.tick);
        // Exact `HarmonicOrchestrator::follow_chord_track` candidate
        // semantics, adapted note-by-note: the active chord is the last
        // event at or before the note tick (960 PPQN, matching the
        // piano-roll insert), candidates are the chord tones in the
        // root octave +/- one octave, and the nearest candidate wins
        // (first minimum on ties). Notes before the first chord, or
        // under a chord with no intervals, are left unchanged. There is
        // no per-track lock field to refuse on (locks are per-region,
        // and the groove-apply precedent transforms scheduled notes
        // without a lock check).
        let ppqn = crate::project_contracts::GROOVE_TICKS_PER_BEAT as f64;
        let matched = std::cell::Cell::new(0usize);
        let changed = std::cell::Cell::new(0usize);
        let applied = self.transform_scheduled_midi_notes(|notes| {
            for note in notes.iter_mut().filter(|note| {
                note.track_id == track_id
                    && range.is_none_or(|(start, end)| {
                        note.start_sample < end
                            && note.start_sample.saturating_add(note.length_samples) > start
                    })
            }) {
                matched.set(matched.get() + 1);
                let tick = self.samples_to_beats(note.start_sample) * ppqn;
                if !tick.is_finite() || tick < 0.0 || tick > u64::MAX as f64 {
                    return false;
                }
                let tick = tick.round() as u64;
                let Some(chord) = chords.iter().rev().find(|event| event.tick <= tick)
                else {
                    continue;
                };
                if chord.intervals.is_empty() {
                    continue;
                }
                let mut candidates = Vec::with_capacity(chord.intervals.len() * 3);
                for octave in -1i16..=1 {
                    for interval in &chord.intervals {
                        let candidate = i16::from(chord.root)
                            + i16::from(*interval % 128)
                            + octave * 12;
                        if (0..=127).contains(&candidate) {
                            candidates.push(candidate as u8);
                        }
                    }
                }
                let Some(nearest) = candidates.into_iter().min_by_key(|candidate| {
                    (i16::from(*candidate) - i16::from(note.pitch)).abs()
                }) else {
                    continue;
                };
                if nearest != note.pitch {
                    changed.set(changed.get() + 1);
                    note.pitch = nearest;
                }
            }
            true
        });
        if !applied {
            return Err("scheduled_midi_chord_follow_rejected");
        }
        Ok((matched.get(), changed.get()))
    }

    /// Snaps every scheduled note of one track onto the active chord
    /// tone in one native undo step (apply-on-demand; see the section
    /// note above). Succeeds as a no-op when the track has no notes.
    pub fn apply_chord_follow_to_track(&self, track_id: u32) -> bool {
        self.apply_chord_follow_counts(track_id, None).is_ok()
    }

    pub fn apply_chord_follow_to_track_diagnostic_json(&self, track_id: u32) -> String {
        match self.apply_chord_follow_counts(track_id, None) {
            Ok((matched, changed)) => serde_json::json!({
                "ok": true,
                "operation": "apply_chord_follow_to_track",
                "track_id": track_id,
                "matched": matched,
                "changed": changed,
            })
            .to_string(),
            Err(code) => serde_json::json!({
                "ok": false,
                "code": code,
                "retryable": false,
                "track_id": track_id,
            })
            .to_string(),
        }
    }

    /// Snaps the scheduled notes of one track overlapping
    /// `[start_sample, end_sample)` onto the active chord tone in one
    /// native undo step (the range form of
    /// `apply_chord_follow_to_track`; notes outside the range
    /// keep their pitches). Succeeds as a no-op when no note of the
    /// track overlaps the range; an empty or inverted range refuses.
    pub fn apply_chord_follow_to_midi_range(
        &self,
        track_id: u32,
        start_sample: u64,
        end_sample: u64,
    ) -> bool {
        self.apply_chord_follow_counts(track_id, Some((start_sample, end_sample)))
            .is_ok()
    }

    pub fn apply_chord_follow_to_midi_range_diagnostic_json(
        &self,
        track_id: u32,
        start_sample: u64,
        end_sample: u64,
    ) -> String {
        match self.apply_chord_follow_counts(track_id, Some((start_sample, end_sample))) {
            Ok((matched, changed)) => serde_json::json!({
                "ok": true,
                "operation": "apply_chord_follow_midi_range",
                "track_id": track_id,
                "start_sample": start_sample,
                "end_sample": end_sample,
                "matched": matched,
                "changed": changed,
            })
            .to_string(),
            Err(code) => serde_json::json!({
                "ok": false,
                "code": code,
                "retryable": false,
                "track_id": track_id,
                "start_sample": start_sample,
                "end_sample": end_sample,
            })
            .to_string(),
        }
    }

    fn region_diagnostic<F>(&self, op: &str, tid: u32, rid: u32, valid: bool, apply: F) -> String
    where
        F: FnOnce(&crate::AudioEngine) -> bool,
    {
        if tid == 0 || rid == 0 {
            let result = crate::bridge_error::BridgeError::new(
                "invalid_region_target",
                "track and region ids must be non-zero",
            )
            .object(format!("track:{tid}/region:{rid}"))
            .at_generation(self.project_generation());
            return serde_json::to_string(&result)
                .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned());
        }
        if !valid {
            let result = crate::bridge_error::BridgeError::new(
                "invalid_region_value",
                format!("{op} received an invalid value"),
            )
            .object(format!("track:{tid}/region:{rid}"))
            .at_generation(self.project_generation());
            return serde_json::to_string(&result)
                .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned());
        }
        let Some(engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        let result = if apply(engine) {
            return format!(
                "{{\"ok\":true,\"operation\":\"{op}\",\"track_id\":{tid},\"region_id\":{rid}}}"
            );
        } else {
            crate::bridge_error::BridgeError::new(
                "region_not_found_or_rejected",
                format!("{op} was rejected"),
            )
            .object(format!("track:{tid}/region:{rid}"))
            .at_generation(self.project_generation())
        };
        serde_json::to_string(&result)
            .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }

    pub fn move_region_diagnostic_json(&self, tid: u32, rid: u32, start: f64) -> String {
        self.region_diagnostic(
            "move_region",
            tid,
            rid,
            start.is_finite() && start >= 0.0,
            |e| e.move_region(tid, rid, self.beats_to_samples(start) as f64),
        )
    }

    pub fn move_region_sync_group_diagnostic_json(&self, tid: u32, rid: u32, start: f64) -> String {
        self.region_diagnostic("move_region_sync_group", tid, rid, start.is_finite() && start >= 0.0, |engine| {
            engine.move_region_sync_group(tid, rid, self.beats_to_samples(start) as f64)
        })
    }

    pub fn split_region_diagnostic_json(&self, tid: u32, rid: u32, beat: f64) -> String {
        self.region_diagnostic(
            "split_region",
            tid,
            rid,
            beat.is_finite() && beat > 0.0,
            |e| e.split_region(tid, rid, self.beats_to_samples(beat) as f64),
        )
    }

    pub fn set_region_gain_diagnostic_json(&self, tid: u32, rid: u32, gain: f32) -> String {
        self.region_diagnostic(
            "set_region_gain",
            tid,
            rid,
            gain.is_finite() && (-24.0..=24.0).contains(&gain),
            |e| e.set_region_gain(tid, rid, gain),
        )
    }

    pub fn set_region_reverse_diagnostic_json(&self, tid: u32, rid: u32, reverse: bool) -> String {
        self.region_diagnostic("set_region_reverse", tid, rid, true, |e| {
            e.set_region_reverse(tid, rid, reverse)
        })
    }

    pub fn set_region_sync_group_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        group: u32,
    ) -> String {
        self.region_diagnostic("set_region_sync_group", tid, rid, true, |e| {
            e.set_region_sync_group(tid, rid, group)
        })
    }

    pub fn set_region_muted_diagnostic_json(&self, tid: u32, rid: u32, muted: bool) -> String {
        self.region_diagnostic("set_region_muted", tid, rid, true, |e| {
            e.set_region_muted(tid, rid, muted)
        })
    }

    pub fn set_region_fades_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        fade_in: f32,
        fade_out: f32,
    ) -> String {
        let valid = fade_in.is_finite()
            && fade_out.is_finite()
            && (0.0..=1.0).contains(&fade_in)
            && (0.0..=1.0).contains(&fade_out);
        self.region_diagnostic("set_region_fades", tid, rid, valid, |e| {
            e.set_region_fades(tid, rid, fade_in, fade_out)
        })
    }

    pub fn set_region_fade_shapes_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        fade_in_shape: u8,
        fade_out_shape: u8,
    ) -> String {
        let valid = fade_in_shape <= 3 && fade_out_shape <= 3;
        self.region_diagnostic("set_region_fade_shapes", tid, rid, valid, |e| {
            e.set_region_fade_shapes(tid, rid, fade_in_shape, fade_out_shape)
        })
    }

    pub fn set_region_trim_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        start: f32,
        end: f32,
    ) -> String {
        let valid = start.is_finite()
            && end.is_finite()
            && (0.0..=1.0).contains(&start)
            && (0.0..=1.0).contains(&end)
            && start < end;
        self.region_diagnostic("set_region_trim", tid, rid, valid, |e| {
            e.set_region_trim(tid, rid, start, end)
        })
    }

    pub fn set_region_warp_ratio_diagnostic_json(&self, tid: u32, rid: u32, ratio: f64) -> String {
        self.region_diagnostic(
            "set_region_warp_ratio",
            tid,
            rid,
            ratio.is_finite() && (0.25..=4.0).contains(&ratio),
            |e| e.set_region_warp_ratio(tid, rid, ratio),
        )
    }

    pub fn set_region_pitch_diagnostic_json(&self, tid: u32, rid: u32, semitones: f32) -> String {
        self.region_diagnostic(
            "set_region_pitch",
            tid,
            rid,
            semitones.is_finite() && (-48.0..=48.0).contains(&semitones),
            |e| e.set_region_pitch_semitones(tid, rid, semitones),
        )
    }

    pub fn set_region_loop_diagnostic_json(&self, tid: u32, rid: u32, count: u32) -> String {
        self.region_diagnostic(
            "set_region_loop_count",
            tid,
            rid,
            (1..=1024).contains(&count),
            |e| e.set_region_loop_count(tid, rid, count),
        )
    }

    pub fn request_video_frame_diagnostic_json(&self, seconds: f64) -> String {
        if !seconds.is_finite() || seconds < 0.0 {
            let result = crate::bridge_error::BridgeError::new(
                "invalid_video_position",
                "video position must be finite and non-negative",
            );
            return serde_json::to_string(&result)
                .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned());
        }
        let Some(engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        let result = if engine.request_video_frame(seconds) {
            return format!(
                "{{\"ok\":true,\"operation\":\"request_video_frame\",\"seconds\":{seconds}}}"
            );
        } else {
            crate::bridge_error::BridgeError::new(
                "video_request_rejected",
                "video frame request was rejected",
            )
        };
        serde_json::to_string(&result)
            .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }

    pub fn load_video_diagnostic_json(&self, path: &str) -> String {
        let path = std::path::Path::new(path);
        if path.as_os_str().is_empty() || path.to_string_lossy().contains('\0') {
            let result = crate::bridge_error::BridgeError::new(
                "invalid_video_path",
                "video path is empty or invalid",
            );
            return serde_json::to_string(&result)
                .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned());
        }
        if !path.is_file() {
            let result = crate::bridge_error::BridgeError::new(
                "video_not_found",
                "video path does not refer to a regular file",
            )
            .retryable(true);
            return serde_json::to_string(&result)
                .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned());
        }
        if self.engine_none() {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        }
        let result = if crate::video_system::video_service()
            .load_video(path.to_string_lossy().as_ref())
        {
            return "{\"ok\":true,\"operation\":\"load_video\"}".to_owned();
        } else {
            crate::bridge_error::BridgeError::new(
                "video_load_rejected",
                "video loading was rejected",
            )
        };
        serde_json::to_string(&result)
            .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }

    fn track_diagnostic<F>(&self, op: &str, tid: u32, valid: bool, apply: F) -> String
    where
        F: FnOnce(&crate::AudioEngine) -> bool,
    {
        if tid == 0 || !valid {
            let result = crate::bridge_error::BridgeError::new(
                "invalid_track_command",
                format!("{op} received an invalid target or value"),
            )
            .object(format!("track:{tid}"))
            .at_generation(self.project_generation());
            return serde_json::to_string(&result)
                .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned());
        }
        let Some(engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        let result = if apply(engine) {
            return format!("{{\"ok\":true,\"operation\":\"{op}\",\"track_id\":{tid}}}");
        } else {
            crate::bridge_error::BridgeError::new(
                "track_not_found_or_rejected",
                format!("{op} was rejected"),
            )
            .object(format!("track:{tid}"))
            .at_generation(self.project_generation())
        };
        serde_json::to_string(&result)
            .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }

    pub fn set_spatial_position_diagnostic_json(&self, tid: u32, x: f32, y: f32, z: f32) -> String {
        let valid = x.is_finite()
            && y.is_finite()
            && z.is_finite()
            && (-1.0..=1.0).contains(&x)
            && (-1.0..=1.0).contains(&y)
            && (-1.0..=1.0).contains(&z);
        self.track_diagnostic("set_spatial_position", tid, valid, |e| {
            e.set_spatial_position(tid, x, y, z)
        })
    }

    pub fn set_track_armed_diagnostic_json(&self, tid: u32, armed: bool) -> String {
        self.track_diagnostic("set_track_armed", tid, true, |e| {
            e.set_track_armed(tid, armed)
        })
    }

    pub fn set_phase_invert_diagnostic_json(&self, tid: u32, inverted: bool) -> String {
        self.track_diagnostic("set_phase_invert", tid, true, |e| {
            e.set_phase_invert(tid, inverted)
        })
    }

    pub fn set_track_eq_diagnostic_json(
        &self,
        tid: u32,
        low_gain: f32,
        low_cut: f32,
        high_gain: f32,
        high_cut: f32,
    ) -> String {
        let valid = [low_gain, low_cut, high_gain, high_cut]
            .iter()
            .all(|value| value.is_finite())
            && (-24.0..=24.0).contains(&low_gain)
            && (0.0..=1.0).contains(&low_cut)
            && (-24.0..=24.0).contains(&high_gain)
            && (0.0..=1.0).contains(&high_cut);
        if tid == 0 || !valid {
            return serde_json::to_string(
                &crate::bridge_error::BridgeError::new(
                    "invalid_track_command",
                    "set_track_eq received an invalid target or value",
                )
                .object(format!("track:{tid}"))
                .at_generation(self.project_generation()),
            )
            .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned());
        }
        let Some(engine) = self.engine_opt() else {
            return serde_json::to_string(
                &crate::bridge_error::BridgeError::new(
                    "engine_unavailable",
                    "audio engine unavailable",
                )
                .retryable(true),
            )
            .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned());
        };
        if engine.set_track_eq(tid, low_gain, low_cut, high_gain, high_cut) {
            format!("{{\"ok\":true,\"operation\":\"set_track_eq\",\"track_id\":{tid}}}")
        } else {
            serde_json::to_string(
                &crate::bridge_error::BridgeError::new(
                    "track_not_found_or_rejected",
                    "set_track_eq was rejected",
                )
                .object(format!("track:{tid}"))
                .at_generation(self.project_generation()),
            )
            .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
        }
    }
}
