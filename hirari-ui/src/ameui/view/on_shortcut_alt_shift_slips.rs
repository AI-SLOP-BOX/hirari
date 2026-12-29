(|| {

        // Alt+Shift+Left/Right in ARRANGE (outside AUTO): slips the
        // selected audio clip source windows by one snap step.
        if modifiers.alt
            && modifiers.shift
            && !modifiers.control
            && !modifiers.super_key
            && matches!(key, "Named(Left)" | "Named(Right)")
            && self.workspace_screen.get() == "ARRANGE"
            && !self.auto_mode.get()
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            if self.recording_active.get() {
                return true;
            }
            let direction = if key == "Named(Right)" { 1.0 } else { -1.0 };
            let _ = self.slip_selected_clips_keyboard(direction);
            return true;
        }
        // Alt+Left/Right in the piano roll: shorten/lengthen the
        // selected notes by one snap step (the keyboard sibling of
        // the right-edge resize drag). Plain Left/Right keep moving
        // the playhead below, and Alt+arrows are otherwise unhandled
        // (the ctrl/alt guard right after this block refuses them),
        // so no existing binding is stolen; Shift+arrows were
        // rejected for this because plain Left/Right move the
        // playhead regardless of Shift. Like Up/Down transpose, a
        // recording transport swallows the arrows instead of editing.
        if modifiers.alt
            && !modifiers.control
            && !modifiers.super_key
            && matches!(key, "Named(Left)" | "Named(Right)")
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
            && (self.workspace_screen.get() == "MIDI"
                || self.workspace_screen.get() == "MIXER"
                || self.workspace_screen.get() == "ARRANGE")
        {
            if self.recording_active.get() {
                return true;
            }
            let delta = if key == "Named(Right)" { 1.0 } else { -1.0 };
            match self.workspace_screen.get().as_str() {
                "MIDI" => self.resize_selected_notes_keyboard(delta),
                "MIXER" => self.adjust_selected_mixer_track(0.05 * delta, 0.0),
                _ => {
                    if self.auto_mode.get()
                        && !effective_auto_points(self.auto_point.get(), &self.auto_points.get())
                            .is_empty()
                    {
                        let _ = self.nudge_selected_auto_beats_keyboard(delta);
                    } else if !self.auto_mode.get() {
                        self.nudge_selected_clip_keyboard(delta);
                    }
                }
            }
            return true;
        }
        // Alt+Shift+Up/Down in ARRANGE automation mode scales the
        // selected automation values by 1.10 or 0.90.
        if modifiers.alt
            && modifiers.shift
            && !modifiers.control
            && !modifiers.super_key
            && matches!(key, "Named(Up)" | "Named(Down)")
            && self.workspace_screen.get() == "ARRANGE"
            && self.auto_mode.get()
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            if self.recording_active.get() {
                return true;
            }
            let scale = if key == "Named(Up)" { 1.10 } else { 0.90 };
            let _ = self.scale_selected_auto_values_keyboard(scale);
            return true;
        }
        // Alt+Up/Down in ARRANGE nudges the selected clip gain.
        if modifiers.alt
            && !modifiers.control
            && !modifiers.super_key
            && matches!(key, "Named(Up)" | "Named(Down)")
            && self.workspace_screen.get() == "ARRANGE"
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            if self.recording_active.get() {
                return true;
            }
            let delta = if key == "Named(Up)" { 0.05 } else { -0.05 };
            if self.auto_mode.get()
                && !effective_auto_points(self.auto_point.get(), &self.auto_points.get()).is_empty()
            {
                let _ = self.adjust_selected_auto_values_keyboard(delta);
                return true;
            }
            let _ = self.adjust_selected_clip_gain_action(delta);
            return true;
        }
        // Alt+Up/Down on the Mixer page nudges the selected track volume.
        if modifiers.alt
            && !modifiers.control
            && !modifiers.super_key
            && matches!(key, "Named(Up)" | "Named(Down)")
            && self.workspace_screen.get() == "MIXER"
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            if self.recording_active.get() {
                return true;
            }
            let delta = if key == "Named(Up)" { 0.05 } else { -0.05 };
            self.adjust_selected_mixer_track(0.0, delta);
            return true;
        }
        if modifiers.control || modifiers.alt || modifiers.super_key {
            return false;
        }
        if self.piano_step_input_key(key, modifiers) {
            return true;
        }
        if matches!(key, "Named(Delete)" | "Named(Backspace)")
            && modifiers.shift
            && self.workspace_screen.get() == "ARRANGE"
            && !self.auto_mode.get()
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            let _ = self.ripple_delete_selected_clips_action();
            return true;
        }
        if matches!(key, "Named(Delete)" | "Named(Backspace)")
            && self.workspace_screen.get() == "ARRANGE"
            && self.selected_clip.get().is_some()
            && !self.auto_mode.get()
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            self.delete_arrange_clip();
            return true;
        }
        // Delete in automation mode removes the selected automation
        // point instead of a clip (the toolbar DEL PT path).
        if matches!(key, "Named(Delete)" | "Named(Backspace)")
            && self.workspace_screen.get() == "ARRANGE"
            && self.auto_mode.get()
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            self.delete_selected_auto_point_keyboard();
            return true;
        }
        // Delete in the piano roll removes the selected notes (the
        // DELETE button path). The framework only calls this with no
        // text editor focused, so Backspace still edits lyric text.
        if matches!(key, "Named(Delete)" | "Named(Backspace)")
            && self.workspace_screen.get() == "MIDI"
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            self.delete_selected_notes_keyboard();
            return true;
        }
        // T taps tempo from the keyboard (any workspace), sharing the
        // TAP TEMPO button's handler and status feedback.
        if matches!(key, "t" | "T") {
            if !self.show_spotlight.get() && !self.close_confirm.get() {
                crate::ameui::cards::tempo_card::apply_tap_tempo(
                    &self.tempo_taps,
                    &self.core,
                    &self.status,
                );
                return true;
            }
            return false;
        }
        // J extends the selected MIDI notes to the next same-pitch note
        // (the LEGATO tool's keyboard sibling).
        if matches!(key, "j" | "J") {
            if self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                self.legato_selected_notes_keyboard();
                return true;
            }
            return false;
        }
        // F toggles the piano-roll follow window in the MIDI editor.
        if matches!(key, "f" | "F") {
            if self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let follow = crate::ameui::shell::draw_piano::piano_view_toggle_follow();
                self.status.set(
                    if follow {
                        "PIANO FOLLOW ON"
                    } else {
                        "PIANO FOLLOW OFF"
                    }
                    .to_owned(),
                );
                return true;
            }
            if self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.toggle_arrange_auto_scroll_action();
                return true;
            }
            return false;
        }
        // Shift+C cycles the selected track color; plain C toggles Click.
        if matches!(key, "c" | "C") {
            if modifiers.shift
                && matches!(self.workspace_screen.get().as_str(), "ARRANGE" | "MIXER")
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.cycle_selected_track_color_action();
                return true;
            }
            if let Some(core) = &self.core {
                let click = !core.is_metronome_enabled();
                core.set_metronome_enabled(click);
                self.metronome_enabled.set(click);
            }
            return true;
        }
        // +/- zoom: in the MIDI editor they step the piano window span
        // (32/64/128 beats); elsewhere they zoom the arrange anchored
        // mid-viewport like the toolbar buttons.
        if matches!(key, "=" | "+" | "-") {
            if self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let span = crate::ameui::shell::draw_piano::piano_view_step_zoom(key != "-");
                self.status.set(format!("PIANO ZOOM {span:.0} BEATS"));
                self.dirty_piano.set((
                    self.piano_track.get(),
                    self.dirty_piano.get().1.wrapping_add(1),
                ));
                self.piano_scene_revision
                    .set(self.piano_scene_revision.get().wrapping_add(1));
                return true;
            }
            let width = self.arrange_canvas_width.get() as f32;
            if width > 0.0 {
                let center = self.arrange_geometry.header_width + width * 0.5;
                self.zoom_arrange_at(center, if key == "-" { 0.8 } else { 1.25 });
            }
            return true;
        }
        // [ / ] scroll the piano window by 16 beats (the header < > buttons).
        if matches!(
            key,
            "[" | "]" | "{" | "}" | "Named(BracketLeft)" | "Named(BracketRight)"
        ) {
            if self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let delta = if matches!(key, "[" | "{" | "Named(BracketLeft)") {
                    -16.0
                } else {
                    16.0
                };
                let start = crate::ameui::shell::draw_piano::piano_view_scroll_by(delta);
                self.status
                    .set(format!("PIANO WINDOW FROM {start:.0} BEATS"));
                self.dirty_piano.set((
                    self.piano_track.get(),
                    self.dirty_piano.get().1.wrapping_add(1),
                ));
                self.piano_scene_revision
                    .set(self.piano_scene_revision.get().wrapping_add(1));
                return true;
            }
            if self.workspace_screen.get() == "MIXER"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                self.on_mixer_header_action(if matches!(key, "[" | "{" | "Named(BracketLeft)") {
                    crate::ameui::shell::draw_mixer::MixerHeaderAction::StripWidthMinus
                } else {
                    crate::ameui::shell::draw_mixer::MixerHeaderAction::StripWidthPlus
                });
                return true;
            }
            if self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let increasing = matches!(key, "]" | "}" | "Named(BracketRight)");
                let delta = if increasing { 0.05 } else { -0.05 };
                let _ = self.adjust_selected_clip_fades_action(!modifiers.shift, delta);
                return true;
            }
            return false;
        }
        if self.recording_active.get()
            && matches!(
                key,
                "l" | "L"
                    | "Named(Left)"
                    | "Named(Right)"
                    | "Named(Return)"
                    | "Named(Home)"
                    | "Named(End)"
                    | "Named(Up)"
                    | "Named(Down)"
            )
        {
            return true;
        }
        // Arrange tools 1-9, in toolbar order (1=Select .. 9=Warp).
        // Like the letters below, this only fires when no text field
        // owns the keyboard, and the toolbar buttons themselves stay
        // enabled under the edit lock, so tool selection is not
        // lock-gated either; AUTO follows tool 6 (index 5), exactly
        // as the toolbar buttons set it.
        if matches!(key, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9") {
            let tool = match key {
                "1" => 0,
                "2" => 1,
                "3" => 2,
                "4" => 3,
                "5" => 4,
                "6" => 5,
                "7" => 6,
                "8" => 7,
                _ => 8,
            };
            self.arrange_tool.set(tool);
            self.auto_mode.set(tool == 5);
            self.dirty_layout
                .set(self.dirty_layout.get().wrapping_add(1));
            return true;
        }
        match key {
            "i" | "I" if modifiers.shift => {
                self.set_cycle_locator_keyboard(true);
                true
            }
            "o" | "O" if modifiers.shift => {
                self.set_cycle_locator_keyboard(false);
                true
            }
            "e" | "E" => {
                if self.workspace_screen.get() == "ARRANGE"
                    && self.auto_mode.get()
                    && !self.show_spotlight.get()
                    && !self.close_confirm.get()
                {
                    let _ = self.cycle_selected_auto_curve_action();
                    true
                } else {
                    false
                }
            }
            "i" | "I" => {
                self.set_punch_point_keyboard(true);
                true
            }
            "o" | "O" => {
                self.set_punch_point_keyboard(false);
                true
            }
            "p" | "P" => {
                self.toggle_punch_keyboard();
                true
            }
            "Named(Space)" => {
                self.transport_commands
                    .borrow_mut()
                    .push(TransportCommand::TogglePlay);
                true
            }
            "r" | "R" => {
                if self.show_spotlight.get() || self.close_confirm.get() {
                    return false;
                }
                self.transport_commands
                    .borrow_mut()
                    .push(TransportCommand::ToggleRecord);
                true
            }
            "l" | "L" => {
                if modifiers.shift
                    && matches!(self.workspace_screen.get().as_str(), "ARRANGE" | "MIDI")
                    && !self.show_spotlight.get()
                    && !self.close_confirm.get()
                {
                    let _ = self.set_cycle_from_selection_action();
                    return true;
                }
                if let Some(core) = &self.core {
                    let loop_on = !self.loop_enabled.get();
                    core.set_loop(loop_on);
                    self.loop_enabled.set(loop_on);
                }
                true
            }
            // Q quantizes the current MIDI track at the cycled strength.
            "q" | "Q" => {
                if self.workspace_screen.get() == "MIDI"
                    && !self.show_spotlight.get()
                    && !self.close_confirm.get()
                {
                    if modifiers.shift {
                        self.quantize_selected_note_keyboard();
                    } else {
                        self.quantize_piano_track_keyboard();
                    }
                    true
                } else {
                    false
                }
            }
            // Arrow nudge moves the playhead one grid step, as Cubase's
            // Left/Right; the grid step follows the ruler's beat step.
            "Named(Left)" | "Named(Right)" => {
                if let Some(core) = &self.core {
                    let step = f64::from(self.arrange_geometry.beat_step.max(0.05));
                    let current = f64::from(self.playhead_beats.get());
                    let next = if key == "Named(Left)" {
                        (current - step).max(0.0)
                    } else {
                        current + step
                    };
                    core.set_playhead(core.beats_to_samples(next));
                    self.playhead_beats.set(next);
                }
                true
            }
            // Return rewinds to the project start, as Cubase's Enter.
            "Named(Return)" => {
                if let Some(core) = &self.core {
                    core.set_playhead(0);
                    self.playhead_beats.set(0.0);
                }
                true
            }
            // Up/Down nudge the selected piano note by a semitone
            // (Shift: an octave), as the roll's TR-/TR+ buttons do.
            "Named(Up)" | "Named(Down)" => {
                if self.show_spotlight.get() || self.close_confirm.get() {
                    return false;
                }
                if self.workspace_screen.get() == "MIDI" {
                    let step = if modifiers.shift { 12 } else { 1 };
                    let delta = if key == "Named(Up)" { step } else { -step };
                    self.transpose_selected_note_keyboard(delta);
                    true
                } else if matches!(self.workspace_screen.get().as_str(), "ARRANGE" | "MIXER")
                    && !modifiers.shift
                {
                    self.select_adjacent_track_keyboard(if key == "Named(Up)" { -1 } else { 1 });
                    true
                } else {
                    false
                }
            }
            // Cubase-standard transport edits: Home rewinds to the project
            // start, End jumps to the timeline end.
            // Z zooms the arrangement to the selected clip (one clip
            // span with context); Shift+Z fits the whole arrangement.
            "z" | "Z" => {
                if self.workspace_screen.get() == "ARRANGE"
                    && !self.show_spotlight.get()
                    && !self.close_confirm.get()
                {
                    if modifiers.shift {
                        self.fit_arrange_zoom_action();
                    } else {
                        let _ = self.zoom_arrange_to_selection_action();
                    }
                    true
                } else {
                    false
                }
            }
            "Named(Home)" => {
                if modifiers.shift {
                    let start = f64::from(self.cycle_start_beats.get());
                    let end = f64::from(self.cycle_end_beats.get());
                    if start.is_finite() && end > start + 1.0e-4 {
                        if let Some(core) = &self.core {
                            core.set_playhead(core.beats_to_samples(start));
                        }
                        self.playhead_beats.set(start);
                        self.status.set(format!("CYCLE START {start:.2}"));
                    } else {
                        self.set_transport_feedback("No cycle range".to_owned());
                    }
                    return true;
                }
                if let Some(core) = &self.core {
                    core.set_playhead(0);
                    self.playhead_beats.set(0.0);
                }
                true
            }
            "Named(End)" => {
                if modifiers.shift {
                    let start = f64::from(self.cycle_start_beats.get());
                    let end = f64::from(self.cycle_end_beats.get());
                    if start.is_finite() && end > start + 1.0e-4 {
                        if let Some(core) = &self.core {
                            core.set_playhead(core.beats_to_samples(end));
                        }
                        self.playhead_beats.set(end);
                        self.status.set(format!("CYCLE END {end:.2}"));
                    } else {
                        self.set_transport_feedback("No cycle range".to_owned());
                    }
                    return true;
                }
                if let Some(core) = &self.core {
                    let end_beat = f64::from(self.timeline_end_beats.get().max(1.0));
                    core.set_playhead(core.beats_to_samples(end_beat));
                    self.playhead_beats.set(end_beat);
                }
                true
            }
            // The selected channel's mute/solo, as on a Cubase desk.
            "a" | "A" => {
                self.toggle_selected_track_arm();
                true
            }
            "m" | "M" => {
                if modifiers.shift
                    && self.workspace_screen.get() == "ARRANGE"
                    && !self.show_spotlight.get()
                    && !self.close_confirm.get()
                {
                    let _ = self.add_marker_at_playhead_action();
                } else {
                    self.toggle_selected_track_flag(false);
                }
                true
            }
            // H hides/shows the selected track; Shift+H unhides all.
            "h" | "H" => {
                let selected = self.piano_track.get();
                if modifiers.shift {
                    let _ = self.show_all_hidden_tracks_action();
                } else if selected != 0 {
                    self.toggle_ctx_track_hidden(selected);
                } else {
                    self.status.set("No track selected".to_owned());
                }
                true
            }
            "s" | "S" => {
                if modifiers.shift
                    && matches!(self.workspace_screen.get().as_str(), "ARRANGE" | "MIDI")
                    && !self.show_spotlight.get()
                    && !self.close_confirm.get()
                {
                    self.cycle_snap_division_action();
                } else {
                    self.toggle_selected_track_flag(true);
                }
                true
            }
            "g" | "G" => {
                if modifiers.shift
                    || self.workspace_screen.get() != "ARRANGE"
                    || self.show_spotlight.get()
                    || self.close_confirm.get()
                {
                    return false;
                }
                let _ = self.toggle_arrange_grid_action();
                true
            }
            _ => false,
        }
    
})()
