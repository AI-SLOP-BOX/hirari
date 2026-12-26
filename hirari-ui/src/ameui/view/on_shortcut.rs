
impl HirariAmeApp {



    /// App-wide shortcuts (parity: Space plays, L loops). The
    /// framework only calls this with no text editor focused, so the
    /// lyric field keeps Space/L as text input.
    fn __app_on_shortcut(&mut self, key: &str, modifiers: KeyModifiers) -> bool {

        if self.project_transition_active() {
            if key == "Named(Escape)" {
                if self.project_load_request.get().is_some() {
                    self.cancel_project_load();
                } else {
                    self.cancel_backup_restore();
                }
            }
            return true;
        }
        if self.freeze_track_name.get().is_some() {
            if key == "Named(Escape)" {
                self.cancel_freeze();
            }
            return true;
        }
        if self.show_shortcut_help.get() {
            if key == "Named(Escape)" {
                self.show_shortcut_help.set(false);
            }
            return true;
        }
        if self.track_rename_target.get() != 0 {
            if key == "Named(Escape)" {
                self.track_rename_target.set(0);
            }
            return true;
        }
        if self.marker_rename_target.get() != 0 {
            if key == "Named(Escape)" {
                self.marker_rename_target.set(0);
            }
            return true;
        }
        if self.clip_rename_clip.get() > 0 {
            if key == "Named(Escape)" {
                self.clip_rename_clip.set(0);
                self.clip_rename_track.set(0);
            }
            return true;
        }
        if self.goto_position_open.get() {
            if key == "Named(Escape)" {
                self.goto_position_open.set(false);
            }
            return true;
        }
        if self.show_undo_history_overlay.get() {
            match key {
                "Named(Escape)" => self.show_undo_history_overlay.set(false),
                "Named(Up)" | "Named(Left)" => {
                    let _ = self.undo_history_step(-1);
                }
                "Named(Down)" | "Named(Right)" => {
                    let _ = self.undo_history_step(1);
                }
                "Named(Home)" => {
                    let _ = self.undo_history_step(-(i64::MAX / 2));
                }
                "Named(End)" => {
                    let _ = self.undo_history_step(i64::MAX / 2);
                }
                _ => {}
            }
            return true;
        }
        if self.about_open.get() {
            if key == "Named(Escape)" {
                self.about_open.set(false);
            }
            return true;
        }
        // Ctrl/Cmd+Shift+R reverses every selected audio clip in
        // ARRANGE; Ctrl/Cmd+Shift+L locks/unlocks every selected clip.
        if (modifiers.control || modifiers.super_key)
            && modifiers.shift
            && !modifiers.alt
            && self.workspace_screen.get() == "ARRANGE"
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            if matches!(key, "r" | "R") {
                let _ = self.toggle_selected_clips_reverse_action();
                return true;
            }
            if matches!(key, "l" | "L") {
                let _ = self.toggle_selected_clips_lock_action();
                return true;
            }
        }
        // Ctrl/Cmd+Alt+1..7 jumps between the main workspaces without
        // taking the plain 1..9 arrange-tool keys or Ctrl/Cmd+Z/K/S.
        if (modifiers.control || modifiers.super_key) && modifiers.alt {
            if let Some(handled) = self.on_shortcut_ctrl_alt(key, modifiers) {
                return handled;
            }
        }
        // Ctrl/Cmd+/ toggles the shortcut cheatsheet.
        // Ctrl/Cmd+E splits the selected audio clip at the playhead.
        if (modifiers.control || modifiers.super_key)
            && matches!(key, "e" | "E")
            && !modifiers.alt
            && matches!(self.workspace_screen.get().as_str(), "ARRANGE" | "MIDI")
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            if self.workspace_screen.get() == "MIDI" {
                self.split_selected_notes_keyboard();
            } else {
                let _ = self.split_selected_clip_at_playhead_action();
            }
            return true;
        }
        if (modifiers.control || modifiers.super_key) && matches!(key, "/" | "?") {
            let next = !self.show_shortcut_help.get();
            self.show_shortcut_help.set(next);
            self.show_spotlight.set(false);
            return true;
        }
        // Escape cancels a live canvas drag when one is active, otherwise
        // clears an active library/browser search.
        if key == "Named(Escape)" {
            if self.cancel_active_canvas_drag_keyboard() {
                return true;
            }
            if !self.library_query.get().trim().is_empty()
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                self.library_query.set(String::new());
                self.status.set("LIBRARY SEARCH CLEARED".to_owned());
                return true;
            }
            if !self.show_spotlight.get() && !self.close_confirm.get() {
                if self.workspace_screen.get() == "ARRANGE"
                    && self.auto_mode.get()
                    && (self.auto_point.get().is_some() || !self.auto_points.get().is_empty())
                {
                    self.auto_point.set(None);
                    self.auto_points.set(Vec::new());
                    self.status.set("AUTOMATION SELECTION CLEARED".to_owned());
                    return true;
                }
                if self.workspace_screen.get() == "ARRANGE"
                    && (self.selected_clip.get().is_some() || !self.selected_clips.get().is_empty())
                {
                    self.selected_clip.set(None);
                    self.selected_clips.set(Vec::new());
                    self.selected_midi_onsets.set(None);
                    self.status.set("SELECTION CLEARED".to_owned());
                    return true;
                }
                if self.workspace_screen.get() == "MIDI"
                    && (self.selected_note.get().is_some() || !self.selected_notes.get().is_empty())
                {
                    self.selected_note.set(None);
                    self.selected_notes.set(Vec::new());
                    self.status.set("SELECTION CLEARED".to_owned());
                    return true;
                }
            }
            return false;
        }
        if (modifiers.control || modifiers.super_key)
            && !modifiers.shift
            && !modifiers.alt
            && matches!(key, "o" | "O")
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            self.open_project_dialog();
            return true;
        }
        if (modifiers.control || modifiers.super_key)
            && !modifiers.shift
            && !modifiers.alt
            && matches!(key, "n" | "N")
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            self.request_project_transition(ProjectTransition::New);
            return true;
        }
        if (modifiers.control || modifiers.super_key) && matches!(key, "s" | "S") {
            if modifiers.shift {
                if !self.close_confirm.get() {
                    self.request_project_save_as();
                }
            } else {
                self.request_project_save();
            }
            return true;
        }

        // Ctrl/Cmd+G opens the Go to Position modal (bar.beat.tick).
        if (modifiers.control || modifiers.super_key)
            && !modifiers.alt
            && !modifiers.shift
            && matches!(key, "g" | "G")
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            self.open_goto_position_dialog();
            return true;
        }
        if (modifiers.control || modifiers.super_key) && matches!(key, "k" | "K") {
            let next = !self.show_spotlight.get();
            self.show_spotlight.set(next);
            if next {
                self.spotlight_query.set(String::new());
            }
            return true;
        }
        // Cubase-standard undo: Cmd/Ctrl+Z steps back, Shift inverts to
        // redo. Only fires when no text field owns the keyboard.
        if (modifiers.control || modifiers.super_key) && matches!(key, "z" | "Z") {
            if let Some(core) = &self.core {
                let verb = if modifiers.shift { "REDO" } else { "UNDO" };
                let depth = if modifiers.shift {
                    core.redo_depth()
                } else {
                    core.undo_depth()
                };
                if depth == 0 {
                    self.status.set(format!("NOTHING TO {verb}"));
                } else {
                    let name = if modifiers.shift {
                        core.redo_top_name()
                    } else {
                        core.undo_top_name()
                    };
                    if modifiers.shift {
                        core.redo();
                    } else {
                        core.undo();
                    }
                    self.refresh_arrange_state(core);
                    let name = name.trim();
                    self.status.set(if name.is_empty() {
                        verb.to_owned()
                    } else {
                        format!("{verb} {}", elide_browser_label(name, 48))
                    });
                }
            }
            return true;
        }
        // Ctrl/Cmd+Shift+M mutes/unmutes the selected clip.
        if (modifiers.control || modifiers.super_key)
            && modifiers.shift
            && matches!(key, "m" | "M")
            && !modifiers.alt
            && self.workspace_screen.get() == "ARRANGE"
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            let _ = self.toggle_selected_clip_mute_action();
            return true;
        }
        // Ctrl/Cmd+Shift+I inverts clips (ARRANGE), notes (MIDI) or
        // automation points (ARRANGE AUTO).
        if (modifiers.control || modifiers.super_key)
            && modifiers.shift
            && !modifiers.alt
            && matches!(key, "i" | "I")
            && matches!(self.workspace_screen.get().as_str(), "ARRANGE" | "MIDI")
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            if !self.invert_selection_action() {
                self.status
                    .set("INVERT SELECTION: NOTHING TO INVERT".to_owned());
            }
            return true;
        }
        // Ctrl/Cmd+Up/Down adjusts the selected MIDI note velocity by 1.
        if (modifiers.control || modifiers.super_key)
            && !modifiers.alt
            && matches!(key, "Named(Up)" | "Named(Down)")
            && self.workspace_screen.get() == "MIDI"
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            let step = if modifiers.shift { 10 } else { 1 };
            self.adjust_selected_note_velocity_keyboard(if key == "Named(Up)" {
                step
            } else {
                -step
            });
            return true;
        }
        // Ctrl/Cmd+Shift+Q snaps the selected MIDI notes' ends to the
        // current snap grid (starts stay put), one undo entry.
        if (modifiers.control || modifiers.super_key)
            && modifiers.shift
            && !modifiers.alt
            && matches!(key, "q" | "Q")
            && self.workspace_screen.get() == "MIDI"
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            self.quantize_selected_note_ends_keyboard();
            return true;
        }
        // Ctrl/Cmd+Shift+Left/Right nudges the selected MIDI notes by one
        // snap step (plain Ctrl+Left/Right stays marker navigation).
        if (modifiers.control || modifiers.super_key)
            && modifiers.shift
            && !modifiers.alt
            && matches!(key, "Named(Left)" | "Named(Right)")
            && self.workspace_screen.get() == "MIDI"
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            self.nudge_selected_notes_keyboard(if key == "Named(Right)" { 1.0 } else { -1.0 });
            return true;
        }
        // Ctrl/Cmd+Alt+Left/Right selects the previous/next clip in the
        // arrangement (time order) or note on the current MIDI track
        // (onset then pitch) — the keyboard path into clip/note editing.
        if (modifiers.control || modifiers.super_key)
            && modifiers.alt
            && matches!(key, "Named(Left)" | "Named(Right)")
            && matches!(self.workspace_screen.get().as_str(), "ARRANGE" | "MIDI")
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            let direction = if key == "Named(Right)" { 1 } else { -1 };
            if modifiers.shift {
                if self.workspace_screen.get() == "MIDI" {
                    self.extend_adjacent_note_selection_keyboard(direction);
                } else {
                    self.extend_adjacent_clip_selection_keyboard(direction);
                }
            } else if self.workspace_screen.get() == "MIDI" {
                self.select_adjacent_note_keyboard(direction);
            } else {
                self.select_adjacent_clip_keyboard(direction);
            }
            return true;
        }
        // Ctrl/Cmd+Left/Right jumps the playhead between markers.
        if (modifiers.control || modifiers.super_key)
            && !modifiers.alt
            && matches!(key, "Named(Left)" | "Named(Right)")
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            self.jump_to_adjacent_marker_action(if key == "Named(Right)" { 1 } else { -1 });
            return true;
        }
        // Ctrl/Cmd+Shift+A selects every note/clip starting at or after
        // the playhead.
        if (modifiers.control || modifiers.super_key)
            && modifiers.shift
            && !modifiers.alt
            && matches!(key, "a" | "A")
            && matches!(self.workspace_screen.get().as_str(), "ARRANGE" | "MIDI")
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            self.select_from_playhead_keyboard();
            return true;
        }
        // Ctrl/Cmd+Alt+A selects every note on the current MIDI track or
        // every clip on the selected track.
        if (modifiers.control || modifiers.super_key)
            && modifiers.alt
            && !modifiers.shift
            && matches!(key, "a" | "A")
            && matches!(self.workspace_screen.get().as_str(), "ARRANGE" | "MIDI")
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            self.select_track_content_keyboard();
            return true;
        }
        // Ctrl/Cmd+A selects every note in the piano roll (indexes
        // into `piano_notes`) or every clip in the arrangement.
        // Selection stays available under the edit lock, as clip
        // drags remain selection-only while locked.
        if (modifiers.control || modifiers.super_key) && matches!(key, "a" | "A") {
            if self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let count = self.piano_notes.get().len();
                self.selected_notes.set((0..count).collect());
                self.status.set(format!("{count} NOTES SELECTED"));
                return true;
            }
            if self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                if self.auto_mode.get() {
                    self.select_all_auto_points_keyboard();
                    return true;
                }
                let tracks = self.tracks.get();
                let all: Vec<(u32, i32)> = tracks
                    .iter()
                    .flat_map(|track| track.clips.iter().map(|clip| (track.id, clip.id)))
                    .collect();
                let count = all.len();
                self.selected_clips.set(all);
                self.status.set(format!("{count} CLIPS SELECTED"));
                return true;
            }
        }
        // Ctrl/Cmd+D duplicates the selected notes in the piano
        // roll (right after the selection, one undo entry) and the
        // selected clip in the arrangement.
        if (modifiers.control || modifiers.super_key) && matches!(key, "d" | "D") {
            if self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                self.duplicate_selected_notes_keyboard();
                return true;
            }
            if self.workspace_screen.get() == "ARRANGE"
                && !self.auto_mode.get()
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                self.duplicate_selected_clip_keyboard();
                return true;
            }
        }
        // Ctrl/Cmd+Shift+V: paste at the original captured position in
        // MIDI, ARRANGE automation mode or ARRANGE clips.
        if (modifiers.control || modifiers.super_key)
            && modifiers.shift
            && !modifiers.alt
            && matches!(key, "v" | "V")
            && self.workspace_screen.get() != "MIXER"
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            let _ = self.paste_at_original_keyboard();
            return true;
        }
        // Ctrl/Cmd+C/X/V: the note clipboard in the piano roll, the
        // clip clipboard in the arrangement.
        // The framework only calls this with no text editor focused;
        // the helpers gate the mutating ops on the edit lock.
        if (modifiers.control || modifiers.super_key)
            && matches!(key, "c" | "C" | "x" | "X" | "v" | "V")
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            if self.workspace_screen.get() == "MIXER" {
                let selected = self.piano_track.get();
                match key {
                    "c" | "C" => {
                        if selected == 0 {
                            self.status.set("No track selected".to_owned());
                        } else {
                            self.copy_ctx_track_strip_settings(selected);
                        }
                        return true;
                    }
                    "v" | "V" => {
                        if modifiers.shift {
                            self.paste_strip_settings_to_all_other_tracks();
                        } else if selected == 0 {
                            self.status.set("No track selected".to_owned());
                        } else {
                            self.paste_ctx_track_strip_settings(&[selected]);
                        }
                        return true;
                    }
                    _ => return true,
                }
            }
            if self.workspace_screen.get() == "MIDI" {
                match key {
                    "c" | "C" => self.copy_selected_notes_keyboard(),
                    "x" | "X" => {
                        self.cut_selected_notes_keyboard();
                        true
                    }
                    _ => {
                        self.paste_notes_clipboard_keyboard();
                        true
                    }
                };
                return true;
            }
            if self.workspace_screen.get() == "ARRANGE" {
                if self.auto_mode.get() {
                    match key {
                        "c" | "C" => {
                            let _ = self.copy_selected_auto_points_keyboard();
                        }
                        "v" | "V" => {
                            let _ = self.paste_auto_points_keyboard();
                        }
                        "x" | "X" => {
                            let _ = self.cut_selected_auto_points_keyboard();
                        }
                        _ => {}
                    }
                    return true;
                }
                match key {
                    "c" | "C" => {
                        self.copy_selected_clip_keyboard();
                        return true;
                    }
                    "v" | "V" => {
                        self.paste_clip_clipboard_keyboard();
                        return true;
                    }
                    "x" | "X" => {
                        self.cut_selected_clip_keyboard();
                        return true;
                    }
                    _ => {}
                }
            }
        }
        // Alt+Shift+Up/Down and Alt+Shift+Left/Right in MIXER reset
        // the selected channel's volume to unity or pan to center.
        if modifiers.alt
            && modifiers.shift
            && !modifiers.control
            && !modifiers.super_key
            && self.workspace_screen.get() == "MIXER"
            && matches!(
                key,
                "Named(Up)" | "Named(Down)" | "Named(Left)" | "Named(Right)"
            )
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            if self.recording_active.get() {
                return true;
            }
            self.reset_selected_mixer_track_keyboard(matches!(key, "Named(Up)" | "Named(Down)"));
            return true;
        }
        // Alt+Shift+S in ARRANGE/MIXER: toggles solo exclusively on the
        // selected track (clears solos on every other track).
        if modifiers.alt
            && modifiers.shift
            && !modifiers.control
            && !modifiers.super_key
            && matches!(key, "s" | "S")
            && matches!(self.workspace_screen.get().as_str(), "ARRANGE" | "MIXER")
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            let _ = self.toggle_solo_exclusive_keyboard();
            return true;
        }
        // Alt+Shift+F / A in ARRANGE/MIDI: toggle chord follow on the
        // selected track and apply it to the written notes.
        if modifiers.alt
            && modifiers.shift
            && !modifiers.control
            && !modifiers.super_key
            && matches!(key, "f" | "F" | "a" | "A")
            && matches!(self.workspace_screen.get().as_str(), "ARRANGE" | "MIDI")
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            if matches!(key, "f" | "F") {
                let _ = self.toggle_selected_track_chord_follow_keyboard();
            } else {
                let _ = self.apply_selected_track_chord_follow_keyboard();
            }
            return true;
        }
        // Alt+Shift+,/. / Q / C in ARRANGE/MIDI: chord-lane authoring
        // controls (root step, quality cycle, add chord at snapped playhead).
        if modifiers.alt
            && modifiers.shift
            && !modifiers.control
            && !modifiers.super_key
            && matches!(
                key,
                "," | "." | "Named(Comma)" | "Named(Period)" | "q" | "Q" | "c" | "C"
            )
            && matches!(self.workspace_screen.get().as_str(), "ARRANGE" | "MIDI")
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            match key {
                "q" | "Q" => {
                    let _ = self.cycle_chord_quality_keyboard();
                }
                "c" | "C" => {
                    let _ = self.add_chord_at_playhead_keyboard();
                }
                "," | "Named(Comma)" => {
                    let _ = self.step_chord_root_keyboard(-1);
                }
                _ => {
                    let _ = self.step_chord_root_keyboard(1);
                }
            }
            return true;
        }
        // Alt+Shift+Delete in ARRANGE/MIDI: removes the chord event at
        // the playhead (one chord-history entry).
        if modifiers.alt
            && modifiers.shift
            && !modifiers.control
            && !modifiers.super_key
            && matches!(key, "Named(Delete)")
            && matches!(self.workspace_screen.get().as_str(), "ARRANGE" | "MIDI")
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            let _ = self.delete_chord_at_playhead_keyboard();
            return true;
        }
        // Alt+Shift+Backspace in ARRANGE/MIDI: clears the chord track
        // (one undoable history entry).
        if modifiers.alt
            && modifiers.shift
            && !modifiers.control
            && !modifiers.super_key
            && matches!(key, "Named(Backspace)")
            && matches!(self.workspace_screen.get().as_str(), "ARRANGE" | "MIDI")
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            let _ = self.clear_chord_track_keyboard();
            return true;
        }
        // Alt+Shift+N in ARRANGE (outside AUTO): opens the rename
        // overlay for the selected audio clip.
        if modifiers.alt
            && modifiers.shift
            && !modifiers.control
            && !modifiers.super_key
            && matches!(key, "n" | "N")
            && self.workspace_screen.get() == "ARRANGE"
            && !self.auto_mode.get()
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            self.open_selected_clip_rename_dialog();
            return true;
        }
        // Alt+Shift+M in ARRANGE/MIXER: cycles the selected track's input
        // monitor mode (AUTO -> IN -> OFF).
        if modifiers.alt
            && modifiers.shift
            && !modifiers.control
            && !modifiers.super_key
            && matches!(key, "m" | "M")
            && matches!(self.workspace_screen.get().as_str(), "ARRANGE" | "MIXER")
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            let _ = self.cycle_selected_track_monitor_keyboard();
            return true;
        }
        // Alt+Shift+K in ARRANGE/MIDI: cycles the color of the marker
        // sitting at the playhead through the marker palette.
        if modifiers.alt
            && modifiers.shift
            && !modifiers.control
            && !modifiers.super_key
            && matches!(key, "k" | "K")
            && matches!(self.workspace_screen.get().as_str(), "ARRANGE" | "MIDI")
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            let _ = self.cycle_marker_color_at_playhead_keyboard();
            return true;
        }
        // Alt+Shift+R in ARRANGE/MIDI: creates a ranged marker over the
        // current selection (clips, MIDI notes or automation points).
        if modifiers.alt
            && modifiers.shift
            && !modifiers.control
            && !modifiers.super_key
            && matches!(key, "r" | "R")
            && matches!(self.workspace_screen.get().as_str(), "ARRANGE" | "MIDI")
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            let _ = self.add_marker_range_from_selection_action();
            return true;
        }
        // Alt+Shift+X in ARRANGE (outside automation): auto-crossfade the
        // overlapping pairs of selected audio clips.
        if modifiers.alt
            && modifiers.shift
            && !modifiers.control
            && !modifiers.super_key
            && matches!(key, "x" | "X")
            && self.workspace_screen.get() == "ARRANGE"
            && !self.auto_mode.get()
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            let _ = self.auto_crossfade_selected_clips_keyboard();
            return true;
        }
        // Alt+Shift+PageUp/PageDown in ARRANGE (outside AUTO): sets the
        // selected audio clips' fade in to the playhead or fade out from it.
        if modifiers.alt
            && modifiers.shift
            && !modifiers.control
            && !modifiers.super_key
            && matches!(key, "Named(PageUp)" | "Named(PageDown)")
            && self.workspace_screen.get() == "ARRANGE"
            && !self.auto_mode.get()
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            let _ = self.set_selected_clip_fade_at_playhead_action(key == "Named(PageUp)");
            return true;
        }
        // Alt+Shift+[ / ] in ARRANGE (outside AUTO): trims the selected
        // audio clips' start or end edge to the playhead position.
        if modifiers.alt
            && modifiers.shift
            && !modifiers.control
            && !modifiers.super_key
            && matches!(
                key,
                "[" | "]" | "{" | "}" | "Named(BracketLeft)" | "Named(BracketRight)"
            )
            && self.workspace_screen.get() == "ARRANGE"
            && !self.auto_mode.get()
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            let trim_start = matches!(key, "[" | "{" | "Named(BracketLeft)");
            let _ = self.trim_selected_clips_at_playhead_keyboard(trim_start);
            return true;
        }
    include!("on_shortcut_alt_shift_slips.rs")
    }
}
