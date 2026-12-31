

impl HirariAmeApp {


    /// The one menu table behind the in-app menu bar, its `•••` overflow
    /// (as submenus), and the macOS/Windows native menu bar. Pure: every
    /// disabled/checked bit comes from `snapshot`. There is deliberately
    /// no "Modulate" top level — no modulation-matrix action exists in
    /// the UI to hang it on, and a dead label was the bug being fixed.
    pub(in crate::ameui) fn build_menu_table(
        snapshot: &MenuSnapshot,
    ) -> Vec<(String, Vec<ame_ui::view::ContextMenuItem>)> {

        type Item = ame_ui::view::ContextMenuItem;
        let item = |id: &str, label: &str| Item::new(id.to_owned(), label.to_owned());
        let locked = snapshot.arrange_locked;
        let file = vec![
            item("project.new", "New  Ctrl+N"),
            item("project.open", "Open…  Ctrl+O"),
            item("project.import_midi", "Import MIDI…"),
            item("project.import_musicxml", "Import MusicXML…"),
            item("project.import_reaper", "Import REAPER Project…"),
            item("project.import_als", "Import Ableton Live Set…"),
            item("project.save", "Save  Ctrl+S"),
            item("project.save_as", "Save As…  Ctrl+Shift+S"),
            item("project.save_as_template", "Save as Template…"),
            item("project.archive", "Archive Project…").disabled(!snapshot.has_project_path),
            Item::separator(),
            item("export.render", "Export Mixdown…"),
            item("export.markers", "Export Ranged Markers…"),
        ];
        let edit = vec![
            item(
                "project.undo",
                &menu_history_label("Undo", &snapshot.undo_name, "Ctrl+Z"),
            )
            .disabled(snapshot.undo_depth == 0),
            item(
                "project.redo",
                &menu_history_label("Redo", &snapshot.redo_name, "Ctrl+Shift+Z"),
            )
            .disabled(snapshot.redo_depth == 0),
            item("edit.undo_history", "Undo History…  Ctrl+Alt+H"),
            Item::separator(),
            item("edit.select_all", "Select All  Ctrl+A"),
            item("edit.duplicate", "Duplicate  Ctrl+D"),
            item("edit.delete", "Delete  Del"),
            item("edit.invert_selection", "Invert Selection  Ctrl+Shift+I"),
            item("edit.lock_toggle", "Toggle Edit Lock  Ctrl+Alt+L"),
            Item::separator(),
            item("edit.cut", "Cut  Ctrl+X"),
            item("edit.copy", "Copy  Ctrl+C"),
            item("edit.paste", "Paste  Ctrl+V"),
            item(
                "edit.paste_original",
                "Paste at Original Position  Ctrl+Shift+V",
            ),
            Item::separator(),
            item(
                "edit.transpose_scale_down",
                "Transpose Notes in Scale Down  Ctrl+Alt+Shift+,",
            )
            .disabled(snapshot.arrange_locked || !snapshot.has_midi_selection),
            item(
                "edit.transpose_scale_up",
                "Transpose Notes in Scale Up  Ctrl+Alt+Shift+.",
            )
            .disabled(snapshot.arrange_locked || !snapshot.has_midi_selection),
            item(
                "edit.velocity_expand",
                "Expand Note Velocities  Ctrl+Alt+Shift+PageUp",
            )
            .disabled(snapshot.arrange_locked || !snapshot.has_midi_selection),
            item(
                "edit.velocity_compress",
                "Compress Note Velocities  Ctrl+Alt+Shift+PageDown",
            )
            .disabled(snapshot.arrange_locked || !snapshot.has_midi_selection),
            item(
                "edit.velocity_reset",
                "Reset Note Velocities to 100  Ctrl+Alt+Shift+Z",
            )
            .disabled(snapshot.arrange_locked || !snapshot.has_midi_selection),
            item(
                "edit.quantize_selected_notes",
                "Quantize Selected Note Starts  Shift+Q",
            )
            .disabled(snapshot.arrange_locked || !snapshot.has_midi_selection),
            item(
                "edit.quantize_selected_note_ends",
                "Quantize Selected Note Ends  Ctrl+Shift+Q",
            )
            .disabled(snapshot.arrange_locked || !snapshot.has_midi_selection),
            Item::submenu(
                "MIDI Selection",
                [
                    ("edit.midi_transform.retrograde", "Retrograde Selection"),
                    ("edit.midi_transform.invert_pitch", "Invert Pitch Contour"),
                    ("edit.midi_transform.length_double", "Double Note Length"),
                    ("edit.midi_transform.length_halve", "Halve Note Length"),
                    ("edit.midi_transform.length_fixed", "Fixed Note Length"),
                    ("edit.midi_transform.velocity_up", "Velocity +10"),
                    ("edit.midi_transform.velocity_down", "Velocity -10"),
                    ("edit.midi_transform.crescendo", "Velocity Crescendo 40 to 120"),
                    ("edit.midi_transform.diminuendo", "Velocity Diminuendo 120 to 40"),
                    ("edit.midi_transform.octave_down", "Transpose Octave Down"),
                    ("edit.midi_transform.octave_up", "Transpose Octave Up"),
                    ("edit.midi_transform.delete_doubles", "Delete Duplicate Notes"),
                    ("edit.midi_transform.reset_velocity", "Reset Velocity to 100"),
                    ("edit.midi_transform.humanize", "Humanize Selected Notes"),
                    ("edit.midi_transform.quantize_starts", "Quantize Note Starts to Grid"),
                    ("edit.midi_transform.quantize_ends", "Quantize Note Ends to Grid"),
                    ("edit.midi_transform.duplicate", "Duplicate Notes One Grid Step"),
                    ("edit.midi_transform.delete_overlaps", "Delete Note Overlaps"),
                    ("edit.midi_transform.merge_notes", "Merge Selected Notes"),
                    ("edit.midi_transform.thin_short_notes", "Delete Notes Shorter Than Grid"),
                    ("edit.midi_transform.semitone_down", "Transpose Semitone Down"),
                    ("edit.midi_transform.semitone_up", "Transpose Semitone Up"),
                    ("edit.midi_transform.velocity_scale_up", "Scale Velocity ×1.10"),
                    ("edit.midi_transform.velocity_scale_down", "Scale Velocity ×0.90"),
                    ("edit.midi_transform.diatonic_down", "Transpose to Previous Scale Note"),
                    ("edit.midi_transform.diatonic_up", "Transpose to Next Scale Note"),
                    ("edit.midi_transform.split_at_playhead", "Split Notes at Playhead"),
                    ("edit.midi_transform.crop_to_cycle", "Crop Notes to Cycle"),
                    ("edit.midi_transform.toggle_mute", "Mute / Unmute Notes"),
                    ("edit.midi_transform.unmute_all_notes", "Unmute All Notes on Track"),
                    ("edit.midi_transform.delete_muted_notes", "Delete Muted Notes"),
                    ("edit.midi_transform.repeat_to_cycle", "Repeat Notes to Cycle"),
                    ("edit.midi_transform.make_monophonic", "Make Selected Notes Monophonic"),
                    ("edit.midi_transform.strum_up", "Strum Selected Notes Up"),
                    ("edit.midi_transform.strum_down", "Strum Selected Notes Down"),
                    ("edit.midi_transform.legato_mono", "Legato Selected Notes (Mono)"),
                    ("edit.midi_transform.split_at_grid", "Split Notes at Grid Lines"),
                    ("edit.midi_transform.divide_by_2", "Divide Selected Notes by 2"),
                    ("edit.midi_transform.divide_by_4", "Divide Selected Notes by 4"),
                    ("edit.midi_transform.duplicate_next_bar", "Duplicate Selection to Next Bar"),
                    ("edit.midi_transform.quantize_lengths", "Quantize Note Lengths to Grid"),
                ]
                .into_iter()
                .map(|(id, label)| {
                    item(id, label)
                        .disabled(snapshot.arrange_locked || !snapshot.has_midi_selection)
                })
                .collect(),
            ),
            item(
                "edit.apply_chord_follow_selection",
                "Apply Chord Follow to Selected Notes",
            )
            .disabled(snapshot.arrange_locked || !snapshot.has_midi_selection),
            Item::separator(),
            item(
                "edit.select_notes_in_scale",
                "Select Notes in Scale  Ctrl+Alt+Shift+Home",
            )
            .disabled(snapshot.arrange_locked),
            item(
                "edit.select_notes_out_of_scale",
                "Select Notes Out of Scale  Ctrl+Alt+Shift+End",
            )
            .disabled(snapshot.arrange_locked),
            Item::separator(),
            item("edit.chord_root_down", "Chord Root Down  Alt+Shift+,"),
            item("edit.chord_root_up", "Chord Root Up  Alt+Shift+."),
            item(
                "edit.chord_quality_cycle",
                "Cycle Chord Quality  Alt+Shift+Q",
            ),
            item(
                "edit.chord_add_at_playhead",
                "Add Chord at Playhead  Alt+Shift+C",
            )
            .disabled(snapshot.arrange_locked),
            item(
                "edit.chord_delete_at_playhead",
                "Delete Chord at Playhead  Alt+Shift+Delete",
            )
            .disabled(snapshot.arrange_locked),
            item(
                "edit.chord_clear_track",
                "Clear Chord Track  Alt+Shift+Backspace",
            )
            .disabled(snapshot.arrange_locked),
            Item::separator(),
            item(
                "edit.auto_crossfade_clips",
                "Auto-Crossfade Selected Clips  Alt+Shift+X",
            )
            .disabled(
                snapshot.arrange_locked
                    || !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio,
            ),
            item(
                "edit.clip_warp_up",
                "Increase Clip Warp +0.05  Ctrl+Alt+Shift+PageUp",
            )
            .disabled(
                snapshot.arrange_locked
                    || !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio,
            ),
            item(
                "edit.clip_warp_down",
                "Decrease Clip Warp -0.05  Ctrl+Alt+Shift+PageDown",
            )
            .disabled(
                snapshot.arrange_locked
                    || !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio,
            ),
            item(
                "edit.reset_clip_warp",
                "Reset Clip Warp to 1.00x  Ctrl+Alt+Shift+Home",
            )
            .disabled(
                snapshot.arrange_locked
                    || !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio,
            ),
        ];
        let freeze_label = if snapshot.selected_track_frozen {
            "Unfreeze selected track"
        } else {
            "Freeze selected track"
        };
        let track = vec![
            item("track.add.audio", "Add Audio Track").disabled(locked),
            item("track.add.midi", "Add MIDI Track").disabled(locked),
            item("track.add.instrument", "Add Instrument Track").disabled(locked),
            item("track.add.bus", "Add Bus Track").disabled(locked),
            item("track.add.aux", "Add Aux Track").disabled(locked),
            Item::separator(),
            item("track.rename_selected", "Rename Selected Track  Ctrl+Alt+R")
                .disabled(locked || snapshot.selected_track == 0),
            item(
                "track.duplicate_selected",
                "Duplicate Selected Track  Ctrl+Alt+D",
            )
            .disabled(locked || snapshot.selected_track == 0),
            item("track.move_up", "Move Selected Track Up  Ctrl+Alt+Shift+Up")
                .disabled(locked || !snapshot.can_move_track_up),
            item(
                "track.move_down",
                "Move Selected Track Down  Ctrl+Alt+Shift+Down",
            )
            .disabled(locked || !snapshot.can_move_track_down),
            item("track.mute_selected", "Mute Selected Track  M")
                .disabled(snapshot.selected_track == 0),
            item("track.solo_selected", "Solo Selected Track  S")
                .disabled(snapshot.selected_track == 0),
            item(
                "track.solo_exclusive_selected",
                "Solo Selected Track Exclusively  Alt+Shift+S",
            )
            .disabled(snapshot.selected_track == 0),
            item(
                "track.chord_follow_toggle_selected",
                "Toggle Chord Follow on Selected Track  Alt+Shift+F",
            )
            .disabled(snapshot.selected_track == 0),
            item(
                "track.chord_follow_apply_selected",
                "Apply Chord Follow to Selected Track  Alt+Shift+A",
            )
            .disabled(snapshot.selected_track == 0),
            item(
                "track.input_monitor_cycle",
                "Cycle Input Monitor Mode  Alt+Shift+M",
            )
            .disabled(snapshot.selected_track == 0),
            item("track.arm_selected", "Record Arm Selected Track  A")
                .checked(snapshot.selected_track_armed)
                .disabled(snapshot.selected_track == 0),
            item(
                "track.phase_selected",
                "Phase Invert Selected Track  Ctrl+Alt+Shift+P",
            )
            .checked(snapshot.selected_track_phase_inverted)
            .disabled(snapshot.selected_track == 0),
            item(
                "track.hide_selected",
                if snapshot.selected_track_hidden {
                    "Show Selected Track"
                } else {
                    "Hide Selected Track"
                },
            )
            .checked(snapshot.selected_track_hidden)
            .disabled(locked || snapshot.selected_track == 0),
            Item::submenu(
                "Track Color",
                crate::ui_shared::arrange_model::TRACK_COLOR_PALETTE
                    .iter()
                    .map(|(label, color)| {
                        Item::new(
                            format!("ctx.track.color.{}.{color:06x}", snapshot.selected_track),
                            format!("Color: {label}"),
                        )
                        .disabled(locked || snapshot.selected_track == 0)
                        .checked(
                            snapshot.selected_track_color
                                == Some(crate::ui_shared::arrange_model::packed_track_color(
                                    *color,
                                )),
                        )
                    })
                    .collect(),
            ),
            item(
                "track.strip_copy_selected",
                "Copy Strip Settings  Mixer Ctrl+C",
            )
            .disabled(snapshot.selected_track == 0),
            item(
                "track.strip_paste_selected",
                "Paste Strip Settings  Mixer Ctrl+V",
            )
            .disabled(locked || snapshot.strip_clipboard_empty || snapshot.selected_track == 0),
            item(
                "track.strip_paste_all_selected",
                "Paste Strip Settings to All Other Tracks  Mixer Ctrl+Shift+V",
            )
            .disabled(locked || snapshot.strip_clipboard_empty || snapshot.selected_track == 0),
            item("track.show_all_hidden", "Show All Hidden Tracks")
                .disabled(locked || snapshot.hidden_track_count == 0),
            item("track.delete_selected", "Delete Selected Track")
                .disabled(locked || snapshot.selected_track == 0),
            Item::separator(),
            Item::new(
                format!("inspector.freeze.{}", snapshot.selected_track),
                format!("{freeze_label}  Ctrl+Alt+Shift+T"),
            )
            .checked(snapshot.selected_track_frozen)
            .disabled(snapshot.selected_track == 0 || !snapshot.selected_track_freezable),
            item("track.freeze_all", "Freeze all tracks").disabled(!snapshot.can_freeze_all),
        ];
        let arrange = vec![
            item("arrange.delete_clip", "Delete Clip").disabled(!snapshot.can_delete_clip),
            item("arrange.zoom_in", "Zoom In  +"),
            item("arrange.zoom_out", "Zoom Out  -"),
            item("arrange.fit", "Fit Arrangement  Shift+Z"),
            item("arrange.zoom_selection", "Zoom to Selection  Z"),
            item(
                "arrange.cycle_from_selection",
                "Set Cycle from Selection  Shift+L",
            )
            .disabled(
                !(snapshot.has_selected_clip
                    || snapshot.has_midi_selection
                    || (snapshot.auto_mode && snapshot.has_auto_selection)),
            ),
            item(
                "arrange.split_at_playhead",
                "Split Clip at Playhead  Ctrl+E",
            )
            .disabled(!snapshot.has_selected_clip || snapshot.arrange_locked),
            item(
                "arrange.split_crossfade",
                "Split Clip at Playhead with Crossfade  Ctrl+Alt+Shift+E",
            )
            .disabled(
                !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio
                    || snapshot.arrange_locked,
            ),
            item(
                "arrange.mute_selected_clip",
                "Mute Selected Clip  Ctrl+Shift+M",
            )
            .checked(snapshot.selected_clip_muted)
            .disabled(!snapshot.has_selected_clip || snapshot.arrange_locked),
            item("arrange.clip_gain_up", "Raise Clip Gain  Alt+Up")
                .disabled(!snapshot.has_selected_clip || snapshot.arrange_locked),
            item("arrange.clip_gain_down", "Lower Clip Gain  Alt+Down")
                .disabled(!snapshot.has_selected_clip || snapshot.arrange_locked),
            item("arrange.reset_clip_gain", "Reset Clip Gain")
                .disabled(!snapshot.has_selected_clip || snapshot.arrange_locked),
            item("arrange.reset_clip_fades", "Reset Clip Fades").disabled(
                !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio
                    || snapshot.arrange_locked,
            ),
            item("arrange.clip_slip_left", "Slip Clip Left  Alt+Shift+Left").disabled(
                !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio
                    || snapshot.arrange_locked,
            ),
            item(
                "arrange.clip_slip_right",
                "Slip Clip Right  Alt+Shift+Right",
            )
            .disabled(
                !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio
                    || snapshot.arrange_locked,
            ),
            item("arrange.clip_fade_in_up", "Increase Clip Fade In  ]").disabled(
                !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio
                    || snapshot.arrange_locked,
            ),
            item("arrange.clip_fade_in_down", "Decrease Clip Fade In  [").disabled(
                !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio
                    || snapshot.arrange_locked,
            ),
            item(
                "arrange.clip_fade_out_up",
                "Increase Clip Fade Out  Shift+]",
            )
            .disabled(
                !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio
                    || snapshot.arrange_locked,
            ),
            item(
                "arrange.clip_fade_out_down",
                "Decrease Clip Fade Out  Shift+[",
            )
            .disabled(
                !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio
                    || snapshot.arrange_locked,
            ),
            item(
                "arrange.fade_in_to_playhead",
                "Set Clip Fade In to Playhead  Alt+Shift+PageUp",
            )
            .disabled(
                !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio
                    || snapshot.arrange_locked,
            ),
            item(
                "arrange.fade_out_from_playhead",
                "Set Clip Fade Out from Playhead  Alt+Shift+PageDown",
            )
            .disabled(
                !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio
                    || snapshot.arrange_locked,
            ),
            item(
                "arrange.cycle_clip_loop",
                "Cycle Clip Loop  Ctrl+Alt+Shift+U",
            )
            .disabled(
                !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio
                    || snapshot.arrange_locked,
            ),
            item(
                "arrange.cycle_clip_fade_in_shape",
                "Cycle Clip Fade In Shape  Ctrl+Alt+Shift+F",
            )
            .disabled(
                !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio
                    || snapshot.arrange_locked,
            ),
            item(
                "arrange.cycle_clip_fade_out_shape",
                "Cycle Clip Fade Out Shape  Ctrl+Alt+Shift+G",
            )
            .disabled(
                !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio
                    || snapshot.arrange_locked,
            ),
            item(
                "arrange.clip_pitch_up",
                "Raise Clip Pitch +1 semitone  Ctrl+Alt+Shift+.",
            )
            .disabled(
                !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio
                    || snapshot.arrange_locked,
            ),
            item(
                "arrange.clip_pitch_down",
                "Lower Clip Pitch -1 semitone  Ctrl+Alt+Shift+,",
            )
            .disabled(
                !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio
                    || snapshot.arrange_locked,
            ),
            item("arrange.reset_clip_pitch", "Reset Clip Pitch").disabled(
                !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio
                    || snapshot.arrange_locked,
            ),
            item("arrange.reset_clip_trim", "Reset Clip Trim").disabled(
                !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio
                    || snapshot.arrange_locked,
            ),
            item("arrange.rename_clip", "Rename Selected Clip…  Alt+Shift+N").disabled(
                !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio
                    || snapshot.arrange_locked,
            ),
            item("arrange.trim_to_cycle", "Trim Selected Clips to Cycle").disabled(
                !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio
                    || snapshot.arrange_locked,
            ),
            item(
                "arrange.trim_clip_start_at_playhead",
                "Trim Clip Start to Playhead  Alt+Shift+[",
            )
            .disabled(
                !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio
                    || snapshot.arrange_locked,
            ),
            item(
                "arrange.trim_clip_end_at_playhead",
                "Trim Clip End to Playhead  Alt+Shift+]",
            )
            .disabled(
                !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio
                    || snapshot.arrange_locked,
            ),
            item("arrange.fill_cycle", "Fill Cycle with Clip").disabled(
                !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio
                    || snapshot.arrange_locked,
            ),
            item(
                "arrange.ripple_delete",
                "Ripple Delete Selected Clips  Shift+Delete",
            )
            .disabled(!snapshot.has_selected_clip || snapshot.arrange_locked),
            item(
                "arrange.move_to_playhead",
                "Move Selected Clips to Playhead  Ctrl+Alt+Shift+H",
            )
            .disabled(!snapshot.has_selected_clip || snapshot.arrange_locked),
            item(
                "arrange.quantize_clips",
                "Quantize Selected Clips to Grid  Ctrl+Alt+Shift+Q",
            )
            .disabled(!snapshot.has_selected_clip || snapshot.arrange_locked),
            item(
                "arrange.auto_quantize_points",
                "Quantize Automation Points to Grid  Ctrl+Alt+Shift+Q",
            )
            .disabled(
                !snapshot.auto_mode || !snapshot.has_auto_selection || snapshot.arrange_locked,
            ),
            item(
                "arrange.auto_reset_values",
                "Reset Automation Values to Default  Ctrl+Alt+Shift+0",
            )
            .disabled(
                !snapshot.auto_mode || !snapshot.has_auto_selection || snapshot.arrange_locked,
            ),
            item(
                "arrange.duplicate_to_playhead",
                "Duplicate Selected Clips to Playhead  Ctrl+Alt+Shift+V",
            )
            .disabled(!snapshot.has_selected_clip || snapshot.arrange_locked),
            item("arrange.cycle_auto_curve", "Cycle Automation Curve  E").disabled(
                !snapshot.auto_mode || !snapshot.has_auto_selection || snapshot.arrange_locked,
            ),
            item(
                "arrange.auto_add_point",
                "Add Automation Point at Playhead  Ctrl+Alt+N",
            )
            .disabled(!snapshot.auto_mode || snapshot.arrange_locked),
            item(
                "arrange.auto_delete_at_playhead",
                "Delete Automation Point at Playhead  Ctrl+Alt+Shift+Backspace",
            )
            .disabled(!snapshot.auto_mode || snapshot.arrange_locked),
            item(
                "arrange.auto_lane_clear",
                "Clear Automation Lane  Ctrl+Alt+Shift+L",
            )
            .disabled(!snapshot.auto_mode || snapshot.arrange_locked),
            item(
                "arrange.auto_mode_cycle",
                "Cycle Automation Record Mode  Ctrl+Alt+Shift+O",
            )
            .disabled(snapshot.arrange_locked),
            item(
                "arrange.audio_normalize",
                "Normalize Selected Clip Peaks  Ctrl+Alt+Shift+N",
            )
            .disabled(
                snapshot.arrange_locked
                    || !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio,
            ),
            item(
                "arrange.audio_normalize_minus1db",
                "Normalize Selected Clip to -1 dBFS  Ctrl+Alt+Shift+0",
            )
            .disabled(
                snapshot.arrange_locked
                    || !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio,
            ),
            item(
                "arrange.audio_remove_dc",
                "Remove Selected Clip DC Offset  Ctrl+Alt+Shift+B",
            )
            .disabled(
                snapshot.arrange_locked
                    || !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio,
            ),
            item(
                "arrange.audio_gain_plus_3db",
                "Process Selected Clip Gain +3 dB  Ctrl+Alt+Shift+=",
            )
            .disabled(
                snapshot.arrange_locked
                    || !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio,
            ),
            item(
                "arrange.audio_gain_minus_3db",
                "Process Selected Clip Gain -3 dB  Ctrl+Alt+Shift+-",
            )
            .disabled(
                snapshot.arrange_locked
                    || !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio,
            ),
            item(
                "arrange.audio_silence",
                "Silence Selected Clip  Ctrl+Alt+Shift+X",
            )
            .disabled(
                snapshot.arrange_locked
                    || !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio,
            ),
            item(
                "arrange.audio_split_silence",
                "Split Selected Clip at Silence  Ctrl+Alt+Shift+S",
            )
            .disabled(
                snapshot.arrange_locked
                    || !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio,
            ),
            Item::submenu(
                "Section",
                vec![
                    item("arrange.section_move", "Move Cycle Range Right")
                        .disabled(snapshot.arrange_locked),
                    item("arrange.section_move_left", "Move Cycle Range Left")
                        .disabled(snapshot.arrange_locked),
                    item(
                        "arrange.section_copy",
                        "Duplicate Cycle Range Forward  Ctrl+Alt+Shift+D",
                    )
                    .disabled(snapshot.arrange_locked),
                    item(
                        "arrange.section_copy_to_playhead",
                        "Copy Cycle Range to Playhead",
                    )
                    .disabled(snapshot.arrange_locked),
                    item("arrange.section_repeat", "Repeat Cycle Range ×2")
                        .disabled(snapshot.arrange_locked),
                    item("arrange.section_delete", "Delete Cycle Range")
                        .disabled(snapshot.arrange_locked),
                    item("arrange.section_bake", "Bake Named Sections")
                        .disabled(snapshot.arrange_locked),
                    item(
                        "arrange.section_replace",
                        "Bake Named Sections and Remove Sources",
                    )
                    .disabled(snapshot.arrange_locked),
                ],
            ),
            item("arrange.auto_scroll_toggle", "Auto-Scroll Playhead")
                .checked(snapshot.arrange_auto_scroll),
            item(
                "arrange.reverse_selected_clip",
                "Reverse Selected Clip  Ctrl+Shift+R",
            )
            .checked(snapshot.selected_clip_reversed)
            .disabled(!snapshot.has_selected_clip || snapshot.arrange_locked),
            item(
                "arrange.lock_selected_clip",
                "Lock Selected Clip  Ctrl+Shift+L",
            )
            .checked(snapshot.selected_clip_locked)
            .disabled(!snapshot.has_selected_clip),
            item("arrange.zoom_cycle", "Zoom to Cycle  Ctrl+Alt+Z"),
            Item::submenu(
                "Markers",
                vec![
                    item("arrange.add_marker", "Add Marker at Playhead  Shift+M"),
                    item(
                        "arrange.add_marker_range",
                        "Add Marker Range from Cycle  Ctrl+Alt+Shift+R",
                    ),
                    item(
                        "arrange.add_marker_range_selection",
                        "Add Marker Range from Selection  Alt+Shift+R",
                    )
                    .disabled(
                        locked
                            || !(snapshot.has_selected_clip
                                || snapshot.has_midi_selection
                                || (snapshot.auto_mode && snapshot.has_auto_selection)),
                    ),
                    item(
                        "arrange.rename_marker",
                        "Rename Marker at Playhead  Ctrl+Alt+M",
                    )
                    .disabled(locked),
                    item(
                        "arrange.marker_nudge_left",
                        "Nudge Marker Left  Ctrl+Alt+Shift+[",
                    )
                    .disabled(locked),
                    item(
                        "arrange.marker_nudge_right",
                        "Nudge Marker Right  Ctrl+Alt+Shift+]",
                    )
                    .disabled(locked),
                    item(
                        "arrange.set_marker_range_start",
                        "Set Ranged Marker Start to Playhead",
                    )
                    .disabled(locked),
                    item(
                        "arrange.set_marker_range_end",
                        "Set Ranged Marker End to Playhead",
                    )
                    .disabled(locked),
                    item(
                        "arrange.clear_marker_range",
                        "Clear Marker Range at Playhead",
                    )
                    .disabled(locked),
                    item(
                        "arrange.cycle_marker_color",
                        "Cycle Marker Color  Alt+Shift+K",
                    )
                    .disabled(locked),
                    item(
                        "arrange.delete_marker",
                        "Delete Marker at Playhead  Ctrl+Alt+Shift+Del",
                    ),
                    item(
                        "arrange.split_marker_range",
                        "Split Ranged Marker at Playhead",
                    ),
                    item("arrange.clear_markers", "Clear All Markers"),
                    Item::separator(),
                    item(
                        "arrange.cycle_from_marker",
                        "Cycle from Ranged Marker  Ctrl+Alt+Shift+M",
                    ),
                    item("arrange.prev_marker", "Previous Marker  Ctrl+Left"),
                    item("arrange.next_marker", "Next Marker  Ctrl+Right"),
                ],
            ),
            item("transport.loop_toggle", "Cycle").checked(snapshot.loop_enabled),
            item("transport.midi_panic", "MIDI Panic (All Notes Off)"),
            Item::submenu(
                "Punch & Cycle",
                vec![
                    item("arrange.cycle_from_punch", "Cycle from Punch Locators")
                        .disabled(snapshot.arrange_locked),
                    item("arrange.punch_from_cycle", "Set Punch Locators from Cycle")
                        .disabled(snapshot.arrange_locked),
                    item(
                        "arrange.punch_from_selection",
                        "Set Punch Locators from Selection",
                    )
                    .disabled(
                        snapshot.arrange_locked
                            || !(snapshot.has_selected_clip
                                || snapshot.has_midi_selection
                                || (snapshot.auto_mode && snapshot.has_auto_selection)),
                    ),
                ],
            ),
        ];
    include!("build_menu_table_menus.rs")
    }
}
