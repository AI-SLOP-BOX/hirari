//! View card for editing the selected note's expression curves (MIDI page).
use crate::ameui::*;

/// One-line summaries of a note's expression curves read from the core JSON.
fn note_expression_curve_lines(json: &str) -> Vec<String> {
    let curves: serde_json::Value = serde_json::from_str(json).unwrap_or(serde_json::Value::Null);
    curves
        .as_array()
        .map(|curves| {
            curves
                .iter()
                .map(|curve| {
                    let parameter = curve["parameter"]
                        .as_str()
                        .unwrap_or("?")
                        .to_ascii_uppercase();
                    let points = curve["points"].as_array().map_or(&[][..], Vec::as_slice);
                    let first = points
                        .first()
                        .and_then(|point| point["value"].as_f64())
                        .unwrap_or(0.0);
                    let last = points
                        .last()
                        .and_then(|point| point["value"].as_f64())
                        .unwrap_or(0.0);
                    format!(
                        "{parameter}: {} POINTS, {first:.2} -> {last:.2}",
                        points.len()
                    )
                })
                .collect()
        })
        .unwrap_or_default()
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
        // curves are read live from the core on every paint.
        use hirari_core_bridge::mpe::NoteExpressionParameter;
        let notes = self.piano_notes.get();
        let selected = self
            .selected_note
            .get()
            .and_then(|index| notes.get(index).cloned());
        let mut views: Vec<View> = vec![icon("midi"), View::Text("NOTE EXPRESSION".to_owned())];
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
        let start = self
            .core
            .as_ref()
            .map(|core| core.beats_to_samples(f64::from(note.start_beat.max(0.0))))
            .unwrap_or(0);
        let curves_json = self
            .core
            .as_ref()
            .map(|core| core.midi_note_expression_json(note.track_id, start, note.pitch))
            .unwrap_or_else(|| "[]".to_owned());
        let lines = note_expression_curve_lines(&curves_json);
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
                    note_expression_curve_lines(&core.midi_note_expression_json(track, start, 60)),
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
}
