/// Outcome of a successful comp flatten: where the rendered region landed.
struct FlattenedCompRegion {
    track_id: u32,
    region_id: u32,
    start_sample: u64,
    frames: u64,
}

impl HirariCore {
    /// Returns the next stable take identity from the persisted comp registry.
    /// The recording preview keeps only a bounded recent history, so its
    /// length cannot be used as the project-wide comp take ID.
    pub fn next_comp_take_id(&self) -> u32 {
        let Ok(comp) = self.comping.lock() else {
            return 0;
        };
        comp.takes
            .iter()
            .map(|take| take.id)
            .max()
            .map_or(1, |id| id.checked_add(1).unwrap_or(0))
    }

    /// Registers a recorded take as a source for non-destructive comping.
    /// Take metadata lives in the Core so the Arrange view and renderer use
    /// the same boundaries instead of maintaining competing selections.
    pub fn register_comp_take(
        &self,
        take_id: u32,
        name: &str,
        start_sample: u64,
        end_sample: u64,
    ) -> bool {
        self.register_comp_take_with_regions(take_id, name, start_sample, end_sample, Vec::new())
    }

    /// Registers a take together with the native regions that contain its
    /// recorded audio. These links let later comp operations reach the actual
    /// arrangement signal instead of stopping at take metadata.
    pub fn register_comp_take_with_regions(
        &self,
        take_id: u32,
        name: &str,
        start_sample: u64,
        end_sample: u64,
        regions: Vec<comping::TakeRegion>,
    ) -> bool {
        if take_id == 0 || end_sample <= start_sample || name.trim().is_empty() {
            return false;
        }
        let before = self.comping_snapshot_json();
        let changed = self
            .comping
            .lock()
            .map(|mut comp| {
                if comp.takes.iter().any(|take| take.id == take_id) {
                    return false;
                }
                comp.add_take(comping::Take {
                    id: take_id,
                    name: name.chars().take(128).collect(),
                    start_sample,
                    end_sample,
                    regions,
                    lane: false,
                });
                comp.takes.last().is_some_and(|take| take.id == take_id)
            })
            .unwrap_or(false);
        if changed {
            if let Ok(before) = serde_json::from_str::<comping::CompingOrchestrator>(&before) {
                self.record_comping_history(before);
            }
        }
        changed
    }

    /// Plans MIDI lane-take registration for a folded cycle commit
    /// (batch 420 foundation): when the committed notes span more
    /// than one unwrapped pass, returns one lane take per
    /// (track, pass) group plus the (track_id, pass) -> take_id
    /// mapping used to stamp notes before publish. Single-pass
    /// commits return `None` (historical untagged behavior,
    /// unchanged). Registration itself happens after the note
    /// commit lands (`register_midi_lane_takes`), so a rejected
    /// note commit never leaves orphan takes; a failed registration
    /// after commit leaves notes tagged with unregistered ids,
    /// which the future comp filter treats as untagged.
    pub(crate) fn plan_midi_lane_takes(
        &self,
        notes: &[crate::project_contracts::MidiNoteContract],
        note_passes: &[u64],
    ) -> Option<(Vec<comping::Take>, std::collections::HashMap<(u32, u64), u32>)> {
        if notes.is_empty() || notes.len() != note_passes.len() {
            return None;
        }
        let mut spans: std::collections::BTreeMap<(u32, u64), (u64, u64)> =
            std::collections::BTreeMap::new();
        let mut distinct_passes = std::collections::HashSet::new();
        for (note, pass) in notes.iter().zip(note_passes.iter()) {
            distinct_passes.insert(*pass);
            let end = note
                .start_sample
                .saturating_add(note.length_samples.max(1));
            let entry = spans
                .entry((note.track_id, *pass))
                .or_insert((note.start_sample, end));
            entry.0 = entry.0.min(note.start_sample);
            entry.1 = entry.1.max(end);
        }
        if distinct_passes.len() <= 1 {
            return None;
        }
        let base = self.next_comp_take_id();
        if base == 0 {
            return None;
        }
        let mut takes = Vec::with_capacity(spans.len());
        let mut mapping = std::collections::HashMap::with_capacity(spans.len());
        for (index, ((track_id, pass), (start, end))) in spans.into_iter().enumerate() {
            let take_id = base.checked_add(index as u32)?;
            mapping.insert((track_id, pass), take_id);
            takes.push(comping::Take {
                id: take_id,
                name: format!("MIDI Pass {} · Track {} · #{take_id}", pass + 1, track_id),
                start_sample: start,
                end_sample: end.max(start + 1),
                regions: vec![comping::TakeRegion {
                    track_id,
                    region_id: 0,
                }],
                lane: true,
            });
        }
        Some((takes, mapping))
    }

    /// Registers planned MIDI lane takes in one comping-history step
    /// (batch 420): all-or-nothing like the audio cycle path (clone,
    /// add each, assign under lock only if unchanged meanwhile,
    /// record history once). No segments are created — playback does
    /// not consume lane takes yet (the note filter is the next
    /// increment), so registration alone changes nothing audible.
    pub(crate) fn register_midi_lane_takes(&self, takes: &[comping::Take]) -> bool {
        if takes.is_empty()
            || takes.iter().any(|take| {
                !take.lane
                    || take.id == 0
                    || take.start_sample >= take.end_sample
                    || take.name.trim().is_empty()
            })
        {
            return false;
        }
        let before = {
            let Ok(comp) = self.comping.lock() else {
                return false;
            };
            comp.clone()
        };
        let mut candidate = before.clone();
        for take in takes {
            let previous_len = candidate.takes.len();
            candidate.add_take(take.clone());
            if candidate.takes.len() != previous_len + 1 {
                return false;
            }
        }
        let Ok(mut current) = self.comping.lock() else {
            return false;
        };
        if *current != before {
            drop(current);
            return false;
        }
        *current = candidate;
        drop(current);
        self.record_comping_history(before);
        true
    }

    /// Republishes scheduled notes after a comp change so the batch-421
    /// lane filter re-evaluates against the new segments (segment
    /// changes alone never republish). No undo entry (record_undo=false):
    /// the comp change already recorded its own comping-history step;
    /// this only refreshes the engine-visible snapshot from unchanged
    /// authoring metadata. No-op when nothing is scheduled.
    fn republish_notes_after_comp_change(&self) {
        let notes = match self.scheduled_midi_notes.lock() {
            Ok(metadata) => metadata.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        };
        if notes.is_empty() {
            return;
        }
        let _ = self.replace_midi_note_contracts(notes, false);
    }

    /// Applies every audio-cycle pass to the comp registry while the caller's
    /// native region undo transaction is still open. The caller records one
    /// sidecar snapshot after that transaction commits.
    ///
    /// When `window_scores` scores more than one pass (see
    /// `cycle_auto_comp_window_scores`), the best-scoring take per window is
    /// swiped into the comp in place of the legacy blanket last-take
    /// retake, preserving comp material outside the new takes' range. Any
    /// failure to build or apply that auto-comp falls back to the legacy
    /// last-take selection below (which is also the exact single-pass
    /// behavior, unchanged), so scoring can never fail a recording.
    pub(crate) fn register_recording_cycle_takes(
        &self,
        takes: &[comping::Take],
        window_scores: &[(u64, u64, Vec<comping::ScoredTake>)],
    ) -> bool {
        if takes.is_empty() || takes.iter().any(|take| {
            take.id == 0 || take.start_sample >= take.end_sample || take.name.trim().is_empty()
        }) {
            return false;
        }
        let before = {
            let Ok(comp) = self.comping.lock() else { return false };
            comp.clone()
        };
        let mut candidate = before.clone();
        for take in takes {
            let previous_len = candidate.takes.len();
            candidate.add_take(take.clone());
            if candidate.takes.len() != previous_len + 1 {
                return false;
            }
        }
        let Some(selected) = takes.last().and_then(|take| {
            candidate.takes.iter().find(|candidate| candidate.id == take.id)
        }).cloned() else { return false };
        // Auto-comp attempt: per-window winners (coalesced by
        // `auto_comp_window_picks` through `auto_select_take`) swiped over
        // the range they cover, leaving any prior comp segments outside
        // that range — and their split fragments at its edges — intact.
        let auto_candidate = if takes.len() > 1 && !window_scores.is_empty() {
            candidate
                .auto_comp_window_picks(window_scores, 0)
                .and_then(|picks| {
                    let mut attempt = candidate.clone();
                    for segment in &picks {
                        let end = segment.start.checked_add(segment.len)?;
                        if !attempt.swipe_take_region(segment.take_id, segment.start, end, 0) {
                            return None;
                        }
                    }
                    attempt.audit_comping().then_some(attempt)
                })
        } else {
            None
        };
        let mut auto_applied = false;
        if let Some(auto) = auto_candidate {
            if self.apply_comping_audio_masks(&auto) {
                candidate = auto;
                auto_applied = true;
            } else {
                // Roll the masks back to the pre-recording comp, then let
                // the legacy path below rebuild and re-apply its own.
                let _ = self.apply_comping_audio_masks(&before);
            }
        }
        if !auto_applied {
            if candidate.current_comp.is_empty() {
                candidate.current_comp.push(comping::CompSegment {
                    take_id: selected.id,
                    start: selected.start_sample,
                    len: selected.end_sample - selected.start_sample,
                    crossfade_samples: 0,
                });
            } else {
                for segment in &mut candidate.current_comp {
                    segment.take_id = selected.id;
                }
                if !candidate.audit_comping() {
                    candidate.current_comp = vec![comping::CompSegment {
                        take_id: selected.id,
                        start: selected.start_sample,
                        len: selected.end_sample - selected.start_sample,
                        crossfade_samples: 0,
                    }];
                }
            }
            if !candidate.audit_comping() || !self.apply_comping_audio_masks(&candidate) {
                let _ = self.apply_comping_audio_masks(&before);
                return false;
            }
        }
        let Ok(mut current) = self.comping.lock() else {
            let _ = self.apply_comping_audio_masks(&before);
            return false;
        };
        if *current != before {
            drop(current);
            let _ = self.apply_comping_audio_masks(&before);
            return false;
        }
        *current = candidate;
        true
    }

    /// Removes an unreferenced comp take. Active segments are never silently
    /// rewritten; callers must clear or replace those segments first.
    pub fn remove_comp_take(&self, take_id: u32) -> bool {
        if take_id == 0 {
            return false;
        }
        let before = self.comping_snapshot_json();
        let Ok(mut comp) = self.comping.lock() else {
            return false;
        };
        if comp
            .current_comp
            .iter()
            .any(|segment| segment.take_id == take_id)
        {
            return false;
        }
        let Some(take) = comp.takes.iter().find(|take| take.id == take_id).cloned() else {
            return false;
        };
        for region in &take.regions {
            // Lane bindings (batch 430) carry no audio masks: region
            // 0 is the track-lane sentinel, not a native region, so
            // there is nothing to clear — skipping it keeps lane
            // takes deletable (previously the mask-clear lookup
            // failed on region 0 and refused the whole removal).
            if take.lane && region.region_id == 0 {
                continue;
            }
            if !self.set_region_comp_ranges(region.track_id, region.region_id, &[], false) {
                return false;
            }
        }
        let old_len = comp.takes.len();
        comp.takes.retain(|take| take.id != take_id);
        let changed = comp.takes.len() != old_len;
        drop(comp);
        if changed {
            if let Ok(before) = serde_json::from_str::<comping::CompingOrchestrator>(&before) {
                self.record_comping_history(before);
            }
        }
        changed
    }

    /// Replaces the current comp with sorted, non-overlapping segments.
    /// `crossfade_samples` is validated against each segment length.
    pub fn set_comp_segments(&self, segments: &[(u32, u64, u64, u32)]) -> bool {
        let mut segments = segments
            .iter()
            .map(
                |(take_id, start, len, crossfade_samples)| comping::CompSegment {
                    take_id: *take_id,
                    start: *start,
                    len: *len,
                    crossfade_samples: *crossfade_samples,
                },
            )
            .collect::<Vec<_>>();
        let before = self.comping_snapshot_json();
        let Ok(mut comp) = self.comping.lock() else {
            return false;
        };
        segments.sort_by_key(|segment| segment.start);
        // Mirror the document admission cap (and the orchestrator's own
        // refusal in `set_segments`): past it the bulk replace would
        // silently keep the old comp while reporting success instead
        // of refusing the oversized request outright.
        let valid = segments.len() <= crate::project::MAX_PROJECT_COMP_SEGMENTS
            && segments.iter().all(|segment| {
            segment.len > 0
                && segment.crossfade_samples as u64 <= segment.len
                && segment.start <= u64::MAX - segment.len
                && comp.takes.iter().any(|take| take.id == segment.take_id)
        }) && segments.windows(2).all(|pair| {
            pair[0].start <= u64::MAX - pair[0].len && pair[0].start + pair[0].len <= pair[1].start
        });
        if !valid {
            return false;
        }
        comp.set_segments(segments);
        let valid = comp.audit_comping();
        if valid {
            let candidate = comp.clone();
            if !self.apply_comping_audio_masks(&candidate) {
                if let Ok(previous) = serde_json::from_str::<comping::CompingOrchestrator>(&before)
                {
                    *comp = previous.clone();
                    drop(comp);
                    let _ = self.apply_comping_audio_masks(&previous);
                }
                return false;
            }
        }
        drop(comp);
        if valid {
            if let Ok(before) = serde_json::from_str::<comping::CompingOrchestrator>(&before) {
                self.record_comping_history(before);
            }
            self.republish_notes_after_comp_change();
        }
        valid
    }

    /// Applies one non-destructive quick-swipe over an absolute timeline range.
    /// Existing material outside the swipe is retained; intersected segments
    /// are split at the swipe edges and the selected take owns the new range.
    pub fn swipe_comp_take_region(
        &self,
        take_id: u32,
        start_sample: u64,
        end_sample: u64,
        crossfade_samples: u32,
    ) -> bool {
        if take_id == 0 || end_sample <= start_sample {
            return false;
        }
        let before = self.comping_snapshot_json();
        let Ok(mut comp) = self.comping.lock() else {
            return false;
        };
        let Some(take) = comp.takes.iter().find(|take| take.id == take_id) else {
            return false;
        };
        if start_sample < take.start_sample
            || end_sample > take.end_sample
            || crossfade_samples as u64 > end_sample - start_sample
        {
            return false;
        }

        let mut next = Vec::with_capacity(comp.current_comp.len().saturating_add(2));
        for segment in &comp.current_comp {
            let Some(segment_end) = segment.start.checked_add(segment.len) else {
                return false;
            };
            if segment_end <= start_sample || segment.start >= end_sample {
                next.push(segment.clone());
                continue;
            }
            if segment.start < start_sample {
                next.push(comping::CompSegment {
                    take_id: segment.take_id,
                    start: segment.start,
                    len: start_sample - segment.start,
                    crossfade_samples: crossfade_samples.min(
                        (start_sample - segment.start).min(u64::from(u32::MAX)) as u32,
                    ),
                });
            }
            if segment_end > end_sample {
                next.push(comping::CompSegment {
                    take_id: segment.take_id,
                    start: end_sample,
                    len: segment_end - end_sample,
                    crossfade_samples: segment.crossfade_samples.min(
                        (segment_end - end_sample).min(u64::from(u32::MAX)) as u32,
                    ),
                });
            }
        }
        next.push(comping::CompSegment {
            take_id,
            start: start_sample,
            len: end_sample - start_sample,
            crossfade_samples,
        });
        next.sort_by_key(|segment| segment.start);
        // Same admission mirror as `set_comp_segments`: `set_segments`
        // below refuses an oversized candidate by keeping the old comp,
        // which would otherwise audit clean and report a swipe that
        // never landed.
        if next.len() > crate::project::MAX_PROJECT_COMP_SEGMENTS
            || next.windows(2).any(|pair| {
                pair[0].start.saturating_add(pair[0].len) > pair[1].start
            })
        {
            return false;
        }
        let mut candidate = comp.clone();
        candidate.set_segments(next);
        if !candidate.audit_comping() || !self.apply_comping_audio_masks(&candidate) {
            let _ = self.apply_comping_audio_masks(&comp);
            return false;
        }
        *comp = candidate;
        drop(comp);
        if let Ok(before) = serde_json::from_str::<comping::CompingOrchestrator>(&before) {
            self.record_comping_history(before);
        }
        self.republish_notes_after_comp_change();
        true
    }

    /// Audio-only by construction — the MIDI comp blocker lives here:
    /// every take region must resolve in the live layout or the whole
    /// apply fails (so a synthetic pass `region_id` breaks restore,
    /// swipe, and select alike), the lane sentinel `region_id == 0`
    /// never audits (see `regions::comping` module docs), and the
    /// ranges written here are `NativeCompRange` buffer masks consumed
    /// by region audio rendering only. Scheduled-note playback does
    /// not read comp state at all — the note snapshot schedule emits
    /// every published note filtered only by track and probability —
    /// so there is no existing path a MIDI segment could take to
    /// silence another pass's notes. A real MIDI comp needs a
    /// note-level filter at schedule/publish time plus the
    /// lane-take registry form; until then cycle-recorded MIDI passes
    /// stay folded on the track lane and no take is registered.
    fn apply_comping_audio_masks(&self, state: &comping::CompingOrchestrator) -> bool {
        type Range = (u64, u64, u64, u64);
        let Ok(layout) =
            serde_json::from_str::<Vec<NativeLayoutTrack>>(&self.get_project_layout_json())
        else {
            return false;
        };
        let mut linked = std::collections::BTreeMap::new();
        for take in &state.takes {
            // Lane takes (batch 420) have no audio regions to mask:
            // their `{track, 0}` binding must not enter the audio
            // mask map (two passes on one track would collide on the
            // key, and region 0 does not exist natively). The note
            // filter that will consume lane segments is future work.
            if take.lane {
                continue;
            }
            for region in &take.regions {
                let key = (region.track_id, region.region_id);
                if linked.insert(key, Vec::<Range>::new()).is_some() {
                    return false;
                }
            }
        }
        let managed = !state.current_comp.is_empty();
        if managed {
            for (index, segment) in state.current_comp.iter().enumerate() {
                let Some(take) = state.takes.iter().find(|take| take.id == segment.take_id) else {
                    return false;
                };
                // Lane segments produce no audio masks (note filter
                // is future work — see regions/comping.rs blocker map).
                if take.lane {
                    continue;
                }
                let segment_end = match segment.start.checked_add(segment.len) {
                    Some(end) => end,
                    None => return false,
                };
                let previous_segment = index.checked_sub(1).and_then(|i| state.current_comp.get(i));
                let fade_in = previous_segment
                    .filter(|previous| {
                        previous.take_id != segment.take_id
                            && previous.start.checked_add(previous.len) == Some(segment.start)
                    })
                    .map_or(0, |previous| {
                        let previous_take_end = state
                            .takes
                            .iter()
                            .find(|candidate| candidate.id == previous.take_id)
                            .map_or(previous.start, |candidate| candidate.end_sample);
                        let previous_end = previous.start.saturating_add(previous.len);
                        u64::from(segment.crossfade_samples)
                            .min(previous.len)
                            .min(segment.len)
                            .min(previous_take_end.saturating_sub(previous_end))
                    });
                let next_segment = state.current_comp.get(index + 1);
                let fade_out = next_segment
                    .filter(|next| next.take_id != segment.take_id && next.start == segment_end)
                    .map_or(0, |next| {
                        u64::from(next.crossfade_samples)
                            .min(segment.len)
                            .min(next.len)
                    });
                let extended_end = segment_end.saturating_add(fade_out).min(take.end_sample);
                let actual_fade_out = extended_end.saturating_sub(segment_end);
                let mut linked_segment = false;
                for take_region in &take.regions {
                    let Some(region) = layout
                        .iter()
                        .find(|track| track.id == take_region.track_id)
                        .and_then(|track| {
                            track
                                .regions
                                .iter()
                                .find(|region| region.id == take_region.region_id)
                        })
                    else {
                        return false;
                    };
                    let Some(region_end) = region.start.checked_add(region.len) else {
                        return false;
                    };
                    let absolute_start = segment.start.max(region.start);
                    let absolute_end = extended_end.min(region_end);
                    if absolute_start >= absolute_end {
                        continue;
                    }
                    let local_start = absolute_start - region.start;
                    let local_end = absolute_end - region.start;
                    let local_fade_in = if absolute_start == segment.start {
                        fade_in.min(local_end - local_start)
                    } else {
                        0
                    };
                    let local_fade_out = if absolute_end == extended_end {
                        actual_fade_out.min(local_end - local_start)
                    } else {
                        0
                    };
                    let Some(take_ranges) =
                        linked.get_mut(&(take_region.track_id, take_region.region_id))
                    else {
                        return false;
                    };
                    take_ranges.push((local_start, local_end, local_fade_in, local_fade_out));
                    linked_segment = true;
                }
                if !linked_segment && !take.regions.is_empty() {
                    return false;
                }
            }
        }

        for ((track_id, region_id), mut ranges) in linked {
            ranges.sort_by_key(|range| range.0);
            if ranges.windows(2).any(|pair| pair[0].1 > pair[1].0) {
                return false;
            }
            if !self.set_region_comp_ranges(track_id, region_id, &ranges, managed) {
                return false;
            }
        }
        true
    }

    fn clear_removed_comp_audio_masks(
        &self,
        previous: &comping::CompingOrchestrator,
        next: &comping::CompingOrchestrator,
    ) {
        let retained = next
            .takes
            .iter()
            .filter(|take| !take.lane)
            .flat_map(|take| take.regions.iter())
            .map(|region| (region.track_id, region.region_id))
            .collect::<std::collections::BTreeSet<_>>();
        for region in previous
            .takes
            .iter()
            .filter(|take| !take.lane)
            .flat_map(|take| take.regions.iter())
        {
            if !retained.contains(&(region.track_id, region.region_id)) {
                let _ = self.set_region_comp_ranges(region.track_id, region.region_id, &[], false);
            }
        }
    }

    /// Applies a take choice to the current comp without maintaining a second
    /// UI-side selection model. Existing timeline intervals are preserved;
    /// when no intervals exist, the take becomes a one-segment comp so the
    /// first real selection is immediately audible and renderable.
    pub fn select_comp_take(&self, take_id: u32) -> bool {
        if take_id == 0 {
            return false;
        }
        let before = self.comping_snapshot_json();
        let Ok(mut comp) = self.comping.lock() else {
            return false;
        };
        let Some(take) = comp.takes.iter().find(|take| take.id == take_id).cloned() else {
            return false;
        };
        let mut candidate = comp.current_comp.clone();
        if candidate.is_empty() {
            candidate.push(comping::CompSegment {
                take_id,
                start: take.start_sample,
                len: take.end_sample.saturating_sub(take.start_sample),
                crossfade_samples: 0,
            });
        } else {
            for segment in &mut candidate {
                segment.take_id = take_id;
            }
        }
        let mut candidate_state = comping::CompingOrchestrator {
            takes: comp.takes.clone(),
            current_comp: candidate.clone(),
        };
        if !candidate_state.audit_comping() {
            candidate_state.current_comp = vec![comping::CompSegment {
                take_id,
                start: take.start_sample,
                len: take.end_sample.saturating_sub(take.start_sample),
                crossfade_samples: 0,
            }];
            if !candidate_state.audit_comping() {
                return false;
            }
        }
        if !self.apply_comping_audio_masks(&candidate_state) {
            let _ = self.apply_comping_audio_masks(&comp);
            return false;
        }
        comp.current_comp = std::mem::take(&mut candidate_state.current_comp);
        drop(comp);
        if let Ok(before) = serde_json::from_str::<comping::CompingOrchestrator>(&before) {
            self.record_comping_history(before);
        }
        self.republish_notes_after_comp_change();
        true
    }

    /// Sets the crossfade for every active comp segment. The UI supplies a
    /// normalized value, while the Core owns the frame-unit conversion and
    /// clamps it against each segment's actual length.
    pub fn set_comp_crossfade_normalized(&self, normalized: f32) -> bool {
        if !normalized.is_finite() || !(0.0..=1.0).contains(&normalized) {
            return false;
        }
        self.set_comp_crossfade_samples((normalized * 4096.0).round() as u32)
    }

    /// Sets the active comp boundary fade in audio frames.
    pub fn set_comp_crossfade_samples(&self, samples: u32) -> bool {
        let before = self.comping_snapshot_json();
        let Ok(mut comp) = self.comping.lock() else {
            return false;
        };
        for segment in &mut comp.current_comp {
            segment.crossfade_samples = u64::from(samples).min(segment.len) as u32;
        }
        let valid = comp.audit_comping();
        if valid {
            let candidate = comp.clone();
            if !self.apply_comping_audio_masks(&candidate) {
                if let Ok(previous) = serde_json::from_str::<comping::CompingOrchestrator>(&before)
                {
                    *comp = previous.clone();
                    drop(comp);
                    let _ = self.apply_comping_audio_masks(&previous);
                }
                return false;
            }
        }
        drop(comp);
        if valid {
            if let Ok(before) = serde_json::from_str::<comping::CompingOrchestrator>(&before) {
                self.record_comping_history(before);
            }
        }
        valid
    }

    pub fn set_comp_segments_diagnostic_json(&self, snapshot: &str) -> String {
        let segments = match serde_json::from_str::<Vec<(u32, u64, u64, u32)>>(snapshot) {
            Ok(value) => value,
            Err(_) => {
                return serde_json::to_string(&crate::bridge_error::BridgeError::new(
                    "invalid_comp_segments_json",
                    "comp segments must be an array of [take_id,start,length,crossfade] tuples",
                ))
                .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
            }
        };
        if self.set_comp_segments(&segments) {
            return format!("{{\"ok\":true,\"segment_count\":{}}}", segments.len());
        }
        let result = crate::bridge_error::BridgeError::new(
            "invalid_comp_segments",
            "segments overlap, reference an unknown take, or have invalid bounds",
        );
        serde_json::to_string(&result)
            .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }

    /// Returns the take and fade distance selected at a timeline sample.
    pub fn resolve_comp_at(&self, sample: u64) -> (u32, u32) {
        self.comping
            .lock()
            .map(|comp| comp.resolve_active_take_at(sample))
            .unwrap_or((0, 0))
    }

    pub fn render_comped_audio(&self, take_audio: &[(u32, &[f32])]) -> Vec<f32> {
        self.comping
            .lock()
            .map(|comp| comp.render_audio(take_audio))
            .unwrap_or_default()
    }

    /// Renders the current comp into a NEW audio region (non-destructive
    /// flatten): the source takes and comp segments are left untouched.
    ///
    /// `render_audio` returns one mono, absolute-timeline-positioned buffer
    /// per call, so each channel is rendered separately and interleaved into
    /// a float WAV that is committed through the same
    /// `PreparedRegionAudio` pipeline as recordings and render-in-place.
    /// The region is placed on `track_id` (or, when 0, on the first comp
    /// segment take's track) at the first comp segment's start, spanning to
    /// the last segment's end; silent gaps between segments are preserved.
    ///
    /// Take audio is rebuilt take-relative from each take region's source
    /// frames (`source_offset` + timeline-local offset, mirroring the comp
    /// mask mapping). Regions whose source rate differs from the timeline
    /// rate, or that carry reverse/warp/pitch processing (which the raw
    /// source read would not reproduce), are refused rather than flattened
    /// incorrectly. The insert runs inside one undo transaction, following
    /// `import_rendered_track`; on any failure the transaction is aborted
    /// and the rendered file removed. Returns the placed frame count.
    pub fn flatten_comp_to_region(
        &self,
        track_id: u32,
        project_path: Option<&str>,
    ) -> Option<u64> {
        self.flatten_comp_to_region_impl(track_id, project_path)
            .ok()
            .map(|flattened| flattened.frames)
    }

    /// Diagnostic twin of [`Self::flatten_comp_to_region`]: on success it
    /// reports the placed track/region/start/frames, on refusal the stable
    /// error `code` (see `flatten_comp_to_region_impl`).
    pub fn flatten_comp_to_region_diagnostic_json(
        &self,
        track_id: u32,
        project_path: Option<&str>,
    ) -> String {
        match self.flatten_comp_to_region_impl(track_id, project_path) {
            Ok(flattened) => format!(
                "{{\"ok\":true,\"operation\":\"flatten_comp_to_region\",\
                 \"track_id\":{},\"region_id\":{},\"start_sample\":{},\"frames\":{}}}",
                flattened.track_id, flattened.region_id, flattened.start_sample, flattened.frames
            ),
            Err(code) => {
                let message = match code {
                    "no_comp_segments" => "no comp segments to flatten",
                    "no_comp_track" => "the comp has no track to flatten onto",
                    "comp_track_not_found" => "flatten target track was not found",
                    "take_without_regions" => "a comp take has no linked audio regions",
                    "take_region_not_found" => "a comp take region was not found in the layout",
                    "comp_flatten_sample_rate_mismatch" => {
                        "a comp take region does not match the timeline sample rate"
                    }
                    "comp_flatten_channel_mismatch" => {
                        "comp take regions disagree on channel count"
                    }
                    "comp_flatten_processed_region_unsupported" => {
                        "a comp take region carries reverse, warp, or pitch processing"
                    }
                    "undo_transaction_active" => "finish the current edit before flattening",
                    "project_busy" => "the project is busy",
                    _ => "the comp could not be flattened",
                };
                serde_json::to_string(
                    &crate::bridge_error::BridgeError::new(code, message)
                        .object(format!("track:{track_id}"))
                        .at_generation(self.project_generation()),
                )
                .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
            }
        }
    }

    fn flatten_comp_to_region_impl(
        &self,
        track_id: u32,
        project_path: Option<&str>,
    ) -> Result<FlattenedCompRegion, &'static str> {
        use crate::region_jobs::{PreparedRegionAudio, recording_track_identity};

        let _project = self
            .project_transaction
            .lock()
            .map_err(|_| "project_busy")?;
        let engine = self.engine_opt().ok_or("engine_unavailable")?;
        if engine.is_undo_transaction_active() {
            return Err("undo_transaction_active");
        }
        let timeline_rate = engine.get_sample_rate();
        if !timeline_rate.is_finite()
            || timeline_rate.fract() != 0.0
            || !(1.0..=384_000.0).contains(&timeline_rate)
        {
            return Err("comp_flatten_sample_rate_mismatch");
        }

        let (takes, mut segments) = {
            let comp = self.comping.lock().map_err(|_| "invalid_comp_state")?;
            (comp.takes.clone(), comp.current_comp.clone())
        };
        if segments.is_empty() {
            return Err("no_comp_segments");
        }
        if !(comping::CompingOrchestrator {
            takes: takes.clone(),
            current_comp: segments.clone(),
        })
        .audit_comping()
        {
            return Err("invalid_comp_state");
        }
        segments.sort_by_key(|segment| segment.start);
        let comp_start = segments.first().map_or(0, |segment| segment.start);
        let comp_end = segments
            .iter()
            .map(|segment| segment.start.saturating_add(segment.len))
            .max()
            .unwrap_or(comp_start);
        if comp_end <= comp_start {
            return Err("invalid_comp_state");
        }

        // Distinct referenced takes, in first-use order.
        let mut take_ids: Vec<u32> = Vec::new();
        for segment in &segments {
            if !take_ids.contains(&segment.take_id) {
                take_ids.push(segment.take_id);
            }
        }
        let referenced_takes: Vec<&comping::Take> = take_ids
            .iter()
            .filter_map(|id| takes.iter().find(|take| take.id == *id))
            .collect();
        if referenced_takes.len() != take_ids.len() {
            return Err("invalid_comp_state");
        }
        if referenced_takes
            .iter()
            .any(|take| take.regions.is_empty())
        {
            return Err("take_without_regions");
        }

        let layout: Vec<serde_json::Value> = serde_json::from_str(&self.get_project_layout_json())
            .map_err(|_| "take_region_not_found")?;
        let layout_region = |region_track: u32, region_id: u32| -> Option<serde_json::Value> {
            layout
                .iter()
                .find(|track| track["id"].as_u64() == Some(u64::from(region_track)))
                .and_then(|track| track["regions"].as_array())
                .and_then(|regions| {
                    regions
                        .iter()
                        .find(|region| region["id"].as_u64() == Some(u64::from(region_id)))
                        .cloned()
                })
        };

        let target_track = if track_id != 0 {
            track_id
        } else {
            segments
                .first()
                .and_then(|segment| {
                    referenced_takes
                        .iter()
                        .find(|take| take.id == segment.take_id)
                })
                .and_then(|take| take.regions.first())
                .map(|region| region.track_id)
                .ok_or("no_comp_track")?
        };
        if !layout
            .iter()
            .any(|track| track["id"].as_u64() == Some(u64::from(target_track)))
        {
            return Err("comp_track_not_found");
        }

        // Channel/rate agreement across every referenced take region, plus
        // refusal of processed regions whose raw source read would differ
        // from what comp playback hears.
        let mut channels: Option<u32> = None;
        for take in &referenced_takes {
            for take_region in &take.regions {
                let region_channels =
                    engine.get_region_channel_count(take_region.track_id, take_region.region_id);
                if region_channels == 0 || region_channels > 32 {
                    return Err("take_audio_read_failed");
                }
                match channels {
                    None => channels = Some(region_channels),
                    Some(existing) if existing != region_channels => {
                        return Err("comp_flatten_channel_mismatch");
                    }
                    _ => {}
                }
                let source_rate =
                    engine.get_region_sample_rate(take_region.track_id, take_region.region_id);
                if !source_rate.is_finite() || (source_rate - timeline_rate).abs() >= 0.5 {
                    return Err("comp_flatten_sample_rate_mismatch");
                }
                let layout_entry = layout_region(take_region.track_id, take_region.region_id)
                    .ok_or("take_region_not_found")?;
                let warp_ratio = layout_entry["warp_ratio"].as_f64().unwrap_or(1.0);
                let pitch = layout_entry["pitch_semitones"].as_f64().unwrap_or(0.0);
                if layout_entry["reverse"].as_bool().unwrap_or(false)
                    || (warp_ratio - 1.0).abs() > 1.0e-6
                    || pitch.abs() > 1.0e-6
                {
                    return Err("comp_flatten_processed_region_unsupported");
                }
            }
        }
        let channels = channels.ok_or("take_without_regions")?;
        let channels_usize = channels as usize;

        // Rebuild each take's timeline-rate, take-relative audio per channel.
        const MAX_TAKE_FRAMES: u64 = 64 * 1024 * 1024;
        const READ_CHUNK_FRAMES: u64 = 8192;
        let mut take_buffers: Vec<Vec<Vec<f32>>> = Vec::with_capacity(referenced_takes.len());
        for take in &referenced_takes {
            let take_len = take.end_sample.saturating_sub(take.start_sample);
            if take_len == 0 || take_len > MAX_TAKE_FRAMES {
                return Err("invalid_comp_state");
            }
            let take_len_usize =
                usize::try_from(take_len).map_err(|_| "invalid_comp_state")?;
            let mut buffers = vec![vec![0.0f32; take_len_usize]; channels_usize];
            for take_region in &take.regions {
                let layout_entry =
                    layout_region(take_region.track_id, take_region.region_id)
                        .ok_or("take_region_not_found")?;
                let region_start = layout_entry["start"]
                    .as_u64()
                    .ok_or("take_region_not_found")?;
                let region_len = layout_entry["len"].as_u64().unwrap_or(0);
                let source_offset = layout_entry["source_offset"].as_u64().unwrap_or(0);
                let region_end = region_start
                    .checked_add(region_len)
                    .ok_or("invalid_comp_state")?;
                let overlap_start = region_start.max(take.start_sample);
                let overlap_end = region_end.min(take.end_sample);
                if overlap_start >= overlap_end {
                    continue;
                }
                let mut source_frame = source_offset
                    .checked_add(overlap_start - region_start)
                    .ok_or("invalid_comp_state")?;
                let mut written: u64 = 0;
                let overlap_len = overlap_end - overlap_start;
                while written < overlap_len {
                    let frames = (overlap_len - written).min(READ_CHUNK_FRAMES);
                    let audio = engine.get_region_audio_interleaved_range(
                        take_region.track_id,
                        take_region.region_id,
                        source_frame,
                        frames as u32,
                        channels,
                    );
                    if audio.len() != frames as usize * channels_usize {
                        return Err("take_audio_read_failed");
                    }
                    let base = usize::try_from(overlap_start - take.start_sample + written)
                        .map_err(|_| "invalid_comp_state")?;
                    for frame in 0..frames as usize {
                        for channel in 0..channels_usize {
                            buffers[channel][base + frame] =
                                audio[frame * channels_usize + channel];
                        }
                    }
                    source_frame += frames;
                    written += frames;
                }
            }
            take_buffers.push(buffers);
        }

        // Render one channel at a time through the existing comp renderer;
        // every channel must produce the same absolute-length buffer.
        let frames_total = comp_end - comp_start;
        let mut rendered_channels: Vec<Vec<f32>> = Vec::with_capacity(channels_usize);
        for channel in 0..channels_usize {
            let take_audio: Vec<(u32, &[f32])> = referenced_takes
                .iter()
                .zip(&take_buffers)
                .map(|(take, buffers)| (take.id, buffers[channel].as_slice()))
                .collect();
            let rendered = self.render_comped_audio(&take_audio);
            if rendered.len() as u64 != comp_end {
                return Err("comp_flatten_render_failed");
            }
            let start = usize::try_from(comp_start).map_err(|_| "comp_flatten_render_failed")?;
            rendered_channels.push(rendered[start..].to_vec());
        }

        // Write the flattened take where rendered audio lives, then commit
        // it onto the target track inside a single undo transaction.
        let directory = Self::create_render_in_place_directory(project_path)
            .map_err(|_| "comp_flatten_storage_failed")?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| "comp_flatten_storage_failed")?
            .as_nanos();
        let path = directory.join(format!(
            "comp-flatten-{}-{stamp}.wav",
            std::process::id()
        ));
        let write_result = (|| -> Result<std::path::PathBuf, &'static str> {
            let mut writer = crate::recording_stream::StreamingRecordingWriter::create_float32(
                &path,
                timeline_rate as u32,
                channels as u16,
            )
            .map_err(|_| "comp_flatten_storage_failed")?;
            let frames_usize =
                usize::try_from(frames_total).map_err(|_| "comp_flatten_render_failed")?;
            let mut interleaved = vec![0.0f32; frames_usize * channels_usize];
            for (channel, rendered) in rendered_channels.iter().enumerate() {
                for (frame, sample) in rendered.iter().enumerate() {
                    interleaved[frame * channels_usize + channel] = *sample;
                }
            }
            writer
                .append_interleaved(&interleaved)
                .map_err(|_| "comp_flatten_storage_failed")?;
            writer
                .finalize()
                .map_err(|_| "comp_flatten_storage_failed")
        })();
        let path = match write_result {
            Ok(path) => path,
            Err(code) => {
                let _ = std::fs::remove_file(&path);
                let _ = std::fs::remove_dir(&directory);
                return Err(code);
            }
        };
        let path_str = match path.to_str() {
            Some(path_str) => path_str.to_owned(),
            None => {
                let _ = std::fs::remove_file(&path);
                let _ = std::fs::remove_dir(&directory);
                return Err("comp_flatten_storage_failed");
            }
        };

        let host = crate::get_unified_engine(engine).host();
        let identity = recording_track_identity(host, target_track);
        let prepared = match PreparedRegionAudio::decode(&path_str) {
            Some(prepared) if identity != 0 => prepared,
            _ => {
                let _ = std::fs::remove_file(&path);
                let _ = std::fs::remove_dir(&directory);
                return Err("comp_flatten_insert_failed");
            }
        };
        self.begin_undo_transaction("Flatten Comp");
        if !engine.is_undo_transaction_active() {
            let _ = std::fs::remove_file(&path);
            let _ = std::fs::remove_dir(&directory);
            return Err("comp_flatten_insert_failed");
        }
        let region_id = prepared.commit(host, target_track, identity, &path_str, comp_start);
        match region_id {
            Some(region_id) if self.end_undo_transaction() => Ok(FlattenedCompRegion {
                track_id: target_track,
                region_id,
                start_sample: comp_start,
                frames: frames_total,
            }),
            _ => {
                let _ = self.abort_undo_transaction();
                let _ = std::fs::remove_file(&path);
                let _ = std::fs::remove_dir(&directory);
                Err("comp_flatten_insert_failed")
            }
        }
    }

    pub fn midi_events_json(&self) -> String {
        self.midi_events
            .lock()
            .ok()
            .and_then(|events| serde_json::to_string(&*events).ok())
            .unwrap_or_else(|| "[]".to_owned())
    }
}

#[cfg(test)]
mod comp_flatten_tests {
    use super::*;

    /// Writes a minimal mono PCM16 WAV filled with one constant sample.
    fn write_constant_wav(path: &std::path::Path, frames: u32, sample: i16) {
        let mut wav = Vec::with_capacity(44 + frames as usize * 2);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + frames * 2).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&48_000u32.to_le_bytes());
        wav.extend_from_slice(&96_000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(frames * 2).to_le_bytes());
        for _ in 0..frames {
            wav.extend_from_slice(&sample.to_le_bytes());
        }
        std::fs::write(path, &wav).expect("fixture wav must be writable");
    }

    fn layout_regions(core: &HirariCore, track_id: u32) -> Vec<serde_json::Value> {
        let layout: serde_json::Value =
            serde_json::from_str(&core.get_project_layout_json()).expect("layout JSON");
        layout
            .as_array()
            .expect("layout is an array")
            .iter()
            .find(|track| track["id"].as_u64() == Some(u64::from(track_id)))
            .and_then(|track| track["regions"].as_array())
            .cloned()
            .unwrap_or_default()
    }

    /// Seeds two takes (constant +0.25 / -0.25) over 0..4800 and a comp that
    /// splices take 1's first half to take 2's second half.
    fn seed_comp(core: &HirariCore, directory: &std::path::Path) -> (u32, Vec<u32>) {
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let mut region_ids = Vec::new();
        for (index, sample) in [(1u32, 8192i16), (2u32, -8192i16)] {
            let wav = directory.join(format!("flatten-take-{index}.wav"));
            write_constant_wav(&wav, 4_800, sample);
            assert!(
                core.add_region(track, wav.to_str().expect("wav path"), 0.0),
                "take {index} region import must succeed"
            );
            let known: std::collections::HashSet<u64> = region_ids
                .iter()
                .map(|id| u64::from(*id))
                .collect();
            let region_id = layout_regions(core, track)
                .iter()
                .filter_map(|region| region["id"].as_u64())
                .find(|id| !known.contains(id))
                .expect("imported region must appear in layout");
            region_ids.push(region_id as u32);
        }
        assert!(core.register_comp_take_with_regions(
            1,
            "Flatten Take 1",
            0,
            4_800,
            vec![comping::TakeRegion {
                track_id: track,
                region_id: region_ids[0],
            }],
        ));
        assert!(core.register_comp_take_with_regions(
            2,
            "Flatten Take 2",
            0,
            4_800,
            vec![comping::TakeRegion {
                track_id: track,
                region_id: region_ids[1],
            }],
        ));
        assert!(core.set_comp_segments(&[(1, 0, 2_400, 0), (2, 2_400, 2_400, 0)]));
        (track, region_ids)
    }

    #[test]
    fn flatten_comp_to_region_creates_region_at_comp_start_and_undoes_in_one_step() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let unique = format!(
            "hirari-comp-flatten-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let directory = std::env::temp_dir().join(unique);
        std::fs::create_dir_all(&directory).expect("fixture directory must be writable");
        let (track, seed_regions) = seed_comp(&core, &directory);
        assert_eq!(layout_regions(&core, track).len(), 2);

        let flattened = core
            .flatten_comp_to_region(0, None)
            .expect("flatten must succeed on a seeded comp");
        assert_eq!(flattened, 4_800);

        let regions = layout_regions(&core, track);
        assert_eq!(regions.len(), 3, "flatten must add exactly one region");
        let new_region = regions
            .iter()
            .find(|region| {
                !seed_regions
                    .iter()
                    .any(|id| Some(u64::from(*id)) == region["id"].as_u64())
            })
            .expect("flattened region must be present");
        assert_eq!(new_region["start"].as_u64(), Some(0));
        assert_eq!(new_region["len"].as_u64(), Some(4_800));
        let new_region_id = new_region["id"].as_u64().expect("region id") as u32;

        // The splice must be audible in the flattened audio itself: take 1
        // (+0.25) before the splice, take 2 (-0.25) after it.
        for (frame, expected) in [(0u64, 0.25f32), (2_400, -0.25)] {
            let response =
                core.ara2_read_region_audio_json(track, new_region_id, frame, 1, 1);
            let value: serde_json::Value =
                serde_json::from_str(&response).expect("ara2 read response");
            let sample = value["samples"][0]
                .as_f64()
                .unwrap_or(f64::NAN) as f32;
            assert!(
                (sample - expected).abs() < 0.01,
                "frame {frame} must render {expected}, got {sample} ({response})"
            );
        }

        // One undo removes the flattened region and nothing else.
        core.undo();
        let regions = layout_regions(&core, track);
        assert_eq!(regions.len(), 2, "one undo must remove the flattened region");
        assert!(
            regions
                .iter()
                .all(|region| region["id"].as_u64() != Some(u64::from(new_region_id))),
            "flattened region must be gone after one undo"
        );

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn midi_lane_take_registration_is_refused_without_fake_comp() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let before = core.comping_snapshot_json();
        let depth_before = core.undo_depth();

        // A cycle pass on the track lane (`region_id == 0`) cannot be
        // registered: the registry refuses lane takes, so no segment
        // is recorded for playback to ignore. Pinning this keeps the
        // folded MIDI commit honest until note-level comp filtering
        // exists (see `apply_comping_audio_masks`).
        assert!(!core.register_comp_take_with_regions(
            1,
            "MIDI Cycle Pass",
            0,
            4_800,
            vec![comping::TakeRegion {
                track_id: track,
                region_id: 0,
            }],
        ));
        assert_eq!(core.comping_snapshot_json(), before);
        assert_eq!(core.resolve_comp_at(100), (0, 0));
        assert_eq!(core.undo_depth(), depth_before);
        assert!(
            core.comping_history.lock().expect("history lock").is_empty(),
            "a refused lane take records no comping history"
        );
    }

    #[test]
    fn lane_take_removal_skips_audio_mask_clear_and_undoes_cleanly() {
        // Batch 430: lane takes (region_id == 0 binding) must be
        // removable — their region has no audio masks to clear, and
        // the removal records a comping-history step the depth-0
        // undo replays.
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let snapshot = serde_json::json!({
            "takes": [{
                "id": 5, "name": "MIDI Pass 1", "start_sample": 0,
                "end_sample": 48000, "lane": true,
                "regions": [{"track_id": track, "region_id": 0}]
            }],
            "current_comp": []
        })
        .to_string();
        assert!(core.restore_comping_snapshot_json(&snapshot));
        assert!(core.remove_comp_take(5), "lane take removal must succeed");
        let after: serde_json::Value =
            serde_json::from_str(&core.comping_snapshot_json()).unwrap();
        assert_eq!(after["takes"].as_array().unwrap().len(), 0);
        core.undo();
        let restored: serde_json::Value =
            serde_json::from_str(&core.comping_snapshot_json()).unwrap();
        assert_eq!(
            restored["takes"].as_array().unwrap().len(),
            1,
            "undo must restore the lane take: {restored}"
        );
        assert_eq!(restored["takes"][0]["lane"], true);
    }

    #[test]
    fn comp_snapshot_and_bulk_replace_refuse_past_the_admission_caps() {
        // Document admission caps the comp table at
        // `MAX_PROJECT_COMP_SEGMENTS` segments; a snapshot restore or a
        // bulk segment replace past that cap must refuse wholesale
        // (leaving the live comp untouched) instead of admitting a
        // state no save could write back. The lane take keeps the
        // audio-mask path out of the picture.
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let snapshot = serde_json::json!({
            "takes": [{
                "id": 5, "name": "MIDI Pass 1", "start_sample": 0,
                "end_sample": 48000, "lane": true,
                "regions": [{"track_id": track, "region_id": 0}]
            }],
            "current_comp": []
        })
        .to_string();
        assert!(core.restore_comping_snapshot_json(&snapshot));
        let before = core.comping_snapshot_json();

        let oversized = comping::CompingOrchestrator {
            takes: vec![comping::Take {
                id: 5,
                name: "MIDI Pass 1".into(),
                start_sample: 0,
                end_sample: 4_800_000,
                regions: vec![comping::TakeRegion {
                    track_id: track,
                    region_id: 0,
                }],
                lane: true,
            }],
            current_comp: (0..=crate::project::MAX_PROJECT_COMP_SEGMENTS)
                .map(|index| comping::CompSegment {
                    take_id: 5,
                    start: index as u64,
                    len: 1,
                    crossfade_samples: 0,
                })
                .collect(),
        };
        let oversized_json = serde_json::to_string(&oversized).expect("oversized snapshot");
        assert!(
            !core.restore_comping_snapshot_json(&oversized_json),
            "a snapshot past the segment cap must be refused"
        );
        assert_eq!(
            core.comping_snapshot_json(),
            before,
            "a refused restore must leave the live comp untouched"
        );

        let bulk: Vec<(u32, u64, u64, u32)> = (0..=crate::project::MAX_PROJECT_COMP_SEGMENTS)
            .map(|index| (5, index as u64, 1, 0))
            .collect();
        assert!(
            !core.set_comp_segments(&bulk),
            "a bulk replace past the segment cap must be refused"
        );
        assert_eq!(
            core.comping_snapshot_json(),
            before,
            "a refused bulk replace must leave the live comp untouched"
        );
    }

    #[test]
    fn flatten_comp_without_segments_or_track_is_refused_with_code() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);

        // No comp segments at all.
        assert_eq!(core.flatten_comp_to_region(0, None), None);
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.flatten_comp_to_region_diagnostic_json(0, None))
                .expect("diagnostic JSON");
        assert_eq!(diagnostic["code"], "no_comp_segments");
        assert!(layout_regions(&core, track).is_empty());

        // Takes registered without regions also refuse (no comp track).
        assert!(core.register_comp_take(1, "Regionless Take", 0, 4_800));
        assert!(core.select_comp_take(1));
        assert_eq!(core.flatten_comp_to_region(0, None), None);
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.flatten_comp_to_region_diagnostic_json(0, None))
                .expect("diagnostic JSON");
        assert_eq!(diagnostic["code"], "take_without_regions");
    }
}
