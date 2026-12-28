

impl HirariAmeApp {

    fn on_shortcut_ctrl_alt(
        &mut self,
        key: &str,
        modifiers: KeyModifiers,
    ) -> Option<bool> {


            if !modifiers.shift {
                if let Some(screen) = workspace_shortcut_target(key) {
                    self.workspace_screen.set(screen.to_owned());
                    self.select_midi_track_for_midi_workspace();
                    self.show_spotlight.set(false);
                    self.status.set(format!("WORKSPACE {screen}"));
                    return Some(true);
                }
                // Ctrl/Cmd+Alt+M in ARRANGE: rename the marker sitting at
                // the playhead through the marker rename modal.
                if matches!(key, "m" | "M")
                    && self.workspace_screen.get() == "ARRANGE"
                    && !self.show_spotlight.get()
                    && !self.close_confirm.get()
                {
                    self.open_marker_rename_dialog();
                    return Some(true);
                }
            }
            // MIXER snapshot shortcuts: Ctrl+Alt+Shift+S captures,
            // Ctrl+Alt+Shift+,/. recalls the previous/next snapshot and
            // Ctrl+Alt+Shift+Backspace/Delete removes the recalled one.
            if modifiers.shift
                && matches!(key, "s" | "S")
                && self.workspace_screen.get() == "MIXER"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.capture_mix_snapshot_keyboard();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "," | "." | "Named(Comma)" | "Named(Period)")
                && self.workspace_screen.get() == "MIXER"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let direction = if matches!(key, "." | "Named(Period)") {
                    1
                } else {
                    -1
                };
                let _ = self.recall_mix_snapshot_keyboard(direction);
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "Named(Backspace)" | "Named(Delete)")
                && self.workspace_screen.get() == "MIXER"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.delete_mix_snapshot_keyboard();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "Named(Backspace)")
                && self.workspace_screen.get() == "ARRANGE"
                && self.auto_mode.get()
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.delete_automation_point_at_playhead_action();
                return Some(true);
            }
            // MIDI editor: Ctrl+Alt+Shift+,/. transposes selected notes
            // diatonically inside the project scale; PageUp/PageDown
            // expands/compresses their velocities around 100.
            if modifiers.shift
                && matches!(key, "," | "." | "Named(Comma)" | "Named(Period)")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let direction = if matches!(key, "." | "Named(Period)") {
                    1
                } else {
                    -1
                };
                let _ = self.transpose_selected_notes_in_scale_keyboard(direction);
                return Some(true);
            }
            // ARRANGE: Ctrl+Alt+Shift+[ / ] nudges the marker at the
            // playhead by one snap step, moving the playhead with it.
            if modifiers.shift
                && matches!(
                    key,
                    "[" | "]" | "{" | "}" | "Named(BracketLeft)" | "Named(BracketRight)"
                )
                && self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let direction = if matches!(key, "]" | "}" | "Named(BracketRight)") {
                    1.0
                } else {
                    -1.0
                };
                let _ = self.nudge_marker_at_playhead_keyboard(direction);
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "Named(PageUp)" | "Named(PageDown)")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let expand = key == "Named(PageUp)";
                let _ = self.compress_expand_selected_note_velocities_keyboard(expand);
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "Named(Home)" | "Named(End)")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.select_notes_by_scale_keyboard(key == "Named(Home)");
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "Named(PageUp)" | "Named(PageDown)" | "Named(Home)")
                && self.workspace_screen.get() == "ARRANGE"
                && !self.auto_mode.get()
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                if key == "Named(Home)" {
                    let _ = self.reset_selected_clip_warp_keyboard();
                } else {
                    let direction = if key == "Named(PageUp)" { 1.0 } else { -1.0 };
                    let _ = self.adjust_selected_clip_warp_keyboard(direction);
                }
                return Some(true);
            }
            // PROJECT time signature navigation: PageUp/PageDown seeks
            // to the previous/next time signature event.
            if modifiers.shift
                && matches!(key, "Named(PageUp)" | "Named(PageDown)")
                && self.workspace_screen.get() == "PROJECT"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let direction = if key == "Named(PageDown)" { 1 } else { -1 };
                let _ = self.navigate_time_signature_event_keyboard(direction);
                return Some(true);
            }
            // PROJECT time signature: [ / ] numerator step, / denominator
            // cycle and X delete at the playhead bar.
            if modifiers.shift
                && matches!(
                    key,
                    "[" | "]" | "{" | "}" | "Named(BracketLeft)" | "Named(BracketRight)"
                )
                && self.workspace_screen.get() == "PROJECT"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let down = matches!(key, "[" | "{" | "Named(BracketLeft)");
                let _ = self.nudge_time_signature_keyboard(if down { -1 } else { 1 });
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "/" | "?")
                && self.workspace_screen.get() == "PROJECT"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.cycle_time_signature_denominator_keyboard();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "x" | "X")
                && self.workspace_screen.get() == "PROJECT"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.delete_time_signature_keyboard();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "a" | "A")
                && self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                self.cycle_auto_lane_keyboard();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "h" | "H")
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                if self.workspace_screen.get() == "MIDI" {
                    self.humanize_piano_track_keyboard();
                    return Some(true);
                }
                if self.workspace_screen.get() == "MIXER" {
                    self.on_mixer_header_action(
                        crate::ameui::shell::draw_mixer::MixerHeaderAction::ToggleShowHidden,
                    );
                    return Some(true);
                }
                if self.workspace_screen.get() == "ARRANGE" {
                    let _ = self.move_selected_clips_to_playhead_action();
                    return Some(true);
                }
            }
            if modifiers.shift
                && matches!(key, "w" | "W")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                self.swing_piano_track_keyboard();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "x" | "X")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                self.clear_selected_note_expression_keyboard();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "r" | "R")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                self.render_note_expression_to_lanes_keyboard();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "l" | "L")
                && self.workspace_screen.get() == "ARRANGE"
                && self.auto_mode.get()
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.clear_auto_lane_keyboard();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "m" | "M")
                && self.workspace_screen.get() == "ARRANGE"
                && self.auto_mode.get()
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.move_selected_auto_points_to_playhead_keyboard();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "n" | "N")
                && self.workspace_screen.get() == "ARRANGE"
                && self.auto_mode.get()
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.duplicate_selected_auto_points_to_playhead_keyboard();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "m" | "M")
                && self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.set_cycle_from_marker_at_playhead_action();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "c" | "C")
                && self.workspace_screen.get() == "MIXER"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                self.on_mixer_header_action(
                    crate::ameui::shell::draw_mixer::MixerHeaderAction::CenterSelected,
                );
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "e" | "E")
                && self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.split_selected_clip_with_crossfade_action();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "e" | "E")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                use crate::ameui::shell::draw_piano::{
                    cycle_piano_note_expression_parameter, piano_note_expression_parameter_label,
                };
                let mut parameter = cycle_piano_note_expression_parameter();
                parameter = cycle_piano_note_expression_parameter();
                parameter = cycle_piano_note_expression_parameter();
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
            if modifiers.shift
                && matches!(key, "k" | "K")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.convert_controllers_to_note_expression_keyboard();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "j" | "J")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.humanize_selected_notes_keyboard();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "y" | "Y")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.copy_note_expression_to_selected_keyboard();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "o" | "O")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.delete_selected_note_overlaps_keyboard();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "v" | "V")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.ramp_selected_note_velocity_keyboard();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "v" | "V")
                && self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.duplicate_selected_clips_to_playhead_action();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "f" | "F")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.set_selected_note_fixed_length_keyboard();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "p" | "P")
                && matches!(self.workspace_screen.get().as_str(), "ARRANGE" | "MIXER")
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                self.toggle_selected_track_phase();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "n" | "N")
                && self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.selected_audio_clip_process_action("normalize");
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "s" | "S")
                && self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.selected_audio_clip_process_action("split_silence");
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "d" | "D")
                && self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.arranger_section_action("copy");
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "s" | "S")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.snap_selected_notes_to_scale_keyboard();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "b" | "B")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                self.toggle_ghost_notes_keyboard();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "d" | "D")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                self.toggle_drum_mode_keyboard();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "i" | "I")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                self.toggle_input_quantize_midi_keyboard();
                return Some(true);
            }
            if modifiers.shift
                && matches!(
                    key,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "0"
                )
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let digit = match key {
                    "1" => 1,
                    "2" => 2,
                    "3" => 3,
                    "4" => 4,
                    "5" => 5,
                    "6" => 6,
                    "7" => 7,
                    "8" => 8,
                    "9" => 9,
                    _ => 10,
                };
                if self.toggle_workspace_panel_keyboard(digit) {
                    return Some(true);
                }
            }
            if modifiers.shift
                && matches!(key, "u" | "U")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.cycle_groove_template_keyboard();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "u" | "U")
                && self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.cycle_selected_clip_loop_action();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "m" | "M")
                && self.workspace_screen.get() == "MIXER"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.cycle_selected_track_monitor_keyboard();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "b" | "B")
                && self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.selected_audio_clip_process_action("remove_dc");
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "z" | "Z")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.reset_selected_note_velocities_keyboard();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "0")
                && self.workspace_screen.get() == "ARRANGE"
                && self.auto_mode.get()
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.reset_selected_auto_values_keyboard();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "0")
                && self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.selected_audio_clip_process_action("normalize_minus1");
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "x" | "X")
                && self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.selected_audio_clip_process_action("silence");
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "Named(Left)" | "Named(Right)")
                && self.workspace_screen.get() == "PROJECT"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let direction = if key == "Named(Right)" { 1 } else { -1 };
                let _ = self.navigate_tempo_event_keyboard(direction);
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "e" | "E")
                && self.workspace_screen.get() == "PROJECT"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.add_tempo_event_at_playhead_keyboard();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "Named(Backspace)" | "Named(Delete)")
                && self.workspace_screen.get() == "PROJECT"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.delete_selected_tempo_event_keyboard();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "q" | "Q")
                && self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                if self.auto_mode.get() {
                    let _ = self.quantize_selected_auto_points_to_grid_keyboard();
                } else {
                    let _ = self.quantize_selected_clips_to_grid_action();
                }
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "," | "." | "Named(Comma)" | "Named(Period)")
                && self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let delta = if matches!(key, "." | "Named(Period)") {
                    1.0
                } else {
                    -1.0
                };
                let _ = self.adjust_selected_clip_pitch_action(Some(delta));
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "=" | "+")
                && self.workspace_screen.get() == "PROJECT"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.nudge_tempo_keyboard(1.0);
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "-" | "_")
                && self.workspace_screen.get() == "PROJECT"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.nudge_tempo_keyboard(-1.0);
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "k" | "K")
                && self.workspace_screen.get() == "PROJECT"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.cycle_tonal_key_keyboard(false);
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "l" | "L")
                && self.workspace_screen.get() == "PROJECT"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.cycle_tonal_key_keyboard(true);
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "r" | "R")
                && self.workspace_screen.get() == "PROJECT"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.toggle_selected_tempo_event_ramp_keyboard();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "Named(Backspace)" | "Named(Delete)")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.delete_selected_groove_keyboard();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "f" | "F")
                && self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.cycle_selected_clip_fade_shape_action(true);
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "g" | "G")
                && self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.cycle_selected_clip_fade_shape_action(false);
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "=" | "+")
                && self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.selected_audio_clip_process_action("gain_up");
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "-" | "_")
                && self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.selected_audio_clip_process_action("gain_down");
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "m" | "M")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.move_selected_notes_to_playhead_keyboard();
                return Some(true);
            }
            if modifiers.shift
                && matches!(key, "n" | "N")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.duplicate_selected_notes_to_playhead_keyboard();
                return Some(true);
            }
            if !modifiers.shift
                && matches!(key, "l" | "L")
                && matches!(self.workspace_screen.get().as_str(), "ARRANGE" | "MIXER")
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.toggle_arrange_lock_keyboard();
                return Some(true);
            }
            if modifiers.shift
                && matches!(
                    key,
                    "[" | "]" | "{" | "}" | "Named(BracketLeft)" | "Named(BracketRight)"
                )
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let factor = if matches!(key, "]" | "}" | "Named(BracketRight)") {
                    2.0
                } else {
                    0.5
                };
                let _ = self.scale_selected_note_lengths_keyboard(factor);
                return Some(true);
            }
    include!("on_shortcut_ctrl_alt_shift_keys.rs")
    }

}
