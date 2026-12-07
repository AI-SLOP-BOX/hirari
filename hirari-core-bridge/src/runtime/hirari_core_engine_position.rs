#[derive(Clone, Copy, Debug)]
pub enum MixerDragTarget {
    TrackFader(u32),
    TrackPan(u32),
    MasterFader,
}

impl MixerDragTarget {
    fn apply(self, engine: &crate::AudioEngine, value: f32) -> bool {
        match self {
            Self::TrackFader(id) => {
                crate::routing_edit_host::preview_track_mix(engine, id, false, value)
            }
            Self::TrackPan(id) => {
                crate::routing_edit_host::preview_track_mix(engine, id, true, value)
            }
            Self::MasterFader => {
                crate::master_edit_host::admit_master_gain(value) && engine.set_master_gain(value)
            }
        }
    }
}

impl HirariCore {
    pub fn mixer_drag_value(&self, target: MixerDragTarget) -> Option<f32> {
        let engine = self.engine_opt()?;
        match target {
            MixerDragTarget::TrackFader(id) => {
                crate::routing_edit_host::track_mix_value(engine, id, false)
            }
            MixerDragTarget::TrackPan(id) => {
                crate::routing_edit_host::track_mix_value(engine, id, true)
            }
            MixerDragTarget::MasterFader => Some(engine.get_master_gain()),
        }
    }

    /// Applies a live mixer value without adding a history entry.
    pub fn preview_mixer_drag(&self, target: MixerDragTarget, value: f32) -> Option<f32> {
        let engine = self.engine_opt()?;
        let applied = match target {
            MixerDragTarget::TrackFader(id) => self.track_fader_values(id, value)?.0,
            _ => value,
        };
        target.apply(engine, applied).then_some(applied)
    }

    pub fn cancel_mixer_drag(&self, target: MixerDragTarget, before: f32) {
        if let Some(engine) = self.engine_opt() {
            if !target.apply(engine, before) {
                log::warn!("cancel_mixer_drag failed to restore {target:?} to {before}");
            }
        }
    }

    /// Records the entire drag once, with the original value captured on press.
    pub fn finish_mixer_drag(&self, target: MixerDragTarget, before: f32, value: f32) -> bool {
        let Some(engine) = self.engine_opt() else {
            return false;
        };
        let (after, base_change, name) = match target {
            MixerDragTarget::TrackFader(id) => {
                let Some((after, base)) = self.track_fader_values(id, value) else {
                    self.cancel_mixer_drag(target, before);
                    return false;
                };
                (after, base.map(|base| (id, base)), format!("Track Volume {id}"))
            }
            MixerDragTarget::TrackPan(id) => (value, None, format!("Track Pan {id}")),
            MixerDragTarget::MasterFader => (value, None, String::from("Master Gain")),
        };
        let stack_update = if let Some((id, base)) = base_change {
            let Ok(bases) = self.track_stack_base_volumes.lock() else {
                self.cancel_mixer_drag(target, before);
                return false;
            };
            Some((id, bases.get(&id).copied(), base))
        } else {
            None
        };
        if !target.apply(engine, after) {
            self.cancel_mixer_drag(target, before);
            return false;
        }
        if before == after
            && stack_update.is_none_or(|(_, old, new)| old == Some(new) || before == value)
        {
            return true;
        }

        // History is owned by the same engine as the target. Keep the stack
        // baseline with the effective fader value so replay restores both.
        let engine_ptr: *const crate::AudioEngine = engine;
        let bases = self.track_stack_base_volumes.clone();
        let replay = move |gain, redo| {
            if !target.apply(unsafe { &*engine_ptr }, gain) {
                return;
            }
            if let Some((id, old, new)) = stack_update {
                if let Ok(mut bases) = bases.lock() {
                    if let Some(base) = if redo { Some(new) } else { old } {
                        bases.insert(id, base);
                    } else {
                        bases.remove(&id);
                    }
                }
            }
        };
        let undo = replay.clone();
        if !crate::record_external_action(
            self.undo_state as *mut std::ffi::c_void,
            self.log_state as *const std::ffi::c_void,
            &name,
            move || undo(before, false),
            move || replay(after, true),
        ) {
            self.cancel_mixer_drag(target, before);
            return false;
        }
        if let Some((id, _, base)) = stack_update {
            if let Ok(mut bases) = self.track_stack_base_volumes.lock() {
                bases.insert(id, base);
            }
        }
        if let MixerDragTarget::TrackFader(track_id) = target {
            self.publish_production_event(crate::production_events::ProductionEvent::TrackGainChanged {
                track_id,
                gain: after,
            });
        }
        true
    }

    pub fn set_playhead(&self, pos: u64) {
        if self.recording_preview_active() {
            return;
        }
        if let Some(e) = self.engine_opt() {
            e.set_playhead(pos);
            let sample_rate = self.get_sample_rate().round().max(1.0) as u64;
            let clock = crate::production_timeline::MasterClock {
                tick: crate::production_timeline::MasterTick(pos as u128),
                ticks_per_second: sample_rate,
            };
            self.publish_production_event(
                crate::production_events::ProductionEvent::PlayheadMoved { clock },
            );
        }
    }

    pub fn set_playhead_diagnostic_json(&self, pos: u64) -> String {
        if self.recording_preview_active() {
            return "{\"code\":\"recording_active\",\"retryable\":true}".to_owned();
        }
        let Some(engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        engine.set_playhead(pos);
        serde_json::json!({
            "ok": true,
            "operation": "set_playhead",
            "playhead": engine.get_playhead(),
        })
        .to_string()
    }
    pub fn set_test_tone(&self, enabled: bool) {
        if let Some(e) = self.engine_opt() {
            e.set_test_tone(enabled);
        }
    }

    pub fn is_test_tone_enabled(&self) -> bool {
        self.engine_opt()
            .is_some_and(|engine| engine.is_test_tone_enabled())
    }

    pub fn set_test_tone_diagnostic_json(&self, enabled: bool) -> String {
        let Some(engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        engine.set_test_tone(enabled);
        serde_json::json!({"ok": true, "operation": "set_test_tone", "enabled": enabled})
            .to_string()
    }

    // Actions
    pub fn set_track_fader(&self, tid: u32, val: f32) {
        self.set_volume(tid, val);
    }
    pub fn set_track_fader_diagnostic_json(&self, tid: u32, val: f32) -> String {
        self.set_volume_diagnostic_json(tid, val)
    }
    pub fn set_track_pan(&self, tid: u32, val: f32) {
        self.set_pan(tid, val);
    }
    pub fn set_track_pan_diagnostic_json(&self, tid: u32, val: f32) -> String {
        self.set_pan_diagnostic_json(tid, val)
    }

    pub fn set_volume(&self, tid: u32, val: f32) -> bool {
        let Some(gain) = self.set_track_volume_with_stack_applied(tid, val) else {
            return false;
        };
        self.publish_production_event(
            crate::production_events::ProductionEvent::TrackGainChanged {
                track_id: tid,
                gain,
            },
        );
        true
    }

    pub fn set_volume_diagnostic_json(&self, tid: u32, val: f32) -> String {
        if !val.is_finite() || !(0.0..=2.0).contains(&val) {
            let message = if val.is_finite() {
                "track volume must be within 0..=2"
            } else {
                "track volume must be finite"
            };
            let error = crate::bridge_error::BridgeError::new("invalid_parameter", message)
                .object(format!("track:{tid}"));
            return serde_json::to_string(&error).unwrap_or_else(|_| {
                "{\"code\":\"diagnostic_serialization_failed\",\"retryable\":false}".to_owned()
            });
        }
        if self.engine_opt().is_none() {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        }
        // Route through the Track Stack applied value (as `set_volume` does)
        // instead of writing the native fader directly: a raw write would
        // snap back on the next stack edit, publish no event, and lose the
        // unscaled baseline.
        let Some(applied) = self.set_track_volume_with_stack_applied(tid, val) else {
            let result = crate::bridge_error::BridgeError::new(
                "track_not_found_or_rejected",
                format!("track {tid} rejected volume update"),
            )
            .object(format!("track:{tid}"))
            .at_generation(self.project_generation());
            return serde_json::to_string(&result).unwrap_or_else(|_| {
                "{\"code\":\"diagnostic_serialization_failed\",\"retryable\":false}".to_owned()
            });
        };
        self.publish_production_event(
            crate::production_events::ProductionEvent::TrackGainChanged {
                track_id: tid,
                gain: applied,
            },
        );
        serde_json::json!({"ok":true,"field":"volume","track_id":tid,"applied_gain":applied})
            .to_string()
    }

    pub fn set_eq_diagnostic_json(
        &self,
        tid: u32,
        low_band: f32,
        low_cut: f32,
        high_band: f32,
        high_cut: f32,
    ) -> String {
        if [low_band, low_cut, high_band, high_cut]
            .iter()
            .any(|value| !value.is_finite())
        {
            return "{\"code\":\"invalid_parameter\",\"message\":\"EQ parameters must be finite\"}"
                .to_owned();
        }
        let ok = self
            .engine_opt()
            .is_some_and(|engine| engine.set_track_eq(tid, low_band, low_cut, high_band, high_cut));
        if ok {
            serde_json::json!({"ok":true,"operation":"set_eq","track_id":tid,"low_band":low_band,"low_cut":low_cut,"high_band":high_band,"high_cut":high_cut}).to_string()
        } else {
            serde_json::json!({"code":"eq_rejected","track_id":tid}).to_string()
        }
    }

    /// Apply a bounded gain-staging correction in dB to the current fader
    /// value. This is reversible through the command transaction/undo layer.
    pub fn apply_gain_staging_diagnostic_json(&self, tid: u32, gain_db: f32) -> String {
        if !gain_db.is_finite() || !(-24.0..=24.0).contains(&gain_db) {
            return serde_json::json!({"code":"invalid_parameter","message":"gain staging correction must be within -24..=24 dB","track_id":tid}).to_string();
        }
        let Some(engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\"}".to_owned();
        };
        // `before` is the user-facing (stack-applied) fader value. For a
        // Track Stack member the correction must land on the unscaled
        // baseline (`track_fader_values` semantics: baseline =
        // user-facing / multiplier, applied = baseline * multiplier), so
        // derive the baseline from the stored base volumes, falling back
        // to applied/multiplier, scale it, then set it through the
        // stack-applied path — which re-derives the baseline and clamps
        // exactly like a fader edit. A raw native write would snap back
        // on the next stack edit.
        let before = engine.get_track_volume(tid);
        let factor = 10.0_f32.powf(gain_db / 20.0);
        let (multiplier, is_member) = match self.track_stacks.lock() {
            Ok(stacks) => {
                let mut matching = stacks
                    .iter()
                    .filter(|stack| stack.member_track_ids.contains(&tid));
                match matching.next() {
                    Some(first) => (
                        matching.fold(first.master_gain, |gain, stack| {
                            gain * stack.master_gain
                        }),
                        true,
                    ),
                    None => (1.0, false),
                }
            }
            Err(_) => (1.0, false),
        };
        let stored_base = if is_member {
            self.track_stack_base_volumes
                .lock()
                .ok()
                .and_then(|bases| bases.get(&tid).copied())
        } else {
            None
        };
        let base = stored_base.unwrap_or_else(|| {
            if multiplier > f32::EPSILON {
                (before / multiplier).clamp(0.0, 2.0)
            } else {
                before
            }
        });
        let candidate_base = (base * factor).clamp(0.0, 2.0);
        // The stack-applied setter takes the desired user-facing value.
        // With a zero stack gain there is no user-facing value to derive
        // the baseline from, so pass the scaled baseline itself:
        // `track_fader_values` preserves it as the future baseline while
        // the applied gain stays muted at zero.
        let candidate = if multiplier > f32::EPSILON {
            (candidate_base * multiplier).clamp(0.0, 2.0)
        } else {
            candidate_base
        };
        let Some(applied) = self.set_track_volume_with_stack_applied(tid, candidate) else {
            return serde_json::json!({"code":"track_not_found","track_id":tid}).to_string();
        };
        self.publish_production_event(
            crate::production_events::ProductionEvent::TrackGainChanged {
                track_id: tid,
                gain: applied,
            },
        );
        serde_json::json!({"ok":true,"operation":"apply_gain_staging","track_id":tid,"gain_db":gain_db,"before":before,"after":applied}).to_string()
    }
    pub fn set_track_delay_samples(&self, tid: u32, samples: u32) -> bool {
        self.engine_opt()
            .is_some_and(|engine| engine.set_track_delay_samples(tid, samples))
    }
    pub fn track_delay_samples(&self, tid: u32) -> Option<u32> {
        self.engine_opt()
            .map(|engine| engine.get_track_delay_samples(tid))
    }
    pub fn set_track_delay_samples_diagnostic_json(&self, tid: u32, samples: u32) -> String {
        if samples > 8192 {
            return serde_json::json!({"code":"invalid_parameter","message":"track delay must be within 0..=8192 samples","track_id":tid}).to_string();
        }
        let Some(engine) = self.engine_opt() else {
            return serde_json::json!({"code":"engine_unavailable","retryable":true}).to_string();
        };
        if engine.set_track_delay_samples(tid, samples) {
            serde_json::json!({"ok":true,"field":"track_delay_samples","track_id":tid,"value":samples}).to_string()
        } else {
            serde_json::json!({"code":"track_not_found_or_rejected","track_id":tid}).to_string()
        }
    }
    pub fn track_volume(&self, tid: u32) -> Option<f32> {
        self.engine_opt().and_then(|engine| {
            let value = engine.get_track_volume(tid);
            value.is_finite().then_some(value)
        })
    }
    pub fn set_pan(&self, tid: u32, val: f32) -> bool {
        self.engine_opt()
            .is_some_and(|engine| engine.set_track_pan(tid, val))
    }

    pub fn set_pan_diagnostic_json(&self, tid: u32, val: f32) -> String {
        self.set_track_scalar_diagnostic_json("pan", tid, val, |engine, id, value| {
            engine.set_track_pan(id, value)
        })
    }

    fn set_track_scalar_diagnostic_json<F>(
        &self,
        field: &str,
        tid: u32,
        val: f32,
        apply: F,
    ) -> String
    where
        F: FnOnce(&crate::AudioEngine, u32, f32) -> bool,
    {
        if !val.is_finite() {
            let error = crate::bridge_error::BridgeError::new(
                "invalid_parameter",
                format!("track {field} must be finite"),
            )
            .object(format!("track:{tid}"));
            return serde_json::to_string(&error).unwrap_or_else(|_| {
                "{\"code\":\"diagnostic_serialization_failed\",\"retryable\":false}".to_owned()
            });
        }
        let Some(engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        let result = if apply(engine, tid, val) {
            return format!("{{\"ok\":true,\"field\":\"{field}\",\"track_id\":{tid}}}");
        } else {
            crate::bridge_error::BridgeError::new(
                "track_not_found_or_rejected",
                format!("track {tid} rejected {field} update"),
            )
            .object(format!("track:{tid}"))
            .at_generation(self.project_generation())
        };
        serde_json::to_string(&result).unwrap_or_else(|_| {
            "{\"code\":\"diagnostic_serialization_failed\",\"retryable\":false}".to_owned()
        })
    }
}
