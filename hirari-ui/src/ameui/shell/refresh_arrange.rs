//! Engine-bound shell methods for the AmeUI app, split out of ameui/mod.rs.
use crate::ameui::*;
use crate::ui_shared::arrange_model::{
    group_midi_spans, parse_arranger_sections, parse_midi_notes_with_onsets, ArrangeClip,
};

impl HirariAmeApp {
    /// Builds the same combined track list for canvas gestures and card callbacks.
    pub(in crate::ameui) fn read_arrange_tracks(core: &HirariCore) -> Vec<ArrangeTrack> {
        Self::read_arrangement(core).0
    }

    fn read_arrangement(core: &HirariCore) -> (Vec<ArrangeTrack>, Vec<PianoNote>) {
        let mut tracks = parse_arrange_tracks(&core.get_project_layout_json(), |samples| {
            core.samples_to_beats(samples)
        });
        let notes = parse_midi_notes_with_onsets(&core.midi_notes_json(), |samples| {
            core.samples_to_beats(samples)
        });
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
                });
            }
        }
        (tracks, notes.into_iter().map(|(note, _)| note).collect())
    }

    /// Republishes lanes, markers, ruler and timeline end from the engine.
    /// Shared by the poll cadence and by clip-move commits, which refresh
    /// immediately instead of waiting for the next layout tick.
    pub(in crate::ameui) fn refresh_arrange_state(&self, core: &HirariCore) {
        // The neutral arrange model is the one layout parser for both
        // surfaces, so this shell and the arranger reduce the
        // same native layout to the same lanes, ruler and timeline.
        let (tracks, notes) = Self::read_arrangement(core);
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
        self.markers.set(parse_markers(&core.markers_json()));
        self.arranger_sections.set(parse_arranger_sections(
            &core.arranger_sections_json(),
            |samples| core.samples_to_beats(samples),
        ));
        self.step_seq_patterns
            .set(serde_json::from_str(&core.step_sequencer_patterns_json()).unwrap_or_default());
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
