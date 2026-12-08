//! Engine-bound shell methods for the AmeUI app, split out of ameui/mod.rs.
use crate::ameui::*;
use crate::ui_shared::arrange_model::{
    attach_comp_takes, attach_region_hitpoints, attach_track_visuals, group_midi_spans,
    parse_comping_takes, parse_track_visuals, try_parse_arrange_tracks,
    try_parse_arranger_sections, try_parse_grooves, try_parse_markers,
    try_parse_midi_notes_with_onsets, ArrangeClip,
};

/// Whether a freshly read arrangement may replace the mirrored one.
/// A parse failure or a layout revision that moved mid-read always
/// keeps the last good state. A well-formed empty layout also keeps
/// it when the revision has not advanced past the published one (a
/// spurious empty read must never blank the arranger); an empty
/// layout at a new revision (e.g. after `new_project`) publishes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArrangePublishDecision {
    Publish,
    KeepLastGood,
}

fn arrange_publish_decision(
    parse_failed: bool,
    rev_changed_mid_read: bool,
    parsed_empty: bool,
    current_nonempty: bool,
    rev: u64,
    stored_rev: u64,
) -> ArrangePublishDecision {
    if parse_failed || rev_changed_mid_read {
        return ArrangePublishDecision::KeepLastGood;
    }
    if parsed_empty && current_nonempty && rev == stored_rev {
        ArrangePublishDecision::KeepLastGood
    } else {
        ArrangePublishDecision::Publish
    }
}

impl HirariAmeApp {
    /// Builds the same combined track list for canvas gestures and card callbacks.
    pub(in crate::ameui) fn read_arrange_tracks(core: &HirariCore) -> Vec<ArrangeTrack> {
        Self::read_arrangement(core).0
    }

    fn read_arrangement(core: &HirariCore) -> (Vec<ArrangeTrack>, Vec<PianoNote>) {
        Self::try_read_arrangement(core).unwrap_or_default()
    }

    /// Like `read_arrangement`, but `None` when either the layout or
    /// the MIDI notes fail to parse, so the refresh gate can keep the
    /// last good arrange state instead of blanking it.
    fn try_read_arrangement(core: &HirariCore) -> Option<(Vec<ArrangeTrack>, Vec<PianoNote>)> {
        let mut tracks = try_parse_arrange_tracks(&core.get_project_layout_json(), |samples| {
            core.samples_to_beats(samples)
        })?;
        // Hitpoints live only in the Core mirror (the layout JSON
        // publishes none), so attach them here, once per refresh,
        // from a single `hitpoints_json()` snapshot — the paint and
        // pointer layers then read the model instead of querying
        // the core per clip per frame.
        if let Ok(rows) = serde_json::from_str::<
            Vec<hirari_core_bridge::project_contracts::HitpointContract>,
        >(&core.hitpoints_json())
        {
            let mut by_region: std::collections::HashMap<u32, Vec<u64>> =
                std::collections::HashMap::new();
            for row in rows {
                by_region
                    .entry(row.region_id)
                    .or_default()
                    .push(row.source_sample);
            }
            attach_region_hitpoints(&mut tracks, &by_region);
        }
        // Track color/hide live only in the Core visual mirror (the
        // layout JSON publishes neither), so attach them here, once
        // per refresh, from a single `track_visuals_json()` snapshot —
        // the same bridge-side overlay seam as the hitpoints above.
        // This read feeds both the poll mirror and every
        // `read_arrange_tracks` caller, so lane filtering and lane
        // colors agree everywhere.
        attach_track_visuals(
            &mut tracks,
            &parse_track_visuals(&core.track_visuals_json()),
        );
        // Comp lanes ride the same seam: the layout JSON publishes no
        // takes or segments, so read `comping_snapshot_json()` once per
        // refresh (segments distributed onto takes by the parser) and
        // merge them onto the clips a take's regions reference. The
        // tracks mirror is then the single source the arrange canvas
        // paints and hit-tests comp sub-lanes from — no per-frame core
        // queries, and no second comp mirror to keep in step. This read
        // feeds both the poll mirror and every `read_arrange_tracks`
        // caller, like the visuals above.
        attach_comp_takes(
            &mut tracks,
            &parse_comping_takes(&core.comping_snapshot_json()),
        );
        let notes = try_parse_midi_notes_with_onsets(&core.midi_notes_json(), |samples| {
            core.samples_to_beats(samples)
        })?;
        for track in &mut tracks {
            let first = notes.partition_point(|(note, _)| note.track_id < track.id);
            let end = notes.partition_point(|(note, _)| note.track_id <= track.id);
            let track_notes = &notes[first..end];
            let spans = track_notes
                .iter()
                .map(|(note, _)| {
                    (
                        f64::from(note.start_beat),
                        f64::from(note.start_beat + note.length_beats),
                    )
                })
                .collect::<Vec<_>>();
            if spans.is_empty() {
                continue;
            }
            for (index, (start, end)) in group_midi_spans(spans).into_iter().enumerate() {
                let first =
                    track_notes.partition_point(|(note, _)| f64::from(note.start_beat) < start);
                let after =
                    track_notes.partition_point(|(note, _)| f64::from(note.start_beat) < end);
                let group = &track_notes[first..after];
                // Region-linked notes follow their owning region. Only a
                // group of independent notes can move as a standalone clip.
                let midi_onsets = if group.iter().all(|(note, _)| note.region_id == 0) {
                    group.iter().map(|(_, sample)| *sample).min().zip(
                        group
                            .iter()
                            .map(|(_, sample)| *sample)
                            .max()
                            .and_then(|last| last.checked_add(1)),
                    )
                } else {
                    None
                };
                track.clips.push(ArrangeClip {
                    id: -(index as i32) - 1,
                    name: String::new(),
                    start_beat: start as f32,
                    length_beats: (end - start).max(0.25) as f32,
                    midi: true,
                    midi_onsets,
                    sync_group: 0,
                    trim_start: 0.0,
                    trim_end: 1.0,
                    reverse: false,
                    fade_in: 0.0,
                    fade_out: 0.0,
                    fade_in_shape: 0,
                    fade_out_shape: 0,
                    warp_ratio: 1.0,
                    pitch_preserve_warp: false,
                    gain: 1.0,
                    pitch_semitones: 0.0,
                    loop_count: 1,
                    muted: false,
                    locked: false,
                    warp_markers: Vec::new(),
                    source_length: 0,
                    hitpoints: Vec::new(),
                    source_offset: 0,
                    source_sample_rate: 0.0,
                    comp_takes: Vec::new(),
                });
            }
        }
        Some((tracks, notes.into_iter().map(|(note, _)| note).collect()))
    }

    /// Republishes lanes, markers, ruler and timeline end from the engine.
    /// Shared by the poll cadence and by clip-move commits, which refresh
    /// immediately instead of waiting for the next layout tick.
    pub(in crate::ameui) fn refresh_arrange_state(&self, core: &HirariCore) {
        // The neutral arrange model is the one layout parser for both
        // surfaces, so this shell and the arranger reduce the
        // same native layout to the same lanes, ruler and timeline.
        let rev_before = core.project_layout_revision();
        let parsed = Self::try_read_arrangement(core);
        let rev_after = core.project_layout_revision();
        // Gate on last-good state: a failed parse, a revision that
        // moved mid-read, or a spurious empty layout at the published
        // revision keeps the current tracks/selection untouched
        // (no sets, no prunes, no dirty-layout bump below).
        let parse_failed = parsed.is_none();
        let rev_changed_mid_read = rev_after != rev_before;
        let parsed_empty = parsed
            .as_ref()
            .is_some_and(|(tracks, _notes)| tracks.is_empty());
        let current_nonempty = !self.tracks.get().is_empty();
        let decision = arrange_publish_decision(
            parse_failed,
            rev_changed_mid_read,
            parsed_empty,
            current_nonempty,
            rev_after,
            self.arrange_layout_revision.get(),
        );
        if decision == ArrangePublishDecision::KeepLastGood {
            let err = if parse_failed {
                "arrange layout parse failed"
            } else if rev_changed_mid_read {
                "arrange layout changed during read"
            } else {
                "arrange layout returned empty unexpectedly"
            };
            self.note_poll_mirror_error("arrange layout", err.to_owned());
            return;
        }
        self.clear_poll_mirror_error("arrange layout");
        self.arrange_layout_revision.set(rev_after);
        let (tracks, notes) = parsed.expect("publish decision implies a parsed arrangement");
        // The negative IDs are list indices and can change when another
        // group is inserted or removed. Keep the exact selected note range.
        if let Some((track_id, id)) = self.selected_clip.get().filter(|(_, id)| *id < 0) {
            if let Some(onsets) = self.selected_midi_onsets.get() {
                let selected = tracks
                    .iter()
                    .find(|track| track.id == track_id)
                    .and_then(|track| {
                        track
                            .clips
                            .iter()
                            .find(|clip| clip.midi_onsets == Some(onsets))
                    })
                    .map(|clip| (track_id, clip.id));
                self.selected_clip.set(selected);
            } else if !tracks.iter().any(|track| {
                track.id == track_id
                    && track
                        .clips
                        .iter()
                        .any(|clip| clip.id == id && clip.midi_onsets.is_none())
            }) {
                self.selected_clip.set(None);
            }
        }
        self.recording_inputs.set(core.audio_input_assignments());
        let raw_time_signatures = core.get_time_signature_events();
        // Markers, arranger sections and step-sequencer patterns are
        // gated per source: a bad payload keeps that source's last
        // good state without blocking the arrangement publish above.
        match try_parse_markers(&core.markers_json()) {
            Some(markers) => {
                self.clear_poll_mirror_error("markers");
                self.markers.set(markers);
            }
            None => self.note_poll_mirror_error("markers", "markers parse failed".to_owned()),
        }
        match try_parse_grooves(&core.grooves_json()) {
            Some(grooves) => {
                self.clear_poll_mirror_error("groove templates");
                self.groove_templates.set(grooves);
            }
            None => self.note_poll_mirror_error(
                "groove templates",
                "groove templates parse failed".to_owned(),
            ),
        }
        match try_parse_arranger_sections(&core.arranger_sections_json(), |samples| {
            core.samples_to_beats(samples)
        }) {
            Some(sections) => {
                self.clear_poll_mirror_error("arranger sections");
                self.arranger_sections.set(sections);
            }
            None => self.note_poll_mirror_error(
                "arranger sections",
                "arranger sections parse failed".to_owned(),
            ),
        }
        match serde_json::from_str::<Vec<hirari_core_bridge::project::StepSequencerPatternContract>>(
            &core.step_sequencer_patterns_json(),
        ) {
            Ok(patterns) => {
                self.clear_poll_mirror_error("step sequencer");
                self.step_seq_patterns.set(patterns);
            }
            Err(err) => {
                self.note_poll_mirror_error("step sequencer", err.to_string());
            }
        }
        // The loop brace paints real transport state, not a UI-only guess.
        self.cycle_start_beats
            .set(core.samples_to_beats(core.cycle_start_sample()) as f32);
        self.cycle_end_beats
            .set(core.samples_to_beats(core.cycle_end_sample()) as f32);
        let timeline_end = arrangement_timeline_end(
            last_clip_end(&tracks),
            &valid_time_signatures(&raw_time_signatures),
        );
        self.measure_starts.set(arrangement_measure_starts(
            &raw_time_signatures,
            timeline_end,
        ));
        self.timeline_end_beats.set(timeline_end);
        if self.piano_track.get() == 0 {
            let default = notes
                .first()
                .map(|note| note.track_id)
                .unwrap_or_else(|| tracks.first().map(|track| track.id).unwrap_or(0));
            self.piano_track.set(default);
        }
        self.piano_notes.set(notes);
        // Prune multi-selections to entities that still exist in the
        // republished arrangement (indexes/ids can shift on edits).
        let existing_clips: Vec<(u32, i32)> = self
            .selected_clips
            .get()
            .into_iter()
            .filter(|(track_id, clip_id)| {
                tracks.iter().any(|track| {
                    track.id == *track_id && track.clips.iter().any(|clip| clip.id == *clip_id)
                })
            })
            .collect();
        self.selected_clips.set(existing_clips);
        let piano_track = self.piano_track.get();
        let current_notes = self.piano_notes.get();
        let existing_notes: Vec<usize> = self
            .selected_notes
            .get()
            .into_iter()
            .filter(|index| {
                current_notes
                    .get(*index)
                    .is_some_and(|note| note.track_id == piano_track)
            })
            .collect();
        self.selected_notes.set(existing_notes);
        self.tracks.set(tracks);
        self.dirty_layout
            .set(self.dirty_layout.get().wrapping_add(1));
    }
}

#[cfg(test)]
mod arrange_gate_tests {
    use super::{arrange_publish_decision, ArrangePublishDecision};

    #[test]
    fn arrange_publish_decision_table() {
        use ArrangePublishDecision::{KeepLastGood, Publish};
        // Parse failure always keeps the last good arrangement.
        assert_eq!(
            arrange_publish_decision(true, false, false, true, 7, 7),
            KeepLastGood
        );
        assert_eq!(
            arrange_publish_decision(true, false, true, true, 7, 7),
            KeepLastGood
        );
        // A revision that moved mid-read discards the torn read.
        assert_eq!(
            arrange_publish_decision(false, true, false, true, 8, 7),
            KeepLastGood
        );
        assert_eq!(
            arrange_publish_decision(false, true, true, true, 8, 7),
            KeepLastGood
        );
        // Spurious empty at the published revision keeps last good.
        assert_eq!(
            arrange_publish_decision(false, false, true, true, 7, 7),
            KeepLastGood
        );
        // Empty at an advanced revision is legitimate (new project).
        assert_eq!(
            arrange_publish_decision(false, false, true, true, 8, 7),
            Publish
        );
        // Empty when nothing is currently shown publishes anyway.
        assert_eq!(
            arrange_publish_decision(false, false, true, false, 7, 7),
            Publish
        );
        assert_eq!(
            arrange_publish_decision(false, false, true, false, 8, 7),
            Publish
        );
        // Ordinary non-empty reads publish at any revision.
        assert_eq!(
            arrange_publish_decision(false, false, false, true, 7, 7),
            Publish
        );
        assert_eq!(
            arrange_publish_decision(false, false, false, false, 7, 7),
            Publish
        );
        assert_eq!(
            arrange_publish_decision(false, false, false, true, 8, 7),
            Publish
        );
    }
}
