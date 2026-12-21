//! Engine-bound shell methods for the AmeUI app, split out of ameui/mod.rs.
use crate::ameui::*;
use crate::ui_shared::arrange_model::{
    attach_comp_takes, attach_region_hitpoints, attach_track_stack_collapse,
    attach_track_visuals, group_midi_spans, parse_comping_takes, parse_track_stacks,
    try_parse_arrange_tracks, try_parse_arranger_sections,
    try_parse_drum_lane_names, try_parse_grooves, try_parse_markers,
    try_parse_midi_notes_with_onsets, try_parse_repeat_sections, try_parse_track_visuals,
    ArrangeClip,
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

/// Cheap change token for the polled arrange refresh (round-17 P1-3).
///
/// The layout revision alone does NOT cover everything
/// `refresh_arrange_state` republishes: tempo/time-signature and
/// cycle edits mark the native control revision, and the MIDI-note,
/// comping, marker, step-sequencer and audio-input stores are
/// `RevisionedMutex`es whose revisions fold into
/// `project_state_revision()` (which itself mixes the layout, MIDI
/// snapshot and control revisions). A layout-only gate would leave
/// those mirrors stale on the poll path — the tempo card's
/// time-signature buttons and the markers card's cycle button, for
/// example, rely on the poll and never refresh directly. The gate
/// therefore compares the (layout, state) pair; either side moving
/// opens a full read.
///
/// The remaining republished sources — track visuals, hitpoints,
/// groove templates and arranger sections — are in neither token,
/// but every UI writer of them publishes through a forced path:
/// `refresh_arrange_state` / `read_arrange_tracks` after the edit
/// (track color/hide, warp hitpoints, section create/delete), or by
/// setting its own mirror directly from the same read (groove
/// extract/delete, marker add/delete, step-sequencer writes). The
/// poll gate only has to catch edits that rely on the poll, and
/// those are exactly the token-covered ones above.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ArrangeRevisionToken {
    layout: u64,
    state: u64,
}

fn arrange_revision_token(core: &HirariCore) -> ArrangeRevisionToken {
    ArrangeRevisionToken {
        layout: core.project_layout_revision(),
        state: core.project_state_revision(),
    }
}

/// Whether the polled refresh may skip its full read: only when a
/// previous publish stored a token that still matches, bit for bit,
/// and the stored layout revision is the one the app last published
/// (the side-table cross-checks in [`arrange_publish_token`] make a
/// stale entry for a recycled app address read as `None`, and a
/// zero layout revision is the never-published sentinel — the
/// native token starts at 1 and only grows).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArrangePollGate {
    SkipUnchanged,
    FullRead,
}

fn arrange_poll_gate(
    stored: Option<ArrangeRevisionToken>,
    current: ArrangeRevisionToken,
    published_layout_rev: u64,
) -> ArrangePollGate {
    match stored {
        Some(token)
            if token == current && token.layout != 0 && token.layout == published_layout_rev =>
        {
            ArrangePollGate::SkipUnchanged
        }
        _ => ArrangePollGate::FullRead,
    }
}

thread_local! {
    /// Last published arrange token per app (round-17 P1-3), keyed by
    /// app address with the publish-time `dirty_layout` value as the
    /// recycling guard — the same side-table shape as
    /// `SCENE_SEEN_FRESH` in `polling_engine.rs`. A miss (fresh app,
    /// moved app, or a publish-counter that does not match) reads as
    /// "never published" and falls back to a full read, so the worst
    /// case is one un-gated refresh, never a stale mirror.
    static ARRANGE_PUBLISH_TOKENS: std::cell::RefCell<
        std::collections::HashMap<usize, (u64, ArrangeRevisionToken)>,
    > = std::cell::RefCell::new(std::collections::HashMap::new());
}

fn arrange_publish_token(app: &HirariAmeApp) -> Option<ArrangeRevisionToken> {
    let key = app as *const HirariAmeApp as usize;
    ARRANGE_PUBLISH_TOKENS.with(|cell| {
        let seen = cell.borrow();
        match seen.get(&key) {
            Some((dirty_layout, token))
                if *dirty_layout == app.dirty_layout.get()
                    && token.layout == app.arrange_layout_revision.get()
                    && token.layout != 0 =>
            {
                Some(*token)
            }
            _ => None,
        }
    })
}

fn store_arrange_publish_token(app: &HirariAmeApp, token: ArrangeRevisionToken) {
    let key = app as *const HirariAmeApp as usize;
    ARRANGE_PUBLISH_TOKENS.with(|cell| {
        cell.borrow_mut()
            .insert(key, (app.dirty_layout.get(), token));
    });
}

impl HirariAmeApp {
    /// Builds the same combined track list for canvas gestures and card callbacks.
    pub(in crate::ameui) fn read_arrange_tracks(core: &HirariCore) -> Vec<ArrangeTrack> {
        Self::read_arrangement(core).0
    }

    fn read_arrangement(core: &HirariCore) -> (Vec<ArrangeTrack>, Vec<PianoNote>) {
        Self::try_read_arrangement(core)
            .map(|(tracks, notes, _visuals_failed)| (tracks, notes))
            .unwrap_or_default()
    }

    /// Like `read_arrangement`, but `None` when either the layout or
    /// the MIDI notes fail to parse, so the refresh gate can keep the
    /// last good arrange state instead of blanking it. A malformed
    /// track-visuals snapshot does not fail the read; it rides along
    /// as the third return value so the poll mirror can report it
    /// (forced readers ignore it, as before).
    fn try_read_arrangement(
        core: &HirariCore,
    ) -> Option<(Vec<ArrangeTrack>, Vec<PianoNote>, bool)> {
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
        let visuals = try_parse_track_visuals(&core.track_visuals_json());
        let visuals_failed = visuals.is_none();
        attach_track_visuals(&mut tracks, &visuals.unwrap_or_default());
        // Collapsed Track Stacks hide their member lanes the same way:
        // membership/collapse lives only in `track_stacks_json()`.
        attach_track_stack_collapse(
            &mut tracks,
            &parse_track_stacks(&core.track_stacks_json()),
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
        // Comp lanes ride the same seam: the layout JSON publishes no
        // takes or segments, so read `comping_snapshot_json()` once per
        // refresh (segments distributed onto takes by the parser) and
        // merge them onto the clips a take's regions reference. The
        // tracks mirror is then the single source the arrange canvas
        // paints and hit-tests comp sub-lanes from — no per-frame core
        // queries, and no second comp mirror to keep in step. This read
        // feeds both the poll mirror and every `read_arrange_tracks`
        // caller, like the visuals above. It runs AFTER the MIDI span
        // clips above are synthesized (lane takes bind to those
        // spans), with take spans converted to beats on the loaded
        // tempo map for the attach overlap test.
        let mut comp_takes = parse_comping_takes(&core.comping_snapshot_json());
        for take in &mut comp_takes {
            take.start_beat = core.samples_to_beats(take.start_sample) as f32;
            take.end_beat = core.samples_to_beats(take.end_sample) as f32;
        }
        attach_comp_takes(&mut tracks, &comp_takes);
        Some((
            tracks,
            notes.into_iter().map(|(note, _)| note).collect(),
            visuals_failed,
        ))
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
        // Captured beside `rev_after` for the polled-refresh gate
        // token (round-17 P1-3): stored only on publish, so a change
        // landing after this point leaves the token stale and the
        // next polled refresh re-reads instead of skipping.
        let state_after = core.project_state_revision();
        // Gate on last-good state: a failed parse, a revision that
        // moved mid-read, or a spurious empty layout at the published
        // revision keeps the current tracks/selection untouched
        // (no sets, no prunes, no dirty-layout bump below).
        let parse_failed = parsed.is_none();
        let rev_changed_mid_read = rev_after != rev_before;
        let parsed_empty = parsed
            .as_ref()
            .is_some_and(|(tracks, _notes, _visuals_failed)| tracks.is_empty());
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
        let (tracks, notes, visuals_failed) =
            parsed.expect("publish decision implies a parsed arrangement");
        // Track visuals ride inside the arrangement read above; a
        // malformed snapshot publishes palette/visible defaults (as
        // before) but is reported here, gated like the markers and
        // groove mirrors below instead of dropping silently.
        if visuals_failed {
            self.note_poll_mirror_error("track visuals", "track visuals parse failed".to_owned());
        } else {
            self.clear_poll_mirror_error("track visuals");
        }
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
        // Batch 572: authored repeat sections mirror, gated
        // like markers above.
        match try_parse_repeat_sections(&core.repeat_sections_json()) {
            Some(sections) => {
                self.clear_poll_mirror_error("repeat sections");
                self.repeat_sections.set(sections);
            }
            None => self.note_poll_mirror_error(
                "repeat sections",
                "repeat sections parse failed".to_owned(),
            ),
        }
        // Batch 602: drum lane name overrides mirror, gated
        // like markers above.
        match try_parse_drum_lane_names(&core.drum_lane_names_json()) {
            Some(names) => {
                self.clear_poll_mirror_error("drum lane names");
                self.drum_lane_names.set(names);
            }
            None => self.note_poll_mirror_error(
                "drum lane names",
                "drum lane names parse failed".to_owned(),
            ),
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
        store_arrange_publish_token(
            self,
            ArrangeRevisionToken {
                layout: rev_after,
                state: state_after,
            },
        );
    }

    /// Poll-shaped arrange refresh (round-17 P1-3): the revision-first
    /// gate for the 10-tick poll in `polling_engine.rs`. When the
    /// (layout, state) token is unchanged since the last publish the
    /// mirrors already describe the engine, so the five whole-project
    /// JSON reads in `try_read_arrangement` (layout, hitpoints,
    /// visuals, comping, all MIDI notes) and the marker/groove/
    /// section/step-sequence/cycle reads after them are skipped
    /// entirely — no publish, no `dirty_layout` bump, no scene
    /// revision bump. Any token move falls through to the forced
    /// `refresh_arrange_state`, byte-for-byte the previous poll
    /// behavior, including its mid-read revision gate.
    ///
    /// The gate lives here, not inside `try_read_arrangement` or
    /// `read_arrange_tracks`: those are the forced post-action paths
    /// (100+ callers setting fresh track lists after their own edits,
    /// with no published mirror to fall back on), and they keep their
    /// unconditional full read and signatures unchanged. No
    /// `read_arrange_tracks` caller is poll-shaped — the only polled
    /// arrange read in the app is the 10-tick site this entry serves
    /// — so no force parameter was added at any call site.
    pub(in crate::ameui) fn refresh_arrange_state_polled(&self, core: &HirariCore) {
        let current = arrange_revision_token(core);
        let stored = arrange_publish_token(self);
        if arrange_poll_gate(stored, current, self.arrange_layout_revision.get())
            == ArrangePollGate::SkipUnchanged
        {
            return;
        }
        self.refresh_arrange_state(core);
    }
}

#[cfg(test)]
mod arrange_gate_tests {
    use super::{
        arrange_poll_gate, arrange_publish_decision, ArrangePollGate, ArrangePublishDecision,
        ArrangeRevisionToken,
    };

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

    #[test]
    fn arrange_poll_gate_table() {
        use ArrangePollGate::{FullRead, SkipUnchanged};
        let token = |layout: u64, state: u64| ArrangeRevisionToken { layout, state };
        // Never published (no stored token): full read.
        assert_eq!(arrange_poll_gate(None, token(7, 11), 7), FullRead);
        // Unchanged token at the published layout revision: skip.
        assert_eq!(
            arrange_poll_gate(Some(token(7, 11)), token(7, 11), 7),
            SkipUnchanged
        );
        // Layout revision moved: full read.
        assert_eq!(
            arrange_poll_gate(Some(token(7, 11)), token(8, 11), 7),
            FullRead
        );
        // State revision moved alone (tempo/cycle, Rust-owned stores):
        // full read — the reason the gate carries the pair.
        assert_eq!(
            arrange_poll_gate(Some(token(7, 11)), token(7, 12), 7),
            FullRead
        );
        // Stored token disagrees with the app's published layout
        // revision (stale side-table entry): full read.
        assert_eq!(
            arrange_poll_gate(Some(token(8, 11)), token(8, 11), 7),
            FullRead
        );
        // Zero layout revision is the never-published sentinel, never
        // a skip even when the pair happens to match.
        assert_eq!(
            arrange_poll_gate(Some(token(0, 11)), token(0, 11), 0),
            FullRead
        );
    }

    #[test]
    fn polled_refresh_skips_unchanged_and_publishes_on_revision_change() {
        let context = ame_ui::app::StateContext::default();
        let app = crate::ameui::create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        app.refresh_arrange_state(&core);
        assert_eq!(app.tracks.get().len(), 1);
        let published_dirty = app.dirty_layout.get();

        // No revision change: the polled refresh performs no read and
        // no publish — `dirty_layout` (bumped once per publish) and
        // the mirrors stay exactly as they were.
        app.refresh_arrange_state_polled(&core);
        assert_eq!(
            app.dirty_layout.get(),
            published_dirty,
            "unchanged revision must skip the full read"
        );
        assert_eq!(app.tracks.get().len(), 1);

        // State-token-only change: setting the cycle range marks the
        // native control revision (folded into
        // `project_state_revision`), not the layout revision. The
        // polled refresh must still do a full read and republish the
        // cycle brace.
        assert!(core.set_cycle_range(core.beats_to_samples(4.0), core.beats_to_samples(8.0), true));
        app.refresh_arrange_state_polled(&core);
        assert_eq!(
            app.dirty_layout.get(),
            published_dirty.wrapping_add(1),
            "a state-revision change must open a full read"
        );
        assert!(
            (app.cycle_start_beats.get() - 4.0).abs() < 1e-4,
            "cycle start must republish through the gate: {}",
            app.cycle_start_beats.get()
        );
        assert!(
            (app.cycle_end_beats.get() - 8.0).abs() < 1e-4,
            "cycle end must republish through the gate: {}",
            app.cycle_end_beats.get()
        );

        // Layout-revision change: a new track publishes.
        let second = core.add_audio_track();
        assert_ne!(second, 0);
        app.refresh_arrange_state_polled(&core);
        assert_eq!(app.tracks.get().len(), 2);

        // Forced paths are unchanged: a track-visual edit bumps
        // neither token, so the polled gate skips it, but the forced
        // refresh (every post-action caller's path) still reads it.
        assert!(core.set_track_hidden(second, true));
        let after_polled = app.dirty_layout.get();
        app.refresh_arrange_state_polled(&core);
        assert_eq!(
            app.dirty_layout.get(),
            after_polled,
            "visual-only edits stay on the forced path, not the poll gate"
        );
        app.refresh_arrange_state(&core);
        assert!(
            app.tracks
                .get()
                .iter()
                .find(|t| t.id == second)
                .is_some_and(|t| t.hidden),
            "forced refresh must still publish track visuals"
        );

        // `read_arrange_tracks` keeps its unconditional full read: a
        // further visual edit is visible through it with no refresh
        // of any kind in between.
        assert!(core.set_track_hidden(second, false));
        let fresh = crate::ameui::HirariAmeApp::read_arrange_tracks(&core);
        assert!(
            fresh
                .iter()
                .find(|t| t.id == second)
                .is_some_and(|t| !t.hidden),
            "post-action read_arrange_tracks must keep forcing reads"
        );
    }
}
