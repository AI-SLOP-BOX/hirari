

impl HirariAmeApp {

    pub(crate) fn piano_selector_view(&self) -> (View, Option<View>) {

        let tracks = self.tracks.get();
        // Piano roll (read-only for now): track picker + note canvas.
        let piano_track = self.piano_track.get();
        let mut track_buttons: Vec<View> = Vec::new();
        for track in &tracks {
            let selector_track = self.piano_track.clone();
            let track_id = track.id;
            let name = track.name.trim();
            let display = if name.chars().count() > 14 {
                format!("{}…", name.chars().take(13).collect::<String>())
            } else {
                name.to_owned()
            };
            let label = if display.is_empty() {
                format!("T{}", track.id)
            } else {
                format!("{display} T{}", track.id)
            };
            let tooltip = if name.is_empty() {
                format!("Edit track {} — untitled", track.id)
            } else {
                format!("Edit track {} — {}", track.id, name)
            };
            let button = ButtonView::new(label)
                .tooltip(tooltip)
                .action_id(format!("piano.track.{}", track.id))
                .on_press(move |_| selector_track.set(track_id));
            let button = if track_id == piano_track {
                button.primary()
            } else {
                button.secondary()
            };
            track_buttons.push(button.into());
        }
        let delete_core = self.core.clone();
        let mut piano_tool_buttons: Vec<View> = Vec::new();
        let mut piano_lane_buttons: Vec<View> = Vec::new();
        let mut piano_cc_buttons: Vec<View> = Vec::new();
        let mut piano_quantize_buttons: Vec<View> = Vec::new();
        let mut piano_feel_buttons: Vec<View> = Vec::new();
        let mut piano_shape_buttons: Vec<View> = Vec::new();
        let mut piano_nudge_buttons: Vec<View> = Vec::new();
        let mut piano_transform_buttons: Vec<View> = Vec::new();
        let mut piano_pitch_buttons: Vec<View> = Vec::new();
        let mut piano_velocity_buttons: Vec<View> = Vec::new();
        let mut piano_clean_buttons: Vec<View> = Vec::new();
        let mut piano_ornament_buttons: Vec<View> = Vec::new();
        let mut piano_articulation_buttons: Vec<View> = Vec::new();
        let mut piano_expression_buttons: Vec<View> = Vec::new();
        let mut piano_notation_buttons: Vec<View> = Vec::new();
        let mut piano_chord_buttons: Vec<View> = Vec::new();
        // Groove controls are collected separately so they can move to
        // their own row on narrow viewports (see the tool-row assembly
        // below) instead of being ellipsized in row one.
        let mut groove_tool_buttons: Vec<View> = Vec::new();
        // Articulation-name / lyric text fields: inline in the tool
        // row at wide widths, but on their own explicitly framed row
        // at compact widths (see the row assembly below).
        let mut text_field_buttons: Vec<View> = Vec::new();

        let delete_notes = self.piano_notes.clone();
        let delete_selected = self.selected_note.clone();
        let delete_multi = self.selected_notes.clone();
        let delete_button = ButtonView::new("DELETE")
            .action_id("piano.delete_note")
            .secondary()
            .content(View::Text("DELETE".to_owned()).font_size(11))
            .tooltip("Delete the selected notes (Del)")
            .on_press(move |_| {
                if delete_core.is_none() {
                    return;
                }
                // The effective selection is the primary note plus any
                // Shift extras; one replace deletes them all as a single
                // undo transaction.
                let mut indexes = delete_multi.get();
                if let Some(primary) = delete_selected.get() {
                    if !indexes.contains(&primary) {
                        indexes.push(primary);
                    }
                }
                indexes.sort_unstable();
                indexes.dedup();
                if indexes.is_empty() {
                    return;
                }
                let mut notes = delete_notes.get();
                for index in indexes.iter().rev() {
                    if *index < notes.len() {
                        notes.remove(*index);
                    }
                }
                if let Some(core) = &delete_core {
                    replace_notes(core, &delete_notes, notes, None);
                }
                delete_selected.set(None);
                delete_multi.set(Vec::new());
            });
        piano_tool_buttons.push(delete_button.into());
        let drum_state = self.drum_mode.clone();
        let drum_on = self.drum_mode.get();
        let drum_label = if drum_on { "PIANO" } else { "DRUM" };
        let drum_button = ButtonView::new(drum_label)
            .action_id("piano.drum_mode")
            .secondary()
            .content(View::Text(drum_label.to_owned()).font_size(11))
            .tooltip("Toggle drum lane mode (GM drum lane names)")
            .on_press(move |_| {
                drum_state.set(!drum_on);
            });
        piano_tool_buttons.push(drum_button.into());
        // Ghost notes toggle (round-13 F6): other tracks faint behind the
        // edited track. State is thread-local in draw_piano (editor-local
        // display toggle, lane-drag precedent); the feedback set drives
        // the repaint that re-reads it.
        let ghost_feedback = self.transport_feedback.clone();
        let ghost_on = crate::ameui::shell::draw_piano::ghost_notes_enabled();
        let ghost_button = ButtonView::new("GHOST")
            .action_id("piano.ghost_notes")
            .tooltip("Show other tracks' notes faintly behind the edited track")
            .on_press(move |_| {
                let on = crate::ameui::shell::draw_piano::toggle_ghost_notes();
                ghost_feedback.set(Some(format!(
                    "Ghost notes {}",
                    if on { "shown" } else { "hidden" }
                )));
            });
        let ghost_button = if ghost_on {
            ghost_button.primary()
        } else {
            ghost_button.secondary()
        };
        piano_tool_buttons.push(ghost_button.into());
        // Controller-lane selector (round-13 F5 UI): segmented, beside
        // the GHOST/DRUM display toggles. Exactly one lane occupies the
        // strip below the roll at a time (no stacked lanes this wave):
        // VELOCITY is the default lane; PITCHBEND / MOD (CC1) /
        // EXPRESSION (CC11) are core clip-controller lanes. Selection
        // is thread-local in draw_piano; the feedback set drives the
        // repaint that re-reads it (the GHOST idiom above).
        let selected_lane = crate::ameui::shell::draw_piano::piano_controller_lane();
        for lane in crate::ameui::shell::draw_piano::PianoControllerLane::ALL {
            let lane_feedback = self.transport_feedback.clone();
            let lane_button = ButtonView::new(lane.label())
                .action_id(lane.selector_action())
                .tooltip(match lane {
                    crate::ameui::shell::draw_piano::PianoControllerLane::Velocity => {
                        "Show the velocity lane below the roll"
                    }
                    crate::ameui::shell::draw_piano::PianoControllerLane::PitchBend => {
                        "Show the pitch-bend lane below the roll"
                    }
                    crate::ameui::shell::draw_piano::PianoControllerLane::Mod => {
                        "Show the modulation (CC1) lane below the roll"
                    }
                    crate::ameui::shell::draw_piano::PianoControllerLane::Expression => {
                        "Show the expression (CC11) lane below the roll"
                    }
                    crate::ameui::shell::draw_piano::PianoControllerLane::Sustain => {
                        "Show the sustain pedal (CC64) lane below the roll"
                    }
                    crate::ameui::shell::draw_piano::PianoControllerLane::Volume => {
                        "Show the channel volume (CC7) lane below the roll"
                    }
                    crate::ameui::shell::draw_piano::PianoControllerLane::Pan => {
                        "Show the channel pan (CC10) lane below the roll"
                    }
                    crate::ameui::shell::draw_piano::PianoControllerLane::NoteExpression => {
                        "Show the selected note's expression curve lane (drag to draw it; EXPR PARAM cycles the parameter)"
                    }
                })
                .on_press(move |_| {
                    let chosen = crate::ameui::shell::draw_piano::set_piano_controller_lane(lane);
                    lane_feedback.set(Some(format!("Controller lane {}", chosen.label())));
                });
            let lane_button = if lane == selected_lane {
                lane_button.primary()
            } else {
                lane_button.secondary()
            };
            let lane_button = if lane
                == crate::ameui::shell::draw_piano::PianoControllerLane::PitchBend
            {
                lane_button.content(View::Text("PITCH".to_owned()).font_size(11))
            } else {
                lane_button
            };
            // Extended CC lanes sit in their own CC block for compact fit.
            if matches!(
                lane,
                crate::ameui::shell::draw_piano::PianoControllerLane::Sustain
                    | crate::ameui::shell::draw_piano::PianoControllerLane::Volume
                    | crate::ameui::shell::draw_piano::PianoControllerLane::Pan
            ) {
                piano_cc_buttons.push(lane_button.into());
            } else {
                piano_lane_buttons.push(lane_button.into());
            }
        }
        let expr_parameter_feedback = self.transport_feedback.clone();
        let expr_parameter_button = ButtonView::new(format!(
            "EXPR {}",
            crate::ameui::shell::draw_piano::piano_note_expression_parameter_label(
                crate::ameui::shell::draw_piano::piano_note_expression_parameter(),
            )
        ))
        .action_id("piano.note_expression.parameter")
        .secondary()
        .tooltip("Cycle the note-expression lane parameter (pitch, pressure, timbre, CC74)")
        .on_press(move |_| {
            let parameter =
                crate::ameui::shell::draw_piano::cycle_piano_note_expression_parameter();
            expr_parameter_feedback.set(Some(format!(
                "Note expression parameter {}",
                crate::ameui::shell::draw_piano::piano_note_expression_parameter_label(parameter),
            )));
        });
        piano_expression_buttons.push(expr_parameter_button.into());
        // Convert the track's clip controller lanes (pitch bend / CC) into
        // per-note expression curves following the Cubase-default Note
        // Expression MIDI setup. The core conversion records one undo
        // entry and keeps curves that are already there.
        let convert_expr_core = self.core.clone();
        let convert_expr_track = self.piano_track.clone();
        let convert_expr_locked = self.arrange_locked.clone();
        let convert_expr_status = self.status.clone();
        let convert_expr_feedback = self.transport_feedback.clone();
        let convert_expr_button = ButtonView::new("CC TO NOTE EXPR")
            .action_id("piano.convert_note_expression")
            .secondary()
            .disabled(self.arrange_locked.get())
            .tooltip(
                "Convert this track's pitch-bend and CC controller lanes into per-note expression curves (one undo entry)",
            )
            .on_press(move |_| {
                if convert_expr_locked.get() {
                    return;
                }
                let Some(core) = &convert_expr_core else {
                    convert_expr_status.set("NOTE EXPRESSION CONVERT FAILED".to_owned());
                    return;
                };
                let summary: Option<serde_json::Value> = serde_json::from_str(
                    &core.convert_midi_controllers_to_note_expression_json(
                        convert_expr_track.get(),
                        "",
                    ),
                )
                .ok();
                let Some(summary) = summary.filter(|summary| summary["ok"] == serde_json::json!(true))
                else {
                    convert_expr_status.set("NOTE EXPRESSION CONVERT FAILED".to_owned());
                    return;
                };
                let converted = summary["converted_points"].as_u64().unwrap_or(0);
                let remaining = summary["remaining_events"].as_u64().unwrap_or(0);
                let updated = summary["updated_notes"].as_u64().unwrap_or(0);
                convert_expr_status.set(format!(
                    "NOTE EXPRESSION: {converted} POINTS ON {updated} NOTES ({remaining} LEFT)"
                ));
                convert_expr_feedback.set(Some(format!(
                    "Note expression: {converted} points on {updated} notes"
                )));
            });
        piano_expression_buttons.push(convert_expr_button.into());
        // CLEAR empties the selected controller lane through the core
        // whole-lane replace; on the VELOCITY lane it instead resets
        // every note on the track to the default velocity through
        // the shared whole-list `replace_notes` commit (one undo
        // entry — velocities are note data, unlike the core lanes'
        // non-undo mirror swap, so the feedback says so outright).
        let clear_lane_core = self.core.clone();
        let clear_lane_notes = self.piano_notes.clone();
        let clear_lane_selected = self.selected_note.clone();
        let clear_lane_multi = self.selected_notes.clone();
        let clear_lane_track = self.piano_track.clone();
        let clear_lane_locked = self.arrange_locked.clone();
        let clear_lane_feedback = self.transport_feedback.clone();
        let clear_lane_status = self.status.clone();
        let clear_lane_button = ButtonView::new("CLEAR")
            .action_id("piano.controller_lane_clear")
            .secondary()
            .content(View::Text("CLEAR".to_owned()).font_size(11))
            .disabled(self.arrange_locked.get())
            .tooltip(
                if selected_lane == crate::ameui::shell::draw_piano::PianoControllerLane::Velocity {
                    format!(
                        "Reset every note on this track to velocity {} (one undo entry)",
                        crate::ameui::shell::draw_piano::PIANO_DEFAULT_VELOCITY
                    )
                } else {
                    "Clear the selected controller lane (not undoable)".to_owned()
                },
            )
            .on_press(move |_| {
                if clear_lane_locked.get() {
                    return;
                }
                let lane = crate::ameui::shell::draw_piano::piano_controller_lane();
                if lane == crate::ameui::shell::draw_piano::PianoControllerLane::Velocity {
                    let Some(core) = &clear_lane_core else { return };
                    crate::ameui::shell::draw_piano::clear_velocity_lane(
                        core,
                        &clear_lane_notes,
                        &clear_lane_selected,
                        &clear_lane_multi,
                        &clear_lane_track,
                        &clear_lane_locked,
                        &clear_lane_feedback,
                        &clear_lane_status,
                    );
                    return;
                }
                let Some(kind) = lane.kind() else {
                    return;
                };
                let Some(core) = &clear_lane_core else {
                    return;
                };
                let track_id = clear_lane_track.get();
                if track_id == 0 {
                    return;
                }
                // Track-scoped lane, following the roll's track-wide
                // note scoping — see draw_piano.
                let region_id = crate::ameui::shell::draw_piano::piano_controller_lane_region(
                    &clear_lane_notes.get(),
                    track_id,
                );
                let label = lane.commit_label();
                let report_status = clear_lane_status.clone();
                if engine_checked(
                    core.set_clip_controller_events(track_id, region_id, kind, Vec::new()),
                    label,
                    move |msg| report_status.set(msg),
                ) {
                    clear_lane_status.set(format!("{label} CLEARED (not undoable): 0 POINTS"));
                }
            });
        piano_lane_buttons.push(clear_lane_button.into());
        // Engine-side MIDI transforms: quantize/humanize/swing run inside
        // the engine's native MIDI undo history (authoring metadata such as
        // lyrics and vibrato rates is preserved), scoped to the selected
        // piano-roll track. The UI then republishes the canonical notes.
        // Iterative quantize: the strength cycler rounds toward the grid by
        // 25% steps, so repeated presses walk the notes in (Cubase's
        // iterative quantize), driven by the engine's own strength param.
        const QUANTIZE_STRENGTHS: [f32; 4] = [1.0, 0.75, 0.5, 0.25];
        let quantize_core = self.core.clone();
        let quantize_notes = self.piano_notes.clone();
        let quantize_track = self.piano_track.clone();
        let quantize_snap = self.arrange_snap_division.clone();
        let quantize_locked = self.arrange_locked.clone();
        let quantize_strength = self.quantize_strength.clone();
        let quantize_button = ButtonView::new(format!(
            "Q {}%",
            (QUANTIZE_STRENGTHS[quantize_strength.get() as usize] * 100.0) as u32
        ))
        .action_id("piano.quantize")
        .secondary()
        .tooltip("Snap this track's notes to the grid at the cycled strength (engine undo)")
        .on_press(move |_| {
            if quantize_locked.get() {
                return;
            }
            let Some(core) = &quantize_core else { return };
            let step = 4.0 / quantize_snap.get().max(1.0);
            let track_id = quantize_track.get();
            if track_id == 0 {
                return;
            }
            let strength = QUANTIZE_STRENGTHS[quantize_strength.get() as usize];
            if core.quantize_track_midi(track_id, step, strength) {
                republish_notes_from_engine(core, &quantize_notes);
            }
        });
        let strength_state = self.quantize_strength.clone();
        let strength_button = ButtonView::new(format!(
            "STR {}%",
            (QUANTIZE_STRENGTHS[strength_state.get() as usize] * 100.0) as u32
        ))
        .action_id("piano.quantize_strength")
        .secondary()
        .tooltip("Cycle the quantize strength (100 / 75 / 50 / 25%)")
        .on_press(move |_| {
            strength_state.set((strength_state.get() + 1) % 4);
        });
        piano_quantize_buttons.push(quantize_button.into());
        piano_quantize_buttons.push(strength_button.into());
        // Input-quantize toggle for transport MIDI recording: the
        // commit path in `transport_recording.rs` reads this cell
        // (and the strength cycler above) at stop time.
        let input_quantize_state = self.input_quantize_midi.clone();
        let input_quantize_on = self.input_quantize_midi.get();
        let input_quantize_button = ButtonView::new(if input_quantize_on {
            "IN Q ON"
        } else {
            "IN Q OFF"
        })
        .action_id("piano.input_quantize")
        .secondary()
        .tooltip("Quantize MIDI recording takes on commit (same undo step)")
        .on_press(move |_| {
            input_quantize_state.set(!input_quantize_on);
        });
        piano_quantize_buttons.push(input_quantize_button.into());
        let humanize_core = self.core.clone();
        let humanize_notes = self.piano_notes.clone();
        let humanize_track = self.piano_track.clone();
        let humanize_locked = self.arrange_locked.clone();
        let humanize_button = ButtonView::new("HUMANIZE")
            .action_id("piano.humanize")
            .secondary()
            .tooltip("Deterministic seeded timing/velocity jitter on this track's notes")
            .on_press(move |_| {
                if humanize_locked.get() {
                    return;
                }
                let Some(core) = &humanize_core else { return };
                let track_id = humanize_track.get();
                if track_id == 0 {
                    return;
                }
                if core.humanize_track_midi(track_id, 0.05, 20, 0x9E3779B97F4A7C15) {
                    republish_notes_from_engine(core, &humanize_notes);
                }
            });
        piano_feel_buttons.push(humanize_button.into());
        let swing_core = self.core.clone();
        let swing_notes = self.piano_notes.clone();
        let swing_track = self.piano_track.clone();
        let swing_snap = self.arrange_snap_division.clone();
        let swing_locked = self.arrange_locked.clone();
        let swing_button = ButtonView::new("SWING")
            .action_id("piano.swing")
            .secondary()
            .tooltip("Offset off-cell notes toward the next line (50% swing) on this track")
            .on_press(move |_| {
                if swing_locked.get() {
                    return;
                }
                let Some(core) = &swing_core else { return };
                let step = 4.0 / swing_snap.get().max(1.0);
                let track_id = swing_track.get();
                if track_id == 0 {
                    return;
                }
                if core.swing_track_midi(track_id, step, 0.5) {
                    republish_notes_from_engine(core, &swing_notes);
                }
            });
        piano_feel_buttons.push(swing_button.into());
        // Groove templates: cycle the selected template, apply it to the
        // selection (or the whole track), extract a new template from the
        // selection (or the whole track), and delete the selection. The
        // strength cycler above drives APPLY exactly like quantize.
        let groove_list = self.groove_templates.get();
        let groove_selected_id = self.groove_selected.get();
        let groove_label_name = groove_list
            .iter()
            .find(|groove| groove.id == groove_selected_id)
            .map(|groove| groove.name.clone())
            .unwrap_or_else(|| "NONE".to_owned());
        let groove_cycle_selected = self.groove_selected.clone();
        let groove_cycle_templates = self.groove_templates.clone();
        let groove_cycler = ButtonView::new(format!("GROOVE {groove_label_name}"))
            .action_id("piano.groove.cycle")
            .secondary()
            .tooltip("Cycle the selected groove template (NONE, then each template)")
            .on_press(move |_| {
                let ids: Vec<u32> = groove_cycle_templates
                    .get()
                    .iter()
                    .map(|groove| groove.id)
                    .collect();
                let next = match ids.iter().position(|id| *id == groove_cycle_selected.get()) {
                    Some(index) if index + 1 < ids.len() => ids[index + 1],
                    Some(_) => 0,
                    None => ids.first().copied().unwrap_or(0),
                };
                groove_cycle_selected.set(next);
            });
        groove_tool_buttons.push(groove_cycler.into());
        let groove_apply_disabled =
            groove_selected_id == 0 || groove_list.is_empty() || self.arrange_locked.get();
        let apply_groove_core = self.core.clone();
        let apply_groove_notes = self.piano_notes.clone();
        let apply_groove_track = self.piano_track.clone();
        let apply_groove_selected = self.selected_note.clone();
        let apply_groove_multi = self.selected_notes.clone();
        let apply_groove_locked = self.arrange_locked.clone();
        let apply_groove_strength = self.quantize_strength.clone();
        let apply_groove_id = self.groove_selected.clone();
        let apply_groove_templates = self.groove_templates.clone();
        let apply_groove_status = self.status.clone();
        let groove_apply_button = ButtonView::new("APPLY")
            .action_id("piano.groove_apply")
            .secondary()
            .disabled(groove_apply_disabled)
            .tooltip("Apply the selected groove to the selected notes (or this track)")
            .on_press(move |_| {
                if apply_groove_locked.get() {
                    return;
                }
                let Some(core) = &apply_groove_core else {
                    return;
                };
                let groove_id = apply_groove_id.get();
                if groove_id == 0 {
                    return;
                }
                let track_id = apply_groove_track.get();
                if track_id == 0 {
                    return;
                }
                let strength = QUANTIZE_STRENGTHS[apply_groove_strength.get() as usize];
                let notes = apply_groove_notes.get();
                let mut indexes = apply_groove_multi.get();
                if let Some(primary) = apply_groove_selected.get() {
                    if !indexes.contains(&primary) {
                        indexes.push(primary);
                    }
                }
                let mut range: Option<(f32, f32)> = None;
                for index in &indexes {
                    if let Some(note) = notes.get(*index).filter(|note| note.track_id == track_id) {
                        let start = note.start_beat;
                        let end = note.start_beat + note.length_beats.max(0.0);
                        range = Some(match range {
                            Some((range_start, range_end)) => {
                                (range_start.min(start), range_end.max(end))
                            }
                            None => (start, end),
                        });
                    }
                }
                let applied = match range {
                    Some((start, end)) if end > start => core.apply_groove_to_midi_range(
                        track_id,
                        core.beats_to_samples(f64::from(start.max(0.0))),
                        core.beats_to_samples(f64::from(end.max(0.0))),
                        groove_id,
                        strength,
                    ),
                    _ => core.apply_groove_to_track_midi(track_id, groove_id, strength),
                };
                let report_status = apply_groove_status.clone();
                if engine_checked(applied, "Apply groove", move |msg| {
                    report_status.set(msg);
                }) {
                    republish_notes_from_engine(core, &apply_groove_notes);
                    let name = apply_groove_templates
                        .get()
                        .iter()
                        .find(|groove| groove.id == groove_id)
                        .map(|groove| groove.name.clone())
                        .unwrap_or_else(|| groove_id.to_string());
                    apply_groove_status.set(format!("GROOVE APPLIED: {name}"));
                }
            });
        groove_tool_buttons.push(groove_apply_button.into());
        let extract_groove_core = self.core.clone();
        let extract_groove_notes = self.piano_notes.clone();
        let extract_groove_track = self.piano_track.clone();
        let extract_groove_selected_note = self.selected_note.clone();
        let extract_groove_multi = self.selected_notes.clone();
        let extract_groove_selected = self.groove_selected.clone();
        let extract_groove_templates = self.groove_templates.clone();
        let extract_groove_locked = self.arrange_locked.clone();
        let extract_groove_snap = self.arrange_snap_division.clone();
        let extract_groove_status = self.status.clone();
        let groove_extract_button = ButtonView::new("EXTRACT")
            .action_id("piano.groove_extract")
            .secondary()
            .disabled(self.arrange_locked.get())
            .tooltip("Extract a new groove template from the selected notes (or this track)")
            .on_press(move |_| {
                if extract_groove_locked.get() {
                    return;
                }
                let Some(core) = &extract_groove_core else {
                    return;
                };
                let track_id = extract_groove_track.get();
                if track_id == 0 {
                    return;
                }
                let notes = extract_groove_notes.get();
                let mut indexes = extract_groove_multi.get();
                if let Some(primary) = extract_groove_selected_note.get() {
                    if !indexes.contains(&primary) {
                        indexes.push(primary);
                    }
                }
                let mut range: Option<(f32, f32)> = None;
                for index in &indexes {
                    if let Some(note) = notes.get(*index).filter(|note| note.track_id == track_id) {
                        let start = note.start_beat;
                        let end = note.start_beat + note.length_beats.max(0.0);
                        range = Some(match range {
                            Some((range_start, range_end)) => {
                                (range_start.min(start), range_end.max(end))
                            }
                            None => (start, end),
                        });
                    }
                }
                let (start_sample, end_sample) = match range {
                    Some((start, end)) if end > start => (
                        core.beats_to_samples(f64::from(start.max(0.0))),
                        core.beats_to_samples(f64::from(end.max(0.0))),
                    ),
                    _ => (0, u64::MAX / 4),
                };
                let grid = 4.0 / extract_groove_snap.get().max(1.0);
                match core.extract_groove_from_midi(track_id, grid, start_sample, end_sample) {
                    Some(id) => {
                        extract_groove_selected.set(id);
                        let parsed = crate::ui_shared::arrange_model::try_parse_grooves(
                            &core.grooves_json(),
                        );
                        let name = parsed
                            .as_ref()
                            .and_then(|templates| {
                                templates
                                    .iter()
                                    .find(|groove| groove.id == id)
                                    .map(|groove| groove.name.clone())
                            })
                            .unwrap_or_else(|| id.to_string());
                        if let Some(templates) = parsed {
                            extract_groove_templates.set(templates);
                        }
                        extract_groove_status.set(format!("GROOVE EXTRACTED: {name}"));
                    }
                    None => {
                        let report_status = extract_groove_status.clone();
                        engine_checked(false, "Extract groove", move |msg| {
                            report_status.set(msg);
                        });
                    }
                }
            });
        groove_tool_buttons.push(groove_extract_button.into());
        let delete_groove_core = self.core.clone();
        let delete_groove_selected = self.groove_selected.clone();
        let delete_groove_templates = self.groove_templates.clone();
        let delete_groove_locked = self.arrange_locked.clone();
        let delete_groove_status = self.status.clone();
        let groove_delete_button = ButtonView::new("DEL")
            .action_id("piano.groove_delete")
            .secondary()
            .disabled(groove_apply_disabled)
            .tooltip("Delete the selected groove template")
            .on_press(move |_| {
                if delete_groove_locked.get() {
                    return;
                }
                let Some(core) = &delete_groove_core else {
                    return;
                };
                let groove_id = delete_groove_selected.get();
                if groove_id == 0 {
                    return;
                }
                let name = delete_groove_templates
                    .get()
                    .iter()
                    .find(|groove| groove.id == groove_id)
                    .map(|groove| groove.name.clone())
                    .unwrap_or_else(|| groove_id.to_string());
                let report_status = delete_groove_status.clone();
                if engine_checked(core.delete_groove(groove_id), "Delete groove", move |msg| {
                    report_status.set(msg);
                }) {
                    if delete_groove_selected.get() == groove_id {
                        delete_groove_selected.set(0);
                    }
                    if let Some(templates) =
                        crate::ui_shared::arrange_model::try_parse_grooves(&core.grooves_json())
                    {
                        delete_groove_templates.set(templates);
                    }
                    delete_groove_status.set(format!("GROOVE DELETED: {name}"));
                }
            });
        groove_tool_buttons.push(groove_delete_button.into());
        // Selection-scoped edits through the UI note-contract replace (one
        // undo entry per press): Q-SEL snaps only the selected note's
        // start, TR- / TR+ transpose it by a semitone. The engine-wide
        // transforms above stay the track-level tools.
        let qsel_core = self.core.clone();
        let qsel_notes = self.piano_notes.clone();
        let qsel_selected = self.selected_note.clone();
        let qsel_track = self.piano_track.clone();
        let qsel_snap = self.arrange_snap_division.clone();
        let qsel_button = ButtonView::new("Q-SEL")
            .action_id("piano.quantize_selection")
            .secondary()
            .tooltip("Snap the selected note's start to the grid (one undo entry)")
            .on_press(move |_| {
                let Some(index) = qsel_selected.get() else {
                    return;
                };
                let Some(core) = &qsel_core else { return };
                let track_id = qsel_track.get();
                if track_id == 0 {
                    return;
                }
                let mut notes = qsel_notes.get();
                let Some(note) = notes.get_mut(index) else {
                    return;
                };
                if note.track_id != track_id {
                    return;
                }
                let step = 4.0 / f64::from(qsel_snap.get().max(1.0));
                note.start_beat = ((f64::from(note.start_beat) / step).round() * step) as f32;
                replace_notes(core, &qsel_notes, notes, None);
            });
        piano_quantize_buttons.push(qsel_button.into());
        // Scale Assistant snap: selected notes move to the nearest
        // pitch in the project tonal scale through the UI note-contract
        // replace (one undo entry per press). In-scale notes stay put,
        // equidistant neighbours prefer the lower pitch.
        let snap_core = self.core.clone();
        let snap_notes = self.piano_notes.clone();
        let snap_selected = self.selected_note.clone();
        let snap_multi = self.selected_notes.clone();
        let snap_track = self.piano_track.clone();
        let snap_locked = self.arrange_locked.clone();
        let snap_status = self.status.clone();
        let snap_button = ButtonView::new("SNAP TO SCALE")
            .action_id("piano.snap_to_scale")
            .secondary()
            .content(View::Text("SNAP".to_owned()).font_size(11))
            .tooltip(
                "Snap selected notes to the nearest pitch in the project scale (one undo entry)",
            )
            .on_press(move |_| {
                if snap_locked.get() {
                    snap_status.set("SCALE SNAP: ARRANGE LOCKED".to_owned());
                    return;
                }
                let Some(core) = &snap_core else { return };
                let track_id = snap_track.get();
                if track_id == 0 {
                    snap_status.set("SCALE SNAP: NO TRACK".to_owned());
                    return;
                }
                let mut selection: Vec<usize> = snap_multi.get();
                if let Some(primary) = snap_selected.get() {
                    if !selection.contains(&primary) {
                        selection.push(primary);
                    }
                }
                let mut notes = snap_notes.get();
                let mut changed = 0usize;
                let mut selected_count = 0usize;
                for index in selection {
                    let Some(note) = notes.get_mut(index) else {
                        continue;
                    };
                    if note.track_id != track_id {
                        continue;
                    }
                    selected_count += 1;
                    let snapped = core
                        .nearest_tonal_scale_pitch(i32::from(note.pitch))
                        .clamp(0, 127) as u8;
                    if snapped != note.pitch {
                        note.pitch = snapped;
                        changed += 1;
                    }
                }
                if selected_count == 0 {
                    snap_status.set("SCALE SNAP: NO SELECTION".to_owned());
                    return;
                }
                if changed == 0 {
                    snap_status.set("SCALE SNAP: ALL IN SCALE".to_owned());
                    return;
                }
                if replace_notes(core, &snap_notes, notes, None) {
                    snap_status.set(format!("SCALE SNAP: {changed} NOTES"));
                } else {
                    snap_status.set("SCALE SNAP FAILED".to_owned());
                }
            });
        piano_quantize_buttons.push(snap_button.into());
    include!("piano_selector_legato.rs")
    }

}
