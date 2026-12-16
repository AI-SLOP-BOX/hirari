/// Source admission for region tempo detection: the shared channel
/// range (`1..=32`) and the `dsp_limits` sample-rate range the tempo
/// estimator itself refuses outside of, plus a non-empty source.
fn tempo_detection_source_valid(channels: u32, sample_rate: f64, sample_count: u64) -> bool {
    (1..=32).contains(&channels)
        && crate::dsp_limits::is_supported_sample_rate(sample_rate)
        && sample_count > 0
}

impl HirariCore {
    pub fn set_playing(&self, p: bool) {
        if let Some(e) = self.engine_opt() {
            let _ = crate::engine_transport::try_set_playing(e, e.get_core(), p);
        }
    }

    pub fn try_set_playing(&self, p: bool) -> bool {
        let changed = self
            .engine_opt()
            .is_some_and(|engine| crate::engine_transport::try_set_playing(engine, engine.get_core(), p));
        if changed {
            self.publish_production_event(if p {
                crate::production_events::ProductionEvent::TransportStarted
            } else {
                crate::production_events::ProductionEvent::TransportStopped
            });
        }
        changed
    }

    pub fn set_playing_diagnostic_json(&self, playing: bool) -> String {
        if self.engine_opt().is_none() {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        }
        if self.try_set_playing(playing) {
            return serde_json::json!({
                "ok": true,
                "operation": "set_playing",
                "playing": playing,
            })
            .to_string();
        }
        serde_json::json!({
            "ok": false,
            "code": "transport_rejected",
            "retryable": true,
            "playing": playing,
        })
        .to_string()
    }
    pub fn set_loop(&self, enabled: bool) {
        if self.recording_preview_active() {
            return;
        }
        if let Some(e) = self.engine_opt() {
            e.set_loop(enabled);
        }
    }

    /// Sets the cycle range in samples. Returns false when the engine is
    /// offline or the range is empty; callers keep their previous brace.
    pub fn set_cycle_range(&self, start_sample: u64, end_sample: u64, enabled: bool) -> bool {
        let Some(engine) = self.engine_opt() else {
            return false;
        };
        if self.recording_preview_active()
            || start_sample >= end_sample
            || !engine.set_cycle_range(start_sample, end_sample, enabled)
        {
            return false;
        }
        engine.mark_project_state_changed();
        true
    }

    pub fn is_loop_enabled(&self) -> bool {
        self.engine_opt()
            .is_some_and(|engine| engine.is_loop_enabled())
    }

    pub fn is_metronome_enabled(&self) -> bool {
        self.engine_opt()
            .is_some_and(|engine| engine.is_metronome_enabled())
    }

    pub fn set_metronome_enabled(&self, enabled: bool) {
        if let Some(e) = self.engine_opt() {
            e.set_metronome_enabled(enabled);
        }
    }

    pub fn cycle_start_sample(&self) -> u64 {
        self.engine_opt()
            .map_or(0, |engine| engine.cycle_start())
    }

    pub fn cycle_end_sample(&self) -> u64 {
        self.engine_opt().map_or(0, |engine| engine.cycle_end())
    }

    pub fn set_loop_diagnostic_json(&self, enabled: bool) -> String {
        if self.recording_preview_active() {
            return "{\"code\":\"recording_active\",\"retryable\":true}".to_owned();
        }
        let Some(engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        engine.set_loop(enabled);
        serde_json::json!({"ok": true, "operation": "set_loop", "enabled": enabled}).to_string()
    }

    pub fn set_metronome_diagnostic_json(&self, enabled: bool) -> String {
        let Some(engine) = self.engine_opt() else {
            return "{\"ok\":false,\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        engine.set_metronome_enabled(enabled);
        serde_json::json!({
            "ok": true,
            "operation": "set_metronome",
            "enabled": engine.is_metronome_enabled(),
        })
        .to_string()
    }

    pub fn set_cycle_range_diagnostic_json(
        &self,
        start_sample: u64,
        end_sample: u64,
        enabled: bool,
    ) -> String {
        let Some(engine) = self.engine_opt() else {
            return "{\"ok\":false,\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        if start_sample >= end_sample || !engine.set_cycle_range(start_sample, end_sample, enabled)
        {
            return serde_json::json!({
                "ok": false,
                "code": "invalid_cycle_range",
                "retryable": false,
                "start_sample": start_sample,
                "end_sample": end_sample,
            })
            .to_string();
        }
        serde_json::json!({
            "ok": true,
            "operation": "set_cycle_range",
            "enabled": enabled,
            "start_sample": start_sample,
            "end_sample": end_sample,
        })
        .to_string()
    }
    /// The project key signature derived from the tonal root/scale —
    /// the single persisted key state (see
    /// `KeySignatureContract::from_tonal_scale`). No separate signature
    /// storage exists, so legacy documents need no migration.
    pub fn key_signature(&self) -> crate::project_contracts::KeySignatureContract {
        crate::project_contracts::KeySignatureContract::from_tonal_scale(
            self.tonal_root(),
            self.tonal_scale_type(),
        )
        .unwrap_or_default()
    }

    /// Sets the project key by signature (fifths `-7..=7`: positive is
    /// sharps, negative flats) and major/minor family. This writes the
    /// same tonal root/scale `set_tonal_scale` writes — the Core copy
    /// first, then the native engine scale when an engine is present,
    /// rolling the Core copy back on engine rejection, mirroring
    /// project loading. Enharmonic signatures sharing a pitch class
    /// (Db major vs C# major) collapse to the canonical spelling the
    /// KEY root names use; see `KeySignatureContract`.
    pub fn set_key_signature(&self, fifths: i8, minor: bool) -> bool {
        let Some(signature) = crate::project_contracts::KeySignatureContract::from_fifths(
            fifths,
            if minor {
                crate::project_contracts::KeySignatureMode::Minor
            } else {
                crate::project_contracts::KeySignatureMode::Major
            },
        ) else {
            return false;
        };
        let (root_pc, scale_type) = signature.to_tonal_scale();
        let previous_root = self.tonal_root();
        let previous_scale = self.tonal_scale_type();
        if !self.set_tonal_scale(i32::from(root_pc), scale_type) {
            return false;
        }
        if let Some(engine) = self.engine_opt() {
            if !engine.set_project_scale(i32::from(root_pc), scale_type as i32) {
                self.set_tonal_scale(previous_root, previous_scale);
                return false;
            }
        }
        true
    }

    pub fn set_key_signature_diagnostic_json(&self, fifths: i32, minor: bool) -> String {
        let Ok(fifths_i8) = i8::try_from(fifths) else {
            return serde_json::json!({
                "ok": false,
                "code": "invalid_key_signature",
                "retryable": false,
                "fifths": fifths,
                "minor": minor,
            })
            .to_string();
        };
        if !self.set_key_signature(fifths_i8, minor) {
            return serde_json::json!({
                "ok": false,
                "code": "invalid_key_signature",
                "retryable": false,
                "fifths": fifths,
                "minor": minor,
            })
            .to_string();
        }
        let signature = self.key_signature();
        serde_json::json!({
            "ok": true,
            "operation": "set_key_signature",
            "fifths": signature.fifths,
            "mode": signature.mode.as_str(),
            "minor": signature.mode.is_minor(),
            "tonic_pc": signature.tonic_pitch_class(),
        })
        .to_string()
    }

    /// Key-signature timeline snapshot (batch 477): canonical
    /// strictly-increasing events, empty when the project uses
    /// the single derived signature everywhere.
    pub fn key_signature_events_json(&self) -> String {
        self.key_signature_events
            .lock()
            .ok()
            .and_then(|events| serde_json::to_string(&*events).ok())
            .unwrap_or_else(|| "[]".to_owned())
    }

    pub(crate) fn key_signature_events_snapshot(
        &self,
    ) -> Vec<crate::project_contracts::KeySignatureEventContract> {
        self.key_signature_events
            .lock()
            .map(|events| events.clone())
            .unwrap_or_default()
    }

    /// Bulk restore for load/rollback hydration (records no
    /// history, like `restore_markers_json`): refuses malformed
    /// payloads, duplicate/non-increasing beats, and >4096 rows.
    pub fn restore_key_signature_events_json(&self, snapshot: &str) -> bool {
        let Ok(mut candidate) =
            serde_json::from_str::<Vec<crate::project_contracts::KeySignatureEventContract>>(
                snapshot,
            )
        else {
            return false;
        };
        if candidate.len() > 4096
            || candidate.iter().any(|event| event.validate().is_err())
        {
            return false;
        }
        candidate.sort_by(|a, b| a.beat.total_cmp(&b.beat));
        if candidate.windows(2).any(|pair| pair[0].beat == pair[1].beat) {
            return false;
        }
        let Ok(mut current) = self.key_signature_events.lock() else {
            return false;
        };
        *current = candidate;
        true
    }

    /// Records one timeline snapshot pair in the key-event
    /// history (batch 483): the marker-history pattern verbatim
    /// (depth_after = native undo depth at record time, same-
    /// depth entries bundle into one undo group, stack capped by
    /// the live undo-depth preference, recording clears redo;
    /// poisoned history lock drops the snapshot without clearing
    /// redo, so a lost record never strands the redo path).
    fn record_key_event_snapshot(
        &self,
        before: Vec<crate::project_contracts::KeySignatureEventContract>,
        after: Vec<crate::project_contracts::KeySignatureEventContract>,
    ) {
        if before == after {
            return;
        }
        let depth_after = self.engine_opt().map_or(0, |e| e.get_undo_count());
        let cap = self.undo_max_depth();
        let recorded = if let Ok(mut history) = self.key_event_history.lock() {
            history.push(crate::KeyEventHistoryEntry {
                depth_after,
                before,
                after,
            });
            if history.len() > cap {
                let excess = history.len() - cap;
                history.drain(..excess);
            }
            true
        } else {
            false
        };
        if !recorded {
            return;
        }
        if let Ok(mut redo) = self.key_event_redo_history.lock() {
            redo.clear();
        }
    }

    /// Upserts one timeline event at `beat` (same-beat replaces),
    /// keeping canonical order. One undo step (batch 483).
    pub fn set_key_signature_event(&self, beat: f64, fifths: i8, minor: bool) -> bool {
        let event = crate::project_contracts::KeySignatureEventContract {
            beat,
            fifths,
            minor,
        };
        if event.validate().is_err() {
            return false;
        }
        let mut current = match self.key_signature_events.lock() {
            Ok(current) => current,
            Err(_) => return false,
        };
        let before = current.clone();
        if let Some(existing) = current
            .iter_mut()
            .find(|item| item.beat.total_cmp(&event.beat) == std::cmp::Ordering::Equal)
        {
            *existing = event;
        } else if current.len() >= 4096 {
            return false;
        } else {
            current.push(event);
            current.sort_by(|a, b| a.beat.total_cmp(&b.beat));
        }
        let after = current.clone();
        drop(current);
        self.record_key_event_snapshot(before, after);
        true
    }

    /// Removes the event at exactly `beat`; true when one existed.
    /// One undo step (batch 483).
    pub fn remove_key_signature_event(&self, beat: f64) -> bool {
        if !beat.is_finite() {
            return false;
        }
        let mut current = match self.key_signature_events.lock() {
            Ok(current) => current,
            Err(_) => return false,
        };
        let before = current.clone();
        current.retain(|item| item.beat.total_cmp(&beat) != std::cmp::Ordering::Equal);
        let removed = current.len() != before.len();
        if removed {
            let after = current.clone();
            drop(current);
            self.record_key_event_snapshot(before, after);
        }
        removed
    }

    /// Signature active at `beat` on the timeline, falling back
    /// to the derived project signature before the first event.
    pub fn key_signature_at_beat(&self, beat: f64) -> crate::project_contracts::KeySignatureContract {
        let events = self.key_signature_events_snapshot();
        crate::project_contracts::key_signature_at(&events, beat, self.key_signature())
    }

    pub fn is_playing(&self) -> bool {
        self.engine_opt().is_some_and(|e| e.is_playing())
    }
    pub fn get_playhead(&self) -> u64 {
        self.engine_opt().map_or(0, |e| e.get_playhead())
    }
    pub fn samples_to_beats(&self, samples: u64) -> f64 {
        self.engine_opt()
            .map_or(0.0, |e| e.samples_to_beats(samples))
    }
    pub fn beats_to_samples(&self, beats: f64) -> u64 {
        if !beats.is_finite() || beats <= 0.0 {
            return 0;
        }
        self.engine_opt()
            .map_or(0, |e| e.beats_to_samples(beats))
    }
    pub fn get_tempo_events(&self) -> Vec<f64> {
        self.tempo_read_events()
    }
    pub fn get_time_signature_events(&self) -> Vec<f64> {
        self.tempo_read_signatures()
    }
    pub fn set_time_signature_event(&self, beat: f64, numerator: u8, denominator: u8) -> bool {
        if !beat.is_finite() || beat < 0.0 {
            return false;
        }
        self.tempo_write_signature(beat, numerator, denominator)
    }
    pub fn remove_time_signature_event(&self, beat: f64) -> bool {
        if !beat.is_finite() || beat <= 0.0 {
            return false;
        }
        self.tempo_erase_signature(beat)
    }
    pub fn set_time_signature_event_diagnostic_json(
        &self,
        beat: f64,
        numerator: u8,
        denominator: u8,
    ) -> String {
        if !beat.is_finite()
            || beat < 0.0
            || numerator == 0
            || numerator > 32
            || !matches!(denominator, 1 | 2 | 4 | 8 | 16 | 32)
        {
            return serde_json::json!({
                "ok": false,
                "code": "invalid_time_signature",
                "retryable": false,
            })
            .to_string();
        }
        if self.set_time_signature_event(beat, numerator, denominator) {
            return serde_json::json!({
                "ok": true,
                "beat": beat,
                "numerator": numerator,
                "denominator": denominator,
            })
            .to_string();
        }
        serde_json::json!({
            "ok": false,
            "code": "time_signature_rejected",
            "retryable": false,
        })
        .to_string()
    }
    pub fn set_tempo_event(&self, beat: f64, bpm: f64, ramp: bool) -> bool {
        if !beat.is_finite() || beat < 0.0 || !bpm.is_finite() {
            return false;
        }
        let changed = self.tempo_write_event(beat, bpm, ramp);
        if changed {
            self.publish_production_event(
                crate::production_events::ProductionEvent::TempoMapChanged,
            );
        }
        changed
    }
    pub fn set_tempo_transition_event(&self, beat: f64, bpm: f64, ramp: bool) -> bool {
        if !beat.is_finite() || beat < 0.0 || !bpm.is_finite() || !(20.0..=300.0).contains(&bpm) {
            return false;
        }
        let changed = self.tempo_write_transition(beat, bpm, ramp);
        if changed {
            self.publish_production_event(
                crate::production_events::ProductionEvent::TempoMapChanged,
            );
        }
        changed
    }
    pub fn set_tempo_event_diagnostic_json(&self, beat: f64, bpm: f64, ramp: bool) -> String {
        if !beat.is_finite() || !bpm.is_finite() {
            return "{\"code\":\"non_finite_tempo_event\",\"retryable\":false}".to_owned();
        }
        if beat < 0.0 || !(20.0..=300.0).contains(&bpm) {
            return "{\"code\":\"tempo_event_out_of_range\",\"retryable\":false}".to_owned();
        }
        if self.set_tempo_event(beat, bpm, ramp) {
            return serde_json::json!({"ok": true, "beat": beat, "bpm": bpm, "ramp": ramp})
                .to_string();
        }
        serde_json::to_string(
            &crate::bridge_error::BridgeError::new(
                "tempo_event_rejected",
                "tempo event was rejected",
            )
            .at_generation(self.project_generation()),
        )
        .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }
    pub fn remove_tempo_event(&self, beat: f64) -> bool {
        if !beat.is_finite() || beat <= 0.0 {
            return false;
        }
        let changed = self.tempo_erase_event(beat);
        if changed {
            self.publish_production_event(
                crate::production_events::ProductionEvent::TempoMapChanged,
            );
        }
        changed
    }
    pub fn remove_tempo_event_diagnostic_json(&self, beat: f64) -> String {
        if !beat.is_finite() || beat < 0.0 {
            return "{\"code\":\"invalid_tempo_position\",\"retryable\":false}".to_owned();
        }
        if self.remove_tempo_event(beat) {
            return serde_json::json!({"ok": true, "beat": beat}).to_string();
        }
        serde_json::to_string(
            &crate::bridge_error::BridgeError::new(
                "tempo_event_not_found",
                "tempo event was not found",
            )
            .object(format!("tempo:{beat}"))
            .at_generation(self.project_generation()),
        )
        .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }
    pub fn move_tempo_event(&self, from_beat: f64, to_beat: f64) -> bool {
        if !from_beat.is_finite() || !to_beat.is_finite() || from_beat <= 0.0 || to_beat <= 0.0 {
            return false;
        }
        let changed = self.tempo_move_event(from_beat, to_beat);
        if changed {
            self.publish_production_event(
                crate::production_events::ProductionEvent::TempoMapChanged,
            );
        }
        changed
    }
    pub fn get_tempo(&self) -> f32 {
        self.tempo_read()
    }
    pub fn set_tempo(&self, bpm: f32) -> bool {
        if !bpm.is_finite() {
            return false;
        }
        self.tempo_write(bpm)
    }
    pub fn set_tempo_diagnostic_json(&self, bpm: f32) -> String {
        if !bpm.is_finite() {
            return "{\"code\":\"non_finite_tempo\",\"retryable\":false}".to_owned();
        }
        if !(20.0..=300.0).contains(&bpm) {
            return "{\"code\":\"tempo_out_of_range\",\"retryable\":false}".to_owned();
        }
        if self.set_tempo(bpm) {
            return serde_json::json!({"ok": true, "bpm": bpm}).to_string();
        }
        serde_json::to_string(
            &crate::bridge_error::BridgeError::new("tempo_rejected", "tempo update was rejected")
                .at_generation(self.project_generation()),
        )
        .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }

    /// Detects the steady tempo of a region's decoded audio via
    /// onset-envelope autocorrelation. With `apply`, the detected
    /// tempo also becomes the project tempo. Long regions are
    /// analyzed over their first two minutes.
    pub fn detect_region_tempo_json(&self, tid: u32, rid: u32, apply: bool) -> String {
        if tid == 0 || rid == 0 {
            return serde_json::json!({"ok": false, "code": "invalid_tempo_detection_request"})
                .to_string();
        }
        let Some(engine) = self.engine_opt() else {
            return serde_json::json!({"ok": false, "code": "engine_unavailable"}).to_string();
        };
        let channels = engine.get_region_channel_count(tid, rid);
        let sample_rate = engine.get_region_sample_rate(tid, rid);
        let sample_count = engine.get_region_source_frame_count(tid, rid);
        if !tempo_detection_source_valid(channels, sample_rate, sample_count) {
            return serde_json::json!({"ok": false, "code": "tempo_source_unavailable"}).to_string();
        }
        let frames = sample_count.min((120.0 * sample_rate) as u64);
        let audio =
            engine.get_region_audio_interleaved_range(tid, rid, 0, frames as u32, channels);
        if audio.len() != frames as usize * channels as usize {
            return serde_json::json!({"ok": false, "code": "tempo_audio_read_failed"}).to_string();
        }
        let mut mono = Vec::with_capacity(frames as usize);
        for frame in 0..frames as usize {
            let base = frame * channels as usize;
            let mut sum = 0.0f32;
            for channel in 0..channels as usize {
                sum += audio[base + channel];
            }
            mono.push(sum / channels as f32);
        }
        let Some(detection) = crate::tempo_detection::detect_tempo(&mono, sample_rate) else {
            return serde_json::json!({"ok": false, "code": "tempo_not_detected"}).to_string();
        };
        let mut applied = false;
        if apply {
            applied = self.set_tempo(detection.bpm as f32);
            if !applied {
                return serde_json::json!({
                    "ok": false,
                    "code": "tempo_apply_failed",
                    "bpm": detection.bpm,
                    "confidence": detection.confidence,
                })
                .to_string();
            }
        }
        serde_json::json!({
            "ok": true,
            "operation": "detect_region_tempo",
            "track_id": tid,
            "region_id": rid,
            "bpm": detection.bpm,
            "confidence": detection.confidence,
            "applied": applied,
        })
        .to_string()
    }

    pub fn master_gain(&self) -> f32 {
        self.engine_opt()
            .map_or(1.0, |engine| engine.get_master_gain())
    }

    pub fn set_master_gain(&self, value: f32) -> bool {
        self.engine_opt().is_some_and(|engine| {
            crate::master_edit_host::set_master_gain(
                engine,
                self.undo_state,
                self.log_state,
                value,
                true,
            )
        })
    }

    pub fn set_master_gain_diagnostic_json(&self, value: f32) -> String {
        if !value.is_finite() || !(0.0..=2.0).contains(&value) {
            return "{\"code\":\"master_gain_out_of_range\",\"retryable\":false}".to_owned();
        }
        if self.set_master_gain(value) {
            return serde_json::json!({"ok": true, "master_gain": value}).to_string();
        }
        serde_json::to_string(
            &crate::bridge_error::BridgeError::new(
                "master_gain_rejected",
                "master gain update was rejected",
            )
            .at_generation(self.project_generation()),
        )
        .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }
}

#[cfg(test)]
mod key_signature_accessor_tests {
    use crate::{HirariCore, project_contracts::KeySignatureMode};

    #[test]
    fn key_signature_round_trips_through_the_tonal_state() {
        let core = HirariCore::new_offline().expect("offline core must initialize");
        // Default core tonal state is C major: no sharps or flats.
        assert_eq!(core.key_signature().fifths, 0);
        assert_eq!(core.key_signature().mode, KeySignatureMode::Major);

        // Eb major (-3) is root pc 3 + Major in the persisted tonal
        // state, and reads back as the same signature.
        assert!(core.set_key_signature(-3, false));
        assert_eq!(core.tonal_root(), 3);
        assert_eq!(core.tonal_scale_type(), 0);
        let signature = core.key_signature();
        assert_eq!(signature.fifths, -3);
        assert_eq!(signature.mode, KeySignatureMode::Major);
        assert_eq!(signature.tonic_pitch_class(), 3);

        // C minor shares the Eb signature with the minor family.
        assert!(core.set_key_signature(-3, true));
        assert_eq!(core.tonal_root(), 0);
        assert_eq!(core.tonal_scale_type(), 1);
        assert_eq!(core.key_signature().fifths, -3);
        assert_eq!(core.key_signature().mode, KeySignatureMode::Minor);

        // Enharmonic collapse is explicit: the root is a pitch class,
        // so Db major (-5, pc 1) reads back under the canonical C#
        // spelling (7 sharps) the KEY root names use.
        assert!(core.set_key_signature(-5, false));
        assert_eq!(core.tonal_root(), 1);
        assert_eq!(core.key_signature().fifths, 7);
    }

    #[test]
    fn key_signature_setter_rejects_out_of_range_fifths() {
        let core = HirariCore::new_offline().expect("offline core must initialize");
        assert!(core.set_tonal_scale(5, 0));
        assert!(!core.set_key_signature(8, false));
        assert!(!core.set_key_signature(-8, true));
        // A rejected set leaves the previous, persisted key untouched.
        assert_eq!(core.tonal_root(), 5);
        assert_eq!(core.key_signature().fifths, -1);

        let rejected: serde_json::Value =
            serde_json::from_str(&core.set_key_signature_diagnostic_json(9, false)).unwrap();
        assert_eq!(rejected["ok"], false);
        assert_eq!(rejected["code"], "invalid_key_signature");
        assert_eq!(rejected["fifths"], 9);

        let accepted: serde_json::Value =
            serde_json::from_str(&core.set_key_signature_diagnostic_json(2, false)).unwrap();
        assert_eq!(accepted["ok"], true);
        assert_eq!(accepted["operation"], "set_key_signature");
        assert_eq!(accepted["fifths"], 2);
        assert_eq!(accepted["mode"], "major");
        assert_eq!(accepted["tonic_pc"], 2);
        assert_eq!(core.key_signature().fifths, 2);
    }

    #[test]
    fn key_signature_persistence_is_the_existing_metadata_round_trip() {
        // No new document field: the signature survives exactly as the
        // tonal root/scale already do, through metadata JSON. A legacy
        // metadata object without the (defaulted) tonal fields reads
        // back as C major with no signature bytes added on save.
        let core = HirariCore::new_offline().expect("offline core must initialize");
        assert!(core.set_key_signature(-4, false));
        let legacy: crate::persistence::ProjectMetadata =
            serde_json::from_str(r#"{"name":"t","version":1,"bpm":120.0,"tracks_count":0}"#)
                .expect("legacy metadata without tonal fields must load");
        assert_eq!(legacy.key_root, 0);
        assert_eq!(legacy.scale_type, 0);
        let restored = crate::project_contracts::KeySignatureContract::from_tonal_scale(
            core.tonal_root(),
            core.tonal_scale_type(),
        )
        .unwrap();
        assert_eq!(restored.fifths, -4);
        assert_eq!(restored.mode, KeySignatureMode::Major);
    }
}

#[cfg(test)]
mod tempo_detection_source_tests {
    use super::tempo_detection_source_valid;

    #[test]
    fn source_gate_admits_the_shared_channel_and_rate_bounds() {
        for (channels, rate) in [(1, 8_000.0), (2, 48_000.0), (32, 384_000.0)] {
            assert!(
                tempo_detection_source_valid(channels, rate, 1),
                "{channels}ch @{rate} must be admitted"
            );
        }
    }

    #[test]
    fn source_gate_refuses_out_of_shared_range_sources() {
        // Rates the estimator refuses (outside `dsp_limits`) must be
        // refused at this entrance too, instead of after the audio read.
        for rejected_rate in [
            0.0,
            -1.0,
            100.0,
            7_999.9,
            384_000.1,
            1.0e9,
            f64::NAN,
            f64::INFINITY,
        ] {
            assert!(
                !tempo_detection_source_valid(2, rejected_rate, 48_000),
                "rate {rejected_rate} must be refused"
            );
        }
        for rejected_channels in [0, 33] {
            assert!(
                !tempo_detection_source_valid(rejected_channels, 48_000.0, 48_000),
                "channels {rejected_channels} must be refused"
            );
        }
        assert!(
            !tempo_detection_source_valid(2, 48_000.0, 0),
            "an empty source must be refused"
        );
    }
}
