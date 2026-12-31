

impl HirariAmeApp {

    fn handle_action_invoked(
        &mut self,
        action_id: &str,
        value: &Option<ame_ui::event::ActionValue>,
    ) {

    if self.handle_detached_window_action(action_id) {
        return;
    }
    if matches!(action_id, "spotlight.query") {
                        if let Some(ame_ui::event::ActionValue::Text(query)) = value {
                            self.run_first_spotlight_match(query);
                        }
                
        return;
    }
    if matches!(action_id, "close.cancel") { self.confirm_close_cancel(); return; }
    if matches!(action_id, "close.save") { self.confirm_close_save(); return; }
    if matches!(action_id, "close.discard") { self.confirm_close_discard(); return; }
    if matches!(action_id, "about.dismiss") { self.about_open.set(false); return; }
    if matches!(action_id, "migration.dismiss") { self.migration_report.set(String::new()); return; }
    if matches!(action_id, "migration.open_arrange") {
                        self.workspace_screen.set("ARRANGE".to_owned());
                        self.migration_report.set(String::new());
                
        return;
    }
    if matches!(action_id, "spotlight.dismiss") {
                        self.show_spotlight.set(false);
                        self.spotlight_query.set(String::new());
                
        return;
    }
    if matches!(action_id, "library.scan") { self.open_library_scan_dialog(); return; }
    if matches!(action_id, "window.close") { self.request_close(); return; }
    if matches!(action_id, "notation.export_pdf_parts") {
        match self.export_score_pdf_parts() {
            Ok((exported, skipped)) => {
                let message = format!(
                    "SCORE PARTS EXPORTED: {exported} PDF{} (SKIPPED {skipped})",
                    if exported == 1 { "" } else { "S" }
                );
                self.status.set(message.clone());
                self.set_transport_feedback(message);
            }
            Err(error) => {
                self.status.set(format!("SCORE PARTS EXPORT FAILED: {error}"));
            }
        }
        return;
    }
    if matches!(action_id, "project.new" | "spotlight.new project") {
                        if self.show_spotlight.get() {
                            self.note_spotlight_special_recent(SpotlightCommand::New);
                        }
                        self.request_project_transition(ProjectTransition::New);
                
        return;
    }
    if matches!(action_id, "export.render" | "spotlight.render master") {
                        if self.show_spotlight.get() {
                            self.note_spotlight_special_recent(SpotlightCommand::RenderMaster);
                        }
                        self.choose_audio_export(AudioExportKind::Mix);
                
        return;
    }
    if matches!(action_id, "export.markers") { self.open_marker_export_dialog(); return; }
    if matches!(action_id, "export.bounce_selection") { self.choose_audio_export(AudioExportKind::Cycle); return; }
    if matches!(action_id, "export.stems") { self.choose_audio_export(AudioExportKind::Stems); return; }
    if matches!(action_id, "export.cancel") { self.cancel_audio_export(); return; }
    if matches!(action_id, "project.save" | "spotlight.save project") {
                        if self.show_spotlight.get() {
                            self.note_spotlight_special_recent(SpotlightCommand::Save);
                        }
                        self.request_project_save();
                
        return;
    }
    if matches!(action_id, "project.save_as") {
                        if !self.close_confirm.get() {
                            self.request_project_save_as();
                        }
                
        return;
    }
    if matches!(action_id, "project.save_as_template") {
                        if !self.close_confirm.get() {
                            self.open_save_template_dialog();
                        }
                
        return;
    }
    if matches!(action_id, "project.archive") { self.open_archive_project_dialog(); return; }
    if matches!(action_id, "project.open") { self.open_project_dialog(); return; }
    if matches!(action_id, "project.import_midi") { self.open_midi_import_dialog(); return; }
    if matches!(action_id, "project.import_musicxml") { self.open_musicxml_import_dialog(); return; }
    if matches!(action_id, "project.import_reaper") { self.open_reaper_import_dialog(); return; }
    if matches!(action_id, "project.import_als") { self.open_ableton_import_dialog(); return; }
    if matches!(action_id, "project.undo") {
                        if let Some(core) = &self.core {
                            let name = core.undo_top_name();
                            core.undo();
                            self.refresh_arrange_state(core);
                            let name = name.trim();
                            self.status.set(if name.is_empty() {
                                "UNDO".to_owned()
                            } else {
                                format!("UNDO {}", elide_browser_label(name, 48))
                            });
                        }
                
        return;
    }
    if matches!(action_id, "project.redo") {
                        if let Some(core) = &self.core {
                            let name = core.redo_top_name();
                            core.redo();
                            self.refresh_arrange_state(core);
                            let name = name.trim();
                            self.status.set(if name.is_empty() {
                                "REDO".to_owned()
                            } else {
                                format!("REDO {}", elide_browser_label(name, 48))
                            });
                        }
                
        return;
    }
    if matches!(action_id, "focus.toggle") { self.toggle_focus_mode_action(); return; }
    if matches!(action_id, "view.vertical_rail") {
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
                
        return;
    }
    if matches!(action_id, "view.goto_position") {
                        self.open_goto_position_dialog();
                
        return;
    }
    if matches!(action_id, "goto.apply" | "goto.submit") {
                        let _ = self.apply_goto_position();
                
        return;
    }
    if matches!(action_id, "goto.cancel") { self.goto_position_open.set(false); return; }
    if matches!(action_id, "view.toggle_grid") {
                        let _ = self.toggle_arrange_grid_action();
                
        return;
    }
    if matches!(action_id, "help.shortcuts") { self.show_shortcut_help.set(true); return; }
    if matches!(action_id, "shortcuts.dismiss") { self.show_shortcut_help.set(false); return; }
    if matches!(action_id, "edit.select_all") {
                        if !self.edit_select_all_action() {
                            self.status.set("SELECT ALL: NOTHING TO SELECT".to_owned());
                        }
                
        return;
    }
    if matches!(action_id, "edit.invert_selection") {
                        if !self.invert_selection_action() {
                            self.status
                                .set("INVERT SELECTION: NOTHING TO INVERT".to_owned());
                        }
                
        return;
    }
    if matches!(action_id, "edit.lock_toggle") {
                        let _ = self.toggle_arrange_lock_keyboard();
                
        return;
    }
    if matches!(action_id, "edit.duplicate") {
                        if !self.edit_duplicate_action() {
                            self.status.set("NOTHING TO DUPLICATE".to_owned());
                        }
                
        return;
    }
    if matches!(action_id, "edit.delete") {
                        if !self.edit_delete_action() {
                            self.status.set("NOTHING TO DELETE".to_owned());
                        }
                
        return;
    }
    if matches!(action_id, "edit.copy") {
                        if !self.edit_copy_action() {
                            self.status.set("NOTHING TO COPY".to_owned());
                        }
                
        return;
    }
    if matches!(action_id, "edit.cut") {
                        if !self.edit_cut_action() {
                            self.status.set("NOTHING TO CUT".to_owned());
                        }
                
        return;
    }
    if matches!(action_id, "edit.paste") {
                        if !self.edit_paste_action() {
                            self.status.set("NOTHING TO PASTE".to_owned());
                        }
                
        return;
    }
    if matches!(action_id, "edit.paste_original") {
                        if !self.paste_at_original_keyboard() {
                            self.status.set("NOTHING TO PASTE".to_owned());
                        }
                
        return;
    }
    if matches!(action_id, "edit.transpose_scale_down") {
                        let _ = self.transpose_selected_notes_in_scale_keyboard(-1);
                
        return;
    }
    if matches!(action_id, "edit.transpose_scale_up") {
                        let _ = self.transpose_selected_notes_in_scale_keyboard(1);
                
        return;
    }
    if matches!(action_id, "edit.velocity_expand") {
                        let _ = self.compress_expand_selected_note_velocities_keyboard(true);
                
        return;
    }
    if matches!(action_id, "edit.velocity_compress") {
                        let _ = self.compress_expand_selected_note_velocities_keyboard(false);
                
        return;
    }
    if matches!(action_id, "edit.velocity_reset") {
                        let _ = self.reset_selected_note_velocities_keyboard();
                
        return;
    }
    if matches!(action_id, "edit.quantize_selected_notes") {
                        self.quantize_selected_note_keyboard();
                
        return;
    }
    if matches!(action_id, "edit.quantize_selected_note_ends") {
                        self.quantize_selected_note_ends_keyboard();
                
        return;
    }
    if matches!(action_id, "edit.apply_chord_follow_selection") {
                        let _ = self.apply_chord_follow_to_selection_keyboard();
                
        return;
    }
    if matches!(action_id, "edit.select_notes_in_scale") {
                        let _ = self.select_notes_by_scale_keyboard(true);
                
        return;
    }
    if matches!(action_id, "edit.select_notes_out_of_scale") {
                        let _ = self.select_notes_by_scale_keyboard(false);
                
        return;
    }
    if matches!(action_id, "edit.chord_root_down") {
                        let _ = self.step_chord_root_keyboard(-1);
                
        return;
    }
    if matches!(action_id, "edit.chord_root_up") {
                        let _ = self.step_chord_root_keyboard(1);
                
        return;
    }
    if matches!(action_id, "edit.chord_quality_cycle") {
                        let _ = self.cycle_chord_quality_keyboard();
                
        return;
    }
    if matches!(action_id, "edit.chord_add_at_playhead") {
                        let _ = self.add_chord_at_playhead_keyboard();
                
        return;
    }
    if matches!(action_id, "edit.chord_delete_at_playhead") {
                        let _ = self.delete_chord_at_playhead_keyboard();
                
        return;
    }
    if matches!(action_id, "edit.chord_clear_track") {
                        let _ = self.clear_chord_track_keyboard();
                
        return;
    }
    if matches!(action_id, "edit.auto_crossfade_clips") {
                        let _ = self.auto_crossfade_selected_clips_keyboard();
                
        return;
    }
    if matches!(action_id, "edit.clip_warp_up") {
                        let _ = self.adjust_selected_clip_warp_keyboard(1.0);
                
        return;
    }
    if matches!(action_id, "edit.clip_warp_down") {
                        let _ = self.adjust_selected_clip_warp_keyboard(-1.0);
                
        return;
    }
    if matches!(action_id, "edit.reset_clip_warp") {
                        let _ = self.reset_selected_clip_warp_keyboard();
                
        return;
    }
    if matches!(action_id, "track.mute_selected") { self.toggle_selected_track_flag(false); return; }
    if matches!(action_id, "track.solo_selected") { self.toggle_selected_track_flag(true); return; }
    if matches!(action_id, "track.solo_exclusive_selected") {
                        let _ = self.toggle_solo_exclusive_keyboard();
                
        return;
    }
    if matches!(action_id, "track.chord_follow_toggle_selected") {
                        let _ = self.toggle_selected_track_chord_follow_keyboard();
                
        return;
    }
    if matches!(action_id, "track.chord_follow_apply_selected") {
                        let _ = self.apply_selected_track_chord_follow_keyboard();
                
        return;
    }
    if matches!(action_id, "track.rename_selected") {
                        let selected = self.piano_track.get();
                        if selected != 0 {
                            self.open_track_rename_dialog(selected);
                        } else {
                            self.status.set("No track selected".to_owned());
                        }
                
        return;
    }
    if matches!(action_id, "track.hide_selected") {
                        let selected = self.piano_track.get();
                        if selected != 0 {
                            self.toggle_ctx_track_hidden(selected);
                        }
                
        return;
    }
    if matches!(action_id, "track.rename.apply" | "track.rename.submit") { self.apply_track_rename(); return; }
    if matches!(action_id, "track.rename.cancel") { self.track_rename_target.set(0); return; }
    if matches!(action_id, "marker.rename.apply" | "marker.rename.submit") { self.apply_marker_rename(); return; }
    if matches!(action_id, "marker.rename.cancel") { self.marker_rename_target.set(0); return; }
    if matches!(action_id, "clip.rename.apply" | "clip.rename.submit") { self.apply_clip_rename(); return; }
    if matches!(action_id, "clip.rename.cancel") {
                        self.clip_rename_clip.set(0);
                        self.clip_rename_track.set(0);
                
        return;
    }
    if matches!(action_id, "track.strip_copy_selected") {
                        let selected = self.piano_track.get();
                        if selected != 0 {
                            self.copy_ctx_track_strip_settings(selected);
                        }
                
        return;
    }
    if matches!(action_id, "track.strip_paste_selected") {
                        let selected = self.piano_track.get();
                        if selected != 0 {
                            self.paste_ctx_track_strip_settings(&[selected]);
                        }
                
        return;
    }
    if matches!(action_id, "track.strip_paste_all_selected") {
                        self.paste_strip_settings_to_all_other_tracks();
                
        return;
    }
    if matches!(action_id, "edit.undo_history") { self.open_undo_history_action(); return; }
    if matches!(action_id, "track.duplicate_selected") {
                        let selected = self.piano_track.get();
                        if selected != 0 {
                            self.duplicate_track_by_id(selected);
                        } else {
                            self.status.set("No track selected".to_owned());
                        }
                
        return;
    }
    if matches!(action_id, "track.move_up") {
                        let _ = self.move_selected_track_action(-1);
                
        return;
    }
    if matches!(action_id, "track.move_down") {
                        let _ = self.move_selected_track_action(1);
                
        return;
    }
    if matches!(action_id, "mix.reset_volume_selected") { self.reset_selected_mixer_volume(); return; }
    if matches!(action_id, "mix.reset_pan_selected") { self.reset_selected_mixer_pan(); return; }
    if matches!(action_id, "track.input_monitor_cycle") {
                        let _ = self.cycle_selected_track_monitor_keyboard();
                
        return;
    }
    if matches!(action_id, "track.arm_selected") { self.toggle_selected_track_arm(); return; }
    if matches!(action_id, "track.phase_selected") { self.toggle_selected_track_phase(); return; }
    if matches!(action_id, "mix.center_selected") { self.on_mixer_header_action(
                        crate::ameui::shell::draw_mixer::MixerHeaderAction::CenterSelected,
                    ); return; }
    if matches!(action_id, "mix.show_hidden") { self.on_mixer_header_action(
                        crate::ameui::shell::draw_mixer::MixerHeaderAction::ToggleShowHidden,
                    ); return; }
    if matches!(action_id, "mix.strip_width_minus") { self.on_mixer_header_action(
                        crate::ameui::shell::draw_mixer::MixerHeaderAction::StripWidthMinus,
                    ); return; }
    if matches!(action_id, "mix.strip_width_plus") { self.on_mixer_header_action(
                        crate::ameui::shell::draw_mixer::MixerHeaderAction::StripWidthPlus,
                    ); return; }
    if matches!(action_id, "mix.snapshot_capture") {
                        let _ = self.capture_mix_snapshot_keyboard();
                
        return;
    }
    if matches!(action_id, "mix.snapshot_prev") {
                        let _ = self.recall_mix_snapshot_keyboard(-1);
                
        return;
    }
    if matches!(action_id, "mix.snapshot_next") {
                        let _ = self.recall_mix_snapshot_keyboard(1);
                
        return;
    }
    if matches!(action_id, "mix.snapshot_delete") {
                        let _ = self.delete_mix_snapshot_keyboard();
                
        return;
    }
    if matches!(action_id, "track.delete_selected") {
                        let selected = self.piano_track.get();
                        if selected != 0 {
                            self.delete_track_by_id(selected);
                        }
                
        return;
    }
    if matches!(action_id, "arrange.zoom_in") {
                        self.arrange_zoom
                            .set((self.arrange_zoom.get() * 1.25).min(ARRANGE_ZOOM_MAX));
                
        return;
    }
    if matches!(action_id, "arrange.zoom_out") {
                        self.arrange_zoom
                            .set((self.arrange_zoom.get() / 1.25).max(ARRANGE_ZOOM_MIN));
                
        return;
    }
    if matches!(action_id, "arrange.fit") { self.fit_arrange_zoom_action(); return; }
    if matches!(action_id, "arrange.zoom_selection") {
                        let _ = self.zoom_arrange_to_selection_action();
                
        return;
    }
    if matches!(action_id, "arrange.split_at_playhead") {
                        let _ = self.split_selected_clip_at_playhead_action();
                
        return;
    }
    if matches!(action_id, "arrange.split_crossfade") {
                        let _ = self.split_selected_clip_with_crossfade_action();
                
        return;
    }
    if matches!(action_id, "arrange.move_to_playhead") {
                        let _ = self.move_selected_clips_to_playhead_action();
                
        return;
    }
    if matches!(action_id, "arrange.quantize_clips") {
                        let _ = self.quantize_selected_clips_to_grid_action();
                
        return;
    }
    if matches!(action_id, "arrange.auto_quantize_points") {
                        let _ = self.quantize_selected_auto_points_to_grid_keyboard();
                
        return;
    }
    if matches!(action_id, "arrange.auto_reset_values") {
                        let _ = self.reset_selected_auto_values_keyboard();
                
        return;
    }
    if matches!(action_id, "arrange.duplicate_to_playhead") {
                        let _ = self.duplicate_selected_clips_to_playhead_action();
                
        return;
    }
    if matches!(action_id, "arrange.auto_scroll_toggle") {
                        let _ = self.toggle_arrange_auto_scroll_action();
                
        return;
    }
    if matches!(action_id, "arrange.mute_selected_clip") {
                        let _ = self.toggle_selected_clip_mute_action();
                
        return;
    }
    if matches!(action_id, "arrange.reverse_selected_clip") {
                        let _ = self.toggle_selected_clip_reverse_action();
                
        return;
    }
    if matches!(action_id, "arrange.lock_selected_clip") {
                        let _ = self.toggle_selected_clip_lock_action();
                
        return;
    }
    if matches!(action_id, "arrange.clip_gain_up") {
                        let _ = self.adjust_selected_clip_gain_action(0.05);
                
        return;
    }
    if matches!(action_id, "arrange.clip_gain_down") {
                        let _ = self.adjust_selected_clip_gain_action(-0.05);
                
        return;
    }
    if matches!(action_id, "arrange.reset_clip_gain") {
                        let _ = self.reset_selected_clip_gain_action();
                
        return;
    }
    if matches!(action_id, "arrange.reset_clip_fades") {
                        let _ = self.reset_selected_clip_fades_action();
                
        return;
    }
    if matches!(action_id, "arrange.clip_slip_left") {
                        let _ = self.slip_selected_clips_keyboard(-1.0);
                
        return;
    }
    if matches!(action_id, "arrange.clip_slip_right") {
                        let _ = self.slip_selected_clips_keyboard(1.0);
                
        return;
    }
    if matches!(action_id, "arrange.clip_fade_in_up") {
                        let _ = self.adjust_selected_clip_fades_action(true, 0.05);
                
        return;
    }
    if matches!(action_id, "arrange.clip_fade_in_down") {
                        let _ = self.adjust_selected_clip_fades_action(true, -0.05);
                
        return;
    }
    if matches!(action_id, "arrange.clip_fade_out_up") {
                        let _ = self.adjust_selected_clip_fades_action(false, 0.05);
                
        return;
    }
    if matches!(action_id, "arrange.clip_fade_out_down") {
                        let _ = self.adjust_selected_clip_fades_action(false, -0.05);
                
        return;
    }
    if matches!(action_id, "arrange.fade_in_to_playhead") {
                        let _ = self.set_selected_clip_fade_at_playhead_action(true);
                
        return;
    }
    if matches!(action_id, "arrange.fade_out_from_playhead") {
                        let _ = self.set_selected_clip_fade_at_playhead_action(false);
                
        return;
    }
    if matches!(action_id, "arrange.cycle_clip_loop") {
                        let _ = self.cycle_selected_clip_loop_action();
                
        return;
    }
    if matches!(action_id, "arrange.cycle_clip_fade_in_shape") {
                        let _ = self.cycle_selected_clip_fade_shape_action(true);
                
        return;
    }
    if matches!(action_id, "arrange.cycle_clip_fade_out_shape") {
                        let _ = self.cycle_selected_clip_fade_shape_action(false);
                
        return;
    }
    if matches!(action_id, "arrange.clip_pitch_up") {
                        let _ = self.adjust_selected_clip_pitch_action(Some(1.0));
                
        return;
    }
    if matches!(action_id, "arrange.clip_pitch_down") {
                        let _ = self.adjust_selected_clip_pitch_action(Some(-1.0));
                
        return;
    }
    if matches!(action_id, "arrange.reset_clip_pitch") {
                        let _ = self.adjust_selected_clip_pitch_action(None);
                
        return;
    }
    if matches!(action_id, "arrange.reset_clip_trim") {
                        let _ = self.reset_selected_clip_trim_action();
                
        return;
    }
    if matches!(action_id, "arrange.rename_clip") {
                        self.open_selected_clip_rename_dialog();
                
        return;
    }
    if matches!(action_id, "arrange.trim_to_cycle") {
                        let _ = self.trim_selected_clips_to_cycle_action();
                
        return;
    }
    if matches!(action_id, "arrange.trim_clip_start_at_playhead") {
                        let _ = self.trim_selected_clips_at_playhead_keyboard(true);
                
        return;
    }
    if matches!(action_id, "arrange.trim_clip_end_at_playhead") {
                        let _ = self.trim_selected_clips_at_playhead_keyboard(false);
                
        return;
    }
    if matches!(action_id, "arrange.fill_cycle") {
                        let _ = self.fill_cycle_with_selected_clip_action();
                
        return;
    }
    if matches!(action_id, "arrange.ripple_delete") {
                        let _ = self.ripple_delete_selected_clips_action();
                
        return;
    }
    if matches!(action_id, "arrange.cycle_auto_curve") {
                        let _ = self.cycle_selected_auto_curve_action();
                
        return;
    }
    if matches!(action_id, "arrange.auto_add_point") {
                        let _ = self.add_automation_point_at_playhead_action();
                
        return;
    }
    if matches!(action_id, "arrange.auto_delete_at_playhead") {
                        let _ = self.delete_automation_point_at_playhead_action();
                
        return;
    }
    if matches!(action_id, "arrange.auto_lane_clear") {
                        let _ = self.clear_auto_lane_keyboard();
                
        return;
    }
    if matches!(action_id, "arrange.auto_mode_cycle") {
                        let _ = self.cycle_auto_record_mode_keyboard();
                
        return;
    }
    if matches!(action_id, "arrange.audio_normalize") {
                        let _ = self.selected_audio_clip_process_action("normalize");
                
        return;
    }
    if matches!(action_id, "arrange.audio_normalize_minus1db") {
                        let _ = self.selected_audio_clip_process_action("normalize_minus1");
                
        return;
    }
    if matches!(action_id, "arrange.audio_remove_dc") {
                        let _ = self.selected_audio_clip_process_action("remove_dc");
                
        return;
    }
    if matches!(action_id, "arrange.audio_gain_plus_3db") {
                        let _ = self.selected_audio_clip_process_action("gain_up");
                
        return;
    }
    if matches!(action_id, "arrange.audio_gain_minus_3db") {
                        let _ = self.selected_audio_clip_process_action("gain_down");
                
        return;
    }
    if matches!(action_id, "arrange.audio_silence") {
                        let _ = self.selected_audio_clip_process_action("silence");
                
        return;
    }
    if matches!(action_id, "arrange.audio_split_silence") {
                        let _ = self.selected_audio_clip_process_action("split_silence");
                
        return;
    }
    if matches!(action_id, "arrange.section_move") {
                        let _ = self.arranger_section_action("move");
                
        return;
    }
    if matches!(action_id, "arrange.section_repeat") {
                        let _ = self.arranger_section_action("repeat");
                
        return;
    }
    if matches!(action_id, "arrange.section_copy") {
                        let _ = self.arranger_section_action("copy");
                
        return;
    }
    if matches!(action_id, "arrange.section_move_left") {
                        let _ = self.arranger_section_action("move_left");
                
        return;
    }
    if matches!(action_id, "arrange.section_copy_to_playhead") {
                        let _ = self.arranger_section_action("copy_to_playhead");
                
        return;
    }
    if matches!(action_id, "arrange.section_delete") {
                        let _ = self.arranger_section_action("delete");
                
        return;
    }
    if matches!(action_id, "arrange.section_bake") {
                        let _ = self.arranger_section_action("bake");
                
        return;
    }
    if matches!(action_id, "arrange.section_replace") {
                        let _ = self.arranger_section_action("replace");
                
        return;
    }
    if matches!(action_id, "track.show_all_hidden") {
                        let _ = self.show_all_hidden_tracks_action();
                
        return;
    }
    if matches!(action_id, "history.overlay.dismiss") { self.show_undo_history_overlay.set(false); return; }
    if action_id.starts_with("edit.midi_transform.") {
        self.midi_selection_transform_menu_action(action_id);
        return;
    }
    include!("handle_action_invoked_actions.rs")
    }

}
