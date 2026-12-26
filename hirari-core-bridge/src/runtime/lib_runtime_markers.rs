impl HirariCore {
    pub fn step_sequencer_patterns_json(&self) -> String {
        self.step_sequencer_patterns
            .lock()
            .ok()
            .and_then(|patterns| serde_json::to_string(&*patterns).ok())
            .unwrap_or_else(|| "[]".to_owned())
    }

    /// Replace the persisted step-sequencer pattern display settings.
    ///
    /// Validation accepts a pattern when its track exists and is
    /// MIDI/Instrument — and, when `region_id != 0`, the region is also
    /// present on that track — with unique lane pitches (≤ 127), an allowed
    /// resolution (4/8/16/32/64) and a feel (≤ 2), at most 1 024 patterns,
    /// and no duplicate `(track_id, region_id)` scopes.
    pub fn set_step_sequencer_patterns_json(&self, snapshot: &str) -> bool {
        let Ok(patterns) = serde_json::from_str::<
            Vec<crate::project::StepSequencerPatternContract>,
        >(snapshot) else {
            return false;
        };
        if patterns.len() > 1024 {
            return false;
        }
        let Ok(layout) =
            serde_json::from_str::<serde_json::Value>(&self.get_project_layout_json())
        else {
            return false;
        };
        // Track types by id and the owning track per region id, for the
        // existence/ownership checks the document-level validator applies.
        let mut track_types = std::collections::HashMap::with_capacity(8);
        let mut region_owner = std::collections::HashMap::with_capacity(32);
        for track in layout
            .as_array()
            .into_iter()
            .flatten()
        {
            let Some(id) = track.get("id").and_then(serde_json::Value::as_u64) else {
                continue;
            };
            let track_type = track
                .get("type")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .to_owned();
            track_types.insert(id, track_type);
            for region in track
                .get("regions")
                .and_then(serde_json::Value::as_array)
                .into_iter()
                .flatten()
            {
                if let Some(region_id) = region.get("id").and_then(serde_json::Value::as_u64) {
                    region_owner.insert(region_id, id);
                }
            }
        }
        let mut unique_scope = std::collections::HashSet::with_capacity(patterns.len());
        for pattern in &patterns {
            if pattern.track_id == 0 {
                return false;
            }
            let Some(track_type) = track_types.get(&u64::from(pattern.track_id)) else {
                return false;
            };
            if !matches!(track_type.as_str(), "Midi" | "MIDI" | "Instrument") {
                return false;
            }
            if !matches!(pattern.resolution, 4 | 8 | 16 | 32 | 64)
                || pattern.feel > 2
                || pattern
                    .lane_steps
                    .iter()
                    .any(|steps| *steps == 0 || *steps > 128)
            {
                return false;
            }
            let unique_pitches: std::collections::HashSet<u8> =
                pattern.lane_pitches.iter().copied().collect();
            if unique_pitches.len() != pattern.lane_pitches.len() {
                return false;
            }
            if pattern.region_id != 0 {
                match region_owner.get(&u64::from(pattern.region_id)) {
                    Some(owner) if *owner == u64::from(pattern.track_id) => {}
                    _ => return false,
                }
            }
            if !unique_scope.insert((pattern.track_id, pattern.region_id)) {
                return false;
            }
        }
        let Ok(mut current) = self.step_sequencer_patterns.lock() else {
            return false;
        };
        *current = patterns;
        true
    }

    pub fn track_stacks_json(&self) -> String {
        self.track_stacks
            .lock()
            .ok()
            .and_then(|stacks| serde_json::to_string(&*stacks).ok())
            .unwrap_or_else(|| "[]".to_owned())
    }

    pub fn markers_json(&self) -> String {
        self.markers
            .lock()
            .ok()
            .and_then(|value| serde_json::to_string(&*value).ok())
            .unwrap_or_else(|| "[]".to_owned())
    }

    pub fn restore_markers_json(&self, snapshot: &str) -> bool {
        let Ok(mut candidate) = serde_json::from_str::<Vec<MarkerContract>>(snapshot) else {
            return false;
        };
        let mut ids = HashSet::with_capacity(candidate.len());
        if candidate.len() > 65_536
            || candidate
                .iter()
                .any(|marker| marker.validate().is_err() || !ids.insert(marker.id))
        {
            return false;
        }
        // Canonical order is (beat, id), matching `upsert_marker`. Storing
        // the file's order verbatim let an unsorted hand-edited table
        // survive until the next upsert re-sorted the whole list on save.
        candidate.sort_by(|a, b| a.beat.total_cmp(&b.beat).then_with(|| a.id.cmp(&b.id)));
        let Ok(mut current) = self.markers.lock() else {
            return false;
        };
        *current = candidate;
        true
    }

    /// Upserts a point marker. This is a whole-struct replace: calling it
    /// for an id that previously carried a range CLEARS any existing
    /// `end_beat`. Use [`Self::upsert_marker_with_end_beat`] to preserve or
    /// set a range explicitly. Like every marker mutator, a change is one
    /// marker-history entry (and clears marker redo); an identical rewrite
    /// records nothing. Bulk/load replacement stays on
    /// [`Self::restore_markers_json`], which records nothing.
    pub fn upsert_marker(&self, id: u32, label: &str, beat: f64, color: &str) -> bool {
        self.upsert_marker_with_end_beat(id, label, beat, color, None)
    }

    pub fn upsert_marker_with_end_beat(
        &self,
        id: u32,
        label: &str,
        beat: f64,
        color: &str,
        end_beat: Option<f64>,
    ) -> bool {
        let marker = MarkerContract {
            id,
            label: label.to_owned(),
            beat,
            color: color.to_owned(),
            end_beat,
        };
        if marker.validate().is_err() {
            return false;
        }
        let Ok(mut markers) = self.markers.lock() else {
            return false;
        };
        let before = markers.clone();
        if let Some(existing) = markers.iter_mut().find(|item| item.id == id) {
            *existing = marker;
        } else if markers.len() >= 65_536 {
            return false;
        } else {
            markers.push(marker);
        }
        markers.sort_by(|a, b| a.beat.total_cmp(&b.beat).then_with(|| a.id.cmp(&b.id)));
        let after = markers.clone();
        drop(markers);
        self.record_marker_snapshot(before, after);
        self.publish_production_event(crate::production_events::ProductionEvent::MarkerChanged {
            marker_id: id,
        });
        true
    }

    pub fn upsert_marker_diagnostic_json(
        &self,
        id: u32,
        label: &str,
        beat: f64,
        color: &str,
        end_beat: Option<f64>,
    ) -> String {
        if !self.upsert_marker_with_end_beat(id, label, beat, color, end_beat) {
            return serde_json::json!({
                "ok": false,
                "code": "marker_rejected",
                "retryable": false,
                "marker_id": id,
            })
            .to_string();
        }
        serde_json::json!({
            "ok": true,
            "operation": "upsert_marker",
            "marker_id": id,
            "beat": beat,
            "end_beat": end_beat,
        })
        .to_string()
    }

    /// Sets (or, with `None`, clears) the range end of an existing marker,
    /// as one marker-history entry (one undo step, clearing marker redo;
    /// setting the end already stored records nothing). Returns false for
    /// an unknown id or an invalid end, leaving the stored marker and
    /// history untouched. The start beat is unchanged, so no re-sort is
    /// needed.
    pub fn set_marker_range(&self, id: u32, end_beat: Option<f64>) -> bool {
        let Ok(mut markers) = self.markers.lock() else {
            return false;
        };
        let before = markers.clone();
        let Some(existing) = markers.iter_mut().find(|item| item.id == id) else {
            return false;
        };
        let mut candidate = existing.clone();
        candidate.end_beat = end_beat;
        if candidate.validate().is_err() {
            return false;
        }
        existing.end_beat = end_beat;
        let after = markers.clone();
        drop(markers);
        self.record_marker_snapshot(before, after);
        self.publish_production_event(crate::production_events::ProductionEvent::MarkerChanged {
            marker_id: id,
        });
        true
    }

    pub fn set_marker_range_diagnostic_json(&self, id: u32, end_beat: Option<f64>) -> String {
        // Distinguish an absent marker from a rejected range so callers
        // can tell "no such id" apart from "invalid end".
        let exists = self
            .markers
            .lock()
            .map(|markers| markers.iter().any(|marker| marker.id == id))
            .unwrap_or(false);
        if !exists {
            return serde_json::json!({
                "ok": false,
                "code": "marker_not_found",
                "retryable": false,
                "marker_id": id,
            })
            .to_string();
        }
        if !self.set_marker_range(id, end_beat) {
            return serde_json::json!({
                "ok": false,
                "code": "marker_rejected",
                "retryable": false,
                "marker_id": id,
                "end_beat": end_beat,
            })
            .to_string();
        }
        serde_json::json!({
            "ok": true,
            "operation": "set_marker_range",
            "marker_id": id,
            "end_beat": end_beat,
        })
        .to_string()
    }

    /// Moves (or resizes) the marker `id` to `beat` with the explicit
    /// range end `end_beat`, preserving its label and color, as one
    /// marker-history entry (one undo step). This mirrors the chord
    /// track's snapshot pattern (`move_chord_event` /
    /// `record_chord_snapshot`): the whole marker table is captured
    /// before/after and `undo()`/`redo()` replay it when the native
    /// undo stack is empty. Returns false — without touching the table
    /// or history — for an unknown id or an invalid candidate; moving
    /// to the current beat/end is a true no-op that records nothing.
    /// Callers that shift a ranged marker pass the shifted end
    /// themselves; `None` keeps (or makes) it a point marker.
    pub fn move_marker(&self, id: u32, beat: f64, end_beat: Option<f64>) -> bool {
        let Ok(mut markers) = self.markers.lock() else {
            return false;
        };
        let before = markers.clone();
        let Some(existing) = markers.iter_mut().find(|item| item.id == id) else {
            return false;
        };
        let mut candidate = existing.clone();
        candidate.beat = beat;
        candidate.end_beat = end_beat;
        if candidate.validate().is_err() {
            return false;
        }
        *existing = candidate;
        markers.sort_by(|a, b| a.beat.total_cmp(&b.beat).then_with(|| a.id.cmp(&b.id)));
        let after = markers.clone();
        drop(markers);
        self.record_marker_snapshot(before, after);
        self.publish_production_event(crate::production_events::ProductionEvent::MarkerChanged {
            marker_id: id,
        });
        true
    }

    /// Renames the marker `id` to `label`, preserving its beat, range
    /// end and color exactly as stored, as one marker-history entry
    /// (one undo step, mirroring `move_marker`). Returns false —
    /// without touching the table or history — for an unknown id or a
    /// label `MarkerContract::validate` rejects; renaming to the
    /// current label is a true no-op that records nothing. The label
    /// is stored as passed (callers trim); duplicate labels are
    /// allowed, validation has no uniqueness rule.
    pub fn rename_marker(&self, id: u32, label: &str) -> bool {
        let Ok(mut markers) = self.markers.lock() else {
            return false;
        };
        let before = markers.clone();
        let Some(existing) = markers.iter_mut().find(|item| item.id == id) else {
            return false;
        };
        let mut candidate = existing.clone();
        candidate.label = label.to_owned();
        if candidate.validate().is_err() {
            return false;
        }
        *existing = candidate;
        let after = markers.clone();
        drop(markers);
        self.record_marker_snapshot(before, after);
        self.publish_production_event(crate::production_events::ProductionEvent::MarkerChanged {
            marker_id: id,
        });
        true
    }

    /// Trims the oldest marker-history entries down to exactly `cap`,
    /// draining oldest entries regardless of `depth_after` group
    /// boundaries. A partially drained group still bundles on
    /// undo/redo (the helpers consume the surviving contiguous entries
    /// together): undo installs the earliest survivor's `before`, so
    /// moves whose entries were trimmed stay applied — exactly cap
    /// semantics, as with the native undo cap dropping its oldest
    /// steps. Each entry carries full `before`/`after` snapshots and
    /// the surviving chain stays linked, so the earliest survivor is
    /// a consistent undo target.
    fn trim_marker_history_to_cap(history: &mut Vec<crate::MarkerHistoryEntry>, cap: usize) {
        if history.len() > cap {
            let excess = history.len() - cap;
            history.drain(..excess);
        }
    }

    fn record_marker_snapshot(
        &self,
        before: Vec<MarkerContract>,
        after: Vec<MarkerContract>,
    ) {
        if before == after {
            return;
        }
        // depth_after is the native undo depth at record time so the
        // restore in arrangement_history can match this entry when
        // unwinding to exactly that depth. Hardcoding 0 strands the
        // entry whenever any native edit exists (the pop-at-depth-0
        // path never runs and a depth match above 0 never hits).
        // Entries recorded at the same depth form one bundled group:
        // the native-depth undo/redo helpers consume the whole group
        // together (earliest `before` on undo, latest `after` on
        // redo) instead of replaying single entries.
        let depth_after = self.engine_opt().map_or(0, |e| e.get_undo_count());
        // Bound the stack by the live undo-depth preference (the
        // native manager's cap: persisted `undo_max_depth` clamped to
        // 8..=1024, default 128 with no engine) so full-table
        // snapshots cannot accumulate without bound. Marker redo
        // needs no trim of its own: recording clears it, and it only
        // regrows by undo pops moving entries out of this capped
        // history, so it can never exceed the history it came from.
        let cap = self.undo_max_depth();
        // Poison parity (round-35 P3): a poisoned history lock drops
        // the snapshot WITHOUT clearing redo — clearing redo while
        // recording nothing would silently destroy the user's redo
        // path for an edit that produced no undo entry. (Release
        // builds panic="abort", so poison is dev-only; the ordering
        // is still the honest one.)
        let recorded = if let Ok(mut history) = self.marker_history.lock() {
            history.push(crate::MarkerHistoryEntry {
                depth_after,
                before,
                after,
            });
            Self::trim_marker_history_to_cap(&mut history, cap);
            true
        } else {
            false
        };
        if !recorded {
            return;
        }
        if let Ok(mut redo) = self.marker_redo_history.lock() {
            redo.clear();
        }
    }

    /// Engages the transport cycle over a ranged marker's span. Returns
    /// false when the marker is unknown, is a point marker, or the engine
    /// refuses the converted cycle range.
    pub fn set_cycle_from_marker(&self, id: u32) -> bool {
        let range = self
            .markers
            .lock()
            .ok()
            .and_then(|markers| {
                markers
                    .iter()
                    .find(|marker| marker.id == id)
                    .map(|marker| (marker.beat, marker.end_beat))
            });
        let Some((beat, Some(end_beat))) = range else {
            return false;
        };
        self.set_cycle_range(
            self.beats_to_samples(beat),
            self.beats_to_samples(end_beat),
            true,
        )
    }

    pub fn set_cycle_from_marker_diagnostic_json(&self, id: u32) -> String {
        let range = self
            .markers
            .lock()
            .ok()
            .and_then(|markers| {
                markers
                    .iter()
                    .find(|marker| marker.id == id)
                    .map(|marker| (marker.beat, marker.end_beat))
            });
        let Some((beat, end_beat)) = range else {
            return serde_json::json!({
                "ok": false,
                "code": "marker_not_found",
                "retryable": false,
                "marker_id": id,
            })
            .to_string();
        };
        let Some(end_beat) = end_beat else {
            return serde_json::json!({
                "ok": false,
                "code": "marker_has_no_range",
                "retryable": false,
                "marker_id": id,
            })
            .to_string();
        };
        let start_sample = self.beats_to_samples(beat);
        let end_sample = self.beats_to_samples(end_beat);
        if !self.set_cycle_range(start_sample, end_sample, true) {
            return serde_json::json!({
                "ok": false,
                "code": "invalid_cycle_range",
                "retryable": false,
                "marker_id": id,
                "start_sample": start_sample,
                "end_sample": end_sample,
            })
            .to_string();
        }
        serde_json::json!({
            "ok": true,
            "operation": "set_cycle_from_marker",
            "marker_id": id,
            "start_sample": start_sample,
            "end_sample": end_sample,
        })
        .to_string()
    }

    /// Ranged markers as named export ranges, in canonical store order.
    /// Beats are converted to samples at call time; markers whose span
    /// collapses to an empty sample range, or whose label fails the
    /// `NamedExportRange` name rules, are skipped.
    pub fn cycle_marker_export_ranges(&self) -> Vec<crate::advanced_export_engine::NamedExportRange> {
        let ranged: Vec<(u32, String, f64, f64)> = match self.markers.lock() {
            Ok(markers) => markers
                .iter()
                .filter_map(|marker| {
                    marker
                        .end_beat
                        .map(|end_beat| (marker.id, marker.label.clone(), marker.beat, end_beat))
                })
                .collect(),
            Err(_) => return Vec::new(),
        };
        let mut ranges = Vec::new();
        for (id, name, beat, end_beat) in ranged {
            let start_sample = self.beats_to_samples(beat);
            let end_sample = self.beats_to_samples(end_beat);
            if start_sample >= end_sample {
                continue;
            }
            // Mirror `NamedExportRange::validate` (private to its module):
            // id nonzero, trimmed name non-empty and <= 256 bytes, no
            // filename-unsafe characters, and start < end.
            let unsafe_name = name.contains('\0')
                || name.contains('/')
                || name.contains('\\')
                || name.contains("..")
                || name.chars().any(char::is_control);
            if id == 0 || name.trim().is_empty() || name.len() > 256 || unsafe_name {
                continue;
            }
            ranges.push(crate::advanced_export_engine::NamedExportRange {
                id,
                name,
                start_sample,
                end_sample,
            });
        }
        ranges
    }

    /// Deletes the marker `id` as one marker-history entry (one undo
    /// step, clearing marker redo). Returns false — without touching
    /// the table or history — when no marker carries that id.
    pub fn delete_marker(&self, id: u32) -> bool {
        let Ok(mut markers) = self.markers.lock() else {
            return false;
        };
        let before = markers.clone();
        markers.retain(|marker| marker.id != id);
        let changed = markers.len() != before.len();
        let after = markers.clone();
        drop(markers);
        if changed {
            self.record_marker_snapshot(before, after);
            self.publish_production_event(
                crate::production_events::ProductionEvent::MarkerChanged { marker_id: id },
            );
        }
        changed
    }

    /// Splits the ranged marker `id` at `beat` into two adjacent ranged
    /// markers (the original keeps the start and ends at `beat`; a new
    /// marker with the same label/color starts at `beat` and keeps the
    /// old end) as one marker-history entry (one undo).
    pub fn split_marker_range(&self, id: u32, beat: f64) -> Option<u32> {
        if !beat.is_finite() {
            return None;
        }
        let Ok(mut markers) = self.markers.lock() else {
            return None;
        };
        let before = markers.clone();
        let index = markers.iter().position(|marker| marker.id == id)?;
        let mut first = markers[index].clone();
        let end = first.end_beat?;
        if beat <= first.beat || beat >= end {
            return None;
        }
        let new_id = markers
            .iter()
            .map(|marker| marker.id)
            .max()
            .unwrap_or(0)
            .checked_add(1)?;
        let mut second = first.clone();
        second.id = new_id;
        second.beat = beat;
        first.end_beat = Some(beat);
        markers[index] = first;
        markers.push(second);
        markers.sort_by(|a, b| a.beat.total_cmp(&b.beat).then_with(|| a.id.cmp(&b.id)));
        let after = markers.clone();
        drop(markers);
        self.record_marker_snapshot(before, after);
        Some(new_id)
    }

    /// Removes every marker as one marker-history entry (one undo).
    /// Returns the number removed; an empty table records nothing.
    pub fn clear_markers(&self) -> usize {
        let Ok(mut markers) = self.markers.lock() else {
            return 0;
        };
        let before = markers.clone();
        let removed = before.len();
        if removed == 0 {
            return 0;
        }
        markers.clear();
        let after = markers.clone();
        drop(markers);
        self.record_marker_snapshot(before, after);
        removed
    }

    /// Seeds the fresh-project table only. `new_project` clears the
    /// marker histories around this call, and like
    /// `restore_markers_json` it records no history of its own.
    // Batch 572: authored repeat sections mirror. Canonical
    // order is (start_beat, end_beat, id); sections may touch
    // but never overlap. Edits are undo-recorded since batch
    // 573 (the bulk restore below records nothing, like the
    // marker restore).

    /// Records one repeat-section snapshot pair (batch 573):
    /// the key-event pattern verbatim (depth_after = native
    /// undo depth, same-depth entries bundle, capped by the
    /// live undo-depth preference, recording clears redo;
    /// poisoned history lock drops the snapshot without
    /// clearing redo).
    fn record_repeat_section_snapshot(
        &self,
        before: Vec<crate::project_contracts::RepeatSectionContract>,
        after: Vec<crate::project_contracts::RepeatSectionContract>,
    ) {
        if before == after {
            return;
        }
        let depth_after = self.engine_opt().map_or(0, |e| e.get_undo_count());
        let cap = self.undo_max_depth();
        let recorded = if let Ok(mut history) = self.repeat_section_history.lock() {
            history.push(crate::RepeatSectionHistoryEntry {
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
        if let Ok(mut redo) = self.repeat_section_redo_history.lock() {
            redo.clear();
        }
    }
    pub fn repeat_sections_json(&self) -> String {
        self.repeat_sections
            .lock()
            .ok()
            .and_then(|value| serde_json::to_string(&*value).ok())
            .unwrap_or_else(|| "[]".to_owned())
    }

    /// Pushes the authored repeat window (beats converted to
    /// samples at publish time) into the engine block for
    /// realtime jumps (batch 574). Best-effort: no engine, no
    /// publish. Sections collapsing under conversion drop out.
    pub(crate) fn publish_repeat_sections_to_engine(&self) {
        let Some(engine) = self.engine_opt() else {
            return;
        };
        let Ok(sections) = self.repeat_sections.lock() else {
            return;
        };
        let pairs: Vec<(u64, u64)> = sections
            .iter()
            .map(|section| {
                (
                    self.beats_to_samples(section.start_beat),
                    self.beats_to_samples(section.end_beat),
                )
            })
            .filter(|(start, end)| end > start)
            .collect();
        drop(sections);
        crate::engine_transport::set_repeat_sections(engine.get_core(), &pairs);
    }

    pub fn restore_repeat_sections_json(&self, snapshot: &str) -> bool {
        let Ok(mut candidate) =
            serde_json::from_str::<Vec<crate::project_contracts::RepeatSectionContract>>(snapshot)
        else {
            return false;
        };
        if candidate.len() > 1024 {
            return false;
        }
        let mut ids = HashSet::with_capacity(candidate.len());
        if candidate
            .iter()
            .any(|section| section.validate().is_err() || !ids.insert(section.id))
        {
            return false;
        }
        candidate.sort_by(|a, b| {
            a.start_beat
                .total_cmp(&b.start_beat)
                .then_with(|| a.end_beat.total_cmp(&b.end_beat))
                .then_with(|| a.id.cmp(&b.id))
        });
        if candidate.windows(2).any(|pair| pair[1].start_beat < pair[0].end_beat) {
            return false;
        }
        let Ok(mut current) = self.repeat_sections.lock() else {
            return false;
        };
        *current = candidate;
        drop(current);
        self.publish_repeat_sections_to_engine();
        true
    }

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

    pub fn set_track_stack_collapsed(&self, id: u32, collapsed: bool) -> bool {
        let Ok(mut stacks) = self.track_stacks.lock() else {
            return false;
        };
        let Some(stack) = stacks.iter_mut().find(|stack| stack.id == id) else {
            return false;
        };
        stack.collapsed = collapsed;
        true
    }

    pub fn delete_track_stack(&self, id: u32) -> bool {
        if id == 0 {
            return false;
        }
        let Some(stack) = (match self.track_stacks.lock() {
            Ok(stacks) => stacks.iter().find(|stack| stack.id == id).cloned(),
            Err(_) => None,
        }) else {
            return false;
        };
        if stack.muted || stack.solo {
            if let Some(engine) = self.engine_opt() {
                if let Some(states) = self.stack_member_states(&stack.member_track_ids) {
                    if stack.muted {
                        let baseline = self
                            .track_stack_muted_members
                            .lock()
                            .ok()
                            .and_then(|maps| maps.get(&id).cloned())
                            .unwrap_or_default();
                        let targets: Vec<(u32, bool)> = stack
                            .member_track_ids
                            .iter()
                            .map(|member| (*member, baseline.contains(member)))
                            .collect();
                        let _ = Self::apply_stack_member_toggle(engine, &states, &targets, true);
                    }
                    if stack.solo {
                        let baseline = self
                            .track_stack_solo_members
                            .lock()
                            .ok()
                            .and_then(|maps| maps.get(&id).cloned())
                            .unwrap_or_default();
                        let targets: Vec<(u32, bool)> = stack
                            .member_track_ids
                            .iter()
                            .map(|member| (*member, baseline.contains(member)))
                            .collect();
                        let _ = Self::apply_stack_member_toggle(engine, &states, &targets, false);
                    }
                }
            }
        }
        if let Ok(mut maps) = self.track_stack_muted_members.lock() {
            maps.remove(&id);
        }
        if let Ok(mut maps) = self.track_stack_solo_members.lock() {
            maps.remove(&id);
        }
        let Ok(mut stacks) = self.track_stacks.lock() else {
            return false;
        };
        let before = stacks.len();
        stacks.retain(|stack| stack.id != id);
        if stacks.len() == before {
            return false;
        }
        drop(stacks);
        self.apply_track_stack_gains()
    }

    pub fn add_track_stack_member(&self, stack_id: u32, track_id: u32) -> bool {
        if stack_id == 0 || track_id == 0 {
            return false;
        }
        let (muted, solo) = {
            let Ok(mut stacks) = self.track_stacks.lock() else {
                return false;
            };
            let Some(stack) = stacks.iter_mut().find(|stack| stack.id == stack_id) else {
                return false;
            };
            if stack.member_track_ids.contains(&track_id) {
                return true;
            }
            stack.member_track_ids.push(track_id);
            stack.member_track_ids.sort_unstable();
            (stack.muted, stack.solo)
        };
        if let (Ok(mut bases), Some(engine)) =
            (self.track_stack_base_volumes.lock(), self.engine_opt())
        {
            bases
                .entry(track_id)
                .or_insert_with(|| engine.get_track_volume(track_id));
        }
        let rollback = |core: &Self| {
            if let Ok(mut stacks) = core.track_stacks.lock() {
                if let Some(stack) = stacks.iter_mut().find(|stack| stack.id == stack_id) {
                    stack.member_track_ids.retain(|member| *member != track_id);
                }
            }
            let _ = core.apply_track_stack_gains();
        };
        if !self.apply_track_stack_gains() {
            rollback(self);
            return false;
        }
        if muted || solo {
            let Some(engine) = self.engine_opt() else {
                rollback(self);
                return false;
            };
            let Some(states) = self.stack_member_states(&[track_id]) else {
                rollback(self);
                return false;
            };
            let Some(&(was_muted, was_solo)) = states.get(&track_id) else {
                rollback(self);
                return false;
            };
            if muted {
                if !engine.set_track_mute(track_id, true) {
                    rollback(self);
                    return false;
                }
                if was_muted {
                    if let Ok(mut maps) = self.track_stack_muted_members.lock() {
                        let entry = maps.entry(stack_id).or_default();
                        if !entry.contains(&track_id) {
                            entry.push(track_id);
                            entry.sort_unstable();
                        }
                    }
                }
            }
            if solo {
                if !engine.set_track_solo(track_id, true) {
                    if muted {
                        let _ = engine.set_track_mute(track_id, was_muted);
                        if was_muted {
                            if let Ok(mut maps) = self.track_stack_muted_members.lock() {
                                if let Some(entry) = maps.get_mut(&stack_id) {
                                    entry.retain(|member| *member != track_id);
                                }
                            }
                        }
                    }
                    rollback(self);
                    return false;
                }
                if was_solo {
                    if let Ok(mut maps) = self.track_stack_solo_members.lock() {
                        let entry = maps.entry(stack_id).or_default();
                        if !entry.contains(&track_id) {
                            entry.push(track_id);
                            entry.sort_unstable();
                        }
                    }
                }
            }
        }
        true
    }
}

impl HirariCore {
    pub fn arranger_sections_json(&self) -> String {
        self.arranger_sections
            .lock()
            .ok()
            .and_then(|sections| serde_json::to_string(&*sections).ok())
            .unwrap_or_else(|| "[]".to_owned())
    }

    pub fn restore_arranger_sections_json(&self, snapshot: &str) -> bool {
        let Ok(mut candidate) =
            serde_json::from_str::<Vec<crate::project_contracts::ArrangerSectionContract>>(snapshot)
        else {
            return false;
        };
        if candidate.len() > 256 {
            return false;
        }
        let mut ids = std::collections::HashSet::with_capacity(candidate.len());
        for section in &candidate {
            if section.validate().is_err() || !ids.insert(section.id) {
                return false;
            }
        }
        // Segments tile the timeline: two segments may not overlap.
        let mut sorted = candidate.clone();
        sorted.sort_by_key(|section| (section.start_sample, section.end_sample));
        for pair in sorted.windows(2) {
            if pair[1].start_sample < pair[0].end_sample {
                return false;
            }
        }
        // Canonical order is timeline order, matching
        // `upsert_arranger_section`; store the sorted table (the overlap
        // check above already produced it) instead of the file's order.
        candidate.sort_by_key(|section| (section.start_sample, section.end_sample));
        let Ok(mut current) = self.arranger_sections.lock() else {
            return false;
        };
        *current = candidate;
        true
    }

    /// Inserts or updates one arranger section. The section replaces any
    /// previous definition with the same id; it refuses when the new range
    /// would overlap a different section (segments tile the timeline, so
    /// the caller nudges instead of stacking).
    pub fn upsert_arranger_section(
        &self,
        id: u32,
        name: &str,
        start_sample: u64,
        end_sample: u64,
    ) -> bool {
        if id == 0 || end_sample <= start_sample {
            return false;
        }
        let section = crate::project_contracts::ArrangerSectionContract {
            id,
            name: name.to_owned(),
            start_sample,
            end_sample,
        };
        if section.validate().is_err() {
            return false;
        }
        let Ok(mut current) = self.arranger_sections.lock() else {
            return false;
        };
        // The upsert is atomic: either the new definition is fully
        // installed or the stored set is untouched. Overlap is checked
        // against every other id; the same id replaces in place.
        if current.iter().any(|existing| {
            existing.id != id
                && existing.start_sample < end_sample
                && start_sample < existing.end_sample
        }) || (current.len() == 256 && !current.iter().any(|existing| existing.id == id))
        {
            return false;
        }
        current.retain(|existing| existing.id != id);
        current.push(section);
        current.sort_by_key(|section| (section.start_sample, section.end_sample));
        true
    }

    pub fn delete_arranger_section(&self, id: u32) -> bool {
        let Ok(mut current) = self.arranger_sections.lock() else {
            return false;
        };
        let before = current.len();
        current.retain(|section| section.id != id);
        if current.len() == before {
            return false;
        }
        true
    }
}

impl HirariCore {
    pub fn grooves_json(&self) -> String {
        self.groove_templates
            .lock()
            .ok()
            .and_then(|value| serde_json::to_string(&*value).ok())
            .unwrap_or_else(|| "[]".to_owned())
    }

    pub fn groove_template(&self, id: u32) -> Option<crate::project_contracts::GrooveMapContract> {
        self.groove_templates
            .lock()
            .ok()?
            .iter()
            .find(|groove| groove.id == id)
            .cloned()
    }

    pub fn restore_grooves_json(&self, snapshot: &str) -> bool {
        let Ok(mut candidate) =
            serde_json::from_str::<Vec<crate::project_contracts::GrooveMapContract>>(snapshot)
        else {
            return false;
        };
        if candidate.len() > 4096 {
            return false;
        }
        let mut ids = HashSet::with_capacity(candidate.len());
        let mut total_points = 0usize;
        for groove in &candidate {
            if groove.validate().is_err() || !ids.insert(groove.id) {
                return false;
            }
            total_points += groove.points.len();
            if total_points > 1_000_000 {
                return false;
            }
        }
        candidate.sort_by_key(|groove| groove.id);
        let Ok(mut current) = self.groove_templates.lock() else {
            return false;
        };
        *current = candidate;
        true
    }

    pub fn upsert_groove(&self, groove: crate::project_contracts::GrooveMapContract) -> bool {
        if groove.validate().is_err() {
            return false;
        }
        let id = groove.id;
        let Ok(mut current) = self.groove_templates.lock() else {
            return false;
        };
        // Mirror the aggregate cap `restore_grooves_json` (and document
        // admission) applies: one template may validate with up to 1M
        // points, but the whole table must stay within 1M points or a
        // saved document would fail to reload. A same-id replace frees
        // the old template's points before counting the new one.
        let others_points = current
            .iter()
            .filter(|item| item.id != id)
            .map(|item| item.points.len())
            .sum::<usize>();
        if others_points.saturating_add(groove.points.len()) > 1_000_000 {
            return false;
        }
        if let Some(existing) = current.iter_mut().find(|item| item.id == id) {
            *existing = groove;
        } else if current.len() >= 4096 {
            return false;
        } else {
            current.push(groove);
            current.sort_by_key(|item| item.id);
        }
        true
    }

    pub fn upsert_groove_json(&self, snapshot: &str) -> bool {
        let Ok(groove) =
            serde_json::from_str::<crate::project_contracts::GrooveMapContract>(snapshot)
        else {
            return false;
        };
        self.upsert_groove(groove)
    }

    pub fn upsert_groove_diagnostic_json(
        &self,
        groove: &crate::project_contracts::GrooveMapContract,
    ) -> String {
        if !self.upsert_groove(groove.clone()) {
            return serde_json::json!({
                "ok": false,
                "code": "groove_rejected",
                "retryable": false,
                "groove_id": groove.id,
            })
            .to_string();
        }
        serde_json::json!({
            "ok": true,
            "operation": "upsert_groove",
            "groove_id": groove.id,
            "name": groove.name,
            "point_count": groove.points.len(),
            "length_ticks": groove.length_ticks,
        })
        .to_string()
    }

    pub fn delete_groove(&self, id: u32) -> bool {
        let Ok(mut current) = self.groove_templates.lock() else {
            return false;
        };
        let before = current.len();
        current.retain(|groove| groove.id != id);
        current.len() != before
    }

    pub fn delete_groove_diagnostic_json(&self, id: u32) -> String {
        if !self.delete_groove(id) {
            return serde_json::json!({
                "ok": false,
                "code": "groove_not_found",
                "retryable": false,
                "groove_id": id,
            })
            .to_string();
        }
        serde_json::json!({
            "ok": true,
            "operation": "delete_groove",
            "groove_id": id,
        })
        .to_string()
    }
}
