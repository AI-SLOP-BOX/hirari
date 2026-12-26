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
}
