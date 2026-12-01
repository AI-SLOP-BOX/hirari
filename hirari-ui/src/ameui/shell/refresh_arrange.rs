//! Engine-bound shell methods for the AmeUI app, split out of ameui/mod.rs.
use crate::ameui::*;
use crate::ui_shared::arrange_model::{group_midi_spans, parse_arranger_sections, ArrangeClip};

impl HirariAmeApp {
    /// Republishes lanes, markers, ruler and timeline end from the engine.
    /// Shared by the poll cadence and by clip-move commits, which refresh
    /// immediately instead of waiting for the next layout tick.
    pub(in crate::ameui) fn refresh_arrange_state(&self, core: &HirariCore) {
        // The neutral arrange model is the one layout parser for both
        // surfaces, so this shell and the arranger reduce the
        // same native layout to the same lanes, ruler and timeline.
        let mut tracks = parse_arrange_tracks(&core.get_project_layout_json(), |samples| {
            core.samples_to_beats(samples)
        });
        let raw_time_signatures = core.get_time_signature_events();
        let timeline_end = arrangement_timeline_end(
            last_clip_end(&tracks),
            &valid_time_signatures(&raw_time_signatures),
        );
        self.markers.set(parse_markers(&core.markers_json()));
        self.arranger_sections.set(parse_arranger_sections(
            &core.arranger_sections_json(),
            |samples| core.samples_to_beats(samples),
        ));
        self.step_seq_patterns
            .set(serde_json::from_str(&core.step_sequencer_patterns_json()).unwrap_or_default());
        self.measure_starts.set(arrangement_measure_starts(
            &raw_time_signatures,
            timeline_end,
        ));
        self.timeline_end_beats.set(timeline_end);
        // The loop brace paints real transport state, not a UI-only guess.
        self.cycle_start_beats
            .set(core.samples_to_beats(core.cycle_start_sample()) as f32);
        self.cycle_end_beats
            .set(core.samples_to_beats(core.cycle_end_sample()) as f32);
        let notes = parse_midi_notes(&core.midi_notes_json(), |samples| {
            core.samples_to_beats(samples)
        });
        for track in &mut tracks {
            let spans = notes
                .iter()
                .filter(|note| note.track_id == track.id)
                .map(|note| {
                    (
                        f64::from(note.start_beat),
                        f64::from(note.start_beat + note.length_beats),
                    )
                })
                .collect::<Vec<_>>();
            if spans.is_empty() {
                continue;
            }
            // Regionless MIDI notes form visible note clips. This keeps the
            // arranger useful for tracks that hold sequenced notes without
            // manufacturing audio-region identities for them.
            track.clips.clear();
            for (index, (start, end)) in group_midi_spans(spans).into_iter().enumerate() {
                track.clips.push(ArrangeClip {
                    id: -(index as i32) - 1,
                    name: String::new(),
                    start_beat: start as f32,
                    length_beats: (end - start).max(0.25) as f32,
                    midi: true,
                    sync_group: 0,
                    trim_start: 0.0,
                    trim_end: 1.0,
                    reverse: false,
                    fade_in: 0.0,
                    fade_out: 0.0,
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
        if self.piano_track.get() == 0 {
            let default = notes
                .first()
                .map(|note| note.track_id)
                .unwrap_or_else(|| tracks.first().map(|track| track.id).unwrap_or(0));
            self.piano_track.set(default);
        }
        self.piano_notes.set(notes);
        self.tracks.set(tracks);
        self.dirty_layout
            .set(self.dirty_layout.get().wrapping_add(1));
    }
}
