//! View cards for the AmeUI shell.
use crate::ameui::*;

/// Width-aware piano tool-row count: below 1315px the two-row split
/// still overflows row one at 900px (labels ellipsize to `Q…`,
/// `HUMA…`), so compact widths get three tool rows; at or above
/// 1315px the historical two-row layout is unchanged.
fn piano_tool_row_count(viewport_width: u32) -> usize {
    if viewport_width < 1315 {
        3
    } else {
        2
    }
}

/// Split `buttons` into at most `rows` sequential chunks of
/// `ceil(len / rows)` items (the last chunk may be short), preserving
/// order. Pure so the row balance can be pinned without a harness.
fn tool_row_chunks(mut buttons: Vec<View>, rows: usize) -> Vec<Vec<View>> {
    if buttons.is_empty() {
        return Vec::new();
    }
    let chunk_size = buttons.len().div_ceil(rows.max(1));
    let mut chunks = Vec::new();
    while !buttons.is_empty() {
        let take = chunk_size.min(buttons.len());
        chunks.push(buttons.drain(..take).collect());
    }
    chunks
}

impl HirariAmeApp {
    pub(crate) fn piano_selector_view(&self) -> View {
        let tracks = self.tracks.get();
        // Piano roll (read-only for now): track picker + note canvas.
        let piano_track = self.piano_track.get();
        let mut track_buttons: Vec<View> = vec![icon("piano"), View::Text("PIANO ROLL".to_owned())];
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
        let drum_button = ButtonView::new(if drum_on { "PIANO" } else { "DRUM" })
            .action_id("piano.drum_mode")
            .secondary()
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
            piano_tool_buttons.push(lane_button.into());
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
        piano_tool_buttons.push(expr_parameter_button.into());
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
        piano_tool_buttons.push(convert_expr_button.into());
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
        piano_tool_buttons.push(clear_lane_button.into());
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
            "Q{}",
            (QUANTIZE_STRENGTHS[strength_state.get() as usize] * 100.0) as u32
        ))
        .action_id("piano.quantize_strength")
        .secondary()
        .tooltip("Cycle the quantize strength (100 / 75 / 50 / 25%)")
        .on_press(move |_| {
            strength_state.set((strength_state.get() + 1) % 4);
        });
        piano_tool_buttons.push(strength_button.into());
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
        piano_tool_buttons.push(input_quantize_button.into());
        piano_tool_buttons.push(quantize_button.into());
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
        piano_tool_buttons.push(humanize_button.into());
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
        piano_tool_buttons.push(swing_button.into());
        // Inline insertion point for the groove group, used to restore
        // the exact wide-viewport placement.
        let groove_insert_at = piano_tool_buttons.len();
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
        piano_tool_buttons.push(qsel_button.into());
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
        piano_tool_buttons.push(snap_button.into());
        // LEGATO is the selection-scoped sibling of Q-SEL: it runs the
        // engine's sample-accurate editor transform on the effective
        // selection (primary plus Shift extras, as indexes into the
        // canonical note mirror) inside one native undo entry, then
        // republishes the canonical notes — no UI-side replace. The
        // engine extends each selected note to the next same-pitch
        // note on the piano track; the last same-pitch note and
        // already-legato notes are unchanged there.
        let legato_core = self.core.clone();
        let legato_notes = self.piano_notes.clone();
        let legato_selected = self.selected_note.clone();
        let legato_multi = self.selected_notes.clone();
        let legato_track = self.piano_track.clone();
        let legato_locked = self.arrange_locked.clone();
        let legato_status = self.status.clone();
        let legato_feedback = self.transport_feedback.clone();
        let legato_button = ButtonView::new("LEGATO")
            .action_id("piano.legato_selection")
            .secondary()
            .tooltip(
                "Extend selected notes to the next same-pitch note on this track (J; one undo entry)",
            )
            .on_press(move |_| {
                if legato_locked.get() {
                    let report_status = legato_status.clone();
                    let _ = engine_checked(false, "Legato", move |msg| {
                        report_status.set(msg);
                    });
                    return;
                }
                let Some(core) = &legato_core else { return };
                let track_id = legato_track.get();
                if track_id == 0 {
                    return;
                }
                let mut indexes = legato_multi.get();
                if let Some(primary) = legato_selected.get() {
                    if !indexes.contains(&primary) {
                        indexes.push(primary);
                    }
                }
                indexes.sort_unstable();
                indexes.dedup();
                if indexes.is_empty() {
                    legato_feedback.set(Some("No note selected".to_owned()));
                    return;
                }
                let report_status = legato_status.clone();
                if engine_checked(
                    core.legato_selected_notes(track_id, &indexes),
                    "Legato",
                    move |msg| {
                        report_status.set(msg);
                    },
                ) {
                    republish_notes_from_engine(core, &legato_notes);
                    legato_status.set("LEGATO APPLIED".to_owned());
                }
            });
        piano_tool_buttons.push(legato_button.into());
        // SPLIT cuts the effective selection (primary plus Shift
        // extras, like LEGATO/DELETE) at the playhead: every selected
        // note on this track spanning the playhead becomes two notes
        // (see `split_notes_at_beat` in draw_piano). The selection is
        // global indexes into the whole note list and survives track
        // switches, so selected notes on OTHER tracks are skipped by
        // the cut — reported in the status line, never silently
        // passed over — and their selection is retained (relocated
        // by value in the republished list on a landed split, so the
        // user can switch back and split them there). The playhead
        // line already drawn in the roll is the live preview of the
        // cut; the commit is the shared `replace_notes` whole-list
        // replace `commit_piano_edit` ends with — one undo
        // transaction for the whole split. A cut outside every
        // selected note on this track refuses without a replace, so
        // no empty undo entry is minted, and a refused replace
        // surfaces feedback and retains the selection untouched;
        // only a landed split consumes the notes it cut.
        let split_core = self.core.clone();
        let split_notes = self.piano_notes.clone();
        let split_selected = self.selected_note.clone();
        let split_multi = self.selected_notes.clone();
        let split_track = self.piano_track.clone();
        let split_locked = self.arrange_locked.clone();
        let split_playhead = self.playhead_beats.clone();
        let split_status = self.status.clone();
        let split_feedback = self.transport_feedback.clone();
        let split_button = ButtonView::new("SPLIT")
            // The ButtonView wrapper swaps conventional labels for
            // icon-only content ("split" matched the SPLIT label, the
            // ADD MARKER precedent in markers_card), so override the
            // content with the centered label text.
            .content(ame_kit::button_glyph(View::Text("SPLIT".to_owned())))
            .action_id("piano.split_selection")
            .secondary()
            .tooltip(
                "Split the selected note(s) on this track at the playhead (Ctrl+E; one undo entry)",
            )
            .on_press(move |_| {
                if split_locked.get() {
                    let report_status = split_status.clone();
                    let _ = engine_checked(false, "Split note", move |msg| {
                        report_status.set(msg);
                    });
                    return;
                }
                let Some(core) = &split_core else { return };
                let track_id = split_track.get();
                if track_id == 0 {
                    return;
                }
                let mut indexes = split_multi.get();
                if let Some(primary) = split_selected.get() {
                    if !indexes.contains(&primary) {
                        indexes.push(primary);
                    }
                }
                indexes.sort_unstable();
                indexes.dedup();
                if indexes.is_empty() {
                    split_feedback.set(Some("No note selected".to_owned()));
                    return;
                }
                let split_beat = split_playhead.get() as f32;
                let notes = split_notes.get();
                // Selected notes on other tracks never split here:
                // count them up front so every outcome below can
                // report them instead of silently passing them over.
                let skipped_other_track =
                    crate::ameui::shell::draw_piano::selected_other_track_indexes(
                        &notes, track_id, &indexes,
                    );
                let skipped_note = skipped_other_track.len();
                let Some(outcome) = crate::ameui::shell::draw_piano::split_notes_at_beat_detailed(
                    &notes, track_id, &indexes, split_beat,
                ) else {
                    let has_current_selected = indexes.iter().any(|index| {
                        notes
                            .get(*index)
                            .is_some_and(|note| note.track_id == track_id)
                    });
                    let message = if skipped_note == 0 {
                        "Playhead not inside selected note".to_owned()
                    } else if has_current_selected {
                        format!(
                            "Playhead not inside selected note; \
                             {skipped_note} selected on other tracks skipped"
                        )
                    } else {
                        format!(
                            "No selected note on this track; \
                             {skipped_note} selected on other tracks skipped"
                        )
                    };
                    split_feedback.set(Some(message));
                    return;
                };
                let split_count = outcome.split_indexes.len();
                let primary_before = split_selected.get();
                // Selected notes the cut did not consume (other-track
                // skips and on-track notes the playhead misses) keep
                // their selection; locate them by value after the
                // republish, which re-sorts the list.
                let retained_indexes: Vec<usize> = indexes
                    .iter()
                    .copied()
                    .filter(|index| *index < notes.len() && !outcome.split_indexes.contains(index))
                    .collect();
                let retained_expected: Vec<PianoNote> = retained_indexes
                    .iter()
                    .map(|index| notes[*index].clone())
                    .collect();
                // Surface replace failures through the feedback slot
                // (the `HirariAmeApp::replace_notes` precedent): a
                // plain refusal leaves the slot unchanged, so it gets
                // the generic message below; undo commit/abort
                // failures already reported specifically there.
                let feedback_before = split_feedback.get();
                let applied =
                    replace_notes(core, &split_notes, outcome.notes, Some(&split_feedback));
                // An undo-commit failure still landed the split in
                // the engine (its specific feedback says so), so it
                // consumes selections like a success minus the status
                // line; a plain refusal retains everything.
                let undo_commit_failed = !applied
                    && split_feedback.get() != feedback_before
                    && split_feedback
                        .get()
                        .is_some_and(|msg| msg.contains("applied but undo commit FAILED"));
                if !applied && !undo_commit_failed {
                    if split_feedback.get() == feedback_before {
                        let message = if skipped_note == 0 {
                            "Split note FAILED".to_owned()
                        } else {
                            format!(
                                "Split note FAILED; \
                                 {skipped_note} selected on other tracks skipped"
                            )
                        };
                        split_feedback.set(Some(message));
                    }
                    return;
                }
                let republished = split_notes.get();
                // Exclude the halves this cut minted from the claim
                // pool: a retained note at the cut can match a second
                // half by value and must not be claimed by it.
                let located =
                    crate::ameui::shell::draw_piano::locate_notes_by_value_excluding_split_produced(
                        &republished,
                        &retained_expected,
                        &outcome.split_produced_notes,
                    );
                let new_primary = primary_before.and_then(|primary| {
                    retained_indexes
                        .iter()
                        .position(|index| *index == primary)
                        .and_then(|position| located[position])
                });
                let retained_new: Vec<usize> = located
                    .into_iter()
                    .flatten()
                    .filter(|index| Some(*index) != new_primary)
                    .collect();
                split_selected.set(new_primary);
                split_multi.set(retained_new);
                if applied {
                    if skipped_note == 0 {
                        split_status.set(format!(
                            "NOTE SPLIT AT {split_beat:.2} BEATS: {split_count} NOTES"
                        ));
                    } else {
                        split_status.set(format!(
                            "NOTE SPLIT AT {split_beat:.2} BEATS: {split_count} NOTES; \
                             {skipped_note} SELECTED ON OTHER TRACKS SKIPPED"
                        ));
                    }
                }
            });
        piano_tool_buttons.push(split_button.into());
        for (label, delta) in [("TR-", -1), ("TR+", 1)] {
            let transpose_core = self.core.clone();
            let transpose_notes = self.piano_notes.clone();
            let transpose_selected = self.selected_note.clone();
            let transpose_track = self.piano_track.clone();
            let button = ButtonView::new(label)
                .action_id(format!("piano.transpose.{label}"))
                .secondary()
                .tooltip("Transpose the selected note by one semitone")
                .on_press(move |_| {
                    let Some(index) = transpose_selected.get() else {
                        return;
                    };
                    let Some(core) = &transpose_core else { return };
                    let track_id = transpose_track.get();
                    if track_id == 0 {
                        return;
                    }
                    let mut notes = transpose_notes.get();
                    let Some(note) = notes.get_mut(index) else {
                        return;
                    };
                    if note.track_id != track_id {
                        return;
                    }
                    note.pitch = note.pitch.saturating_add_signed(delta).clamp(1, 127);
                    replace_notes(core, &transpose_notes, notes, None);
                });
            piano_tool_buttons.push(button.into());
        }
        for (label, delta) in [("VEL-", -1), ("VEL+", 1)] {
            let velocity_core = self.core.clone();
            let velocity_notes = self.piano_notes.clone();
            let velocity_selected = self.selected_note.clone();
            let velocity_locked = self.arrange_locked.clone();
            let button = ButtonView::new(label)
                .action_id(format!("piano.velocity.{label}"))
                .secondary()
                .on_press(move |_| {
                    if velocity_locked.get() {
                        return;
                    }
                    let Some(core) = &velocity_core else { return };
                    let Some(index) = velocity_selected.get() else {
                        return;
                    };
                    let mut notes = velocity_notes.get();
                    let Some(note) = notes.get_mut(index) else {
                        return;
                    };
                    note.velocity = (i32::from(note.velocity) + delta).clamp(1, 127) as u8;
                    replace_notes(core, &velocity_notes, notes, None);
                });
            piano_tool_buttons.push(button.into());
        }
        // Notation voice assign (batch 455): V1..V4 set the notation
        // voice field (batch 453) on the effective selection — the
        // same whole-list replace as SPLIT, one undo entry, with
        // other-track selections skipped and reported. The notation
        // header carries the same four buttons over the same
        // selection (`assign_voice_to_selected_notes` in draw_piano).
        for voice in 0..4u8 {
            let voice_core = self.core.clone();
            let voice_notes = self.piano_notes.clone();
            let voice_selected = self.selected_note.clone();
            let voice_multi = self.selected_notes.clone();
            let voice_track = self.piano_track.clone();
            let voice_locked = self.arrange_locked.clone();
            let voice_feedback = self.transport_feedback.clone();
            let voice_status = self.status.clone();
            let button = ButtonView::new(format!("V{}", voice + 1))
                .action_id(format!("piano.assign_voice.{}", voice + 1))
                .secondary()
                .tooltip("Assign the selected note(s) on this track to this notation voice (one undo entry)")
                .on_press(move |_| {
                    let Some(core) = &voice_core else { return };
                    crate::ameui::shell::draw_piano::assign_voice_to_selected_notes(
                        core,
                        &voice_notes,
                        &voice_selected,
                        &voice_multi,
                        &voice_track,
                        &voice_locked,
                        &voice_feedback,
                        &voice_status,
                        voice,
                    );
                });
            piano_tool_buttons.push(button.into());
        }
        // Grace toggle (batch 456): marks the effective selection
        // as grace notes (small slashed heads in notation, never
        // beamed); pressing again with all-grace selected clears.
        // One undo entry, same selection semantics as V1..V4.
        {
            let grace_core = self.core.clone();
            let grace_notes = self.piano_notes.clone();
            let grace_selected = self.selected_note.clone();
            let grace_multi = self.selected_notes.clone();
            let grace_track = self.piano_track.clone();
            let grace_locked = self.arrange_locked.clone();
            let grace_feedback = self.transport_feedback.clone();
            let grace_status = self.status.clone();
            let grace_button = ButtonView::new("GRACE")
                .action_id("piano.toggle_grace")
                .secondary()
                .tooltip("Mark the selected note(s) on this track as grace notes (press again to clear; one undo entry)")
                .on_press(move |_| {
                    let Some(core) = &grace_core else { return };
                    crate::ameui::shell::draw_piano::toggle_grace_on_selected_notes(
                        core,
                        &grace_notes,
                        &grace_selected,
                        &grace_multi,
                        &grace_track,
                        &grace_locked,
                        &grace_feedback,
                        &grace_status,
                    );
                });
            piano_tool_buttons.push(grace_button.into());
        }
        // Repeat cycle (batch 471): advances the selected notes'
        // playback repeat count through 1/2/3/4/8/16 (the packed
        // snapshot expands strikes at publish; see
        // midi_note_playback_strikes in the core). One undo entry.
        {
            let repeat_core = self.core.clone();
            let repeat_notes = self.piano_notes.clone();
            let repeat_selected = self.selected_note.clone();
            let repeat_multi = self.selected_notes.clone();
            let repeat_track = self.piano_track.clone();
            let repeat_locked = self.arrange_locked.clone();
            let repeat_feedback = self.transport_feedback.clone();
            let repeat_status = self.status.clone();
            let repeat_button = ButtonView::new("REPEAT")
                .action_id("piano.repeat_cycle")
                .secondary()
                .tooltip("Cycle the selected note(s) playback repeat count 1/2/3/4/8/16 (one undo entry)")
                .on_press(move |_| {
                    let Some(core) = &repeat_core else { return };
                    if repeat_locked.get() {
                        repeat_feedback
                            .set(Some("Arrange locked: repeat assign refused".to_owned()));
                        return;
                    }
                    let track_id = repeat_track.get();
                    if track_id == 0 {
                        return;
                    }
                    let mut indexes = repeat_multi.get();
                    if let Some(primary) = repeat_selected.get() {
                        if !indexes.contains(&primary) {
                            indexes.push(primary);
                        }
                    }
                    indexes.sort_unstable();
                    indexes.dedup();
                    if indexes.is_empty() {
                        repeat_feedback.set(Some("No note selected".to_owned()));
                        return;
                    }
                    let notes = repeat_notes.get();
                    let skipped_note = crate::ameui::shell::draw_piano::selected_other_track_indexes(
                        &notes, track_id, &indexes,
                    )
                    .len();
                    let current_max = indexes
                        .iter()
                        .filter_map(|index| notes.get(*index))
                        .filter(|note| note.track_id == track_id)
                        .map(|note| note.repeat_count)
                        .max();
                    let Some(current_max) = current_max else {
                        repeat_feedback.set(Some(format!(
                            "No selected note on this track; \
                             {skipped_note} selected on other tracks skipped"
                        )));
                        return;
                    };
                    let target = crate::ameui::shell::draw_piano::next_repeat_count(current_max);
                    let Some(outcome) = crate::ameui::shell::draw_piano::set_repeat_on_selection(
                        &notes, track_id, &indexes, target,
                    ) else {
                        repeat_feedback.set(Some(format!(
                            "Selected notes already at repeat x{target}"
                        )));
                        return;
                    };
                    let changed_count = outcome.changed_indexes.len();
                    let primary_before = repeat_selected.get();
                    let retained_indexes: Vec<usize> = indexes
                        .iter()
                        .copied()
                        .filter(|index| *index < notes.len())
                        .collect();
                    let retained_expected: Vec<PianoNote> = retained_indexes
                        .iter()
                        .map(|index| outcome.notes[*index].clone())
                        .collect();
                    let applied =
                        replace_notes(core, &repeat_notes, outcome.notes, Some(&repeat_feedback));
                    if !applied {
                        return;
                    }
                    let republished = repeat_notes.get();
                    let located =
                        crate::ameui::shell::draw_piano::locate_notes_by_value(
                            &republished,
                            &retained_expected,
                        );
                    let new_primary = primary_before.and_then(|primary| {
                        retained_indexes
                            .iter()
                            .position(|index| *index == primary)
                            .and_then(|position| located[position])
                    });
                    let retained_new: Vec<usize> = located
                        .into_iter()
                        .flatten()
                        .filter(|index| Some(*index) != new_primary)
                        .collect();
                    repeat_selected.set(new_primary);
                    repeat_multi.set(retained_new);
                    repeat_status.set(if skipped_note == 0 {
                        format!("REPEAT x{target} ON {changed_count} NOTES")
                    } else {
                        format!(
                            "REPEAT x{target} ON {changed_count} NOTES; \
                             {skipped_note} SELECTED ON OTHER TRACKS SKIPPED"
                        )
                    });
                });
            piano_tool_buttons.push(repeat_button.into());
        }
        // Stem override cycle (batch 479): auto -> up -> down ->
        // auto on the effective selection (notation authorship;
        // beamed/chord stems keep their group rules). One undo.
        {
            let stem_core = self.core.clone();
            let stem_notes = self.piano_notes.clone();
            let stem_selected = self.selected_note.clone();
            let stem_multi = self.selected_notes.clone();
            let stem_track = self.piano_track.clone();
            let stem_locked = self.arrange_locked.clone();
            let stem_feedback = self.transport_feedback.clone();
            let stem_status = self.status.clone();
            let stem_button = ButtonView::new("STEM")
                .action_id("piano.stem_cycle")
                .secondary()
                .tooltip("Cycle stem direction override for the selected note(s): auto/up/down (one undo entry)")
                .on_press(move |_| {
                    let Some(core) = &stem_core else { return };
                    crate::ameui::shell::draw_piano::cycle_stem_override_on_selected_notes(
                        core,
                        &stem_notes,
                        &stem_selected,
                        &stem_multi,
                        &stem_track,
                        &stem_locked,
                        &stem_feedback,
                        &stem_status,
                    );
                });
            piano_tool_buttons.push(stem_button.into());
        }
        // Fermata toggle (batch 495): marks the effective
        // selection with fermata holds (press again to clear).
        {
            let fermata_core = self.core.clone();
            let fermata_notes = self.piano_notes.clone();
            let fermata_selected = self.selected_note.clone();
            let fermata_multi = self.selected_notes.clone();
            let fermata_track = self.piano_track.clone();
            let fermata_locked = self.arrange_locked.clone();
            let fermata_feedback = self.transport_feedback.clone();
            let fermata_status = self.status.clone();
            let fermata_button = ButtonView::new("FERMATA")
                .action_id("piano.toggle_fermata")
                .secondary()
                .tooltip("Mark the selected note(s) on this track with fermata holds (press again to clear; one undo entry)")
                .on_press(move |_| {
                    let Some(core) = &fermata_core else { return };
                    crate::ameui::shell::draw_piano::toggle_fermata_on_selected_notes(
                        core,
                        &fermata_notes,
                        &fermata_selected,
                        &fermata_multi,
                        &fermata_track,
                        &fermata_locked,
                        &fermata_feedback,
                        &fermata_status,
                    );
                });
            piano_tool_buttons.push(fermata_button.into());
        }
        // Volta ending toggles (batch 566): mark the selected
        // note(s) as the start of the 1st/2nd ending.
        for (volta_ending, volta_label, volta_action) in [
            (1u8, "1ST END", "piano.toggle_volta1"),
            (2u8, "2ND END", "piano.toggle_volta2"),
        ] {
            let volta_core = self.core.clone();
            let volta_notes = self.piano_notes.clone();
            let volta_selected = self.selected_note.clone();
            let volta_multi = self.selected_notes.clone();
            let volta_track = self.piano_track.clone();
            let volta_locked = self.arrange_locked.clone();
            let volta_feedback = self.transport_feedback.clone();
            let volta_status = self.status.clone();
            let volta_button = ButtonView::new(volta_label)
                .action_id(volta_action)
                .secondary()
                .tooltip("Mark the selected note(s) on this track as the start of this numbered ending (press again to clear; one undo entry)")
                .on_press(move |_| {
                    let Some(core) = &volta_core else { return };
                    crate::ameui::shell::draw_piano::toggle_volta_on_selected_notes(
                        core,
                        &volta_notes,
                        &volta_selected,
                        &volta_multi,
                        &volta_track,
                        &volta_locked,
                        &volta_feedback,
                        &volta_status,
                        volta_ending,
                    );
                });
            piano_tool_buttons.push(volta_button.into());
        }
        // Slur toggle (batch 496): pairs the selection's first
        // and last notes (press again to clear both flags).
        {
            let slur_core = self.core.clone();
            let slur_notes = self.piano_notes.clone();
            let slur_selected = self.selected_note.clone();
            let slur_multi = self.selected_notes.clone();
            let slur_track = self.piano_track.clone();
            let slur_locked = self.arrange_locked.clone();
            let slur_feedback = self.transport_feedback.clone();
            let slur_status = self.status.clone();
            let slur_button = ButtonView::new("SLUR")
                .action_id("piano.toggle_slur")
                .secondary()
                .tooltip("Toggle a slur over the selected note(s) on this track (one undo entry)")
                .on_press(move |_| {
                    let Some(core) = &slur_core else { return };
                    crate::ameui::shell::draw_piano::toggle_slur_on_selected_notes(
                        core,
                        &slur_notes,
                        &slur_selected,
                        &slur_multi,
                        &slur_track,
                        &slur_locked,
                        &slur_feedback,
                        &slur_status,
                    );
                });
            piano_tool_buttons.push(slur_button.into());
        }
        // Hairpin toggles (batch 498): spans from the selection's
        // first to its last note (press again to clear).
        for (label, action, crescendo) in [
            ("CRESC", "piano.toggle_cresc", true),
            ("DECRESC", "piano.toggle_decresc", false),
        ] {
            let hairpin_core = self.core.clone();
            let hairpin_notes = self.piano_notes.clone();
            let hairpin_selected = self.selected_note.clone();
            let hairpin_multi = self.selected_notes.clone();
            let hairpin_track = self.piano_track.clone();
            let hairpin_locked = self.arrange_locked.clone();
            let hairpin_feedback = self.transport_feedback.clone();
            let hairpin_status = self.status.clone();
            let direction = if crescendo {
                "crescendo"
            } else {
                "decrescendo"
            };
            let hairpin_button = ButtonView::new(label)
                .action_id(action)
                .secondary()
                .tooltip(&format!(
                    "Toggle a {direction} hairpin over the selected notes on this track (one undo entry)"
                ))
                .on_press(move |_| {
                    let Some(core) = &hairpin_core else { return };
                    crate::ameui::shell::draw_piano::toggle_hairpin_on_selected_notes(
                        core,
                        &hairpin_notes,
                        &hairpin_selected,
                        &hairpin_multi,
                        &hairpin_track,
                        &hairpin_locked,
                        &hairpin_feedback,
                        &hairpin_status,
                        crescendo,
                    );
                });
            piano_tool_buttons.push(hairpin_button.into());
        }
        // Breath-mark toggle (batch 499): marks the effective
        // selection (press again to clear).
        {
            let breath_core = self.core.clone();
            let breath_notes = self.piano_notes.clone();
            let breath_selected = self.selected_note.clone();
            let breath_multi = self.selected_notes.clone();
            let breath_track = self.piano_track.clone();
            let breath_locked = self.arrange_locked.clone();
            let breath_feedback = self.transport_feedback.clone();
            let breath_status = self.status.clone();
            let breath_button = ButtonView::new("BREATH")
                .action_id("piano.toggle_breath")
                .secondary()
                .tooltip("Mark the selected note(s) on this track with breath marks (press again to clear; one undo entry)")
                .on_press(move |_| {
                    let Some(core) = &breath_core else { return };
                    crate::ameui::shell::draw_piano::toggle_breath_on_selected_notes(
                        core,
                        &breath_notes,
                        &breath_selected,
                        &breath_multi,
                        &breath_track,
                        &breath_locked,
                        &breath_feedback,
                        &breath_status,
                    );
                });
            piano_tool_buttons.push(breath_button.into());
        }
        // Ornament cycler (batch 511): none -> trill -> turn ->
        // inverted turn -> mordent -> inverted mordent -> none.
        {
            let ornament_core = self.core.clone();
            let ornament_notes = self.piano_notes.clone();
            let ornament_selected = self.selected_note.clone();
            let ornament_multi = self.selected_notes.clone();
            let ornament_track = self.piano_track.clone();
            let ornament_locked = self.arrange_locked.clone();
            let ornament_feedback = self.transport_feedback.clone();
            let ornament_status = self.status.clone();
            let ornament_button = ButtonView::new("ORNAMENT")
                .action_id("piano.cycle_ornament")
                .secondary()
                .tooltip("Cycle the ornament on the selected note(s) on this track: none, trill, turn, inverted turn, mordent, inverted mordent (one undo entry)")
                .on_press(move |_| {
                    let Some(core) = &ornament_core else { return };
                    crate::ameui::shell::draw_piano::cycle_ornament_on_selected_notes(
                        core,
                        &ornament_notes,
                        &ornament_selected,
                        &ornament_multi,
                        &ornament_track,
                        &ornament_locked,
                        &ornament_feedback,
                        &ornament_status,
                    );
                });
            piano_tool_buttons.push(ornament_button.into());
        }
        // Arpeggio toggle (batch 514): marks the effective
        // selection (press again to clear).
        {
            let arpeggio_core = self.core.clone();
            let arpeggio_notes = self.piano_notes.clone();
            let arpeggio_selected = self.selected_note.clone();
            let arpeggio_multi = self.selected_notes.clone();
            let arpeggio_track = self.piano_track.clone();
            let arpeggio_locked = self.arrange_locked.clone();
            let arpeggio_feedback = self.transport_feedback.clone();
            let arpeggio_status = self.status.clone();
            let arpeggio_button = ButtonView::new("ARPEGGIO")
                .action_id("piano.toggle_arpeggio")
                .secondary()
                .tooltip("Mark the selected note(s) on this track with an arpeggio line (press again to clear; one undo entry)")
                .on_press(move |_| {
                    let Some(core) = &arpeggio_core else { return };
                    crate::ameui::shell::draw_piano::toggle_arpeggio_on_selected_notes(
                        core,
                        &arpeggio_notes,
                        &arpeggio_selected,
                        &arpeggio_multi,
                        &arpeggio_track,
                        &arpeggio_locked,
                        &arpeggio_feedback,
                        &arpeggio_status,
                    );
                });
            piano_tool_buttons.push(arpeggio_button.into());
        }
        // Tremolo cycler (batch 516): none -> 1 -> 2 -> 3 slashes.
        {
            let tremolo_core = self.core.clone();
            let tremolo_notes = self.piano_notes.clone();
            let tremolo_selected = self.selected_note.clone();
            let tremolo_multi = self.selected_notes.clone();
            let tremolo_track = self.piano_track.clone();
            let tremolo_locked = self.arrange_locked.clone();
            let tremolo_feedback = self.transport_feedback.clone();
            let tremolo_status = self.status.clone();
            let tremolo_button = ButtonView::new("TREMOLO")
                .action_id("piano.cycle_tremolo")
                .secondary()
                .tooltip("Cycle the tremolo slashes on the selected note(s) on this track: none, 1, 2, 3 (one undo entry)")
                .on_press(move |_| {
                    let Some(core) = &tremolo_core else { return };
                    crate::ameui::shell::draw_piano::cycle_tremolo_on_selected_notes(
                        core,
                        &tremolo_notes,
                        &tremolo_selected,
                        &tremolo_multi,
                        &tremolo_track,
                        &tremolo_locked,
                        &tremolo_feedback,
                        &tremolo_status,
                    );
                });
            piano_tool_buttons.push(tremolo_button.into());
        }
        // Glissando toggle (batch 517): pairs the selection's
        // first and last notes (press again to clear both flags).
        {
            let gliss_core = self.core.clone();
            let gliss_notes = self.piano_notes.clone();
            let gliss_selected = self.selected_note.clone();
            let gliss_multi = self.selected_notes.clone();
            let gliss_track = self.piano_track.clone();
            let gliss_locked = self.arrange_locked.clone();
            let gliss_feedback = self.transport_feedback.clone();
            let gliss_status = self.status.clone();
            let gliss_button = ButtonView::new("GLISS")
                .action_id("piano.toggle_gliss")
                .secondary()
                .tooltip("Toggle a glissando from the first to the last selected note on this track (one undo entry)")
                .on_press(move |_| {
                    let Some(core) = &gliss_core else { return };
                    crate::ameui::shell::draw_piano::toggle_gliss_on_selected_notes(
                        core,
                        &gliss_notes,
                        &gliss_selected,
                        &gliss_multi,
                        &gliss_track,
                        &gliss_locked,
                        &gliss_feedback,
                        &gliss_status,
                    );
                });
            piano_tool_buttons.push(gliss_button.into());
        }
        // Cue toggle (batch 518): smaller heads on the
        // effective selection (press again to clear).
        {
            let cue_core = self.core.clone();
            let cue_notes = self.piano_notes.clone();
            let cue_selected = self.selected_note.clone();
            let cue_multi = self.selected_notes.clone();
            let cue_track = self.piano_track.clone();
            let cue_locked = self.arrange_locked.clone();
            let cue_feedback = self.transport_feedback.clone();
            let cue_status = self.status.clone();
            let cue_button = ButtonView::new("CUE")
                .action_id("piano.toggle_cue")
                .secondary()
                .tooltip("Mark the selected note(s) on this track as cue notes (smaller heads; press again to clear; one undo entry)")
                .on_press(move |_| {
                    let Some(core) = &cue_core else { return };
                    crate::ameui::shell::draw_piano::toggle_cue_on_selected_notes(
                        core,
                        &cue_notes,
                        &cue_selected,
                        &cue_multi,
                        &cue_track,
                        &cue_locked,
                        &cue_feedback,
                        &cue_status,
                    );
                });
            piano_tool_buttons.push(cue_button.into());
        }
        // Harmonic toggle (batch 519): diamond heads on the
        // effective selection (press again to clear).
        {
            let harmonic_core = self.core.clone();
            let harmonic_notes = self.piano_notes.clone();
            let harmonic_selected = self.selected_note.clone();
            let harmonic_multi = self.selected_notes.clone();
            let harmonic_track = self.piano_track.clone();
            let harmonic_locked = self.arrange_locked.clone();
            let harmonic_feedback = self.transport_feedback.clone();
            let harmonic_status = self.status.clone();
            let harmonic_button = ButtonView::new("HARMONIC")
                .action_id("piano.toggle_harmonic")
                .secondary()
                .tooltip("Mark the selected note(s) on this track as harmonic (diamond heads; press again to clear; one undo entry)")
                .on_press(move |_| {
                    let Some(core) = &harmonic_core else { return };
                    crate::ameui::shell::draw_piano::toggle_harmonic_on_selected_notes(
                        core,
                        &harmonic_notes,
                        &harmonic_selected,
                        &harmonic_multi,
                        &harmonic_track,
                        &harmonic_locked,
                        &harmonic_feedback,
                        &harmonic_status,
                    );
                });
            piano_tool_buttons.push(harmonic_button.into());
        }
        // Fingering cycler (batch 522): none -> 1..=5 -> none.
        {
            let fingering_core = self.core.clone();
            let fingering_notes = self.piano_notes.clone();
            let fingering_selected = self.selected_note.clone();
            let fingering_multi = self.selected_notes.clone();
            let fingering_track = self.piano_track.clone();
            let fingering_locked = self.arrange_locked.clone();
            let fingering_feedback = self.transport_feedback.clone();
            let fingering_status = self.status.clone();
            let fingering_button = ButtonView::new("FINGERING")
                .action_id("piano.cycle_fingering")
                .secondary()
                .tooltip("Cycle the fingering digit on the selected note(s) on this track: none, 1, 2, 3, 4, 5 (one undo entry)")
                .on_press(move |_| {
                    let Some(core) = &fingering_core else { return };
                    crate::ameui::shell::draw_piano::cycle_fingering_on_selected_notes(
                        core,
                        &fingering_notes,
                        &fingering_selected,
                        &fingering_multi,
                        &fingering_track,
                        &fingering_locked,
                        &fingering_feedback,
                        &fingering_status,
                    );
                });
            piano_tool_buttons.push(fingering_button.into());
        }
        // Let-ring toggle (batch 526): marks the effective
        // selection (press again to clear).
        {
            let let_ring_core = self.core.clone();
            let let_ring_notes = self.piano_notes.clone();
            let let_ring_selected = self.selected_note.clone();
            let let_ring_multi = self.selected_notes.clone();
            let let_ring_track = self.piano_track.clone();
            let let_ring_locked = self.arrange_locked.clone();
            let let_ring_feedback = self.transport_feedback.clone();
            let let_ring_status = self.status.clone();
            let let_ring_button = ButtonView::new("LET RING")
                .action_id("piano.toggle_let_ring")
                .secondary()
                .tooltip("Mark the selected note(s) on this track with laissez-vibrer arcs (press again to clear; one undo entry)")
                .on_press(move |_| {
                    let Some(core) = &let_ring_core else { return };
                    crate::ameui::shell::draw_piano::toggle_let_ring_on_selected_notes(
                        core,
                        &let_ring_notes,
                        &let_ring_selected,
                        &let_ring_multi,
                        &let_ring_track,
                        &let_ring_locked,
                        &let_ring_feedback,
                        &let_ring_status,
                    );
                });
            piano_tool_buttons.push(let_ring_button.into());
        }
        // Slash-head toggle (batch 531): diagonal heads on the
        // effective selection (press again to clear).
        {
            let slash_core = self.core.clone();
            let slash_notes = self.piano_notes.clone();
            let slash_selected = self.selected_note.clone();
            let slash_multi = self.selected_notes.clone();
            let slash_track = self.piano_track.clone();
            let slash_locked = self.arrange_locked.clone();
            let slash_feedback = self.transport_feedback.clone();
            let slash_status = self.status.clone();
            let slash_button = ButtonView::new("SLASH")
                .action_id("piano.toggle_slash_head")
                .secondary()
                .tooltip("Mark the selected note(s) on this track with slash heads (press again to clear; one undo entry)")
                .on_press(move |_| {
                    let Some(core) = &slash_core else { return };
                    crate::ameui::shell::draw_piano::toggle_slash_head_on_selected_notes(
                        core,
                        &slash_notes,
                        &slash_selected,
                        &slash_multi,
                        &slash_track,
                        &slash_locked,
                        &slash_feedback,
                        &slash_status,
                    );
                });
            piano_tool_buttons.push(slash_button.into());
        }
        // String-number cycler (batch 532): none -> 1..=6.
        {
            let string_core = self.core.clone();
            let string_notes = self.piano_notes.clone();
            let string_selected = self.selected_note.clone();
            let string_multi = self.selected_notes.clone();
            let string_track = self.piano_track.clone();
            let string_locked = self.arrange_locked.clone();
            let string_feedback = self.transport_feedback.clone();
            let string_status = self.status.clone();
            let string_button = ButtonView::new("STRING")
                .action_id("piano.cycle_string_number")
                .secondary()
                .tooltip("Cycle the string number on the selected note(s) on this track: none, 1, 2, 3, 4, 5, 6 (one undo entry)")
                .on_press(move |_| {
                    let Some(core) = &string_core else { return };
                    crate::ameui::shell::draw_piano::cycle_string_number_on_selected_notes(
                        core,
                        &string_notes,
                        &string_selected,
                        &string_multi,
                        &string_track,
                        &string_locked,
                        &string_feedback,
                        &string_status,
                    );
                });
            piano_tool_buttons.push(string_button.into());
        }
        // Parenthesized toggle (batch 533): parentheses around
        // the heads of the effective selection.
        {
            let paren_core = self.core.clone();
            let paren_notes = self.piano_notes.clone();
            let paren_selected = self.selected_note.clone();
            let paren_multi = self.selected_notes.clone();
            let paren_track = self.piano_track.clone();
            let paren_locked = self.arrange_locked.clone();
            let paren_feedback = self.transport_feedback.clone();
            let paren_status = self.status.clone();
            let paren_button = ButtonView::new("PAREN")
                .action_id("piano.toggle_parenthesized")
                .secondary()
                .tooltip("Mark the selected note(s) on this track as parenthesized (press again to clear; one undo entry)")
                .on_press(move |_| {
                    let Some(core) = &paren_core else { return };
                    crate::ameui::shell::draw_piano::toggle_parenthesized_on_selected_notes(
                        core,
                        &paren_notes,
                        &paren_selected,
                        &paren_multi,
                        &paren_track,
                        &paren_locked,
                        &paren_feedback,
                        &paren_status,
                    );
                });
            piano_tool_buttons.push(paren_button.into());
        }
        // Ottava toggles (batch 502): display spans from the
        // selection's first to its last note (press again to clear).
        for (label, action, above) in [
            ("8VA", "piano.toggle_8va", true),
            ("8VB", "piano.toggle_8vb", false),
        ] {
            let ottava_core = self.core.clone();
            let ottava_notes = self.piano_notes.clone();
            let ottava_selected = self.selected_note.clone();
            let ottava_multi = self.selected_notes.clone();
            let ottava_track = self.piano_track.clone();
            let ottava_locked = self.arrange_locked.clone();
            let ottava_feedback = self.transport_feedback.clone();
            let ottava_status = self.status.clone();
            let ottava_button = ButtonView::new(label)
                .action_id(action)
                .secondary()
                .tooltip(&format!(
                    "Toggle an {} ottava display span over the selected notes on this track (one undo entry)",
                    label.to_lowercase()
                ))
                .on_press(move |_| {
                    let Some(core) = &ottava_core else { return };
                    crate::ameui::shell::draw_piano::toggle_ottava_on_selected_notes(
                        core,
                        &ottava_notes,
                        &ottava_selected,
                        &ottava_multi,
                        &ottava_track,
                        &ottava_locked,
                        &ottava_feedback,
                        &ottava_status,
                        above,
                    );
                });
            piano_tool_buttons.push(ottava_button.into());
        }
        // Chord controls (piano roll): root/quality/length/inversion
        // steppers plus the insert action at the playhead.
        let chord_root_state = self.chord_root.clone();
        let root_down_core = self.chord_root.clone();
        let root_down = ButtonView::new("ROOT-")
            .action_id("piano.chord_root_down")
            .secondary()
            .on_press(move |_| {
                root_down_core.set(root_down_core.get().saturating_sub(1));
            });
        let root_up_core = self.chord_root.clone();
        let root_up = ButtonView::new("ROOT+")
            .action_id("piano.chord_root_up")
            .secondary()
            .on_press(move |_| {
                root_up_core.set((root_up_core.get() + 1).min(127));
            });
        let quality_state = self.chord_quality.clone();
        let quality_label = match self.chord_quality.get() {
            1 => "MIN",
            2 => "7TH",
            3 => "SUS",
            _ => "MAJ",
        };
        let quality_button = ButtonView::new(quality_label)
            .action_id("piano.chord_quality")
            .secondary()
            .on_press(move |_| {
                quality_state.set((quality_state.get() + 1) % 4);
            });
        let length_state = self.chord_length.clone();
        let length_label = format!("LEN{}", self.chord_length.get() as u32);
        let length_button = ButtonView::new(length_label)
            .action_id("piano.chord_length")
            .secondary()
            .on_press(move |_| {
                let next = match length_state.get() {
                    1.0 => 2.0,
                    2.0 => 4.0,
                    _ => 1.0,
                };
                length_state.set(next);
            });
        let inversion_state = self.chord_inversion.clone();
        let inversion_button = ButtonView::new(format!("INV{}", self.chord_inversion.get()))
            .action_id("piano.chord_inversion")
            .secondary()
            .on_press(move |_| {
                inversion_state.set((inversion_state.get() + 1) % 3);
            });
        let chord_core = self.core.clone();
        let chord_notes = self.piano_notes.clone();
        let chord_track = self.piano_track.clone();
        let chord_root = self.chord_root.clone();
        let chord_quality_state = self.chord_quality.clone();
        let chord_length_state = self.chord_length.clone();
        let chord_inversion_state = self.chord_inversion.clone();
        let chord_locked = self.arrange_locked.clone();
        let playhead_state = self.playhead_beats.clone();
        let chord_button = ButtonView::new("CHORD")
            .action_id("piano.chord_insert")
            .secondary()
            .on_press(move |_| {
                if chord_locked.get() {
                    return;
                }
                let Some(core) = &chord_core else { return };
                let root = chord_root.get();
                let quality = chord_quality_state.get();
                let length = chord_length_state.get();
                let inversion = chord_inversion_state.get();
                if !(0..=127).contains(&root)
                    || !(0.0625..=64.0).contains(&length)
                    || quality > 3
                    || inversion > 2
                {
                    return;
                }
                let base_intervals: &[i32] = match quality {
                    0 => &[0, 4, 7],
                    1 => &[0, 3, 7],
                    2 => &[0, 4, 7, 10],
                    _ => &[0, 5, 7],
                };
                let mut intervals = base_intervals.to_vec();
                let rotation = (inversion as usize).min(intervals.len().saturating_sub(1));
                for _ in 0..rotation {
                    let first = intervals.remove(0) + 12;
                    intervals.push(first);
                }
                let track_id = chord_track.get();
                let beat = playhead_state.get().max(0.0) as f32;
                let mut notes = chord_notes.get();
                for interval in &intervals {
                    let pitch = root as i32 + *interval;
                    if !(0..=127).contains(&pitch) {
                        continue;
                    }
                    let pitch = pitch as u8;
                    if notes.iter().any(|note| {
                        note.track_id == track_id
                            && note.pitch == pitch
                            && (note.start_beat - beat).abs() < 0.01
                    }) {
                        continue;
                    }
                    notes.push(PianoNote {
                        track_id,
                        region_id: 0,
                        pitch,
                        midi_channel: 0,
                        articulation: 0,
                        velocity: 100,
                        start_beat: beat,
                        length_beats: length,
                        lyric: String::new(),
                        phoneme: String::new(),
                        pitch_curve_cents: Vec::new(),
                        vibrato_depth_cents: 0,
                        vibrato_rate_millihz: 5_000,
                        portamento_samples: 0,
                        probability: 100,
                        repeat_count: 1,
                        take_id: 0,
                        voice: 0,
                        grace: false,
                        stem_up: None,
                        fermata: false,
                        volta: 0,
                        slur_start: false,
                        slur_end: false,
                        hairpin: 0,
                        breath: false,
                        ottava: 0,
                        ornament: 0,
                        arpeggio: false,
                        tremolo: 0,
                        gliss_start: false,
                        gliss_end: false,
                        cue: false,
                        harmonic: false,
                        fingering: 0,
                        let_ring: false,
                        slash_head: false,
                        string_number: 0,
                        parenthesized: false,
                        note_expression: Vec::new(),
                    });
                }
                // Also record a chord-track event so progression-aware
                // tooling (harmonic stapler, follow-mode voicing) sees the
                // same harmony as the notes the user just inserted.
                const TICKS_PER_BEAT: u64 = 960;
                const PITCH_NAMES: [&str; 12] = [
                    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
                ];
                let suffix = match quality {
                    0 => "",
                    1 => "m",
                    2 => "7",
                    _ => "sus4",
                };
                let name = format!("{}{}", PITCH_NAMES[(root % 12) as usize], suffix);
                let tick = (f64::from(beat) * TICKS_PER_BEAT as f64) as u64;
                let intervals_u8: Vec<u8> =
                    intervals.iter().map(|i| (*i).clamp(0, 127) as u8).collect();
                let _ = core.add_chord_event(tick, root.clamp(0, 127) as u8, intervals_u8, &name);
                replace_notes(core, &chord_notes, notes, None);
            });
        let clear_core = self.core.clone();
        let clear_notes = self.piano_notes.clone();
        let clear_track = self.piano_track.clone();
        let clear_locked = self.arrange_locked.clone();
        let clear_button = ButtonView::new("DELETE ALL")
            .action_id("piano.delete_all")
            .secondary()
            .on_press(move |_| {
                if clear_locked.get() {
                    return;
                }
                let Some(core) = &clear_core else { return };
                let track_id = clear_track.get();
                let notes: Vec<PianoNote> = clear_notes
                    .get()
                    .into_iter()
                    .filter(|note| note.track_id != track_id)
                    .collect();
                replace_notes(core, &clear_notes, notes, None);
            });
        piano_tool_buttons.extend([
            root_down.into(),
            View::Center(vec![View::Text(format!("ROOT{}", chord_root_state.get()))])
                .frame(Some(64), Some(34)),
            root_up.into(),
            quality_button.into(),
            length_button.into(),
            inversion_button.into(),
            chord_button.into(),
            clear_button.into(),
        ]);
        // Arpeggio placement: pattern/steps/octaves cyclers plus ARP,
        // which places the engine-generated arpeggio of the selected
        // notes at the playhead (one undo entry via the Core mutate).
        let arp_pattern_state = self.arp_pattern.clone();
        let arp_pattern_label =
            ["UP", "DOWN", "UPDOWN", "RAND"][(self.arp_pattern.get().min(3)) as usize];
        let arp_pattern_button = ButtonView::new(format!("PAT:{arp_pattern_label}"))
            .action_id("piano.arp_pattern")
            .secondary()
            .tooltip("Cycle the arpeggio pattern: Up, Down, UpDown, Random")
            .on_press(move |_| {
                arp_pattern_state.set((arp_pattern_state.get() + 1) % 4);
            });
        let arp_steps_state = self.arp_steps.clone();
        let arp_steps_button = ButtonView::new(format!("STP{}", self.arp_steps.get()))
            .action_id("piano.arp_steps")
            .secondary()
            .tooltip("Cycle the arpeggio step count: 4, 8, 12, 16")
            .on_press(move |_| {
                let next = match arp_steps_state.get() {
                    4 => 8,
                    8 => 12,
                    12 => 16,
                    _ => 4,
                };
                arp_steps_state.set(next);
            });
        let arp_octaves_state = self.arp_octaves.clone();
        let arp_octaves_button = ButtonView::new(format!("OCT{}", self.arp_octaves.get()))
            .action_id("piano.arp_octaves")
            .secondary()
            .tooltip("Cycle the arpeggio octave span: 1-4")
            .on_press(move |_| {
                arp_octaves_state.set(arp_octaves_state.get() % 4 + 1);
            });
        let arp_core = self.core.clone();
        let arp_notes = self.piano_notes.clone();
        let arp_track = self.piano_track.clone();
        let arp_selected = self.selected_note.clone();
        let arp_multi = self.selected_notes.clone();
        let arp_pattern = self.arp_pattern.clone();
        let arp_steps = self.arp_steps.clone();
        let arp_octaves = self.arp_octaves.clone();
        let arp_snap = self.arrange_snap_division.clone();
        let arp_playhead = self.playhead_beats.clone();
        let arp_locked = self.arrange_locked.clone();
        let arp_status = self.status.clone();
        let arp_feedback = self.transport_feedback.clone();
        let arp_button = ButtonView::new("ARP")
            .action_id("piano.arpeggio_place")
            .secondary()
            .tooltip("Place an arpeggio of the selected notes at the playhead")
            .on_press(move |_| {
                if arp_locked.get() {
                    return;
                }
                let Some(core) = &arp_core else { return };
                let track_id = arp_track.get();
                if track_id == 0 {
                    return;
                }
                let notes = arp_notes.get();
                let mut indexes = arp_multi.get();
                if let Some(primary) = arp_selected.get() {
                    if !indexes.contains(&primary) {
                        indexes.push(primary);
                    }
                }
                let mut held: Vec<(u8, u8)> = Vec::new();
                let mut selected_notes: Vec<&PianoNote> = indexes
                    .iter()
                    .filter_map(|index| notes.get(*index))
                    .filter(|note| note.track_id == track_id)
                    .collect();
                selected_notes.sort_by(|a, b| {
                    a.start_beat
                        .partial_cmp(&b.start_beat)
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then_with(|| a.pitch.cmp(&b.pitch))
                });
                for note in selected_notes {
                    if !held.iter().any(|(pitch, _)| *pitch == note.pitch) {
                        held.push((note.pitch, note.velocity.max(1)));
                    }
                }
                if held.is_empty() {
                    arp_feedback.set(Some("Select notes to arpeggiate".to_owned()));
                    return;
                }
                let step_beats = 4.0 / f64::from(arp_snap.get().max(1.0));
                let start_beat = (arp_playhead.get().max(0.0) / step_beats).floor() * step_beats;
                let start_sample = core.beats_to_samples(start_beat);
                let step_samples = core
                    .beats_to_samples(start_beat + step_beats)
                    .saturating_sub(start_sample);
                let gate_samples = (step_samples as f64 * 0.8) as u64;
                let (pitches, velocities): (Vec<u8>, Vec<u8>) = held.into_iter().unzip();
                let placed = core.place_arpeggio(
                    track_id,
                    start_sample,
                    step_samples,
                    gate_samples,
                    pitches,
                    velocities,
                    arp_pattern.get().min(3),
                    arp_octaves.get().clamp(1, 4),
                    arp_steps.get(),
                );
                if placed > 0 {
                    republish_notes_from_engine(core, &arp_notes);
                    arp_selected.set(None);
                    arp_multi.set(Vec::new());
                    arp_status.set(format!("ARP PLACED: {placed} NOTES"));
                } else {
                    arp_feedback.set(Some("Arpeggio could not be placed".to_owned()));
                }
            });
        piano_tool_buttons.extend([
            arp_pattern_button.into(),
            arp_steps_button.into(),
            arp_octaves_button.into(),
            arp_button.into(),
        ]);
        // Progression insert: four chords
        // from the preset tables at the playhead, each a chord-length
        // apart, with the engine chord-symbol events.
        let preset_state = self.progression_preset.clone();
        let preset_button = ButtonView::new(format!("P{}", self.progression_preset.get() + 1))
            .action_id("piano.progression_preset")
            .secondary()
            .on_press(move |_| {
                preset_state.set((preset_state.get() + 1) % 3);
            });
        let prog_core = self.core.clone();
        let prog_notes = self.piano_notes.clone();
        let prog_track = self.piano_track.clone();
        let prog_root = self.chord_root.clone();
        let prog_length = self.chord_length.clone();
        let prog_inversion = self.chord_inversion.clone();
        let prog_preset = self.progression_preset.clone();
        let prog_locked = self.arrange_locked.clone();
        let prog_playhead = self.playhead_beats.clone();
        let prog_button = ButtonView::new("PROG")
            .action_id("piano.progression_insert")
            .secondary()
            .on_press(move |_| {
                if prog_locked.get() {
                    return;
                }
                let Some(core) = &prog_core else { return };
                let root = prog_root.get() as i32;
                let length = prog_length.get();
                let inversion = prog_inversion.get();
                let preset = prog_preset.get();
                if !(0..=127).contains(&root)
                    || !(0.0625..=64.0).contains(&length)
                    || preset > 2
                    || inversion > 2
                {
                    return;
                }
                let progressions: [[i32; 4]; 3] = [[0, 7, 9, 5], [9, 5, 0, 7], [0, 9, 5, 7]];
                let qualities: [[i32; 4]; 3] = [[0, 0, 1, 0], [1, 0, 0, 0], [0, 1, 0, 0]];
                let track_id = prog_track.get();
                let beat = prog_playhead.get().max(0.0) as f32;
                let mut notes = prog_notes.get();
                for chord_index in 0..4 {
                    let chord_root = root + progressions[preset as usize][chord_index];
                    let chord_quality = qualities[preset as usize][chord_index];
                    let base_intervals: &[i32] = if chord_quality == 0 {
                        &[0, 4, 7]
                    } else {
                        &[0, 3, 7]
                    };
                    let mut intervals = base_intervals.to_vec();
                    let rotation = (inversion as usize).min(intervals.len().saturating_sub(1));
                    for _ in 0..rotation {
                        let first = intervals.remove(0) + 12;
                        intervals.push(first);
                    }
                    let chord_beat = beat + chord_index as f32 * length;
                    for interval in &intervals {
                        let pitch = chord_root + *interval;
                        if !(0..=127).contains(&pitch) {
                            continue;
                        }
                        let pitch = pitch as u8;
                        if notes.iter().any(|note| {
                            note.track_id == track_id
                                && note.pitch == pitch
                                && (note.start_beat - chord_beat).abs() < 0.01
                        }) {
                            continue;
                        }
                        notes.push(PianoNote {
                            track_id,
                            region_id: 0,
                            pitch,
                            midi_channel: 0,
                            articulation: 0,
                            velocity: 100,
                            start_beat: chord_beat,
                            length_beats: length,
                            lyric: String::new(),
                            phoneme: String::new(),
                            pitch_curve_cents: Vec::new(),
                            vibrato_depth_cents: 0,
                            vibrato_rate_millihz: 5_000,
                            portamento_samples: 0,
                            probability: 100,
                            repeat_count: 1,
                            take_id: 0,
                            voice: 0,
                            grace: false,
                            stem_up: None,
                            fermata: false,
                            volta: 0,
                            slur_start: false,
                            slur_end: false,
                            hairpin: 0,
                            breath: false,
                            ottava: 0,
                            ornament: 0,
                            arpeggio: false,
                            tremolo: 0,
                            gliss_start: false,
                            gliss_end: false,
                            cue: false,
                            harmonic: false,
                            fingering: 0,
                            let_ring: false,
                            slash_head: false,
                            string_number: 0,
                            parenthesized: false,
                            note_expression: Vec::new(),
                        });
                    }
                    if (0..=127).contains(&chord_root) {
                        let _ = core.add_chord_event(
                            (f64::from(chord_beat.max(0.0)) * 480.0).round() as u64,
                            chord_root as u8,
                            intervals
                                .iter()
                                .map(|interval| (*interval).clamp(0, 127) as u8)
                                .collect(),
                            if chord_quality == 0 { "major" } else { "minor" },
                        );
                    }
                }
                replace_notes(core, &prog_notes, notes, None);
            });
        piano_tool_buttons.push(preset_button.into());
        piano_tool_buttons.push(prog_button.into());
        // Articulation map: MAP cycles the
        // articulation id; KS steps the keyswitch pitch (off, 60, down).
        let map_state = self.map_articulation_id.clone();
        let map_button = ButtonView::new(format!("MAP{}", self.map_articulation_id.get()))
            .action_id("piano.map_cycle")
            .secondary()
            .on_press(move |_| {
                let next = map_state.get() + 1;
                map_state.set(if next > 255 { 1 } else { next });
            });
        piano_tool_buttons.push(map_button.into());
        let ks_core = self.core.clone();
        let ks_tracks = self.tracks.clone();
        let ks_track = self.piano_track.clone();
        let ks_map_id = self.map_articulation_id.clone();
        let ks_locked = self.arrange_locked.clone();
        let ks_current = tracks
            .iter()
            .find(|track| track.id == piano_track)
            .and_then(|track| {
                track
                    .expression_map
                    .iter()
                    .find(|entry| entry.articulation_id as u32 == self.map_articulation_id.get())
                    .and_then(|entry| entry.keyswitch_pitch)
            });
        let ks_label = match ks_current {
            Some(pitch) => format!("KS{pitch}"),
            None => "KS OFF".to_owned(),
        };
        let ks_button = ButtonView::new(ks_label)
            .action_id("piano.map_keyswitch")
            .secondary()
            .on_press(move |_| {
                if ks_locked.get() {
                    return;
                }
                let Some(core) = &ks_core else { return };
                let track_id = ks_track.get();
                let articulation_id = ks_map_id.get();
                if !(1..=255).contains(&articulation_id) {
                    return;
                }
                let tracks = ks_tracks.get();
                let Some(track) = tracks.iter().find(|track| track.id == track_id) else {
                    return;
                };
                let mut entries = track.expression_map.clone();
                let current = entries
                    .iter()
                    .find(|entry| entry.articulation_id as u32 == articulation_id)
                    .and_then(|entry| entry.keyswitch_pitch);
                let pitch: Option<u8> = match current {
                    None => Some(60),
                    Some(0) => None,
                    Some(pitch) => Some(pitch - 1),
                };
                let id = articulation_id as u8;
                if let Some(entry) = entries.iter_mut().find(|entry| entry.articulation_id == id) {
                    entry.outputs.retain(|output| {
                        !matches!(
                            output,
                            hirari_core_bridge::project_contracts::ExpressionMapOutput::KeySwitch {
                                ..
                            }
                        )
                    });
                    if let Some(pitch) = pitch {
                        entry.outputs.insert(
                            0,
                            hirari_core_bridge::project_contracts::ExpressionMapOutput::KeySwitch {
                                note: pitch,
                                velocity: 127,
                                length_ticks: 0,
                            },
                        );
                        entry.keyswitch_pitch = Some(pitch);
                    } else {
                        entry.keyswitch_pitch = None;
                    }
                } else if let Some(pitch) = pitch {
                    entries.push(hirari_core_bridge::project_contracts::ExpressionMapEntry {
                        articulation_id: id,
                        name: format!("Articulation {id}"),
                        keyswitch_pitch: Some(pitch),
                        channel: 0,
                        group: 0,
                        outputs: vec![
                            hirari_core_bridge::project_contracts::ExpressionMapOutput::KeySwitch {
                                note: pitch,
                                velocity: 127,
                                length_ticks: 0,
                            },
                        ],
                        off_outputs: Vec::new(),
                        transition_off_outputs: Vec::new(),
                    });
                }
                entries.sort_by_key(|entry| entry.articulation_id);
                let accepted =
                    core.set_midi_expression_map(track_id, entries, articulation_id as u8);
                if accepted {
                    ks_tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                }
            });
        piano_tool_buttons.push(ks_button.into());
        // Articulation name field for the MAP id.
        let name_core = self.core.clone();
        let name_tracks = self.tracks.clone();
        let name_track = self.piano_track.clone();
        let name_map_id = self.map_articulation_id.clone();
        let name_locked = self.arrange_locked.clone();
        let current_name = tracks
            .iter()
            .find(|track| track.id == piano_track)
            .and_then(|track| {
                track
                    .expression_map
                    .iter()
                    .find(|entry| entry.articulation_id as u32 == self.map_articulation_id.get())
                    .map(|entry| entry.name.clone())
            })
            .unwrap_or_default();
        let name_text = Rc::new(RefCell::new(current_name.clone()));
        let name_change_text = name_text.clone();
        let name_submit_text = name_text.clone();
        let name_field = TextFieldView::new(current_name, "Articulation name")
            .change_action_id("piano.map_name")
            .submit_action_id("piano.map_name")
            .on_change(move |value| {
                *name_change_text.borrow_mut() = value;
            })
            .on_submit(move || {
                if name_locked.get() {
                    return;
                }
                let Some(core) = &name_core else { return };
                let track_id = name_track.get();
                let articulation_id = name_map_id.get();
                if !(1..=255).contains(&articulation_id) {
                    return;
                }
                let name = name_submit_text.borrow().clone();
                if name.len() > 128 || name.contains('\0') {
                    return;
                }
                let tracks = name_tracks.get();
                let Some(track) = tracks.iter().find(|track| track.id == track_id) else {
                    return;
                };
                let mut entries = track.expression_map.clone();
                let id = articulation_id as u8;
                if let Some(entry) = entries.iter_mut().find(|entry| entry.articulation_id == id) {
                    entry.name = name;
                } else {
                    entries.push(hirari_core_bridge::project_contracts::ExpressionMapEntry {
                        articulation_id: id,
                        name,
                        keyswitch_pitch: None,
                        channel: 0,
                        group: 0,
                        outputs: Vec::new(),
                        off_outputs: Vec::new(),
                        transition_off_outputs: Vec::new(),
                    });
                }
                entries.sort_by_key(|entry| entry.articulation_id);
                if core.set_midi_expression_map(track_id, entries, articulation_id as u8) {
                    name_tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                }
            });
        if self.viewport_width.get() < 1315 {
            text_field_buttons.push(View::from(name_field).frame(Some(200), Some(28)));
        } else {
            piano_tool_buttons.push(name_field.into());
        }
        // Lyric editor for the selected note; commits on submit, like the
        // Lyric field. The text buffer is shared between the change
        // and submit closures so Enter commits the typed value.
        let lyric_notes = self.piano_notes.clone();
        let lyric_selected = self.selected_note.clone();
        let lyric_core = self.core.clone();
        let lyric_locked = self.arrange_locked.clone();
        let lyric_text = Rc::new(RefCell::new(
            self.selected_note
                .get()
                .and_then(|index| {
                    self.piano_notes
                        .get()
                        .get(index)
                        .map(|note| note.lyric.clone())
                })
                .unwrap_or_default(),
        ));
        let lyric_change_text = lyric_text.clone();
        let lyric_submit_text = lyric_text.clone();
        let lyric_field = TextFieldView::new(lyric_text.borrow().clone(), "lyric (Enter to apply)")
            .change_action_id("piano.lyric")
            .submit_action_id("piano.lyric")
            .on_change(move |value| {
                *lyric_change_text.borrow_mut() = value;
            })
            .on_submit(move || {
                if lyric_locked.get() {
                    return;
                }
                let Some(core) = &lyric_core else { return };
                let Some(index) = lyric_selected.get() else {
                    return;
                };
                let mut notes = lyric_notes.get();
                let Some(note) = notes.get_mut(index) else {
                    return;
                };
                let lyric = lyric_submit_text.borrow().clone();
                if lyric.len() > 1_024 || lyric.contains('\0') {
                    return;
                }
                note.lyric = lyric;
                replace_notes(core, &lyric_notes, notes, None);
            });
        if self.viewport_width.get() < 1315 {
            text_field_buttons.push(View::from(lyric_field).frame(Some(240), Some(28)));
        } else {
            piano_tool_buttons.push(lyric_field.into());
        }
        // Batch 603: drum-lane name editor (drum mode only):
        // submits the selected note's pitch lane to the core
        // override table (empty text clears back to the GM name).
        if drum_on {
            let lane_core = self.core.clone();
            let lane_notes = self.piano_notes.clone();
            let lane_selected = self.selected_note.clone();
            let lane_locked = self.arrange_locked.clone();
            let lane_status = self.status.clone();
            let lane_names = self.drum_lane_names.clone();
            let lane_initial = self
                .selected_note
                .get()
                .and_then(|index| self.piano_notes.get().get(index).map(|note| note.pitch))
                .map(|pitch| {
                    self.drum_lane_names
                        .get()
                        .iter()
                        .find(|lane| lane.pitch == pitch)
                        .map(|lane| lane.name.clone())
                        .unwrap_or_else(|| {
                            hirari_core_bridge::piano_roll_editor::drum_lane_label(pitch).to_owned()
                        })
                })
                .unwrap_or_default();
            let lane_text = Rc::new(RefCell::new(lane_initial));
            let lane_change_text = lane_text.clone();
            let lane_submit_text = lane_text.clone();
            let lane_field = TextFieldView::new(
                lane_text.borrow().clone(),
                "drum lane name (Enter to apply)",
            )
            .change_action_id("piano.drum_lane_name")
            .submit_action_id("piano.drum_lane_name")
            .on_change(move |value| {
                *lane_change_text.borrow_mut() = value;
            })
            .on_submit(move || {
                if lane_locked.get() {
                    return;
                }
                let Some(core) = &lane_core else { return };
                let Some(index) = lane_selected.get() else {
                    return;
                };
                let Some(note) = lane_notes.get().get(index).cloned() else {
                    return;
                };
                let text = lane_submit_text.borrow().clone();
                let pitch = note.pitch;
                if core.set_drum_lane_name(pitch, &text) {
                    lane_status.set(if text.trim().is_empty() {
                        format!("DRUM LANE {pitch} RESTORED")
                    } else {
                        format!("DRUM LANE {pitch} RENAMED")
                    });
                    if let Some(names) = crate::ui_shared::arrange_model::try_parse_drum_lane_names(
                        &core.drum_lane_names_json(),
                    ) {
                        lane_names.set(names);
                    }
                }
            });
            if self.viewport_width.get() < 1315 {
                text_field_buttons.push(View::from(lane_field).frame(Some(220), Some(28)));
            } else {
                piano_tool_buttons.push(lane_field.into());
            }
        }
        // Articulation stepper for the selected note.
        for (label, delta) in [("ART-", -1), ("ART+", 1)] {
            let art_core = self.core.clone();
            let art_notes = self.piano_notes.clone();
            let art_selected = self.selected_note.clone();
            let art_locked = self.arrange_locked.clone();
            let button = ButtonView::new(label)
                .action_id(format!("piano.articulation.{label}"))
                .secondary()
                .on_press(move |_| {
                    if art_locked.get() {
                        return;
                    }
                    let Some(core) = &art_core else { return };
                    let Some(index) = art_selected.get() else {
                        return;
                    };
                    let mut notes = art_notes.get();
                    let Some(note) = notes.get_mut(index) else {
                        return;
                    };
                    note.articulation = (i32::from(note.articulation) + delta).clamp(0, 127) as u8;
                    replace_notes(core, &art_notes, notes, None);
                });
            piano_tool_buttons.push(button.into());
        }
        let picker_width = self.viewport_width.get().saturating_sub(48).max(480);
        // The tool row outgrows even a 1600px viewport, and a
        // HorizontalScrollView clips it with no visible affordance
        // (the last buttons were simply cut off), so tools wrap onto
        // balanced rows instead and every button stays reachable.
        // Below 1315px the groove group ellipsizes in row one (the
        // cycler reads "GROO…" and APPLY/DEL go blank at 900px), so it
        // gets its own row; the two-row split still overflows row one
        // at 900px (HUMANIZE/SWING/TR- ellipsize), so compact widths
        // use three tool rows, then the text-fields row, then the
        // groove row. At or above 1315px everything stays inline at
        // its original position on two rows, pixel-identical to before.
        let compact = self.viewport_width.get() < 1315;
        let mut tool_rows: Vec<View> = Vec::new();
        if compact {
            // Natural-width flow instead of fixed equal chunks: every
            // tool keeps its full label and wraps onto the next line
            // when the window narrows, instead of ellipsizing to
            // "E…"/"CC T…"/"GROO…". Text fields and the groove group
            // stay on their own wrapped rows as before.
            tool_rows.push(View::wrap(6, 6, piano_tool_buttons));
            if !text_field_buttons.is_empty() {
                tool_rows.push(View::wrap(6, 6, text_field_buttons));
            }
            if !groove_tool_buttons.is_empty() {
                tool_rows.push(View::wrap(6, 6, groove_tool_buttons));
            }
        } else {
            for (offset, button) in groove_tool_buttons.into_iter().enumerate() {
                piano_tool_buttons.insert(groove_insert_at + offset, button);
            }
            tool_rows.push(View::wrap(6, 6, piano_tool_buttons));
        }
        let mut piano_rows = vec![View::HorizontalScrollView {
            width: picker_width,
            scroll_to: None,
            children: vec![View::HStack(track_buttons)],
        }
        .scrollbar(ame_ui::view::ScrollbarVisibility::Always)];
        piano_rows.extend(tool_rows);
        let piano_selector = View::Card(vec![View::VStack(piano_rows)]);

        piano_selector
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_buttons(count: usize) -> Vec<View> {
        (0..count)
            .map(|index| View::Text(format!("B{index}")))
            .collect()
    }

    fn chunk_labels(chunks: &[Vec<View>]) -> Vec<String> {
        chunks
            .iter()
            .flatten()
            .map(|view| match view {
                View::Text(label) => label.clone(),
                _ => panic!("expected text button"),
            })
            .collect()
    }

    #[test]
    fn tool_row_chunks_balance_at_compact_and_wide_counts() {
        // 900px compact: 35 tool buttons (37 minus the two text fields
        // that move to their own row; the lane selector + CLEAR from
        // round-13 F5 are included) over three rows, ceil-sized.
        assert_eq!(piano_tool_row_count(900), 3);
        let chunks = tool_row_chunks(text_buttons(35), piano_tool_row_count(900));
        assert_eq!(
            chunks.iter().map(Vec::len).collect::<Vec<_>>(),
            vec![12, 12, 11]
        );
        assert_eq!(
            chunk_labels(&chunks),
            (0..35).map(|index| format!("B{index}")).collect::<Vec<_>>(),
            "chunking must preserve button order"
        );
        // 1600px wide: all 41 buttons (tools + groove + text fields)
        // inline over two rows, as before.
        assert_eq!(piano_tool_row_count(1600), 2);
        let chunks = tool_row_chunks(text_buttons(41), piano_tool_row_count(1600));
        assert_eq!(
            chunks.iter().map(Vec::len).collect::<Vec<_>>(),
            vec![21, 20]
        );
        assert_eq!(
            chunk_labels(&chunks),
            (0..41).map(|index| format!("B{index}")).collect::<Vec<_>>()
        );
        // The compact/wide boundary is exactly 1315px.
        assert_eq!(piano_tool_row_count(1314), 3);
        assert_eq!(piano_tool_row_count(1315), 2);
    }

    #[test]
    fn tool_row_chunks_edge_cases() {
        assert!(tool_row_chunks(Vec::new(), 3).is_empty());
        assert_eq!(
            tool_row_chunks(text_buttons(2), 3)
                .iter()
                .map(Vec::len)
                .collect::<Vec<_>>(),
            vec![1, 1]
        );
        // Zero rows clamps to a single row rather than dropping buttons.
        assert_eq!(
            tool_row_chunks(text_buttons(3), 0)
                .iter()
                .map(Vec::len)
                .collect::<Vec<_>>(),
            vec![3]
        );
    }

    #[test]
    fn groove_extract_cycle_apply_and_undo() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                // Notes played an eighth-note grid step late (0.375 beat
                // against the default 16th snap) so extraction captures a
                // real offset and applying it moves the notes again.
                for (pitch, beat) in [(60u8, 0.375f64), (64, 1.375), (67, 2.375)] {
                    let start = core.beats_to_samples(beat);
                    let end = core.beats_to_samples(beat + 0.25);
                    core.set_midi_note(track, pitch, 100, start, end - start);
                }
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.arrange_snap_division.set(16.0);
                app.refresh_arrange_state(&core);
                assert!(app.groove_templates.get().is_empty());

                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1200,
                    },
                )
                .unwrap();
                let starts_of = |app: &HirariAmeApp| {
                    let mut starts: Vec<f32> = app
                        .piano_notes
                        .get()
                        .iter()
                        .filter(|note| note.track_id == track)
                        .map(|note| note.start_beat)
                        .collect();
                    starts.sort_by(|a, b| a.total_cmp(b));
                    starts
                };
                let before = starts_of(harness.app());
                assert_eq!(before.len(), 3, "seeded notes must mirror into the roll");

                let extract = harness
                    .find_button("EXTRACT")
                    .expect("groove extract button must paint");
                assert!(harness.click_button(extract).unwrap());
                harness.refresh().unwrap();
                let templates = harness.app().groove_templates.get();
                assert_eq!(templates.len(), 1, "extraction must publish one template");
                let groove_id = templates[0].id;
                assert_ne!(groove_id, 0);
                assert_eq!(
                    harness.app().groove_selected.get(),
                    groove_id,
                    "extraction must select the new template"
                );
                assert!(
                    harness.app().status.get().starts_with("GROOVE EXTRACTED:"),
                    "extraction must report success in the status line"
                );

                // The cycler wraps 0 -> the only template -> 0 -> template.
                for expected in [0, groove_id] {
                    let cycler = harness
                        .find_button_by_action("piano.groove.cycle")
                        .expect("groove cycler must paint");
                    assert!(harness.click_button(cycler).unwrap());
                    assert_eq!(harness.app().groove_selected.get(), expected);
                    harness.refresh().unwrap();
                }

                let apply = harness
                    .find_button("APPLY")
                    .expect("groove apply button must paint");
                assert!(harness.click_button(apply).unwrap());
                let after = starts_of(harness.app());
                assert_eq!(after.len(), before.len());
                assert!(
                    after
                        .iter()
                        .zip(&before)
                        .any(|(moved, original)| (moved - original).abs() > 0.01),
                    "applying the groove must move notes: before={before:?} after={after:?}"
                );
                assert!(
                    harness.app().status.get().starts_with("GROOVE APPLIED:"),
                    "apply must report success in the status line"
                );

                // One engine undo restores the pre-apply starts exactly.
                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(starts_of(harness.app()), before);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn legato_button_extends_selected_note_to_next_same_pitch_and_undoes() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                // Three same-pitch notes a beat apart, each a quarter
                // beat long, so legato on the first fills exactly the
                // gap to the second note's start.
                for beat in [0.0f64, 1.0, 2.0] {
                    let start = core.beats_to_samples(beat);
                    let end = core.beats_to_samples(beat + 0.25);
                    core.set_midi_note(track, 60, 100, start, end - start);
                }
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);

                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1200,
                    },
                )
                .unwrap();
                let lengths_of = |app: &HirariAmeApp| {
                    let mut notes: Vec<(f32, f32)> = app
                        .piano_notes
                        .get()
                        .iter()
                        .filter(|note| note.track_id == track)
                        .map(|note| (note.start_beat, note.length_beats))
                        .collect();
                    notes.sort_by(|a, b| a.0.total_cmp(&b.0));
                    notes
                        .into_iter()
                        .map(|(_, length)| length)
                        .collect::<Vec<_>>()
                };
                let assert_lengths = |app: &HirariAmeApp, expected: &[f32]| {
                    let lengths = lengths_of(app);
                    assert_eq!(lengths.len(), expected.len(), "lengths: {lengths:?}");
                    for (actual, want) in lengths.iter().zip(expected) {
                        assert!(
                            (actual - want).abs() < 0.01,
                            "length {actual} must be within 0.01 of {want}: {lengths:?}"
                        );
                    }
                };
                assert_lengths(harness.app(), &[0.25, 0.25, 0.25]);

                // No selection yet: feedback, and the notes are untouched.
                let legato = harness
                    .find_button("LEGATO")
                    .expect("legato button must paint");
                assert!(harness.click_button(legato).unwrap());
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("No note selected")
                );
                assert_lengths(harness.app(), &[0.25, 0.25, 0.25]);
                harness.refresh().unwrap();

                // Locked: refused through the checked-engine report.
                let first = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .position(|note| note.track_id == track && note.start_beat.abs() < 0.01)
                    .expect("first seeded note must mirror into the roll");
                harness.app().selected_note.set(Some(first));
                harness.app().arrange_locked.set(true);
                let legato = harness
                    .find_button_by_action("piano.legato_selection")
                    .expect("legato button must paint");
                assert!(harness.click_button(legato).unwrap());
                assert_eq!(harness.app().status.get(), "Legato FAILED");
                assert_lengths(harness.app(), &[0.25, 0.25, 0.25]);
                harness.refresh().unwrap();

                // Unlocked: the selected first note extends to the
                // second note's start; the rest keep their lengths.
                harness.app().arrange_locked.set(false);
                let legato = harness
                    .find_button_by_action("piano.legato_selection")
                    .expect("legato button must paint");
                assert!(harness.click_button(legato).unwrap());
                assert_eq!(harness.app().status.get(), "LEGATO APPLIED");
                assert_lengths(harness.app(), &[1.0, 0.25, 0.25]);

                // One engine undo restores the seeded lengths.
                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_lengths(harness.app(), &[0.25, 0.25, 0.25]);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn controller_lane_selector_switches_repaints_and_clear_empties() {
        use crate::ameui::shell::draw_piano::PianoControllerLane;
        use hirari_core_bridge::project_contracts::{
            ClipControllerEventContract, ClipControllerKind,
        };
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let lane_before = crate::ameui::shell::draw_piano::piano_controller_lane();
                crate::ameui::shell::draw_piano::set_piano_controller_lane(
                    PianoControllerLane::Velocity,
                );

                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1200,
                    },
                )
                .unwrap();
                let bend_lane = |core: &hirari_core_bridge::HirariCore| {
                    core.clip_controller_events_lane(track, 0, ClipControllerKind::PitchBend)
                };
                let seed_bend = |core: &hirari_core_bridge::HirariCore| {
                    assert!(core.set_clip_controller_events(
                        track,
                        0,
                        ClipControllerKind::PitchBend,
                        vec![ClipControllerEventContract {
                            track_id: track,
                            region_id: 0,
                            kind: ClipControllerKind::PitchBend,
                            sample: 0,
                            value: 123,
                        }],
                    ));
                };

                // Switching to PITCHBEND updates the lane selection and
                // repaints through the feedback slot (GHOST idiom).
                let bend_button = harness
                    .find_button("PITCHBEND")
                    .expect("pitchbend lane button must paint");
                assert!(harness.click_button(bend_button).unwrap());
                assert_eq!(
                    crate::ameui::shell::draw_piano::piano_controller_lane(),
                    PianoControllerLane::PitchBend
                );
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("Controller lane PITCHBEND")
                );
                harness.refresh().unwrap();

                // CLEAR empties the bend lane through the checked core
                // whole-lane replace and reports it honestly.
                seed_bend(&core);
                assert_eq!(bend_lane(&core).len(), 1);
                let clear_button = harness
                    .find_button_by_action("piano.controller_lane_clear")
                    .expect("clear lane button must paint");
                assert!(harness.click_button(clear_button).unwrap());
                assert!(
                    bend_lane(&core).is_empty(),
                    "CLEAR must empty the selected controller lane"
                );
                assert_eq!(
                    harness.app().status.get(),
                    "PITCHBEND CLEARED (not undoable): 0 POINTS"
                );
                harness.refresh().unwrap();

                // MOD (CC1) is a distinct lane from pitch bend.
                let mod_button = harness
                    .find_button("MOD")
                    .expect("mod lane button must paint");
                assert!(harness.click_button(mod_button).unwrap());
                assert_eq!(
                    crate::ameui::shell::draw_piano::piano_controller_lane(),
                    PianoControllerLane::Mod
                );
                harness.refresh().unwrap();
                assert!(core.set_clip_controller_events(
                    track,
                    0,
                    ClipControllerKind::Cc { number: 1 },
                    vec![ClipControllerEventContract {
                        track_id: track,
                        region_id: 0,
                        kind: ClipControllerKind::Cc { number: 1 },
                        sample: 0,
                        value: 64,
                    }],
                ));
                let clear_button = harness
                    .find_button_by_action("piano.controller_lane_clear")
                    .expect("clear lane button must paint");
                assert!(harness.click_button(clear_button).unwrap());
                assert!(
                    core.clip_controller_events_lane(
                        track,
                        0,
                        ClipControllerKind::Cc { number: 1 }
                    )
                    .is_empty(),
                    "CLEAR on MOD must empty the CC1 lane"
                );
                assert_eq!(
                    harness.app().status.get(),
                    "MOD CC1 CLEARED (not undoable): 0 POINTS"
                );
                harness.refresh().unwrap();

                // Back on VELOCITY, CLEAR resets every note on the
                // track to the default velocity in one undo entry
                // (the velocity lane has no removable points), and
                // the controller lanes survive untouched.
                seed_bend(&core);
                for (pitch, velocity, beat) in [(60u8, 64u8, 0.0f64), (64u8, 32u8, 1.0)] {
                    let start = core.beats_to_samples(beat);
                    core.set_midi_note(
                        track,
                        pitch,
                        velocity,
                        start,
                        core.beats_to_samples(beat + 1.0) - start,
                    );
                }
                harness.app().refresh_arrange_state(&core);
                let velocity_button = harness
                    .find_button("VELOCITY")
                    .expect("velocity lane button must paint");
                assert!(harness.click_button(velocity_button).unwrap());
                assert_eq!(
                    crate::ameui::shell::draw_piano::piano_controller_lane(),
                    PianoControllerLane::Velocity
                );
                harness.refresh().unwrap();
                let clear_button = harness
                    .find_button_by_action("piano.controller_lane_clear")
                    .expect("clear lane button must paint");
                assert!(harness.click_button(clear_button).unwrap());
                assert_eq!(
                    bend_lane(&core).len(),
                    1,
                    "CLEAR with the velocity lane selected must not touch controller lanes"
                );
                let velocities_of = |app: &HirariAmeApp| {
                    let mut velocities: Vec<u8> = app
                        .piano_notes
                        .get()
                        .iter()
                        .filter(|note| note.track_id == track)
                        .map(|note| note.velocity)
                        .collect();
                    velocities.sort_unstable();
                    velocities
                };
                assert_eq!(velocities_of(harness.app()), vec![100, 100]);
                assert_eq!(
                    harness.app().status.get(),
                    "VELOCITY CLEARED: 2 NOTES RESET TO 100"
                );
                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(velocities_of(harness.app()), vec![32, 64]);

                crate::ameui::shell::draw_piano::set_piano_controller_lane(lane_before);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn split_button_cuts_selected_notes_at_playhead_and_undoes() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                // A two-note chord spanning beats 0..2 plus a later
                // note the split must never touch.
                for (pitch, beat, length) in
                    [(60u8, 0.0f64, 2.0f64), (64, 0.0, 2.0), (67, 3.0, 1.0)]
                {
                    let start = core.beats_to_samples(beat);
                    core.set_midi_note(
                        track,
                        pitch,
                        90,
                        start,
                        core.beats_to_samples(beat + length) - start,
                    );
                }
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);

                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1200,
                    },
                )
                .unwrap();
                let shapes_of = |app: &HirariAmeApp| {
                    let mut shapes: Vec<(u8, f32, f32)> = app
                        .piano_notes
                        .get()
                        .iter()
                        .filter(|note| note.track_id == track)
                        .map(|note| (note.pitch, note.start_beat, note.length_beats))
                        .collect();
                    shapes.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
                    shapes
                        .into_iter()
                        .map(|(pitch, start, length)| {
                            (
                                pitch,
                                (start * 100.0).round() / 100.0,
                                (length * 100.0).round() / 100.0,
                            )
                        })
                        .collect::<Vec<_>>()
                };
                let initial = vec![(60, 0.0, 2.0), (64, 0.0, 2.0), (67, 3.0, 1.0)];
                assert_eq!(shapes_of(harness.app()), initial);
                let split_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.split_selection")
                        .expect("split button must paint")
                };

                // No selection: feedback, and no undo entry is minted.
                let top_before = core.undo_top_name();
                assert!(harness.click_button(split_button(&harness)).unwrap());
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("No note selected")
                );
                assert_eq!(shapes_of(harness.app()), initial);
                assert_eq!(core.undo_top_name(), top_before);
                harness.refresh().unwrap();

                // Selection with the playhead outside it: refused, no
                // replace and no undo entry.
                let first = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .position(|note| note.track_id == track && note.pitch == 60)
                    .expect("first chord note must mirror into the roll");
                harness.app().selected_note.set(Some(first));
                harness.app().playhead_beats.set(3.5);
                assert!(harness.click_button(split_button(&harness)).unwrap());
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("Playhead not inside selected note")
                );
                assert_eq!(shapes_of(harness.app()), initial);
                assert_eq!(core.undo_top_name(), top_before);
                harness.refresh().unwrap();

                // Locked: refused through the checked-engine report,
                // and the selection survives the refusal.
                harness.app().playhead_beats.set(1.0);
                harness.app().arrange_locked.set(true);
                assert!(harness.click_button(split_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "Split note FAILED");
                assert_eq!(shapes_of(harness.app()), initial);
                assert_eq!(harness.app().selected_note.get(), Some(first));
                harness.refresh().unwrap();

                // Unlocked with both chord notes selected (primary +
                // Shift extra): one press cuts both at beat 1 as one
                // undo transaction and clears the stale selection.
                harness.app().arrange_locked.set(false);
                let second = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .position(|note| note.track_id == track && note.pitch == 64)
                    .expect("second chord note must mirror into the roll");
                harness.app().selected_note.set(Some(first));
                harness.app().selected_notes.set(vec![second]);
                assert!(harness.click_button(split_button(&harness)).unwrap());
                assert_eq!(
                    harness.app().status.get(),
                    "NOTE SPLIT AT 1.00 BEATS: 2 NOTES"
                );
                let split_shapes = vec![
                    (60, 0.0, 1.0),
                    (64, 0.0, 1.0),
                    (60, 1.0, 1.0),
                    (64, 1.0, 1.0),
                    (67, 3.0, 1.0),
                ];
                assert_eq!(shapes_of(harness.app()), split_shapes);
                assert_eq!(harness.app().selected_note.get(), None);
                assert!(harness.app().selected_notes.get().is_empty());

                // One engine undo restores the unsplit chord, redo
                // replays the split.
                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(shapes_of(harness.app()), initial);
                core.redo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(shapes_of(harness.app()), split_shapes);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn voice_buttons_assign_selected_notes_voice_and_undo() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                for (pitch, beat, length) in
                    [(60u8, 0.0f64, 2.0f64), (64, 0.0, 2.0), (67, 3.0, 1.0)]
                {
                    let start = core.beats_to_samples(beat);
                    core.set_midi_note(
                        track,
                        pitch,
                        90,
                        start,
                        core.beats_to_samples(beat + length) - start,
                    );
                }
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);

                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1200,
                    },
                )
                .unwrap();
                let voices_of = |app: &HirariAmeApp| {
                    let mut voices: Vec<(u8, u8)> = app
                        .piano_notes
                        .get()
                        .iter()
                        .filter(|note| note.track_id == track)
                        .map(|note| (note.pitch, note.voice))
                        .collect();
                    voices.sort();
                    voices
                };
                let index_of = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>,
                                pitch: u8| {
                    harness
                        .app()
                        .piano_notes
                        .get()
                        .iter()
                        .position(|note| note.track_id == track && note.pitch == pitch)
                        .expect("note must mirror into the roll")
                };
                let voice_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>,
                                    voice: u8| {
                    harness
                        .find_button_by_action(&format!("piano.assign_voice.{voice}"))
                        .expect("voice button must paint")
                };
                assert_eq!(voices_of(harness.app()), vec![(60, 0), (64, 0), (67, 0)]);

                // No selection: feedback, and no undo entry is minted.
                let top_before = core.undo_top_name();
                assert!(harness.click_button(voice_button(&harness, 2)).unwrap());
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("No note selected")
                );
                assert_eq!(core.undo_top_name(), top_before);
                harness.refresh().unwrap();

                // Primary-only selection: V2 assigns voice 2 to pitch
                // 60 as one undo transaction; the selection relocates
                // by value onto the republished note.
                let first = index_of(&harness, 60);
                harness.app().selected_note.set(Some(first));
                assert!(harness.click_button(voice_button(&harness, 2)).unwrap());
                assert_eq!(harness.app().status.get(), "VOICE 2 ASSIGNED TO 1 NOTES");
                assert_eq!(voices_of(harness.app()), vec![(60, 1), (64, 0), (67, 0)]);
                let retained = harness
                    .app()
                    .selected_note
                    .get()
                    .expect("selection must survive the assign");
                assert_eq!(harness.app().piano_notes.get()[retained].pitch, 60);
                harness.refresh().unwrap();

                // Re-assigning the same voice refuses without a new
                // undo entry.
                let top_after_assign = core.undo_top_name();
                assert!(harness.click_button(voice_button(&harness, 2)).unwrap());
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("Selected notes already in voice 2")
                );
                assert_eq!(core.undo_top_name(), top_after_assign);
                harness.refresh().unwrap();

                // Primary + Shift extra: V3 assigns both notes in one
                // press; the unselected note keeps voice 1.
                let second = index_of(&harness, 64);
                harness.app().selected_notes.set(vec![second]);
                assert!(harness.click_button(voice_button(&harness, 3)).unwrap());
                assert_eq!(harness.app().status.get(), "VOICE 3 ASSIGNED TO 2 NOTES");
                assert_eq!(voices_of(harness.app()), vec![(60, 2), (64, 2), (67, 0)]);

                // One engine undo restores the pre-V3 voices, redo
                // replays the assign.
                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(voices_of(harness.app()), vec![(60, 1), (64, 0), (67, 0)]);
                core.redo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(voices_of(harness.app()), vec![(60, 2), (64, 2), (67, 0)]);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn grace_button_marks_and_clears_selected_notes_with_undo() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                for (pitch, beat, length) in [(60u8, 0.0f64, 2.0f64), (64, 0.0, 2.0)] {
                    let start = core.beats_to_samples(beat);
                    core.set_midi_note(
                        track,
                        pitch,
                        90,
                        start,
                        core.beats_to_samples(beat + length) - start,
                    );
                }
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);

                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1200,
                    },
                )
                .unwrap();
                let grace_of = |app: &HirariAmeApp| {
                    let mut graces: Vec<(u8, bool)> = app
                        .piano_notes
                        .get()
                        .iter()
                        .filter(|note| note.track_id == track)
                        .map(|note| (note.pitch, note.grace))
                        .collect();
                    graces.sort();
                    graces
                };
                let grace_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.toggle_grace")
                        .expect("grace button must paint")
                };
                assert_eq!(grace_of(harness.app()), vec![(60, false), (64, false)]);

                // No selection: feedback, no undo entry minted.
                let top_before = core.undo_top_name();
                assert!(harness.click_button(grace_button(&harness)).unwrap());
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("No note selected")
                );
                assert_eq!(core.undo_top_name(), top_before);
                harness.refresh().unwrap();

                // Select pitch 60: GRACE marks it (one undo entry);
                // pressing again with all-grace selected clears it.
                let first = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .position(|note| note.track_id == track && note.pitch == 60)
                    .expect("note must mirror into the roll");
                harness.app().selected_note.set(Some(first));
                assert!(harness.click_button(grace_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "GRACE MARKED ON 1 NOTES");
                assert_eq!(grace_of(harness.app()), vec![(60, true), (64, false)]);
                harness.refresh().unwrap();

                assert!(harness.click_button(grace_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "GRACE CLEARED FROM 1 NOTES");
                assert_eq!(grace_of(harness.app()), vec![(60, false), (64, false)]);

                // One undo restores the marked state, redo clears.
                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(grace_of(harness.app()), vec![(60, true), (64, false)]);
                core.redo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(grace_of(harness.app()), vec![(60, false), (64, false)]);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn stem_button_cycles_override_and_undoes() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                let start = core.beats_to_samples(0.0);
                core.set_midi_note(track, 60, 90, start, core.beats_to_samples(1.0) - start);
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1200,
                    },
                )
                .unwrap();
                let stem_of = |app: &HirariAmeApp| {
                    app.piano_notes
                        .get()
                        .iter()
                        .find(|note| note.track_id == track)
                        .map(|note| note.stem_up)
                };
                let stem_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.stem_cycle")
                        .expect("stem button must paint")
                };
                assert_eq!(stem_of(harness.app()), Some(None));
                let first = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .position(|note| note.track_id == track)
                    .expect("note must mirror into the roll");
                harness.app().selected_note.set(Some(first));

                assert!(harness.click_button(stem_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "STEM UP ON 1 NOTES");
                assert_eq!(stem_of(harness.app()), Some(Some(true)));
                harness.refresh().unwrap();
                assert!(harness.click_button(stem_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "STEM DOWN ON 1 NOTES");
                assert_eq!(stem_of(harness.app()), Some(Some(false)));
                harness.refresh().unwrap();
                assert!(harness.click_button(stem_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "STEM AUTO ON 1 NOTES");
                assert_eq!(stem_of(harness.app()), Some(None));

                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(stem_of(harness.app()), Some(Some(false)));
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn fermata_button_marks_and_clears_selected_notes_with_undo() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                let start = core.beats_to_samples(0.0);
                core.set_midi_note(track, 60, 90, start, core.beats_to_samples(1.0) - start);
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1200,
                    },
                )
                .unwrap();
                let fermata_of = |app: &HirariAmeApp| {
                    app.piano_notes
                        .get()
                        .iter()
                        .find(|note| note.track_id == track)
                        .map(|note| note.fermata)
                };
                let fermata_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.toggle_fermata")
                        .expect("fermata button must paint")
                };
                assert_eq!(fermata_of(harness.app()), Some(false));
                let first = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .position(|note| note.track_id == track)
                    .expect("note must mirror into the roll");
                harness.app().selected_note.set(Some(first));

                assert!(harness.click_button(fermata_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "FERMATA MARKED ON 1 NOTES");
                assert_eq!(fermata_of(harness.app()), Some(true));
                harness.refresh().unwrap();
                assert!(harness.click_button(fermata_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "FERMATA CLEARED FROM 1 NOTES");
                assert_eq!(fermata_of(harness.app()), Some(false));

                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(fermata_of(harness.app()), Some(true));
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn drum_lane_name_field_paints_in_drum_mode() {
        // Batch 603: the drum-lane name field paints in drum
        // mode seeded with the selected lane's current label.
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                let start = core.beats_to_samples(0.0);
                core.set_midi_note(track, 36, 90, start, core.beats_to_samples(1.0) - start);
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.drum_mode.set(true);
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let first = app
                    .piano_notes
                    .get()
                    .iter()
                    .position(|note| note.track_id == track)
                    .expect("note must mirror into the roll");
                app.selected_note.set(Some(first));
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1200,
                    },
                )
                .unwrap();
                harness.refresh().unwrap();
                let nodes = ame_ui::testing::collect_layout_tree(&harness);
                let found = nodes.iter().any(|node| {
                    matches!(
                        &node.kind,
                        ame_ui::view::ViewKind::TextField {
                            submit_action_id,
                            value,
                            ..
                        } if submit_action_id.as_deref() == Some("piano.drum_lane_name")
                            && value == "Bass Drum 1"
                    )
                });
                assert!(
                    found,
                    "drum lane name field must paint in drum mode with the GM label"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn volta_button_marks_and_clears_selected_notes_with_undo() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                let start = core.beats_to_samples(0.0);
                core.set_midi_note(track, 60, 90, start, core.beats_to_samples(1.0) - start);
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1200,
                    },
                )
                .unwrap();
                let volta_of = |app: &HirariAmeApp| {
                    app.piano_notes
                        .get()
                        .iter()
                        .find(|note| note.track_id == track)
                        .map(|note| note.volta)
                };
                let volta_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.toggle_volta1")
                        .expect("volta button must paint")
                };
                assert_eq!(volta_of(harness.app()), Some(0));
                let first = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .position(|note| note.track_id == track)
                    .expect("note must mirror into the roll");
                harness.app().selected_note.set(Some(first));

                assert!(harness.click_button(volta_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "1ST ENDING MARKED ON 1 NOTES");
                assert_eq!(volta_of(harness.app()), Some(1));
                harness.refresh().unwrap();
                assert!(harness.click_button(volta_button(&harness)).unwrap());
                assert_eq!(
                    harness.app().status.get(),
                    "1ST ENDING CLEARED FROM 1 NOTES"
                );
                assert_eq!(volta_of(harness.app()), Some(0));

                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(volta_of(harness.app()), Some(1));
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn slur_button_pairs_selection_and_undoes() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                for pitch in [60u8, 64, 67] {
                    let start = core.beats_to_samples(f64::from(pitch - 60) / 4.0);
                    core.set_midi_note(
                        track,
                        pitch,
                        90,
                        start,
                        core.beats_to_samples(f64::from(pitch - 60) / 4.0 + 0.2) - start,
                    );
                }
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1200,
                    },
                )
                .unwrap();
                let flags_of = |app: &HirariAmeApp| {
                    let mut flags: Vec<(u8, bool, bool)> = app
                        .piano_notes
                        .get()
                        .iter()
                        .filter(|note| note.track_id == track)
                        .map(|note| (note.pitch, note.slur_start, note.slur_end))
                        .collect();
                    flags.sort();
                    flags
                };
                let slur_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.toggle_slur")
                        .expect("slur button must paint")
                };
                assert_eq!(
                    flags_of(harness.app()),
                    vec![(60, false, false), (64, false, false), (67, false, false)]
                );
                let indexes: Vec<usize> = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .enumerate()
                    .filter(|(_, note)| note.track_id == track)
                    .map(|(index, _)| index)
                    .collect();
                harness.app().selected_notes.set(indexes.clone());
                harness.app().selected_note.set(indexes.first().copied());

                assert!(harness.click_button(slur_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "SLUR MARKED ON 2 NOTES");
                assert_eq!(
                    flags_of(harness.app()),
                    vec![(60, true, false), (64, false, false), (67, false, true)]
                );
                harness.refresh().unwrap();
                assert!(harness.click_button(slur_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "SLUR CLEARED FROM 2 NOTES");
                assert_eq!(
                    flags_of(harness.app()),
                    vec![(60, false, false), (64, false, false), (67, false, false)]
                );

                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(
                    flags_of(harness.app()),
                    vec![(60, true, false), (64, false, false), (67, false, true)]
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn hairpin_buttons_span_selection_and_undo() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                for pitch in [60u8, 64, 67] {
                    let start = core.beats_to_samples(f64::from(pitch - 60) / 4.0);
                    core.set_midi_note(
                        track,
                        pitch,
                        90,
                        start,
                        core.beats_to_samples(f64::from(pitch - 60) / 4.0 + 0.2) - start,
                    );
                }
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1200,
                    },
                )
                .unwrap();
                let roles_of = |app: &HirariAmeApp| {
                    let mut roles: Vec<(u8, u8)> = app
                        .piano_notes
                        .get()
                        .iter()
                        .filter(|note| note.track_id == track)
                        .map(|note| (note.pitch, note.hairpin))
                        .collect();
                    roles.sort();
                    roles
                };
                let button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>,
                              action: &str| {
                    harness
                        .find_button_by_action(action)
                        .expect("hairpin button must paint")
                };
                assert_eq!(roles_of(harness.app()), vec![(60, 0), (64, 0), (67, 0)]);
                let indexes: Vec<usize> = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .enumerate()
                    .filter(|(_, note)| note.track_id == track)
                    .map(|(index, _)| index)
                    .collect();
                harness.app().selected_notes.set(indexes.clone());
                harness.app().selected_note.set(indexes.first().copied());

                assert!(harness
                    .click_button(button(&harness, "piano.toggle_cresc"))
                    .unwrap());
                assert_eq!(harness.app().status.get(), "Crescendo MARKED ON 2 NOTES");
                assert_eq!(roles_of(harness.app()), vec![(60, 1), (64, 0), (67, 2)]);
                harness.refresh().unwrap();
                assert!(harness
                    .click_button(button(&harness, "piano.toggle_cresc"))
                    .unwrap());
                assert_eq!(harness.app().status.get(), "Crescendo CLEARED FROM 2 NOTES");
                assert_eq!(roles_of(harness.app()), vec![(60, 0), (64, 0), (67, 0)]);
                harness.refresh().unwrap();
                assert!(harness
                    .click_button(button(&harness, "piano.toggle_decresc"))
                    .unwrap());
                assert_eq!(harness.app().status.get(), "Decrescendo MARKED ON 2 NOTES");
                assert_eq!(roles_of(harness.app()), vec![(60, 3), (64, 0), (67, 4)]);

                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(roles_of(harness.app()), vec![(60, 0), (64, 0), (67, 0)]);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn breath_button_marks_and_clears_selected_notes_with_undo() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                let start = core.beats_to_samples(0.0);
                core.set_midi_note(track, 60, 90, start, core.beats_to_samples(1.0) - start);
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1200,
                    },
                )
                .unwrap();
                let breath_of = |app: &HirariAmeApp| {
                    app.piano_notes
                        .get()
                        .iter()
                        .find(|note| note.track_id == track)
                        .map(|note| note.breath)
                };
                let breath_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.toggle_breath")
                        .expect("breath button must paint")
                };
                assert_eq!(breath_of(harness.app()), Some(false));
                let first = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .position(|note| note.track_id == track)
                    .expect("note must mirror into the roll");
                harness.app().selected_note.set(Some(first));

                assert!(harness.click_button(breath_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "BREATH MARKED ON 1 NOTES");
                assert_eq!(breath_of(harness.app()), Some(true));
                harness.refresh().unwrap();
                assert!(harness.click_button(breath_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "BREATH CLEARED FROM 1 NOTES");
                assert_eq!(breath_of(harness.app()), Some(false));

                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(breath_of(harness.app()), Some(true));
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn ottava_button_marks_span_and_undoes() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                for pitch in [72u8, 76, 79] {
                    let start = core.beats_to_samples(f64::from(pitch - 72) / 4.0);
                    core.set_midi_note(
                        track,
                        pitch,
                        90,
                        start,
                        core.beats_to_samples(f64::from(pitch - 72) / 4.0 + 0.2) - start,
                    );
                }
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1200,
                    },
                )
                .unwrap();
                let roles_of = |app: &HirariAmeApp| {
                    let mut roles: Vec<(u8, u8)> = app
                        .piano_notes
                        .get()
                        .iter()
                        .filter(|note| note.track_id == track)
                        .map(|note| (note.pitch, note.ottava))
                        .collect();
                    roles.sort();
                    roles
                };
                let ottava_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.toggle_8va")
                        .expect("8va button must paint")
                };
                assert_eq!(roles_of(harness.app()), vec![(72, 0), (76, 0), (79, 0)]);
                let indexes: Vec<usize> = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .enumerate()
                    .filter(|(_, note)| note.track_id == track)
                    .map(|(index, _)| index)
                    .collect();
                harness.app().selected_notes.set(indexes.clone());
                harness.app().selected_note.set(indexes.first().copied());

                assert!(harness.click_button(ottava_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "8VA MARKED ON 2 NOTES");
                assert_eq!(roles_of(harness.app()), vec![(72, 1), (76, 0), (79, 2)]);
                harness.refresh().unwrap();
                assert!(harness.click_button(ottava_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "8VA CLEARED FROM 2 NOTES");
                assert_eq!(roles_of(harness.app()), vec![(72, 0), (76, 0), (79, 0)]);

                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(roles_of(harness.app()), vec![(72, 1), (76, 0), (79, 2)]);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn ornament_button_cycles_marks_with_undo() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                for pitch in [60u8, 64, 67] {
                    let start = core.beats_to_samples(f64::from(pitch - 60) / 4.0);
                    core.set_midi_note(
                        track,
                        pitch,
                        90,
                        start,
                        core.beats_to_samples(f64::from(pitch - 60) / 4.0 + 0.2) - start,
                    );
                }
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1200,
                    },
                )
                .unwrap();
                let ornaments_of = |app: &HirariAmeApp| {
                    let mut marks: Vec<(u8, u8)> = app
                        .piano_notes
                        .get()
                        .iter()
                        .filter(|note| note.track_id == track)
                        .map(|note| (note.pitch, note.ornament))
                        .collect();
                    marks.sort();
                    marks
                };
                let ornament_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.cycle_ornament")
                        .expect("ornament button must paint")
                };
                assert_eq!(ornaments_of(harness.app()), vec![(60, 0), (64, 0), (67, 0)]);
                let indexes: Vec<usize> = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .enumerate()
                    .filter(|(_, note)| note.track_id == track)
                    .map(|(index, _)| index)
                    .collect();
                harness.app().selected_notes.set(indexes.clone());
                harness.app().selected_note.set(indexes.first().copied());

                assert!(harness.click_button(ornament_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "ORNAMENT TRILL ON 3 NOTES");
                assert_eq!(ornaments_of(harness.app()), vec![(60, 1), (64, 1), (67, 1)]);
                harness.refresh().unwrap();
                assert!(harness.click_button(ornament_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "ORNAMENT TURN ON 3 NOTES");
                assert_eq!(ornaments_of(harness.app()), vec![(60, 2), (64, 2), (67, 2)]);

                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(ornaments_of(harness.app()), vec![(60, 1), (64, 1), (67, 1)]);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn arpeggio_button_marks_and_clears_selected_notes_with_undo() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                let start = core.beats_to_samples(0.0);
                core.set_midi_note(track, 60, 90, start, core.beats_to_samples(1.0) - start);
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1200,
                    },
                )
                .unwrap();
                let arpeggio_of = |app: &HirariAmeApp| {
                    app.piano_notes
                        .get()
                        .iter()
                        .find(|note| note.track_id == track)
                        .map(|note| note.arpeggio)
                };
                let arpeggio_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.toggle_arpeggio")
                        .expect("arpeggio button must paint")
                };
                assert_eq!(arpeggio_of(harness.app()), Some(false));
                let first = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .position(|note| note.track_id == track)
                    .expect("note must mirror into the roll");
                harness.app().selected_note.set(Some(first));

                assert!(harness.click_button(arpeggio_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "ARPEGGIO MARKED ON 1 NOTES");
                assert_eq!(arpeggio_of(harness.app()), Some(true));
                harness.refresh().unwrap();
                assert!(harness.click_button(arpeggio_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "ARPEGGIO CLEARED FROM 1 NOTES");
                assert_eq!(arpeggio_of(harness.app()), Some(false));

                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(arpeggio_of(harness.app()), Some(true));
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn tremolo_button_cycles_slashes_with_undo() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                for pitch in [60u8, 64, 67] {
                    let start = core.beats_to_samples(f64::from(pitch - 60) / 4.0);
                    core.set_midi_note(
                        track,
                        pitch,
                        90,
                        start,
                        core.beats_to_samples(f64::from(pitch - 60) / 4.0 + 0.2) - start,
                    );
                }
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1200,
                    },
                )
                .unwrap();
                let counts_of = |app: &HirariAmeApp| {
                    let mut counts: Vec<(u8, u8)> = app
                        .piano_notes
                        .get()
                        .iter()
                        .filter(|note| note.track_id == track)
                        .map(|note| (note.pitch, note.tremolo))
                        .collect();
                    counts.sort();
                    counts
                };
                let tremolo_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.cycle_tremolo")
                        .expect("tremolo button must paint")
                };
                assert_eq!(counts_of(harness.app()), vec![(60, 0), (64, 0), (67, 0)]);
                let indexes: Vec<usize> = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .enumerate()
                    .filter(|(_, note)| note.track_id == track)
                    .map(|(index, _)| index)
                    .collect();
                harness.app().selected_notes.set(indexes.clone());
                harness.app().selected_note.set(indexes.first().copied());

                assert!(harness.click_button(tremolo_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "TREMOLO 1 SLASH ON 3 NOTES");
                assert_eq!(counts_of(harness.app()), vec![(60, 1), (64, 1), (67, 1)]);
                harness.refresh().unwrap();
                assert!(harness.click_button(tremolo_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "TREMOLO 2 SLASH ON 3 NOTES");
                assert_eq!(counts_of(harness.app()), vec![(60, 2), (64, 2), (67, 2)]);

                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(counts_of(harness.app()), vec![(60, 1), (64, 1), (67, 1)]);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn gliss_button_pairs_selection_and_undoes() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                for pitch in [60u8, 64, 67] {
                    let start = core.beats_to_samples(f64::from(pitch - 60) / 4.0);
                    core.set_midi_note(
                        track,
                        pitch,
                        90,
                        start,
                        core.beats_to_samples(f64::from(pitch - 60) / 4.0 + 0.2) - start,
                    );
                }
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1200,
                    },
                )
                .unwrap();
                let flags_of = |app: &HirariAmeApp| {
                    let mut flags: Vec<(u8, bool, bool)> = app
                        .piano_notes
                        .get()
                        .iter()
                        .filter(|note| note.track_id == track)
                        .map(|note| (note.pitch, note.gliss_start, note.gliss_end))
                        .collect();
                    flags.sort();
                    flags
                };
                let gliss_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.toggle_gliss")
                        .expect("gliss button must paint")
                };
                assert_eq!(
                    flags_of(harness.app()),
                    vec![(60, false, false), (64, false, false), (67, false, false)]
                );
                let indexes: Vec<usize> = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .enumerate()
                    .filter(|(_, note)| note.track_id == track)
                    .map(|(index, _)| index)
                    .collect();
                harness.app().selected_notes.set(indexes.clone());
                harness.app().selected_note.set(indexes.first().copied());

                assert!(harness.click_button(gliss_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "GLISSANDO MARKED ON 2 NOTES");
                assert_eq!(
                    flags_of(harness.app()),
                    vec![(60, true, false), (64, false, false), (67, false, true)]
                );
                harness.refresh().unwrap();
                assert!(harness.click_button(gliss_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "GLISSANDO CLEARED FROM 2 NOTES");
                assert_eq!(
                    flags_of(harness.app()),
                    vec![(60, false, false), (64, false, false), (67, false, false)]
                );

                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(
                    flags_of(harness.app()),
                    vec![(60, true, false), (64, false, false), (67, false, true)]
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn cue_button_marks_and_clears_selected_notes_with_undo() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                let start = core.beats_to_samples(0.0);
                core.set_midi_note(track, 60, 90, start, core.beats_to_samples(1.0) - start);
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1200,
                    },
                )
                .unwrap();
                let cue_of = |app: &HirariAmeApp| {
                    app.piano_notes
                        .get()
                        .iter()
                        .find(|note| note.track_id == track)
                        .map(|note| note.cue)
                };
                let cue_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.toggle_cue")
                        .expect("cue button must paint")
                };
                assert_eq!(cue_of(harness.app()), Some(false));
                let first = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .position(|note| note.track_id == track)
                    .expect("note must mirror into the roll");
                harness.app().selected_note.set(Some(first));

                assert!(harness.click_button(cue_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "CUE MARKED ON 1 NOTES");
                assert_eq!(cue_of(harness.app()), Some(true));
                harness.refresh().unwrap();
                assert!(harness.click_button(cue_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "CUE CLEARED FROM 1 NOTES");
                assert_eq!(cue_of(harness.app()), Some(false));

                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(cue_of(harness.app()), Some(true));
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn harmonic_button_marks_and_clears_selected_notes_with_undo() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                let start = core.beats_to_samples(0.0);
                core.set_midi_note(track, 60, 90, start, core.beats_to_samples(1.0) - start);
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1200,
                    },
                )
                .unwrap();
                let harmonic_of = |app: &HirariAmeApp| {
                    app.piano_notes
                        .get()
                        .iter()
                        .find(|note| note.track_id == track)
                        .map(|note| note.harmonic)
                };
                let harmonic_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.toggle_harmonic")
                        .expect("harmonic button must paint")
                };
                assert_eq!(harmonic_of(harness.app()), Some(false));
                let first = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .position(|note| note.track_id == track)
                    .expect("note must mirror into the roll");
                harness.app().selected_note.set(Some(first));

                assert!(harness.click_button(harmonic_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "HARMONIC MARKED ON 1 NOTES");
                assert_eq!(harmonic_of(harness.app()), Some(true));
                harness.refresh().unwrap();
                assert!(harness.click_button(harmonic_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "HARMONIC CLEARED FROM 1 NOTES");
                assert_eq!(harmonic_of(harness.app()), Some(false));

                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(harmonic_of(harness.app()), Some(true));
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn fingering_button_cycles_digits_with_undo() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                for pitch in [60u8, 64, 67] {
                    let start = core.beats_to_samples(f64::from(pitch - 60) / 4.0);
                    core.set_midi_note(
                        track,
                        pitch,
                        90,
                        start,
                        core.beats_to_samples(f64::from(pitch - 60) / 4.0 + 0.2) - start,
                    );
                }
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1200,
                    },
                )
                .unwrap();
                let digits_of = |app: &HirariAmeApp| {
                    let mut digits: Vec<(u8, u8)> = app
                        .piano_notes
                        .get()
                        .iter()
                        .filter(|note| note.track_id == track)
                        .map(|note| (note.pitch, note.fingering))
                        .collect();
                    digits.sort();
                    digits
                };
                let fingering_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.cycle_fingering")
                        .expect("fingering button must paint")
                };
                assert_eq!(digits_of(harness.app()), vec![(60, 0), (64, 0), (67, 0)]);
                let indexes: Vec<usize> = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .enumerate()
                    .filter(|(_, note)| note.track_id == track)
                    .map(|(index, _)| index)
                    .collect();
                harness.app().selected_notes.set(indexes.clone());
                harness.app().selected_note.set(indexes.first().copied());

                assert!(harness.click_button(fingering_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "FINGERING 1 ON 3 NOTES");
                assert_eq!(digits_of(harness.app()), vec![(60, 1), (64, 1), (67, 1)]);
                harness.refresh().unwrap();
                assert!(harness.click_button(fingering_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "FINGERING 2 ON 3 NOTES");
                assert_eq!(digits_of(harness.app()), vec![(60, 2), (64, 2), (67, 2)]);

                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(digits_of(harness.app()), vec![(60, 1), (64, 1), (67, 1)]);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn let_ring_button_marks_and_clears_selected_notes_with_undo() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                let start = core.beats_to_samples(0.0);
                core.set_midi_note(track, 60, 90, start, core.beats_to_samples(1.0) - start);
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1200,
                    },
                )
                .unwrap();
                let let_ring_of = |app: &HirariAmeApp| {
                    app.piano_notes
                        .get()
                        .iter()
                        .find(|note| note.track_id == track)
                        .map(|note| note.let_ring)
                };
                let let_ring_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.toggle_let_ring")
                        .expect("let-ring button must paint")
                };
                assert_eq!(let_ring_of(harness.app()), Some(false));
                let first = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .position(|note| note.track_id == track)
                    .expect("note must mirror into the roll");
                harness.app().selected_note.set(Some(first));

                assert!(harness.click_button(let_ring_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "LET-RING MARKED ON 1 NOTES");
                assert_eq!(let_ring_of(harness.app()), Some(true));
                harness.refresh().unwrap();
                assert!(harness.click_button(let_ring_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "LET-RING CLEARED FROM 1 NOTES");
                assert_eq!(let_ring_of(harness.app()), Some(false));

                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(let_ring_of(harness.app()), Some(true));
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn slash_head_button_marks_and_clears_selected_notes_with_undo() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                let start = core.beats_to_samples(0.0);
                core.set_midi_note(track, 60, 90, start, core.beats_to_samples(1.0) - start);
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1200,
                    },
                )
                .unwrap();
                let slash_of = |app: &HirariAmeApp| {
                    app.piano_notes
                        .get()
                        .iter()
                        .find(|note| note.track_id == track)
                        .map(|note| note.slash_head)
                };
                let slash_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.toggle_slash_head")
                        .expect("slash-head button must paint")
                };
                assert_eq!(slash_of(harness.app()), Some(false));
                let first = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .position(|note| note.track_id == track)
                    .expect("note must mirror into the roll");
                harness.app().selected_note.set(Some(first));

                assert!(harness.click_button(slash_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "SLASH HEAD MARKED ON 1 NOTES");
                assert_eq!(slash_of(harness.app()), Some(true));
                harness.refresh().unwrap();
                assert!(harness.click_button(slash_button(&harness)).unwrap());
                assert_eq!(
                    harness.app().status.get(),
                    "SLASH HEAD CLEARED FROM 1 NOTES"
                );
                assert_eq!(slash_of(harness.app()), Some(false));

                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(slash_of(harness.app()), Some(true));
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn string_number_button_cycles_digits_with_undo() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                for pitch in [60u8, 64, 67] {
                    let start = core.beats_to_samples(f64::from(pitch - 60) / 4.0);
                    core.set_midi_note(
                        track,
                        pitch,
                        90,
                        start,
                        core.beats_to_samples(f64::from(pitch - 60) / 4.0 + 0.2) - start,
                    );
                }
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1200,
                    },
                )
                .unwrap();
                let strings_of = |app: &HirariAmeApp| {
                    let mut strings: Vec<(u8, u8)> = app
                        .piano_notes
                        .get()
                        .iter()
                        .filter(|note| note.track_id == track)
                        .map(|note| (note.pitch, note.string_number))
                        .collect();
                    strings.sort();
                    strings
                };
                let string_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.cycle_string_number")
                        .expect("string button must paint")
                };
                assert_eq!(strings_of(harness.app()), vec![(60, 0), (64, 0), (67, 0)]);
                let indexes: Vec<usize> = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .enumerate()
                    .filter(|(_, note)| note.track_id == track)
                    .map(|(index, _)| index)
                    .collect();
                harness.app().selected_notes.set(indexes.clone());
                harness.app().selected_note.set(indexes.first().copied());

                assert!(harness.click_button(string_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "STRING 1 ON 3 NOTES");
                assert_eq!(strings_of(harness.app()), vec![(60, 1), (64, 1), (67, 1)]);
                harness.refresh().unwrap();
                assert!(harness.click_button(string_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "STRING 2 ON 3 NOTES");
                assert_eq!(strings_of(harness.app()), vec![(60, 2), (64, 2), (67, 2)]);

                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(strings_of(harness.app()), vec![(60, 1), (64, 1), (67, 1)]);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn paren_button_marks_and_clears_selected_notes_with_undo() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                let start = core.beats_to_samples(0.0);
                core.set_midi_note(track, 60, 90, start, core.beats_to_samples(1.0) - start);
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1200,
                    },
                )
                .unwrap();
                let paren_of = |app: &HirariAmeApp| {
                    app.piano_notes
                        .get()
                        .iter()
                        .find(|note| note.track_id == track)
                        .map(|note| note.parenthesized)
                };
                let paren_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.toggle_parenthesized")
                        .expect("paren button must paint")
                };
                assert_eq!(paren_of(harness.app()), Some(false));
                let first = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .position(|note| note.track_id == track)
                    .expect("note must mirror into the roll");
                harness.app().selected_note.set(Some(first));

                assert!(harness.click_button(paren_button(&harness)).unwrap());
                assert_eq!(
                    harness.app().status.get(),
                    "PARENTHESIZED MARKED ON 1 NOTES"
                );
                assert_eq!(paren_of(harness.app()), Some(true));
                harness.refresh().unwrap();
                assert!(harness.click_button(paren_button(&harness)).unwrap());
                assert_eq!(
                    harness.app().status.get(),
                    "PARENTHESIZED CLEARED FROM 1 NOTES"
                );
                assert_eq!(paren_of(harness.app()), Some(false));

                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(paren_of(harness.app()), Some(true));
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn split_button_skips_other_track_selection_and_retains_it_on_refusal() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track_a = core.add_midi_track();
                let track_b = core.add_midi_track();
                assert_ne!(track_a, 0);
                assert_ne!(track_b, 0);
                assert_ne!(track_a, track_b);
                // One 2-beat note per track, both spanning beat 1.
                for (track, pitch) in [(track_a, 60u8), (track_b, 62)] {
                    let start = core.beats_to_samples(0.0);
                    core.set_midi_note(track, pitch, 90, start, core.beats_to_samples(2.0) - start);
                }
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                // The roll edits track B; track A's note is a ghost.
                app.piano_track.set(track_b);
                app.refresh_arrange_state(&core);

                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1200,
                    },
                )
                .unwrap();
                let split_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.split_selection")
                        .expect("split button must paint")
                };
                let index_of = |app: &HirariAmeApp, track: u32, pitch: u8| {
                    app.piano_notes
                        .get()
                        .iter()
                        .position(|note| note.track_id == track && note.pitch == pitch)
                        .expect("seeded note must mirror into the roll")
                };
                let shapes_on = |app: &HirariAmeApp, track: u32| {
                    let mut shapes: Vec<(u8, f32, f32)> = app
                        .piano_notes
                        .get()
                        .iter()
                        .filter(|note| note.track_id == track)
                        .map(|note| {
                            (
                                note.pitch,
                                (note.start_beat * 100.0).round() / 100.0,
                                (note.length_beats * 100.0).round() / 100.0,
                            )
                        })
                        .collect();
                    shapes.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
                    shapes
                };
                let a_index = index_of(harness.app(), track_a, 60);
                let b_index = index_of(harness.app(), track_b, 62);

                // Only the other track's note selected: the cut
                // refuses honestly (not "playhead outside"), retains
                // the selection, and mints no undo entry.
                harness.app().selected_note.set(Some(a_index));
                harness.app().selected_notes.set(Vec::new());
                harness.app().playhead_beats.set(1.0);
                let top_before = core.undo_top_name();
                assert!(harness.click_button(split_button(&harness)).unwrap());
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("No selected note on this track; 1 selected on other tracks skipped")
                );
                assert_eq!(harness.app().selected_note.get(), Some(a_index));
                assert_eq!(shapes_on(harness.app(), track_a), vec![(60, 0.0, 2.0)]);
                assert_eq!(shapes_on(harness.app(), track_b), vec![(62, 0.0, 2.0)]);
                assert_eq!(core.undo_top_name(), top_before);
                harness.refresh().unwrap();

                // Cross-track selection: the track-B primary splits,
                // the track-A extra is reported skipped and retained
                // at its republished index.
                harness.app().selected_note.set(Some(b_index));
                harness.app().selected_notes.set(vec![a_index]);
                assert!(harness.click_button(split_button(&harness)).unwrap());
                assert_eq!(
                    harness.app().status.get(),
                    "NOTE SPLIT AT 1.00 BEATS: 1 NOTES; 1 SELECTED ON OTHER TRACKS SKIPPED"
                );
                assert_eq!(
                    shapes_on(harness.app(), track_b),
                    vec![(62, 0.0, 1.0), (62, 1.0, 1.0)]
                );
                assert_eq!(shapes_on(harness.app(), track_a), vec![(60, 0.0, 2.0)]);
                let a_retained = index_of(harness.app(), track_a, 60);
                assert_eq!(harness.app().selected_note.get(), None);
                assert_eq!(harness.app().selected_notes.get(), vec![a_retained]);
                harness.refresh().unwrap();

                // Forced engine refusal: a NUL in the lyric passes
                // UI-side clamping but fails core contract
                // validation (the `replace_notes` refusal precedent
                // in mod.rs), so the split replace is refused.
                let mut poisoned = harness.app().piano_notes.get();
                let poison_index = poisoned
                    .iter()
                    .position(|note| {
                        note.track_id == track_b && note.pitch == 62 && note.start_beat == 0.0
                    })
                    .expect("first split half must mirror into the roll");
                poisoned[poison_index].lyric = "bad\0lyric".to_owned();
                harness.app().piano_notes.set(poisoned);
                let b_first = index_of(harness.app(), track_b, 62);
                harness.app().selected_note.set(Some(b_first));
                harness.app().selected_notes.set(vec![a_retained]);
                harness.app().playhead_beats.set(0.5);
                let status_before = harness.app().status.get();
                let top_before = core.undo_top_name();
                assert!(harness.click_button(split_button(&harness)).unwrap());
                // Feedback surfaces the refusal (no success status),
                // the whole selection is retained, and the engine
                // notes republish unchanged with no undo entry.
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("Split note FAILED; 1 selected on other tracks skipped")
                );
                assert_eq!(harness.app().status.get(), status_before);
                assert_eq!(harness.app().selected_note.get(), Some(b_first));
                assert_eq!(harness.app().selected_notes.get(), vec![a_retained]);
                assert_eq!(index_of(harness.app(), track_b, 62), b_first);
                assert_eq!(index_of(harness.app(), track_a, 60), a_retained);
                assert_eq!(
                    shapes_on(harness.app(), track_b),
                    vec![(62, 0.0, 1.0), (62, 1.0, 1.0)]
                );
                assert_eq!(shapes_on(harness.app(), track_a), vec![(60, 0.0, 2.0)]);
                assert_eq!(core.undo_top_name(), top_before);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn previews_split_note_at_playhead() {
        // PNG preview (manual): HIRARI_SPLIT_SHOT=/path/out.png
        // renders the MIDI workspace right after SPLIT cut a selected
        // 4-beat note at the beat-2 playhead into two 2-beat notes.
        let Ok(output) = std::env::var("HIRARI_SPLIT_SHOT") else {
            return;
        };
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(move || {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                let start = core.beats_to_samples(0.0);
                core.set_midi_note(track, 60, 100, start, core.beats_to_samples(4.0) - start);
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let first = app
                    .piano_notes
                    .get()
                    .iter()
                    .position(|note| note.track_id == track)
                    .expect("seeded note must mirror into the roll");
                app.selected_note.set(Some(first));
                app.playhead_beats.set(2.0);

                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1200,
                    },
                )
                .unwrap();
                let split = harness
                    .find_button_by_action("piano.split_selection")
                    .expect("split button must paint");
                assert!(harness.click_button(split).unwrap());
                assert_eq!(
                    harness.app().status.get(),
                    "NOTE SPLIT AT 2.00 BEATS: 1 NOTES"
                );
                harness.refresh().unwrap();
                // Frame the shot on the first two bars so the two
                // halves read at a glance instead of the default
                // whole-timeline fit shrinking them to a sliver.
                harness.app().timeline_end_beats.set(8.0);
                harness
                    .render_frame_png(std::path::Path::new(&output))
                    .unwrap();
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn convert_note_expression_button_converts_controller_lanes_and_reports() {
        use crate::ameui::shell::draw_piano::{set_piano_controller_lane, PianoControllerLane};
        use hirari_core_bridge::project_contracts::{
            ClipControllerEventContract, ClipControllerKind,
        };
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                let start = core.beats_to_samples(0.0);
                let length = core.beats_to_samples(2.0) - start;
                core.set_midi_note(track, 60, 100, start, length);
                assert!(core.set_clip_controller_events(
                    track,
                    0,
                    ClipControllerKind::Cc { number: 74 },
                    vec![ClipControllerEventContract {
                        track_id: track,
                        region_id: 0,
                        kind: ClipControllerKind::Cc { number: 74 },
                        sample: start + length / 2,
                        value: 127,
                    }],
                ));
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                set_piano_controller_lane(PianoControllerLane::Velocity);

                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1400,
                    },
                )
                .unwrap();
                let convert = harness
                    .find_button_by_action("piano.convert_note_expression")
                    .expect("convert button must paint");
                assert!(harness.click_button(convert).unwrap());
                assert_eq!(
                    harness.app().status.get(),
                    "NOTE EXPRESSION: 1 POINTS ON 1 NOTES (0 LEFT)"
                );
                let curves: serde_json::Value =
                    serde_json::from_str(&core.midi_note_expression_json(track, start, 60))
                        .expect("expression JSON must parse");
                let curves = curves.as_array().expect("curves array");
                assert_eq!(curves.len(), 1);
                assert_eq!(curves[0]["parameter"], serde_json::json!("controller:74"));
                assert_eq!(curves[0]["points"][0]["offset_samples"], length / 2);
                assert_eq!(curves[0]["points"][0]["value"].as_f64(), Some(1.0));

                // One undo step takes the conversion back.
                core.undo();
                assert_eq!(core.midi_note_expression_json(track, start, 60), "[]");
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn snap_to_scale_button_moves_selected_notes_and_undoes_in_one_step() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                assert!(core.set_tonal_scale(0, 0));
                for (pitch, beat) in [(61u8, 0.0f64), (66, 1.0), (63, 2.0)] {
                    let start = core.beats_to_samples(beat);
                    let end = core.beats_to_samples(beat + 0.5);
                    core.set_midi_note(track, pitch, 100, start, end - start);
                }
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1400,
                    },
                )
                .unwrap();
                let pitches = |app: &HirariAmeApp| -> Vec<(u8, f32)> {
                    let mut pitches: Vec<(u8, f32)> = app
                        .piano_notes
                        .get()
                        .iter()
                        .filter(|note| note.track_id == track)
                        .map(|note| (note.pitch, note.start_beat))
                        .collect();
                    pitches.sort_by(|a, b| a.1.total_cmp(&b.1));
                    pitches
                };
                assert_eq!(
                    pitches(harness.app()),
                    vec![(61, 0.0), (66, 1.0), (63, 2.0)]
                );
                let button = harness
                    .find_button_by_action("piano.snap_to_scale")
                    .expect("snap to scale button must paint");

                // No selection: reports and changes nothing.
                assert!(harness.click_button(button).unwrap());
                assert_eq!(harness.app().status.get(), "SCALE SNAP: NO SELECTION");
                harness.refresh().unwrap();

                let indexes: Vec<usize> = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .enumerate()
                    .filter(|(_, note)| note.track_id == track)
                    .map(|(index, _)| index)
                    .collect();
                harness.app().selected_note.set(Some(indexes[0]));
                harness
                    .app()
                    .selected_notes
                    .set(vec![indexes[1], indexes[2]]);
                assert!(harness.click_button(button).unwrap());
                assert_eq!(harness.app().status.get(), "SCALE SNAP: 3 NOTES");
                assert_eq!(
                    pitches(harness.app()),
                    vec![(60, 0.0), (65, 1.0), (62, 2.0)]
                );
                harness.refresh().unwrap();

                // Already in scale: the second press reports all in scale.
                assert!(harness.click_button(button).unwrap());
                assert_eq!(harness.app().status.get(), "SCALE SNAP: ALL IN SCALE");
                harness.refresh().unwrap();

                // One engine undo restores all three pitches.
                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(
                    pitches(harness.app()),
                    vec![(61, 0.0), (66, 1.0), (63, 2.0)]
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
