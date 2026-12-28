//! View card for editing the selected note's expression curves (MIDI page).
use crate::ameui::*;
use hirari_core_bridge::mpe::{NoteExpressionParameter, NoteExpressionPoint};

/// The curve tag for a parameter (`PITCH`, `PRESSURE`, `TIMBRE` or
/// `CONTROLLER:N`).
fn note_expression_parameter_tag(parameter: NoteExpressionParameter) -> String {
    match parameter {
        NoteExpressionParameter::Pitch => "PITCH".to_owned(),
        NoteExpressionParameter::Pressure => "PRESSURE".to_owned(),
        NoteExpressionParameter::Timbre => "TIMBRE".to_owned(),
        NoteExpressionParameter::Controller(controller) => format!("CONTROLLER:{controller}"),
    }
}

/// One-line summaries of the mirrored expression curves on the note.
fn note_expression_curve_lines(
    curves: &[(NoteExpressionParameter, Vec<NoteExpressionPoint>)],
) -> Vec<String> {
    curves
        .iter()
        .map(|(parameter, points)| {
            let parameter = note_expression_parameter_tag(*parameter);
            let first = points.first().map_or(0.0, |point| point.value);
            let last = points.last().map_or(0.0, |point| point.value);
            format!(
                "{parameter}: {} POINTS, {first:.2} -> {last:.2}",
                points.len()
            )
        })
        .collect()
}

/// Builds one NOTE EXPRESSION card button: a parameter button sets the
/// default two-point ramp (0.0 to 1.0 across the note) on the selected
/// note, and `parameter == None` clears every curve. Each edit goes
/// through the undo-recorded core call and reports on the card status.
fn note_expression_button(
    label: &str,
    action: &str,
    parameter: Option<hirari_core_bridge::mpe::NoteExpressionParameter>,
    core: Option<Rc<HirariCore>>,
    notes_state: State<Vec<PianoNote>>,
    selected_note: State<Option<usize>>,
    locked: State<bool>,
    status: State<String>,
) -> View {
    let label_owned = label.to_owned();
    ButtonView::new(label)
        .action_id(action)
        .secondary()
        .disabled(locked.get())
        .on_press(move |_| {
            if locked.get() {
                return;
            }
            let Some(core) = &core else {
                status.set("NOTE EXPRESSION FAILED".to_owned());
                return;
            };
            let Some(note) = selected_note
                .get()
                .and_then(|index| notes_state.get().get(index).cloned())
            else {
                status.set("NOTE EXPRESSION NEEDS A SELECTED NOTE".to_owned());
                return;
            };
            let start = core.beats_to_samples(f64::from(note.start_beat.max(0.0)));
            let end = core.beats_to_samples(f64::from(
                note.start_beat.max(0.0) + note.length_beats.max(0.015625),
            ));
            let length = end.saturating_sub(start).max(1);
            match parameter {
                None => {
                    if core.clear_midi_note_expression(note.track_id, start, note.pitch) {
                        status.set("NOTE EXPRESSION CLEARED".to_owned());
                        crate::ameui::republish_notes_from_engine(core, &notes_state);
                    } else {
                        status.set("NOTE EXPRESSION CLEAR FAILED".to_owned());
                    }
                }
                Some(parameter) => {
                    let points = vec![
                        hirari_core_bridge::mpe::NoteExpressionPoint {
                            offset_samples: 0,
                            value: 0.0,
                        },
                        hirari_core_bridge::mpe::NoteExpressionPoint {
                            offset_samples: length,
                            value: 1.0,
                        },
                    ];
                    if core.set_midi_note_expression(
                        note.track_id,
                        start,
                        note.pitch,
                        parameter,
                        points,
                    ) {
                        status.set(format!("NOTE EXPRESSION {label_owned} SET"));
                        crate::ameui::republish_notes_from_engine(core, &notes_state);
                    } else {
                        status.set("NOTE EXPRESSION FAILED".to_owned());
                    }
                }
            }
        })
        .into()
}

impl HirariAmeApp {
    pub(crate) fn note_expression_card_view(&self) -> View {
        // NOTE EXPRESSION card (MIDI page): edits the selected piano-roll
        // note's expression curves through the core (undo-recorded). The
        // curves are mirrored from the core on every paint.
        let notes = self.piano_notes.get();
        let selected = self
            .selected_note
            .get()
            .and_then(|index| notes.get(index).cloned());
        let mut views: Vec<View> = vec![icon("midi"), View::Text("NOTE EXPRESSION".to_owned()).font_size(13).weight(ame_ui::view::TextWeight::Bold)];
        let Some(note) = selected else {
            views.push(View::Caption(
                "Select a note in the piano roll to edit its expression curves.".to_owned(),
            ));
            views.push(View::Caption(self.note_expr_status.get()));
            return View::Card(views);
        };
        views.push(View::Caption(format!(
            "NOTE {} / PITCH {} / {:.2} BEATS",
            note.track_id, note.pitch, note.length_beats
        )));
        let lines = note_expression_curve_lines(&note.note_expression);
        if lines.is_empty() {
            views.push(View::Caption(
                "No expression curves on this note.".to_owned(),
            ));
        } else {
            for line in lines {
                views.push(View::Caption(line));
            }
        }
        let button = |label: &str, action: &str, parameter| {
            note_expression_button(
                label,
                action,
                parameter,
                self.core.clone(),
                self.piano_notes.clone(),
                self.selected_note.clone(),
                self.arrange_locked.clone(),
                self.note_expr_status.clone(),
            )
        };
        views.push(View::HStack(vec![
            button(
                "PITCH CURVE",
                "note_expr.pitch",
                Some(NoteExpressionParameter::Pitch),
            ),
            button(
                "PRESSURE CURVE",
                "note_expr.pressure",
                Some(NoteExpressionParameter::Pressure),
            ),
            button(
                "TIMBRE CURVE",
                "note_expr.timbre",
                Some(NoteExpressionParameter::Timbre),
            ),
        ]));
        views.push(View::HStack(vec![
            button(
                "CC74 CURVE",
                "note_expr.controller_74",
                Some(NoteExpressionParameter::Controller(74)),
            ),
            button("CLEAR CURVES", "note_expr.clear", None),
        ]));
        views.push(View::Caption(self.note_expr_status.get()));
        let copy_core = self.core.clone();
        let copy_notes = self.piano_notes.clone();
        let copy_selected = self.selected_note.clone();
        let copy_multi = self.selected_notes.clone();
        let copy_locked = self.arrange_locked.clone();
        let copy_status = self.note_expr_status.clone();
        let copy_button = ButtonView::new("COPY TO SELECTED")
            .action_id("note_expr.copy_selected")
            .secondary()
            .disabled(self.arrange_locked.get())
            .tooltip(
                "Copy this note's expression curves onto the other selected notes (one undo entry)",
            )
            .on_press(move |_| {
                if copy_locked.get() {
                    return;
                }
                let Some(core) = &copy_core else {
                    copy_status.set("NOTE EXPRESSION COPY FAILED".to_owned());
                    return;
                };
                let index = copy_selected.get();
                let Some(source) = index.and_then(|index| copy_notes.get().get(index).cloned())
                else {
                    copy_status.set("NOTE EXPRESSION NEEDS A SELECTED NOTE".to_owned());
                    return;
                };
                let targets: Vec<(u64, u8)> = copy_multi
                    .get()
                    .into_iter()
                    .filter(|selected| Some(*selected) != index)
                    .filter_map(|selected| copy_notes.get().get(selected).cloned())
                    .map(|note| {
                        (
                            core.beats_to_samples(f64::from(note.start_beat.max(0.0))),
                            note.pitch,
                        )
                    })
                    .collect();
                if targets.is_empty() {
                    copy_status.set("NOTE EXPRESSION NEEDS ANOTHER SELECTED NOTE".to_owned());
                    return;
                }
                let start = core.beats_to_samples(f64::from(source.start_beat.max(0.0)));
                let copied = core.copy_midi_note_expression(
                    source.track_id,
                    start,
                    source.pitch,
                    targets,
                    None,
                );
                if copied > 0 {
                    copy_status.set(format!("NOTE EXPRESSION COPIED TO {copied} NOTES"));
                    crate::ameui::republish_notes_from_engine(core, &copy_notes);
                } else {
                    copy_status.set("NOTE EXPRESSION COPY FAILED".to_owned());
                }
            });
        let render_core = self.core.clone();
        let render_track = self.piano_track.clone();
        let render_locked = self.arrange_locked.clone();
        let render_status = self.note_expr_status.clone();
        let render_button = ButtonView::new("RENDER TO LANES")
            .action_id("note_expr.render_lanes")
            .secondary()
            .disabled(self.arrange_locked.get())
            .tooltip(
                "Write this track note-expression curves into the clip controller lanes (pitch bend / CC74; lanes are not undoable)",
            )
            .on_press(move |_| {
                if render_locked.get() {
                    return;
                }
                let Some(core) = &render_core else {
                    render_status.set("NOTE EXPRESSION RENDER FAILED".to_owned());
                    return;
                };
                let summary: Option<serde_json::Value> = serde_json::from_str(
                    &core.render_midi_note_expression_to_controller_lanes_json(
                        render_track.get(),
                    ),
                )
                .ok();
                let Some(summary) =
                    summary.filter(|summary| summary["ok"] == serde_json::json!(true))
                else {
                    render_status.set("NOTE EXPRESSION RENDER FAILED".to_owned());
                    return;
                };
                let points = summary["converted_points"].as_u64().unwrap_or(0);
                let lanes = summary["lanes_written"].as_u64().unwrap_or(0);
                let unmapped = summary["unmapped_curves"].as_u64().unwrap_or(0);
                render_status.set(if unmapped > 0 {
                    format!(
                        "NOTE EXPRESSION RENDERED: {points} POINTS / {lanes} LANES / {unmapped} UNMAPPED"
                    )
                } else {
                    format!("NOTE EXPRESSION RENDERED: {points} POINTS / {lanes} LANES")
                });
            });
        views.push(View::HStack(vec![copy_button.into(), render_button.into()]));
        views.push(View::Caption(self.note_expr_status.get()));
        views.push(View::Caption(
            "Each curve ramps 0.0 -> 1.0 across the selected note as one undo step; CLEAR removes every curve on the note.".to_owned(),
        ));
        View::Card(views)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_expression_card_sets_and_clears_selected_note_curves() {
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
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let index = app
                    .piano_notes
                    .get()
                    .iter()
                    .position(|note| note.track_id == track)
                    .expect("seeded note must mirror into the roll");
                app.selected_note.set(Some(index));
                app.show_note_expr.set(true);

                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1400,
                    },
                )
                .unwrap();
                let pitch = harness
                    .find_button_by_action("note_expr.pitch")
                    .expect("pitch curve button must paint");
                assert!(harness.click_button(pitch).unwrap());
                assert_eq!(
                    harness.app().note_expr_status.get(),
                    "NOTE EXPRESSION PITCH CURVE SET"
                );
                let curves: serde_json::Value =
                    serde_json::from_str(&core.midi_note_expression_json(track, start, 60))
                        .expect("expression JSON must parse");
                assert_eq!(curves.as_array().expect("curves").len(), 1);
                assert_eq!(curves[0]["parameter"], serde_json::json!("pitch"));
                assert_eq!(curves[0]["points"][0]["value"].as_f64(), Some(0.0));
                assert_eq!(curves[0]["points"][1]["offset_samples"], length);
                assert_eq!(curves[0]["points"][1]["value"].as_f64(), Some(1.0));

                harness.refresh().unwrap();
                let cc74 = harness
                    .find_button_by_action("note_expr.controller_74")
                    .expect("CC74 curve button must paint");
                assert!(harness.click_button(cc74).unwrap());
                assert_eq!(
                    harness.app().note_expr_status.get(),
                    "NOTE EXPRESSION CC74 CURVE SET"
                );
                assert_eq!(
                    note_expression_curve_lines(
                        &harness.app().piano_notes.get()[index].note_expression
                    ),
                    vec![
                        "PITCH: 2 POINTS, 0.00 -> 1.00",
                        "CONTROLLER:74: 2 POINTS, 0.00 -> 1.00",
                    ]
                );

                harness.refresh().unwrap();
                let clear = harness
                    .find_button_by_action("note_expr.clear")
                    .expect("clear button must paint");
                assert!(harness.click_button(clear).unwrap());
                assert_eq!(
                    harness.app().note_expr_status.get(),
                    "NOTE EXPRESSION CLEARED"
                );
                assert_eq!(core.midi_note_expression_json(track, start, 60), "[]");
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn note_expression_card_hides_curve_buttons_without_a_selected_note() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                core.set_midi_note(track, 60, 100, 0, 24_000);
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let index = app
                    .piano_notes
                    .get()
                    .iter()
                    .position(|note| note.track_id == track)
                    .expect("seeded note must mirror into the roll");
                app.selected_note.set(None);
                app.show_note_expr.set(true);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1400,
                    },
                )
                .unwrap();
                assert!(
                    harness.find_button_by_action("note_expr.pitch").is_none(),
                    "curve buttons must wait for a selected note"
                );
                assert_eq!(core.midi_note_expression_json(track, 0, 60), "[]");

                // Selecting the note paints the buttons and lets them edit.
                harness.app().selected_note.set(Some(index));
                harness.refresh().unwrap();
                let pitch = harness
                    .find_button_by_action("note_expr.pitch")
                    .expect("pitch curve button must paint once a note is selected");
                assert!(harness.click_button(pitch).unwrap());
                assert_eq!(
                    harness.app().note_expr_status.get(),
                    "NOTE EXPRESSION PITCH CURVE SET"
                );
                assert_ne!(core.midi_note_expression_json(track, 0, 60), "[]");
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn ui_note_edit_keeps_mirrored_note_expression_and_truncates_to_length() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                let start = core.beats_to_samples(0.0);
                core.set_midi_note(track, 60, 100, start, 1_000);
                assert!(core.set_midi_note_expression(
                    track,
                    start,
                    60,
                    NoteExpressionParameter::Pitch,
                    vec![
                        NoteExpressionPoint {
                            offset_samples: 0,
                            value: 0.0,
                        },
                        NoteExpressionPoint {
                            offset_samples: 500,
                            value: 0.5,
                        },
                        NoteExpressionPoint {
                            offset_samples: 1_000,
                            value: 1.0,
                        },
                    ],
                ));
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let notes = app.piano_notes.get();
                assert_eq!(notes.len(), 1);
                assert_eq!(notes[0].note_expression.len(), 1);
                assert_eq!(
                    note_expression_curve_lines(&notes[0].note_expression),
                    vec!["PITCH: 3 POINTS, 0.00 -> 1.00"]
                );

                // A full-list UI replace rebuilds the contracts from the
                // mirror and keeps the curve while the note spans its points.
                let contracts = crate::ameui::notes_to_contracts(&core, &notes);
                assert_eq!(contracts.len(), 1);
                assert_eq!(contracts[0].note_expression.len(), 1);
                assert_eq!(
                    contracts[0].note_expression[0].0,
                    NoteExpressionParameter::Pitch
                );
                assert_eq!(contracts[0].note_expression[0].1.len(), 3);

                // Shortening the note in the roll drops points past its end.
                let mut shortened = notes.clone();
                shortened[0].length_beats /= 3.0;
                let contracts = crate::ameui::notes_to_contracts(&core, &shortened);
                assert_eq!(contracts[0].note_expression.len(), 1);
                assert_eq!(contracts[0].note_expression[0].1.len(), 1);
                assert_eq!(contracts[0].note_expression[0].1[0].value, 0.0);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn note_expression_card_renders_curves_to_controller_lanes() {
        use hirari_core_bridge::project_contracts::ClipControllerKind;
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                let start = core.beats_to_samples(0.0);
                let length = core.beats_to_samples(1.0) - start;
                core.set_midi_note(track, 60, 100, start, length);
                assert!(core.set_midi_note_expression(
                    track,
                    start,
                    60,
                    NoteExpressionParameter::Pitch,
                    vec![
                        NoteExpressionPoint {
                            offset_samples: 0,
                            value: 0.0,
                        },
                        NoteExpressionPoint {
                            offset_samples: length,
                            value: 1.0,
                        },
                    ],
                ));
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let index = app
                    .piano_notes
                    .get()
                    .iter()
                    .position(|note| note.pitch == 60)
                    .expect("seeded note must mirror into the roll");
                app.selected_note.set(Some(index));
                app.show_note_expr.set(true);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1400,
                    },
                )
                .unwrap();
                let render = harness
                    .find_button_by_action("note_expr.render_lanes")
                    .expect("render button must paint");
                assert!(harness.click_button(render).unwrap());
                assert_eq!(
                    harness.app().note_expr_status.get(),
                    "NOTE EXPRESSION RENDERED: 2 POINTS / 1 LANES"
                );
                assert!(
                    core.clip_controller_events_lane(track, 0, ClipControllerKind::PitchBend)
                        .len()
                        >= 2,
                    "pitch curve points must land in the pitch-bend lane"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn note_expression_copies_to_the_other_selected_notes() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                let first_start = core.beats_to_samples(0.0);
                let first_length = core.beats_to_samples(1.0) - first_start;
                let second_start = core.beats_to_samples(2.0);
                core.set_midi_note(track, 60, 100, first_start, first_length);
                core.set_midi_note(track, 64, 100, second_start, first_length);
                assert!(core.set_midi_note_expression(
                    track,
                    first_start,
                    60,
                    hirari_core_bridge::mpe::NoteExpressionParameter::Pitch,
                    vec![hirari_core_bridge::mpe::NoteExpressionPoint {
                        offset_samples: 0,
                        value: 0.75,
                    }],
                ));
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let first = app
                    .piano_notes
                    .get()
                    .iter()
                    .position(|note| note.pitch == 60)
                    .expect("first note must mirror");
                let second = app
                    .piano_notes
                    .get()
                    .iter()
                    .position(|note| note.pitch == 64)
                    .expect("second note must mirror");
                app.selected_note.set(Some(first));
                app.selected_notes.set(vec![second]);
                app.show_note_expr.set(true);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1400,
                    },
                )
                .unwrap();
                let copy = harness
                    .find_button_by_action("note_expr.copy_selected")
                    .expect("copy button must paint");
                assert!(harness.click_button(copy).unwrap());
                assert_eq!(
                    harness.app().note_expr_status.get(),
                    "NOTE EXPRESSION COPIED TO 1 NOTES"
                );
                let copied: serde_json::Value =
                    serde_json::from_str(&core.midi_note_expression_json(track, second_start, 64))
                        .expect("expression JSON");
                assert_eq!(copied.as_array().expect("curves").len(), 1);
                assert_eq!(copied[0]["parameter"], serde_json::json!("pitch"));
                assert_eq!(copied[0]["points"][0]["value"].as_f64(), Some(0.75));

                // The clicked curve is mirrored into the UI note, so the
                // card paints from its own state and UI note edits keep it.
                let mirrored = harness.app().piano_notes.get()[first]
                    .note_expression
                    .clone();
                assert_eq!(
                    note_expression_curve_lines(&mirrored),
                    vec!["PITCH: 1 POINTS, 0.75 -> 0.75"]
                );

                // Without another selected note the copy reports and writes
                // nothing; the source note stays untouched by its own copy.
                harness.app().selected_notes.set(Vec::new());
                harness.refresh().unwrap();
                let copy = harness
                    .find_button_by_action("note_expr.copy_selected")
                    .expect("copy button must still paint");
                assert!(harness.click_button(copy).unwrap());
                assert_eq!(
                    harness.app().note_expr_status.get(),
                    "NOTE EXPRESSION NEEDS ANOTHER SELECTED NOTE"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
