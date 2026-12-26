(|| {

            if modifiers.shift
                && matches!(key, "Named(Delete)" | "Named(Backspace)")
                && self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.delete_marker_at_playhead_action();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "r" | "R")
                && self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.add_marker_range_from_cycle_action();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "g" | "G")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.apply_groove_piano_track_keyboard();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "t" | "T")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.extract_groove_piano_track_keyboard();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "t" | "T")
                && matches!(self.workspace_screen.get().as_str(), "ARRANGE" | "MIXER")
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.toggle_selected_track_freeze_keyboard();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "o" | "O")
                && self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.cycle_auto_record_mode_keyboard();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "Named(Up)" | "Named(Down)")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let factor = if key == "Named(Up)" { 1.10 } else { 0.90 };
                let _ = self.scale_selected_note_velocity_keyboard(factor);
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "Named(Up)" | "Named(Down)")
                && matches!(self.workspace_screen.get().as_str(), "ARRANGE" | "MIXER")
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.move_selected_track_action(if key == "Named(Up)" { -1 } else { 1 });
                return Some(true);
            }
            if !modifiers.shift && matches!(key, "b" | "B") {
                let next = !self.vertical_rail.get();
                self.vertical_rail.set(next);
                self.status.set(
                    if next {
                        "VERTICAL WORKSPACES ON"
                    } else {
                        "VERTICAL WORKSPACES OFF"
                    }
                    .to_owned(),
                );
                return Some(true);
            }
            if !modifiers.shift && matches!(key, "f" | "F") {
                self.toggle_focus_mode_action();
                self.status.set(
                    if self.focus_mode.get() {
                        "FOCUS MODE ON"
                    } else {
                        "FOCUS MODE OFF"
                    }
                    .to_owned(),
                );
                return Some(true);
            }
            if !modifiers.shift && matches!(key, "r" | "R") {
                let selected = self.piano_track.get();
                if selected != 0 {
                    self.open_track_rename_dialog(selected);
                } else {
                    self.status.set("No track selected".to_owned());
                }
                return Some(true);
            }
            if !modifiers.shift && matches!(key, "d" | "D") {
                let selected = self.piano_track.get();
                if selected != 0 {
                    self.duplicate_track_by_id(selected);
                } else {
                    self.status.set("No track selected".to_owned());
                }
                return Some(true);
            }
            if !modifiers.shift && matches!(key, "h" | "H") {
                self.open_undo_history_action();
                return Some(true);
            }
            if !modifiers.shift && matches!(key, "z" | "Z") {
                let _ = self.zoom_arrange_to_cycle_action();
                return Some(true);
            }
            // 940: Ctrl/Cmd+Alt+Shift+Q cycles the MIDI quantize strength.
            if matches!(key, "q" | "Q")
                && modifiers.shift
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                const STRENGTHS: [u32; 4] = [100, 75, 50, 25];
                let next = (self.quantize_strength.get() + 1) % 4;
                self.quantize_strength.set(next);
                self.status
                    .set(format!("QUANTIZE STRENGTH {}%", STRENGTHS[next as usize]));
                return Some(true);
            }
            if matches!(key, "n" | "N")
                && !modifiers.shift
                && self.workspace_screen.get() == "ARRANGE"
                && self.auto_mode.get()
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.add_automation_point_at_playhead_action();
                return Some(true);
            }
            if matches!(key, "e" | "E")
                && !modifiers.shift
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                use crate::ameui::shell::draw_piano::{
                    cycle_piano_note_expression_parameter, piano_note_expression_parameter_label,
                };
                let parameter = cycle_piano_note_expression_parameter();
                self.status.set(format!(
                    "NOTE EXPRESSION {}",
                    piano_note_expression_parameter_label(parameter)
                ));
                self.dirty_piano.set((
                    self.piano_track.get(),
                    self.dirty_piano.get().1.wrapping_add(1),
                ));
                self.piano_scene_revision
                    .set(self.piano_scene_revision.get().wrapping_add(1));
                return Some(true);
            }
            if matches!(key, "l" | "L")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                if modifiers.shift {
                    self.clear_controller_lane_keyboard();
                } else {
                    self.cycle_controller_lane_keyboard();
                }
                return Some(true);
            }
            // 935: Ctrl/Cmd+Alt+Shift+P selects every note of the
            // primary note's pitch on the current track.
            if matches!(key, "p" | "P")
                && modifiers.shift
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                self.select_same_pitch_keyboard();
                return Some(true);
            }
            // 939: Ctrl/Cmd+Alt+Shift+C selects clips/notes inside the
            // current cycle range.
            if matches!(key, "c" | "C")
                && modifiers.shift
                && matches!(self.workspace_screen.get().as_str(), "ARRANGE" | "MIDI")
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                self.select_in_cycle_keyboard();
                return Some(true);
            }
            if matches!(key, "p" | "P")
                && !modifiers.shift
                && self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                self.select_clip_at_playhead_keyboard();
                return Some(true);
            }
        
        None
    
})()
