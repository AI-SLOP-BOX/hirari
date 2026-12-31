(|| {

    if matches!(action_id, "arrange.zoom_cycle") {
                        let _ = self.zoom_arrange_to_cycle_action();
                
        return;
    }
    if matches!(action_id, "arrange.add_marker") {
                        let _ = self.add_marker_at_playhead_action();
                
        return;
    }
    if matches!(action_id, "arrange.add_marker_range") {
                        let _ = self.add_marker_range_from_cycle_action();
                
        return;
    }
    if matches!(action_id, "arrange.add_marker_range_selection") {
                        let _ = self.add_marker_range_from_selection_action();
                
        return;
    }
    if matches!(action_id, "arrange.cycle_from_marker") {
                        let _ = self.set_cycle_from_marker_at_playhead_action();
                
        return;
    }
    if matches!(action_id, "arrange.rename_marker") {
                        self.open_marker_rename_dialog();
                
        return;
    }
    if matches!(action_id, "arrange.marker_nudge_left") {
                        let _ = self.nudge_marker_at_playhead_keyboard(-1.0);
                
        return;
    }
    if matches!(action_id, "arrange.marker_nudge_right") {
                        let _ = self.nudge_marker_at_playhead_keyboard(1.0);
                
        return;
    }
    if matches!(action_id, "arrange.set_marker_range_start") {
                        let _ = self.set_marker_range_start_at_playhead_action();
                
        return;
    }
    if matches!(action_id, "arrange.set_marker_range_end") {
                        let _ = self.set_marker_range_end_at_playhead_action();
                
        return;
    }
    if matches!(action_id, "arrange.clear_marker_range") {
                        let _ = self.clear_marker_range_at_playhead_action();
                
        return;
    }
    if matches!(action_id, "arrange.cycle_marker_color") {
                        let _ = self.cycle_marker_color_at_playhead_keyboard();
                
        return;
    }
    if matches!(action_id, "arrange.delete_marker") {
                        let _ = self.delete_marker_at_playhead_action();
                
        return;
    }
    if matches!(action_id, "arrange.split_marker_range") {
                        let _ = self.split_marker_range_at_playhead_action();
                
        return;
    }
    if matches!(action_id, "arrange.clear_markers") {
                        let _ = self.clear_all_markers_keyboard();
                
        return;
    }
    if matches!(action_id, "arrange.prev_marker") {
                        let _ = self.jump_to_adjacent_marker_action(-1);
                
        return;
    }
    if matches!(action_id, "arrange.next_marker") {
                        let _ = self.jump_to_adjacent_marker_action(1);
                
        return;
    }
    if matches!(action_id, "arrange.cycle_from_selection") {
                        let _ = self.set_cycle_from_selection_action();
                
        return;
    }
    if matches!(action_id, "arrange.cycle_from_punch") {
                        let _ = self.set_cycle_from_punch_action();
                
        return;
    }
    if matches!(action_id, "arrange.punch_from_cycle") {
                        let _ = self.set_punch_from_cycle_action();
                
        return;
    }
    if matches!(action_id, "arrange.punch_from_selection") {
                        let _ = self.set_punch_from_selection_action();
                
        return;
    }
    if matches!(action_id, "browser.search.clear" | "library.clear") {
                        self.library_query.set(String::new());
                        self.status.set("LIBRARY SEARCH CLEARED".to_owned());
                
        return;
    }
    if matches!(action_id, "transport.loop_toggle") {
                        if let Some(core) = &self.core {
                            let target = !self.loop_enabled.get();
                            core.set_loop(target);
                            if core.is_loop_enabled() == target {
                                self.loop_enabled.set(target);
                            } else {
                                self.set_transport_feedback("Could not toggle loop".to_owned());
                            }
                        }
                
        return;
    }
    if matches!(action_id, "transport.midi_panic") {
        let ok = self.core.as_ref().is_some_and(|core| core.midi_panic());
        self.set_transport_feedback(if ok {
            "MIDI PANIC · ALL NOTES OFF".to_owned()
        } else {
            "MIDI PANIC FAILED".to_owned()
        });
        return;
    }
    if matches!(action_id, "help.about") { self.about_open.set(true); return; }
    if matches!(action_id, "track.freeze_all") { self.freeze_all_tracks(); return; }
    if matches!(action_id, "arrange.delete_clip") { self.delete_arrange_clip(); return; }
    if matches!(action_id, "project.recover") {
                        if let Some(path) = self.recovery_notice.clone() {
                            self.request_project_transition(ProjectTransition::Recover(path));
                        }
                
        return;
    }
    let action = action_id;
    {
                        if let Some(term) = action.strip_prefix("browser.query.") {
                            // Browser category/device rows carry this id
                            // plus an `on_press` setting the same query, so
                            // press closure and action event are idempotent
                            // (a set, not a toggle), like the workspace tabs.
                            self.library_query.set(term.to_owned());
                        } else if let Some(template) = action.strip_prefix("genesis.template.") {
                            self.request_project_transition(ProjectTransition::Template(
                                template.to_owned(),
                            ));
                        } else if let Some(track) = action.strip_prefix("inspector.render.") {
                            if let Ok(track) = track.parse() {
                                self.start_render_in_place(track);
                            }
                        } else if let Some(track) = action.strip_prefix("inspector.freeze.") {
                            if let Ok(track) = track.parse() {
                                self.toggle_track_freeze(track);
                            }
                        } else if let Some(generation) = action.strip_prefix("project.restore_backup.")
                        {
                            if let Ok(generation) = generation.parse() {
                                self.start_backup_restore(generation);
                            }
                        } else if let Some(screen) = action.strip_prefix("workspace.") {
                            // The workspace tabs carry these ids plus an
                            // `on_press` that sets the same screen, so the
                            // menu path and the tab path are idempotent
                            // against each other (a set, not a toggle).
                            let screen = match screen {
                                "arrange" => "ARRANGE",
                                "mixer" => "MIXER",
                                "midi" => "MIDI",
                                "audio" => "AUDIO",
                                "plugins" => "PLUGINS",
                                "master" => "MASTER",
                                "project" => "PROJECT",
                                _ => "",
                            };
                            if !screen.is_empty() {
                                self.workspace_screen.set(screen.to_owned());
                                self.select_midi_track_for_midi_workspace();
                            }
                        } else if let Some(kind) = action.strip_prefix("track.add.") {
                            let kind = match kind {
                                "audio" => Some(0),
                                "midi" => Some(1),
                                "instrument" => Some(2),
                                "vocal" => Some(3),
                                "bus" => Some(4),
                                "aux" => Some(5),
                                "video" => Some(6),
                                _ => None,
                            };
                            if let Some(kind) = kind {
                                self.add_track_of_kind(kind);
                            }
                        } else if let Some(ctx) = parse_ctx_menu_action(action) {
                            match ctx {
                                CtxMenuAction::ClipSplit {
                                    track_id,
                                    clip_id,
                                    beat_milli,
                                } => {
                                    if self.arrange_locked.get() {
                                        self.set_transport_feedback("Arrange is locked".to_owned());
                                    } else if clip_id > 0 {
                                        if let Some(core) = &self.core {
                                            let beat = (beat_milli.max(0) as f64) / 1000.0;
                                            if core.split_region(track_id, clip_id as u32, beat) {
                                                self.selected_clip.set(Some((track_id, clip_id)));
                                                self.status
                                                    .set(format!("CLIP SPLIT AT {beat:.2} BEATS"));
                                                self.refresh_arrange_state(core);
                                            } else {
                                                self.status.set("CLIP SPLIT REJECTED".to_owned());
                                            }
                                        }
                                    }
                                }
                                CtxMenuAction::ClipDelete { track_id, clip_id } => {
                                    // Aim the existing selection-based delete
                                    // at exactly the right-clicked clip, then
                                    // run it (it re-checks lock/workspace).
                                    let onsets = self.tracks.with(|tracks| {
                                        tracks.iter().find(|track| track.id == track_id).and_then(
                                            |track| {
                                                track
                                                    .clips
                                                    .iter()
                                                    .find(|clip| clip.id == clip_id)
                                                    .and_then(|clip| clip.midi_onsets)
                                            },
                                        )
                                    });
                                    self.selected_clips.set(Vec::new());
                                    self.selected_clip.set(Some((track_id, clip_id)));
                                    self.selected_midi_onsets.set(onsets);
                                    self.piano_track.set(track_id);
                                    self.delete_arrange_clip();
                                }
                                CtxMenuAction::ClipCopy { track_id, clip_id } => {
                                    let onsets = self.tracks.with(|tracks| {
                                        tracks.iter().find(|track| track.id == track_id).and_then(
                                            |track| {
                                                track
                                                    .clips
                                                    .iter()
                                                    .find(|clip| clip.id == clip_id)
                                                    .and_then(|clip| clip.midi_onsets)
                                            },
                                        )
                                    });
                                    self.selected_clips.set(Vec::new());
                                    self.selected_clip.set(Some((track_id, clip_id)));
                                    self.selected_midi_onsets.set(onsets);
                                    self.piano_track.set(track_id);
                                    self.copy_selected_clip_keyboard();
                                }
                                CtxMenuAction::ClipMute { track_id, clip_id } => {
                                    self.toggle_ctx_clip_mute(track_id, clip_id);
                                }
                                CtxMenuAction::ClipReverse { track_id, clip_id } => {
                                    self.toggle_ctx_clip_reverse(track_id, clip_id);
                                }
                                CtxMenuAction::ClipLock { track_id, clip_id } => {
                                    self.toggle_ctx_clip_lock(track_id, clip_id);
                                }
                                CtxMenuAction::ClipResetGain { track_id, clip_id } => {
                                    self.selected_clips.set(Vec::new());
                                    self.selected_clip.set(Some((track_id, clip_id)));
                                    let _ = self.reset_selected_clip_gain_action();
                                }
                                CtxMenuAction::ClipResetFades { track_id, clip_id } => {
                                    self.selected_clips.set(Vec::new());
                                    self.selected_clip.set(Some((track_id, clip_id)));
                                    let _ = self.reset_selected_clip_fades_action();
                                }
                                CtxMenuAction::ClipLoopCycle { track_id, clip_id } => {
                                    self.selected_clips.set(Vec::new());
                                    self.selected_clip.set(Some((track_id, clip_id)));
                                    let _ = self.cycle_selected_clip_loop_action();
                                }
                                CtxMenuAction::ClipFadeInShape { track_id, clip_id } => {
                                    self.selected_clips.set(Vec::new());
                                    self.selected_clip.set(Some((track_id, clip_id)));
                                    let _ = self.cycle_selected_clip_fade_shape_action(true);
                                }
                                CtxMenuAction::ClipFadeOutShape { track_id, clip_id } => {
                                    self.selected_clips.set(Vec::new());
                                    self.selected_clip.set(Some((track_id, clip_id)));
                                    let _ = self.cycle_selected_clip_fade_shape_action(false);
                                }
                                CtxMenuAction::ClipPitchUp { track_id, clip_id } => {
                                    self.selected_clips.set(Vec::new());
                                    self.selected_clip.set(Some((track_id, clip_id)));
                                    let _ = self.adjust_selected_clip_pitch_action(Some(1.0));
                                }
                                CtxMenuAction::ClipPitchDown { track_id, clip_id } => {
                                    self.selected_clips.set(Vec::new());
                                    self.selected_clip.set(Some((track_id, clip_id)));
                                    let _ = self.adjust_selected_clip_pitch_action(Some(-1.0));
                                }
                                CtxMenuAction::ClipPitchReset { track_id, clip_id } => {
                                    self.selected_clips.set(Vec::new());
                                    self.selected_clip.set(Some((track_id, clip_id)));
                                    let _ = self.adjust_selected_clip_pitch_action(None);
                                }
                                CtxMenuAction::ClipTrimReset { track_id, clip_id } => {
                                    self.selected_clips.set(Vec::new());
                                    self.selected_clip.set(Some((track_id, clip_id)));
                                    let _ = self.reset_selected_clip_trim_action();
                                }
                                CtxMenuAction::ClipRename { track_id, clip_id } => {
                                    self.open_clip_rename_dialog(track_id, clip_id);
                                }
                                CtxMenuAction::ClipFillCycle { track_id, clip_id } => {
                                    self.selected_clips.set(Vec::new());
                                    self.selected_clip.set(Some((track_id, clip_id)));
                                    let _ = self.fill_cycle_with_selected_clip_action();
                                }
                                CtxMenuAction::ClipRippleDelete { track_id, clip_id } => {
                                    let onsets = self.tracks.with(|tracks| {
                                        tracks
                                            .iter()
                                            .find(|track| track.id == track_id)
                                            .and_then(|track| {
                                                track.clips.iter().find(|clip| clip.id == clip_id)
                                            })
                                            .and_then(|clip| clip.midi_onsets)
                                    });
                                    self.selected_clips.set(Vec::new());
                                    self.selected_clip.set(Some((track_id, clip_id)));
                                    self.selected_midi_onsets.set(onsets);
                                    let _ = self.ripple_delete_selected_clips_action();
                                }
                                CtxMenuAction::TrackMoveUp(track_id) => {
                                    self.piano_track.set(track_id);
                                    let _ = self.move_selected_track_action(-1);
                                }
                                CtxMenuAction::TrackMoveDown(track_id) => {
                                    self.piano_track.set(track_id);
                                    let _ = self.move_selected_track_action(1);
                                }
                                CtxMenuAction::ClipCut { track_id, clip_id } => {
                                    let onsets = self.tracks.with(|tracks| {
                                        tracks.iter().find(|track| track.id == track_id).and_then(
                                            |track| {
                                                track
                                                    .clips
                                                    .iter()
                                                    .find(|clip| clip.id == clip_id)
                                                    .and_then(|clip| clip.midi_onsets)
                                            },
                                        )
                                    });
                                    self.selected_clips.set(Vec::new());
                                    self.selected_clip.set(Some((track_id, clip_id)));
                                    self.selected_midi_onsets.set(onsets);
                                    self.piano_track.set(track_id);
                                    self.cut_selected_clip_keyboard();
                                }
                                CtxMenuAction::ClipDuplicate { track_id, clip_id } => {
                                    let onsets = self.tracks.with(|tracks| {
                                        tracks.iter().find(|track| track.id == track_id).and_then(
                                            |track| {
                                                track
                                                    .clips
                                                    .iter()
                                                    .find(|clip| clip.id == clip_id)
                                                    .and_then(|clip| clip.midi_onsets)
                                            },
                                        )
                                    });
                                    self.selected_clips.set(Vec::new());
                                    self.selected_clip.set(Some((track_id, clip_id)));
                                    self.selected_midi_onsets.set(onsets);
                                    self.piano_track.set(track_id);
                                    self.duplicate_selected_clip_keyboard();
                                }
                                CtxMenuAction::TrackDelete(track_id) => {
                                    self.delete_track_by_id(track_id)
                                }
                                CtxMenuAction::TrackDuplicate(track_id) => {
                                    self.duplicate_track_by_id(track_id)
                                }
                                CtxMenuAction::TrackRename(track_id) => {
                                    self.open_track_rename_dialog(track_id);
                                }
                                CtxMenuAction::TrackColor { track_id, color } => {
                                    self.set_ctx_track_color(track_id, color)
                                }
                                CtxMenuAction::TrackHide(track_id) => {
                                    self.toggle_ctx_track_hidden(track_id)
                                }
                                CtxMenuAction::TrackMute(track_id) => {
                                    self.toggle_ctx_track_flag("mute", track_id)
                                }
                                CtxMenuAction::TrackSolo(track_id) => {
                                    self.toggle_ctx_track_flag("solo", track_id)
                                }
                                CtxMenuAction::TrackArm(track_id) => {
                                    self.toggle_ctx_track_flag("arm", track_id)
                                }
                                CtxMenuAction::TrackStripCopy(track_id) => {
                                    self.copy_ctx_track_strip_settings(track_id)
                                }
                                CtxMenuAction::TrackStripPaste(track_id) => {
                                    self.paste_ctx_track_strip_settings(&[track_id])
                                }
                                CtxMenuAction::TrackStripPasteAll(_) => {
                                    self.paste_strip_settings_to_all_other_tracks();
                                }
                            }
                        }
                    }
    
})()
