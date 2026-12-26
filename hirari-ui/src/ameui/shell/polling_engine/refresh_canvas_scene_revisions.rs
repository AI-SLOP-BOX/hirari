

impl HirariAmeApp {


    /// Poll-time seen-snapshot consumption for `canvas_scene_revision`
    /// (#111): compares the live snapshot against the cells the old
    /// `&self` dirty query consumed, bumps the arrange/piano scene
    /// revisions on change, and only then records the seen state.
    /// Skipped (without consuming) while a project transition owns the
    /// engine, so the first post-load poll still bumps.
    ///
    /// Round 9 A3: the arrange move/slip drag previews are tracked
    /// here because their pointer handlers live in `canvas_impl`
    /// (outside this change's ownership) and cannot bump the revision
    /// cell directly; the poll cadence (30 Hz) is acceptable for a
    /// drag preview. The piano pointer, by contrast, bumps its
    /// revision directly in `on_piano_pointer` (A3-1).
    ///
    /// Round 10 extends the same treatment to the other arrange
    /// painter inputs (trim/marquee/auto-edit/arranger/warp drags,
    /// mixer peaks, playing) whose seen-state has no `dirty_*` cell;
    /// see `FreshDims`. The note/clip selections are XOR folds now
    /// (R11), so a middle-member swap bumps too.
    pub(in crate::ameui) fn refresh_canvas_scene_revisions(&mut self) {
        if self.project_transition_active() {
            return;
        }
        let selected_notes = self.selected_notes.get();
        let selected_clips = self.selected_clips.get();
        // Round-10 dims with no dedicated `dirty_*` cell (see
        // `FreshDims`): computed live here, seen-state kept beside
        // this snapshot in the thread-local side table.
        let fresh = FreshDims {
            trim: (
                self.trim_clip,
                self.trim_clip
                    .map(|_| beats_milli(self.trim_delta_beats))
                    .unwrap_or(0),
            ),
            marquee: self
                .arrange_marquee
                .map(|(x1, y1, x2, y2)| (px_milli(x1), px_milli(y1), px_milli(x2), px_milli(y2))),
            auto_edit: match &self.auto_edit {
                Some(edit) => (
                    edit.track_id,
                    edit.lane,
                    edit.point_index,
                    beats_milli(edit.delta_beats),
                    value_milli(edit.delta_value),
                ),
                None => (0, 0, None, 0, 0),
            },
            arranger_drag: match &self.arranger_lane_drag {
                Some(drag) => (
                    drag.edge,
                    beats_milli(drag.start_beat),
                    beats_milli(drag.end_beat),
                ),
                None => (0, 0, 0),
            },
            warp: match &self.warp_working {
                Some(drag) => (Some((drag.track_id, drag.clip_id)), drag.hitpoint_mode),
                None => (None, false),
            },
            move_destination: if self.move_clip.is_some() {
                self.move_destination
            } else {
                None
            },
            move_copy: self.move_clip.is_some() && self.move_copy,
            mixer_peaks: {
                let peaks = self.mixer_peaks.get();
                (
                    peaks
                        .iter()
                        .map(|level| (level * 1000.0).round() as i64)
                        .sum(),
                    peaks.len(),
                )
            },
            playing: self.playing.get(),
        };
        let seen_fresh = seen_fresh_dims(self);
        let current = SceneSnapshot {
            playhead: self.playhead_beats.get(),
            zoom: self.arrange_zoom.get(),
            scroll: self.arrange_scroll_beats.get(),
            selected: self.selected_clip.get(),
            piano: (self.piano_track.get(), self.dirty_piano.get().1),
            layout: self.dirty_layout.get(),
            drum_mode: self.drum_mode.get(),
            note_selection: (
                self.selected_note.get(),
                selected_notes.len(),
                // XOR fold of every selected index (round 10 R11):
                // a middle-member swap with the same len/first/last
                // still changes the fold.
                selected_notes
                    .iter()
                    .fold(0usize, |fold, index| fold ^ *index),
            ),
            cycle: (self.cycle_start_beats.get(), self.cycle_end_beats.get()),
            selected_clips: (selected_clips.len(), xor_fold_clips(&selected_clips)),
            move_drag: (
                self.move_clip,
                self.move_clip
                    .map(|_| beats_milli(self.move_delta_beats))
                    .unwrap_or(0),
                fresh.move_destination,
                fresh.move_copy,
            ),
            slip_drag: (
                self.slip_clip,
                self.slip_clip
                    .map(|_| beats_milli(self.slip_delta_beats))
                    .unwrap_or(0),
            ),
            piano_track: self.piano_track.get(),
            playing: fresh.playing,
            trim: fresh.trim,
            marquee: fresh.marquee,
            auto_edit: fresh.auto_edit,
            arranger_drag: fresh.arranger_drag,
            warp: fresh.warp,
            mixer_peaks: fresh.mixer_peaks,
        };
        let seen_note_selection = self.dirty_note_selection.get();
        let seen_selected_clips = self.dirty_selected_clips.get();
        let seen_move_drag = self.dirty_move_drag.get();
        let seen = SceneSnapshot {
            playhead: self.dirty_playhead.get(),
            zoom: self.dirty_zoom.get(),
            scroll: self.dirty_scroll.get(),
            selected: self.dirty_selected.get(),
            piano: self.dirty_piano.get(),
            layout: self.dirty_layout_seen.get(),
            drum_mode: self.dirty_drum_mode.get(),
            // The cell's last two slots now carry the round-10 XOR
            // fold (see the store below); slot three is the fold.
            note_selection: (
                seen_note_selection.0,
                seen_note_selection.1,
                seen_note_selection.2.unwrap_or(usize::MAX),
            ),
            cycle: self.dirty_cycle.get(),
            selected_clips: (
                seen_selected_clips.0,
                seen_selected_clips.1.unwrap_or(i32::MAX),
            ),
            move_drag: (
                seen_move_drag.0,
                seen_move_drag.1,
                seen_fresh.move_destination,
                seen_fresh.move_copy,
            ),
            slip_drag: self.dirty_slip_drag.get(),
            piano_track: self.dirty_piano.get().0,
            playing: seen_fresh.playing,
            trim: seen_fresh.trim,
            marquee: seen_fresh.marquee,
            auto_edit: seen_fresh.auto_edit,
            arranger_drag: seen_fresh.arranger_drag,
            warp: seen_fresh.warp,
            mixer_peaks: seen_fresh.mixer_peaks,
        };
        let (arrange_changed, piano_changed) = scene_revision_bumps(&seen, &current);
        if arrange_changed {
            self.arrange_scene_revision
                .set(self.arrange_scene_revision.get().wrapping_add(1));
        }
        if piano_changed {
            self.piano_scene_revision
                .set(self.piano_scene_revision.get().wrapping_add(1));
        }
        self.dirty_playhead.set(current.playhead);
        self.dirty_zoom.set(current.zoom);
        self.dirty_scroll.set(current.scroll);
        self.dirty_selected.set(current.selected);
        self.dirty_piano.set(current.piano);
        self.dirty_layout_seen.set(current.layout);
        self.dirty_drum_mode.set(current.drum_mode);
        self.dirty_note_selection.set((
            current.note_selection.0,
            current.note_selection.1,
            Some(current.note_selection.2),
            Some(current.note_selection.2),
        ));
        self.dirty_cycle.set(current.cycle);
        self.dirty_selected_clips
            .set((current.selected_clips.0, Some(current.selected_clips.1)));
        self.dirty_move_drag
            .set((current.move_drag.0, current.move_drag.1));
        self.dirty_slip_drag.set(current.slip_drag);
        store_seen_fresh_dims(self, &fresh);
    }

}
