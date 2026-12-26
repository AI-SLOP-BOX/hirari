impl HirariCore {


    pub fn upsert_repeat_section(&self, id: u32, start_beat: f64, end_beat: f64) -> bool {
        let section = crate::project_contracts::RepeatSectionContract {
            id,
            start_beat,
            end_beat,
        };
        if section.validate().is_err() {
            return false;
        }
        let Ok(mut current) = self.repeat_sections.lock() else {
            return false;
        };
        if current.iter().any(|existing| {
            existing.id != id
                && existing.start_beat < end_beat
                && start_beat < existing.end_beat
        }) || (current.len() >= 1024 && !current.iter().any(|existing| existing.id == id))
        {
            return false;
        }
        let before = current.clone();
        current.retain(|existing| existing.id != id);
        current.push(section);
        current.sort_by(|a, b| {
            a.start_beat
                .total_cmp(&b.start_beat)
                .then_with(|| a.end_beat.total_cmp(&b.end_beat))
                .then_with(|| a.id.cmp(&b.id))
        });
        let after = current.clone();
        drop(current);
        self.record_repeat_section_snapshot(before, after);
        self.publish_repeat_sections_to_engine();
        true
    }

    pub fn delete_repeat_section(&self, id: u32) -> bool {
        let Ok(mut current) = self.repeat_sections.lock() else {
            return false;
        };
        let before = current.clone();
        current.retain(|section| section.id != id);
        let changed = current.len() != before.len();
        let after = current.clone();
        drop(current);
        if changed {
            self.record_repeat_section_snapshot(before, after);
            self.publish_repeat_sections_to_engine();
        }
        changed
    }

    /// Clears every authored repeat section as one history
    /// entry (batch 573). Returns false when already empty.
    pub fn clear_repeat_sections(&self) -> bool {
        let Ok(mut current) = self.repeat_sections.lock() else {
            return false;
        };
        if current.is_empty() {
            return false;
        }
        let before = current.clone();
        current.clear();
        drop(current);
        self.record_repeat_section_snapshot(before, Vec::new());
        self.publish_repeat_sections_to_engine();
        true
    }

    // Batch 602: custom drum-lane name overrides. Batch 603:
    // edits are undo-recorded (repeat-section pattern; the
    // bulk restore records nothing either).

    /// Records one drum-lane snapshot pair (batch 603): the
    /// repeat-section pattern verbatim (depth anchoring,
    /// same-depth bundling, capped, recording clears redo;
    /// poisoned history lock drops without clearing redo).
    fn record_drum_lane_snapshot(
        &self,
        before: Vec<crate::project_contracts::DrumLaneNameContract>,
        after: Vec<crate::project_contracts::DrumLaneNameContract>,
    ) {
        if before == after {
            return;
        }
        let depth_after = self.engine_opt().map_or(0, |e| e.get_undo_count());
        let cap = self.undo_max_depth();
        let recorded = if let Ok(mut history) = self.drum_lane_history.lock() {
            history.push(crate::DrumLaneHistoryEntry {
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
        if let Ok(mut redo) = self.drum_lane_redo_history.lock() {
            redo.clear();
        }
    }
    pub fn drum_lane_names_json(&self) -> String {
        self.drum_lane_names
            .lock()
            .ok()
            .and_then(|value| serde_json::to_string(&*value).ok())
            .unwrap_or_else(|| "[]".to_owned())
    }

    pub fn restore_drum_lane_names_json(&self, snapshot: &str) -> bool {
        let Ok(mut candidate) =
            serde_json::from_str::<Vec<crate::project_contracts::DrumLaneNameContract>>(snapshot)
        else {
            return false;
        };
        if candidate.len() > 128 {
            return false;
        }
        let mut pitches = HashSet::with_capacity(candidate.len());
        if candidate
            .iter()
            .any(|lane| lane.validate().is_err() || !pitches.insert(lane.pitch))
        {
            return false;
        }
        candidate.sort_by_key(|lane| lane.pitch);
        for lane in &mut candidate {
            lane.name = lane.name.trim().to_owned();
        }
        let Ok(mut current) = self.drum_lane_names.lock() else {
            return false;
        };
        *current = candidate;
        true
    }

    /// Sets (or with an empty/whitespace name, clears) the
    /// custom label for one drum lane. Returns false when the
    /// name is invalid or the table is at its cap.
    pub fn set_drum_lane_name(&self, pitch: u8, name: &str) -> bool {
        let trimmed = name.trim();
        let Ok(mut current) = self.drum_lane_names.lock() else {
            return false;
        };
        let before = current.clone();
        if trimmed.is_empty() {
            current.retain(|lane| lane.pitch != pitch);
            if current.len() == before.len() {
                return false;
            }
            let after = current.clone();
            drop(current);
            self.record_drum_lane_snapshot(before, after);
            return true;
        }
        let lane = crate::project_contracts::DrumLaneNameContract {
            pitch,
            name: trimmed.to_owned(),
        };
        if lane.validate().is_err() {
            return false;
        }
        if let Some(existing) = current.iter_mut().find(|lane| lane.pitch == pitch) {
            if existing.name == trimmed {
                return false;
            }
            existing.name = trimmed.to_owned();
        } else if current.len() >= 128 {
            return false;
        } else {
            current.push(lane);
            current.sort_by_key(|lane| lane.pitch);
        }
        let after = current.clone();
        drop(current);
        self.record_drum_lane_snapshot(before, after);
        true
    }

    pub fn reset_drum_lane_names(&self) {
        if let Ok(mut current) = self.drum_lane_names.lock() {
            current.clear();
        }
    }

    pub fn reset_repeat_sections(&self) {
        if let Ok(mut current) = self.repeat_sections.lock() {
            current.clear();
        }
        self.publish_repeat_sections_to_engine();
    }

    pub fn next_repeat_section_id(&self) -> u32 {
        self.repeat_sections
            .lock()
            .map(|sections| sections.iter().map(|section| section.id).max().unwrap_or(0) + 1)
            .unwrap_or(1)
    }

    pub fn reset_markers(&self) {
        if let Ok(mut markers) = self.markers.lock() {
            markers.clear();
            markers.push(MarkerContract {
                id: 1,
                label: "START".to_owned(),
                beat: 0.0,
                color: "#646496".to_owned(),
                end_beat: None,
            });
        }
    }

    fn valid_track_stacks(candidate: &[TrackStackContract]) -> bool {
        if candidate.len() > crate::project::MAX_TRACK_STACKS {
            return false;
        }
        let mut ids = HashSet::new();
        !candidate.iter().any(|stack| {
            stack.id == 0
                || !ids.insert(stack.id)
                || stack.name.trim().is_empty()
                || stack.name.len() > 256
                || !stack.master_gain.is_finite()
                || !(0.0..=2.0).contains(&stack.master_gain)
                || stack.member_track_ids.is_empty()
                || stack.member_track_ids.len() > 65_536
                || {
                    let mut members = HashSet::new();
                    stack
                        .member_track_ids
                        .iter()
                        .any(|id| *id == 0 || !members.insert(*id))
                }
        })
    }

    pub fn restore_track_stacks_json(&self, snapshot: &str) -> bool {
        let Ok(candidate) = serde_json::from_str::<Vec<TrackStackContract>>(snapshot) else {
            return false;
        };
        if !Self::valid_track_stacks(&candidate) {
            return false;
        }
        let Ok(mut current) = self.track_stacks.lock() else {
            return false;
        };
        *current = candidate;
        drop(current);
        if let Ok(mut bases) = self.track_stack_base_volumes.lock() {
            bases.clear();
        }
        if let Ok(mut baselines) = self.track_stack_muted_members.lock() {
            baselines.clear();
        }
        if let Ok(mut baselines) = self.track_stack_solo_members.lock() {
            baselines.clear();
        }
        self.apply_track_stack_gains()
    }

    /// Restores hydrated stack topology without multiplying the native faders
    /// a second time. New documents carry the unscaled baselines explicitly;
    /// legacy documents fall back to deriving them from post-stack faders.
    pub(crate) fn restore_project_track_stacks(
        &self,
        candidate: Vec<TrackStackContract>,
        persisted_bases: Vec<crate::project_contracts::TrackStackBaseVolumeContract>,
    ) -> bool {
        if !Self::valid_track_stacks(&candidate) {
            return false;
        }
        let mut multipliers = HashMap::<u32, f32>::new();
        for stack in &candidate {
            for track_id in &stack.member_track_ids {
                multipliers
                    .entry(*track_id)
                    .and_modify(|value| *value *= stack.master_gain)
                    .or_insert(stack.master_gain);
            }
        }
        let mut bases = HashMap::with_capacity(multipliers.len());
        if persisted_bases.is_empty() {
            let Some(engine) = self.engine_opt() else {
                return false;
            };
            for (track_id, multiplier) in multipliers {
                let actual = engine.get_track_volume(track_id);
                if !actual.is_finite() || !(0.0..=2.0).contains(&actual) {
                    return false;
                }
                bases.insert(
                    track_id,
                    if multiplier > f32::EPSILON {
                        (actual / multiplier).clamp(0.0, 2.0)
                    } else {
                        actual
                    },
                );
            }
        } else {
            for base in persisted_bases {
                if base.track_id == 0
                    || !multipliers.contains_key(&base.track_id)
                    || bases.contains_key(&base.track_id)
                    || !base.base_volume.is_finite()
                    || !(0.0..=2.0).contains(&base.base_volume)
                {
                    return false;
                }
                bases.insert(base.track_id, base.base_volume);
            }
            if bases.len() != multipliers.len() {
                return false;
            }
        }
        let Ok(mut current) = self.track_stacks.lock() else {
            return false;
        };
        let Ok(mut current_bases) = self.track_stack_base_volumes.lock() else {
            return false;
        };
        *current = candidate;
        *current_bases = bases;
        if let Ok(mut baselines) = self.track_stack_muted_members.lock() {
            baselines.clear();
        }
        if let Ok(mut baselines) = self.track_stack_solo_members.lock() {
            baselines.clear();
        }
        true
    }

    /// Reads the live mute/solo flags of stack members from the native
    /// layout JSON. Returns `None` when any member is missing or the
    /// layout cannot be parsed, so callers never guess a track's state.
    fn stack_member_states(&self, member_ids: &[u32]) -> Option<HashMap<u32, (bool, bool)>> {
        let layout: serde_json::Value =
            serde_json::from_str(&self.get_project_layout_json()).ok()?;
        let tracks = layout.as_array()?;
        let mut states = HashMap::with_capacity(member_ids.len());
        for id in member_ids {
            let track = tracks.iter().find(|track| {
                track.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(*id))
            })?;
            let muted = track
                .get("mute")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let solo = track
                .get("solo")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            states.insert(*id, (muted, solo));
        }
        Some(states)
    }

    /// Applies member mute (muted_flag = true) or solo targets, rolling
    /// back the already-applied members when one engine write is refused.
    fn apply_stack_member_toggle(
        engine: &crate::AudioEngine,
        states: &HashMap<u32, (bool, bool)>,
        targets: &[(u32, bool)],
        muted_flag: bool,
    ) -> bool {
        let mut applied = Vec::with_capacity(targets.len());
        for (member, target) in targets {
            let previous = states
                .get(member)
                .map(|state| if muted_flag { state.0 } else { state.1 })
                .unwrap_or(false);
            let accepted = if muted_flag {
                engine.set_track_mute(*member, *target)
            } else {
                engine.set_track_solo(*member, *target)
            };
            if !accepted {
                for (rolled, prev) in applied {
                    if muted_flag {
                        let _ = engine.set_track_mute(rolled, prev);
                    } else {
                        let _ = engine.set_track_solo(rolled, prev);
                    }
                }
                return false;
            }
            applied.push((*member, previous));
        }
        true
    }

    fn set_track_stack_toggle(&self, id: u32, enabled: bool, muted_flag: bool) -> bool {
        if id == 0 {
            return false;
        }
        let Some(engine) = self.engine_opt() else {
            return false;
        };
        let (members, current) = {
            let Ok(stacks) = self.track_stacks.lock() else {
                return false;
            };
            let Some(stack) = stacks.iter().find(|stack| stack.id == id) else {
                return false;
            };
            (
                stack.member_track_ids.clone(),
                if muted_flag { stack.muted } else { stack.solo },
            )
        };
        if current == enabled {
            return true;
        }
        let baseline = if enabled {
            Vec::new()
        } else {
            let map = if muted_flag {
                self.track_stack_muted_members.lock()
            } else {
                self.track_stack_solo_members.lock()
            };
            map.ok()
                .and_then(|map| map.get(&id).cloned())
                .unwrap_or_default()
        };
        let Some(states) = self.stack_member_states(&members) else {
            return false;
        };
        let targets: Vec<(u32, bool)> = members
            .iter()
            .map(|member| {
                (
                    *member,
                    if enabled {
                        true
                    } else {
                        baseline.contains(member)
                    },
                )
            })
            .collect();
        if !Self::apply_stack_member_toggle(engine, &states, &targets, muted_flag) {
            return false;
        }
        let captured: Vec<u32> = if enabled {
            members
                .iter()
                .copied()
                .filter(|member| {
                    states
                        .get(member)
                        .map(|state| if muted_flag { state.0 } else { state.1 })
                        .unwrap_or(false)
                })
                .collect()
        } else {
            Vec::new()
        };
        let map_lock = if muted_flag {
            self.track_stack_muted_members.lock()
        } else {
            self.track_stack_solo_members.lock()
        };
        if let Ok(mut maps) = map_lock {
            if enabled {
                maps.insert(id, captured);
            } else {
                maps.remove(&id);
            }
        }
        if let Ok(mut stacks) = self.track_stacks.lock() {
            if let Some(stack) = stacks.iter_mut().find(|stack| stack.id == id) {
                if muted_flag {
                    stack.muted = enabled;
                } else {
                    stack.solo = enabled;
                }
            }
        }
        true
    }

    /// Mutes or unmutes every member of a Track Stack. The members' own
    /// mute flags are captured when the stack is muted and restored when
    /// it is unmuted; a track added while muted is muted as well.
    pub fn set_track_stack_mute(&self, id: u32, muted: bool) -> bool {
        self.set_track_stack_toggle(id, muted, true)
    }

    /// Solos or unsolos every member of a Track Stack, preserving the
    /// members' own solo flags the same way mute does.
    pub fn set_track_stack_solo(&self, id: u32, solo: bool) -> bool {
        self.set_track_stack_toggle(id, solo, false)
    }

    /// Recomputes native member faders from their unscaled project values.
    /// Stack gain is therefore idempotent and overlapping stacks remain
    /// deterministic instead of multiplying an already-scaled fader.
    fn apply_track_stack_gains(&self) -> bool {
        let Ok(stacks) = self.track_stacks.lock() else {
            return false;
        };
        let Ok(mut bases) = self.track_stack_base_volumes.lock() else {
            return false;
        };
        let Some(engine) = self.engine_opt() else {
            return false;
        };
        let active_members = stacks
            .iter()
            .flat_map(|stack| stack.member_track_ids.iter().copied())
            .collect::<HashSet<_>>();
        bases.retain(|track_id, _| active_members.contains(track_id));
        let mut multipliers = bases
            .keys()
            .copied()
            .map(|track_id| (track_id, 1.0))
            .collect::<HashMap<_, _>>();
        for stack in stacks.iter() {
            for track_id in &stack.member_track_ids {
                multipliers
                    .entry(*track_id)
                    .and_modify(|value| *value *= stack.master_gain)
                    .or_insert(stack.master_gain);
                let entry = bases
                    .entry(*track_id)
                    .or_insert_with(|| engine.get_track_volume(*track_id));
                if !entry.is_finite() {
                    return false;
                }
            }
        }
        multipliers.into_iter().all(|(track_id, multiplier)| {
            let Some(base) = bases.get(&track_id).copied() else {
                return false;
            };
            engine.set_track_volume(track_id, (base * multiplier).clamp(0.0, 2.0))
        })
    }

    /// Applies a user-facing member fader edit while preserving the stack
    /// multiplier. This prevents the next stack edit from snapping the fader
    /// back to an older baseline.
    pub fn set_track_volume_with_stack(&self, track_id: u32, value: f32) -> bool {
        self.set_track_volume_with_stack_applied(track_id, value)
            .is_some()
    }

    /// Like [`Self::set_track_volume_with_stack`], but returns the applied
    /// (stack-scaled, clamped) gain on success so callers can publish it
    /// instead of the raw user-facing value.
    fn set_track_volume_with_stack_applied(&self, track_id: u32, value: f32) -> Option<f32> {
        let (applied, base) = self.track_fader_values(track_id, value)?;
        let engine = self.engine_opt()?;
        if let Some(base) = base {
            let mut bases = self
                .track_stack_base_volumes
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if !engine.set_track_volume(track_id, applied) {
                return None;
            }
            bases.insert(track_id, base);
            return Some(applied);
        }
        engine.set_track_volume(track_id, applied).then_some(applied)
    }

    /// Returns the effective gain and, for a stack member, its unscaled gain.
    fn track_fader_values(&self, track_id: u32, value: f32) -> Option<(f32, Option<f32>)> {
        if !value.is_finite() || !(0.0..=2.0).contains(&value) {
            return None;
        }
        let stacks = self.track_stacks.lock_recover();
        let mut matching = stacks
            .iter()
            .filter(|stack| stack.member_track_ids.contains(&track_id));
        let Some(first) = matching.next() else {
            return Some((value, None));
        };
        let multiplier = matching.fold(first.master_gain, |gain, stack| gain * stack.master_gain);
        if !multiplier.is_finite() {
            return None;
        }
        let base = if multiplier > f32::EPSILON {
            value / multiplier
        } else {
            // A zero stack gain is effectively a mute. Preserve the user's
            // member-fader edit as the future baseline instead of losing it.
            value
        };
        let base = base.clamp(0.0, 2.0);
        Some(((base * multiplier).clamp(0.0, 2.0), Some(base)))
    }

    /// Creates or replaces one Track Stack atomically on the control plane.
    /// Native member faders are republished from their stable baselines after
    /// the metadata change, so callers never observe a half-written stack.
    pub fn upsert_track_stack(
        &self,
        id: u32,
        name: &str,
        member_track_ids: &[u32],
        master_gain: f32,
        collapsed: bool,
    ) -> bool {
        if id == 0
            || name.trim().is_empty()
            || name.len() > 256
            || !master_gain.is_finite()
            || !(0.0..=2.0).contains(&master_gain)
            || member_track_ids.is_empty()
            || member_track_ids.len() > 65_536
        {
            return false;
        }
        let mut members = HashSet::with_capacity(member_track_ids.len());
        if member_track_ids
            .iter()
            .any(|track_id| *track_id == 0 || !members.insert(*track_id))
        {
            return false;
        }
        let previous = {
            let Ok(stacks) = self.track_stacks.lock() else {
                return false;
            };
            stacks.clone()
        };
        let previous_stack = previous.iter().find(|stack| stack.id == id);
        let preserve_muted = previous_stack.is_some_and(|stack| stack.muted);
        let preserve_solo = previous_stack.is_some_and(|stack| stack.solo);
        // Restore the old members' own mute/solo flags before the
        // member list changes, then re-apply the stack flags below so
        // newly added members are included and removed members are
        // restored instead of staying muted/soloed behind the stack.
        if preserve_muted && !self.set_track_stack_mute(id, false) {
            return false;
        }
        if preserve_solo && !self.set_track_stack_solo(id, false) {
            if preserve_muted {
                let _ = self.set_track_stack_mute(id, true);
            }
            return false;
        }
        let mut rollback_stacks = previous.clone();
        if let Some(stack) = rollback_stacks.iter_mut().find(|stack| stack.id == id) {
            if preserve_muted {
                stack.muted = false;
            }
            if preserve_solo {
                stack.solo = false;
            }
        }
        let Ok(mut stacks) = self.track_stacks.lock() else {
            return false;
        };
        let candidate = TrackStackContract {
            id,
            name: name.trim().chars().take(256).collect(),
            member_track_ids: {
                let mut ids = member_track_ids.to_vec();
                ids.sort_unstable();
                ids
            },
            master_gain,
            collapsed,
            muted: false,
            solo: false,
        };
        if let Some(existing) = stacks.iter_mut().find(|stack| stack.id == id) {
            *existing = candidate;
        } else {
            stacks.push(candidate);
            stacks.sort_by_key(|stack| stack.id);
        }
        drop(stacks);
        if let (Ok(mut bases), Some(engine)) =
            (self.track_stack_base_volumes.lock(), self.engine_opt())
        {
            for track_id in member_track_ids {
                bases
                    .entry(*track_id)
                    .or_insert_with(|| engine.get_track_volume(*track_id));
            }
        }
        if !self.apply_track_stack_gains() {
            if let Ok(mut stacks) = self.track_stacks.lock() {
                *stacks = rollback_stacks;
            }
            let _ = self.apply_track_stack_gains();
            return false;
        }
        if preserve_muted && !self.set_track_stack_mute(id, true) {
            if preserve_solo {
                let _ = self.set_track_stack_solo(id, false);
            }
            let _ = self.set_track_stack_mute(id, false);
            if let Ok(mut stacks) = self.track_stacks.lock() {
                *stacks = rollback_stacks;
            }
            let _ = self.apply_track_stack_gains();
            return false;
        }
        if preserve_solo && !self.set_track_stack_solo(id, true) {
            let _ = self.set_track_stack_mute(id, false);
            let _ = self.set_track_stack_solo(id, false);
            if let Ok(mut stacks) = self.track_stacks.lock() {
                *stacks = rollback_stacks;
            }
            let _ = self.apply_track_stack_gains();
            return false;
        }
        true
    }

    pub fn set_track_stack_gain(&self, id: u32, master_gain: f32) -> bool {
        if !master_gain.is_finite() || !(0.0..=2.0).contains(&master_gain) {
            return false;
        }
        let previous_gain = {
            let Ok(mut stacks) = self.track_stacks.lock() else {
                return false;
            };
            let Some(stack) = stacks.iter_mut().find(|stack| stack.id == id) else {
                return false;
            };
            let previous_gain = stack.master_gain;
            stack.master_gain = master_gain;
            previous_gain
        };
        if self.apply_track_stack_gains() {
            return true;
        }
        if let Ok(mut stacks) = self.track_stacks.lock() {
            if let Some(stack) = stacks.iter_mut().find(|stack| stack.id == id) {
                stack.master_gain = previous_gain;
            }
        }
        let _ = self.apply_track_stack_gains();
        false
    }
}
