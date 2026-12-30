(|| {

                    // Harmonic toggle (batch 519): same button and
                    // semantics as the piano-roll toolbar's.
                    {
                        let harmonic_core = self.core.clone();
                        let harmonic_notes = self.piano_notes.clone();
                        let harmonic_selected = self.selected_note.clone();
                        let harmonic_multi = self.selected_notes.clone();
                        let harmonic_track = self.piano_track.clone();
                        let harmonic_locked = self.arrange_locked.clone();
                        let harmonic_feedback = self.transport_feedback.clone();
                        let harmonic_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new("HARMONIC")
                                .small()
                                .secondary()
                                .tooltip("Mark the selected note(s) on this track as harmonic (diamond heads; press again to clear; one undo entry)")
                                .action_id("notation.toggle_harmonic")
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
                                })
                                .into(),
                        );
                    }
                    // Fingering cycler (batch 522): same button
                    // and semantics as the piano-roll toolbar's.
                    {
                        let fingering_core = self.core.clone();
                        let fingering_notes = self.piano_notes.clone();
                        let fingering_selected = self.selected_note.clone();
                        let fingering_multi = self.selected_notes.clone();
                        let fingering_track = self.piano_track.clone();
                        let fingering_locked = self.arrange_locked.clone();
                        let fingering_feedback = self.transport_feedback.clone();
                        let fingering_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new("FINGERING")
                                .small()
                                .secondary()
                                .tooltip("Cycle the fingering digit on the selected note(s) on this track: none, 1, 2, 3, 4, 5 (one undo entry)")
                                .action_id("notation.cycle_fingering")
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
                                })
                                .into(),
                        );
                    }
                    // Let-ring toggle (batch 526): same button and
                    // semantics as the piano-roll toolbar's.
                    {
                        let let_ring_core = self.core.clone();
                        let let_ring_notes = self.piano_notes.clone();
                        let let_ring_selected = self.selected_note.clone();
                        let let_ring_multi = self.selected_notes.clone();
                        let let_ring_track = self.piano_track.clone();
                        let let_ring_locked = self.arrange_locked.clone();
                        let let_ring_feedback = self.transport_feedback.clone();
                        let let_ring_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new("LET RING")
                                .small()
                                .secondary()
                                .tooltip("Mark the selected note(s) on this track with laissez-vibrer arcs (press again to clear; one undo entry)")
                                .action_id("notation.toggle_let_ring")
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
                                })
                                .into(),
                        );
                    }
                    // Slash-head toggle (batch 531): same button
                    // and semantics as the piano-roll toolbar's.
                    {
                        let slash_core = self.core.clone();
                        let slash_notes = self.piano_notes.clone();
                        let slash_selected = self.selected_note.clone();
                        let slash_multi = self.selected_notes.clone();
                        let slash_track = self.piano_track.clone();
                        let slash_locked = self.arrange_locked.clone();
                        let slash_feedback = self.transport_feedback.clone();
                        let slash_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new("SLASH")
                                .small()
                                .secondary()
                                .tooltip("Mark the selected note(s) on this track with slash heads (press again to clear; one undo entry)")
                                .action_id("notation.toggle_slash_head")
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
                                })
                                .into(),
                        );
                    }
                    // String-number cycler (batch 532): same
                    // button and semantics as the piano-roll
                    // toolbar's.
                    {
                        let string_core = self.core.clone();
                        let string_notes = self.piano_notes.clone();
                        let string_selected = self.selected_note.clone();
                        let string_multi = self.selected_notes.clone();
                        let string_track = self.piano_track.clone();
                        let string_locked = self.arrange_locked.clone();
                        let string_feedback = self.transport_feedback.clone();
                        let string_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new("STRING")
                                .small()
                                .secondary()
                                .tooltip("Cycle the string number on the selected note(s) on this track: none, 1, 2, 3, 4, 5, 6 (one undo entry)")
                                .action_id("notation.cycle_string_number")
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
                                })
                                .into(),
                        );
                    }
                    // Parenthesized toggle (batch 533): same
                    // button and semantics as the piano-roll
                    // toolbar's.
                    {
                        let paren_core = self.core.clone();
                        let paren_notes = self.piano_notes.clone();
                        let paren_selected = self.selected_note.clone();
                        let paren_multi = self.selected_notes.clone();
                        let paren_track = self.piano_track.clone();
                        let paren_locked = self.arrange_locked.clone();
                        let paren_feedback = self.transport_feedback.clone();
                        let paren_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new("PAREN")
                                .small()
                                .secondary()
                                .tooltip("Mark the selected note(s) on this track as parenthesized (press again to clear; one undo entry)")
                                .action_id("notation.toggle_parenthesized")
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
                                })
                                .into(),
                        );
                    }
                    let score_export_status = self.status.clone();
                    let score_export_slot = self.pending_score_export.clone();
                    let score_export_open = self.score_export_dialog_open.clone();
                    let score_export_project_open = self.save_dialog_open.clone();
                    let score_export_png_pdf = self.score_export_pdf.clone();
                    let score_export_png_all = self.score_export_all_pages.clone();
                    let score_export_png_vec = self.score_export_vector.clone();
                    let score_export_button = ButtonView::new("PNG")
                        .small()
                        .secondary()
                        .tooltip("Export the current notation window as a PNG image")
                        .action_id("notation.export_png")
                        .on_press(move |_| {
                            if score_export_open.get() || score_export_project_open.get() {
                                score_export_status
                                    .set("SCORE EXPORT: ANOTHER FILE DIALOG IS OPEN".to_owned());
                                return;
                            }
                            score_export_open.set(true);
                            score_export_png_pdf.set(false);
                            score_export_png_all.set(false);
                            score_export_png_vec.set(false);
                            let dialog = ame_ui::platform::NativeFileDialog::new()
                                .set_file_name("score.png")
                                .add_filter("PNG image", &["png"]);
                            crate::ameui::store_dialog_handle(
                                &score_export_slot,
                                dialog.save_file_handle(),
                            );
                            score_export_status.set("CHOOSE SCORE PNG DESTINATION".to_owned());
                        });
                    let score_pdf_export_status = self.status.clone();
                    let score_pdf_export_slot = self.pending_score_export.clone();
                    let score_pdf_export_open = self.score_export_dialog_open.clone();
                    let score_pdf_export_project_open = self.save_dialog_open.clone();
                    let score_pdf_export_pdf = self.score_export_pdf.clone();
                    let score_pdf_export_all = self.score_export_all_pages.clone();
                    let score_pdf_export_vec = self.score_export_vector.clone();
                    let score_pdf_export_button =
                        ButtonView::new("PDF")
                            .small()
                            .secondary()
                            .tooltip(
                                "Export the current notation window as a printable PDF (raster image, 3x)",
                            )
                            .action_id("notation.export_pdf")
                            .on_press(move |_| {
                                if score_pdf_export_open.get()
                                    || score_pdf_export_project_open.get()
                                {
                                    score_pdf_export_status.set(
                                        "SCORE EXPORT: ANOTHER FILE DIALOG IS OPEN"
                                            .to_owned(),
                                    );
                                    return;
                                }
                                score_pdf_export_open.set(true);
                                score_pdf_export_pdf.set(true);
                                score_pdf_export_all.set(false);
                                score_pdf_export_vec.set(false);
                                let dialog =
                                    ame_ui::platform::NativeFileDialog::new()
                                        .set_file_name("score.pdf")
                                        .add_filter("PDF document", &["pdf"]);
                                crate::ameui::store_dialog_handle(
                                    &score_pdf_export_slot,
                                    dialog.save_file_handle(),
                                );
                                score_pdf_export_status
                                    .set("CHOOSE SCORE PDF DESTINATION".to_owned());
                            });
                    let score_all_status = self.status.clone();
                    let score_all_slot = self.pending_score_export.clone();
                    let score_all_open = self.score_export_dialog_open.clone();
                    let score_all_project_open = self.save_dialog_open.clone();
                    let score_all_pdf = self.score_export_pdf.clone();
                    let score_all_pages = self.score_export_all_pages.clone();
                    let score_all_vec = self.score_export_vector.clone();
                    let score_all_button =
                        ButtonView::new("PDF ALL")
                            .small()
                            .secondary()
                            .tooltip(
                                "Export the whole score as a multi-page PDF (one window-span page at a time, raster images, 3x)",
                            )
                            .action_id("notation.export_pdf_all")
                            .on_press(move |_| {
                                if score_all_open.get() || score_all_project_open.get() {
                                    score_all_status.set(
                                        "SCORE EXPORT: ANOTHER FILE DIALOG IS OPEN"
                                            .to_owned(),
                                    );
                                    return;
                                }
                                score_all_open.set(true);
                                score_all_pdf.set(true);
                                score_all_pages.set(true);
                                score_all_vec.set(false);
                                let dialog =
                                    ame_ui::platform::NativeFileDialog::new()
                                        .set_file_name("score.pdf")
                                        .add_filter("PDF document", &["pdf"]);
                                crate::ameui::store_dialog_handle(
                                    &score_all_slot,
                                    dialog.save_file_handle(),
                                );
                                score_all_status
                                    .set("CHOOSE SCORE PDF DESTINATION".to_owned());
                            });
                    let score_vec_status = self.status.clone();
                    let score_vec_slot = self.pending_score_export.clone();
                    let score_vec_open = self.score_export_dialog_open.clone();
                    let score_vec_project_open = self.save_dialog_open.clone();
                    let score_vec_pdf = self.score_export_pdf.clone();
                    let score_vec_all = self.score_export_all_pages.clone();
                    let score_vec_vector = self.score_export_vector.clone();
                    let score_vec_button =
                        ButtonView::new("PDF VEC")
                            .small()
                            .secondary()
                            .tooltip(
                                "Export the current notation window as a vector PDF (geometry + traced text outlines)",
                            )
                            .action_id("notation.export_pdf_vector")
                            .on_press(move |_| {
                                if score_vec_open.get() || score_vec_project_open.get() {
                                    score_vec_status.set(
                                        "SCORE EXPORT: ANOTHER FILE DIALOG IS OPEN"
                                            .to_owned(),
                                    );
                                    return;
                                }
                                score_vec_open.set(true);
                                score_vec_pdf.set(true);
                                score_vec_all.set(false);
                                score_vec_vector.set(true);
                                let dialog =
                                    ame_ui::platform::NativeFileDialog::new()
                                        .set_file_name("score-vector.pdf")
                                        .add_filter("PDF document", &["pdf"]);
                                crate::ameui::store_dialog_handle(
                                    &score_vec_slot,
                                    dialog.save_file_handle(),
                                );
                                score_vec_status
                                    .set("CHOOSE SCORE PDF DESTINATION".to_owned());
                            });
                    let score_vecall_status = self.status.clone();
                    let score_vecall_slot = self.pending_score_export.clone();
                    let score_vecall_open = self.score_export_dialog_open.clone();
                    let score_vecall_project_open = self.save_dialog_open.clone();
                    let score_vecall_pdf = self.score_export_pdf.clone();
                    let score_vecall_pages = self.score_export_all_pages.clone();
                    let score_vecall_vector = self.score_export_vector.clone();
                    let score_vecall_button =
                        ButtonView::new("VEC ALL")
                            .small()
                            .secondary()
                            .tooltip(
                                "Export the whole score as a multi-page vector PDF (geometry + traced text outlines)",
                            )
                            .action_id("notation.export_pdf_vector_all")
                            .on_press(move |_| {
                                if score_vecall_open.get() || score_vecall_project_open.get() {
                                    score_vecall_status.set(
                                        "SCORE EXPORT: ANOTHER FILE DIALOG IS OPEN"
                                            .to_owned(),
                                    );
                                    return;
                                }
                                score_vecall_open.set(true);
                                score_vecall_pdf.set(true);
                                score_vecall_pages.set(true);
                                score_vecall_vector.set(true);
                                let dialog =
                                    ame_ui::platform::NativeFileDialog::new()
                                        .set_file_name("score-vector-all.pdf")
                                        .add_filter("PDF document", &["pdf"]);
                                crate::ameui::store_dialog_handle(
                                    &score_vecall_slot,
                                    dialog.save_file_handle(),
                                );
                                score_vecall_status
                                    .set("CHOOSE SCORE PDF DESTINATION".to_owned());
                            });
                    let score_parts_button = ButtonView::new("PARTS")
                        .content(View::Text("PARTS".to_owned()).font_size(10))
                        .small()
                        .secondary()
                        .tooltip("Export one PDF per MIDI track with notes into the project's score-parts folder")
                        .action_id("notation.export_pdf_parts");
                    let paper_status = self.status.clone();
                    let paper_button = ButtonView::new(
                        crate::ameui::shell::draw_notation::notation_pdf_paper_label(
                            crate::ameui::shell::draw_notation::notation_view_snapshot()
                                .pdf_paper,
                        ),
                    )
                    .small()
                    .secondary()
                    .tooltip(
                        "Score PDF paper size (click to cycle A4 landscape / A4 portrait / Letter landscape)",
                    )
                    .action_id("notation.pdf_paper_cycle")
                    .on_press(move |_| {
                        let index =
                            crate::ameui::shell::draw_notation::notation_view_cycle_pdf_paper();
                        paper_status.set(format!(
                            "SCORE PDF PAPER: {}",
                            crate::ameui::shell::draw_notation::notation_pdf_paper_label(index)
                        ));
                    });
                    let systems_status = self.status.clone();
                    let systems_label =
                        crate::ameui::shell::draw_notation::notation_pdf_systems_label(
                            crate::ameui::shell::draw_notation::notation_view_snapshot()
                                .pdf_systems_per_page,
                        );
                    let systems_button = ButtonView::new(systems_label.clone())
                        .content(View::Text(systems_label).font_size(10))
                        .small()
                        .secondary()
                    .tooltip(
                        "Score PDF systems per page (click to cycle AUTO / 2 / 3 / 4 slots per page)",
                    )
                    .action_id("notation.pdf_systems_cycle")
                    .on_press(move |_| {
                        let setting =
                            crate::ameui::shell::draw_notation::notation_view_cycle_pdf_systems();
                        systems_status.set(format!(
                            "SCORE PDF SYSTEMS: {}",
                            crate::ameui::shell::draw_notation::notation_pdf_systems_label(setting)
                        ));
                    });
                    let justify_status = self.status.clone();
                    let justify_label = if crate::ameui::shell::draw_notation::notation_view_snapshot()
                        .pdf_justify_last
                    {
                        "JUST LAST"
                    } else {
                        "LEFT LAST"
                    };
                    let justify_button = ButtonView::new(justify_label)
                        .small()
                        .secondary()
                        .tooltip(
                            "Score PDF final system alignment (LEFT LAST keeps the natural width; JUST LAST stretches it to the page slot)",
                        )
                        .action_id("notation.pdf_justify_last_toggle")
                        .on_press(move |_| {
                            let justified =
                                crate::ameui::shell::draw_notation::notation_view_toggle_pdf_justify_last();
                            justify_status.set(
                                if justified {
                                    "SCORE PDF LAST SYSTEM: JUSTIFIED"
                                } else {
                                    "SCORE PDF LAST SYSTEM: LEFT"
                                }
                                .to_owned(),
                            );
                        });
                    {
                        let playhead = self.playhead_beats.get();
                        let break_beat = self
                            .measure_starts
                            .get()
                            .iter()
                            .rev()
                            .filter(|measure| f64::from(measure.beat) <= playhead + 1.0e-4)
                            .map(|measure| f64::from(measure.beat))
                            .next()
                            .unwrap_or(0.0);
                        let add_core = self.core.clone();
                        let add_status = self.status.clone();
                        let add_button = ButtonView::new("BRK+")
                            .content(View::Text("BRK+".to_owned()).font_size(10))
                            .small()
                            .secondary()
                            .tooltip("Add a score-PDF system break at this bar")
                            .action_id("notation.add_system_break")
                            .on_press(move |_| {
                                let Some(core) = &add_core else {
                                    add_status.set("SYSTEM BREAK FAILED".to_owned());
                                    return;
                                };
                                add_status.set(
                                    if core.add_score_system_break(break_beat) {
                                        format!("SYSTEM BREAK @ {break_beat:.2}")
                                    } else {
                                        "SYSTEM BREAK FAILED".to_owned()
                                    },
                                );
                            });
                        let del_core = self.core.clone();
                        let del_status = self.status.clone();
                        let del_button = ButtonView::new("BRK-")
                            .content(View::Text("BRK-".to_owned()).font_size(10))
                            .small()
                            .secondary()
                            .tooltip("Remove the score-PDF system break at this bar")
                            .action_id("notation.remove_system_break")
                            .on_press(move |_| {
                                let Some(core) = &del_core else {
                                    del_status.set("SYSTEM BREAK REMOVE FAILED".to_owned());
                                    return;
                                };
                                del_status.set(
                                    if core.remove_score_system_break(break_beat) {
                                        format!("SYSTEM BREAK REMOVED @ {break_beat:.2}")
                                    } else {
                                        "NO SYSTEM BREAK AT THIS BAR".to_owned()
                                    },
                                );
                            });
                        notation_voice_views.push(add_button.into());
                        notation_voice_views.push(del_button.into());
                    }
                    {
                        let playhead = self.playhead_beats.get();
                        let break_beat = self
                            .measure_starts
                            .get()
                            .iter()
                            .rev()
                            .filter(|measure| f64::from(measure.beat) <= playhead + 1.0e-4)
                            .map(|measure| f64::from(measure.beat))
                            .next()
                            .unwrap_or(0.0);
                        let add_core = self.core.clone();
                        let add_status = self.status.clone();
                        let add_button = ButtonView::new("PG+")
                            .content(View::Text("PG+".to_owned()).font_size(10))
                            .small()
                            .secondary()
                            .tooltip("Add a score-PDF page break at this bar")
                            .action_id("notation.add_page_break")
                            .on_press(move |_| {
                                let Some(core) = &add_core else {
                                    add_status.set("PAGE BREAK FAILED".to_owned());
                                    return;
                                };
                                add_status.set(if core.add_score_page_break(break_beat) {
                                    format!("PAGE BREAK @ {break_beat:.2}")
                                } else {
                                    "PAGE BREAK FAILED".to_owned()
                                });
                            });
                        let del_core = self.core.clone();
                        let del_status = self.status.clone();
                        let del_button = ButtonView::new("PG-")
                            .content(View::Text("PG-".to_owned()).font_size(10))
                            .small()
                            .secondary()
                            .tooltip("Remove the score-PDF page break at this bar")
                            .action_id("notation.remove_page_break")
                            .on_press(move |_| {
                                let Some(core) = &del_core else {
                                    del_status.set("PAGE BREAK REMOVE FAILED".to_owned());
                                    return;
                                };
                                del_status.set(if core.remove_score_page_break(break_beat) {
                                    format!("PAGE BREAK REMOVED @ {break_beat:.2}")
                                } else {
                                    "NO PAGE BREAK AT THIS BAR".to_owned()
                                });
                            });
                        notation_voice_views.push(add_button.into());
                        notation_voice_views.push(del_button.into());
                    }
let publication_row = {
                        let (title, subtitle, composer) = self.score_pdf_publication_metadata();
                        let commit_field = |which: u8,
                                            value: String,
                                            core: Option<
                            std::rc::Rc<hirari_core_bridge::HirariCore>,
                        >|
                         -> Option<bool> {
                            let core = core?;
                            let (current_title, current_subtitle, current_composer) =
                                serde_json::from_str::<serde_json::Value>(
                                    &core.score_publication_json(),
                                )
                                .map(|json| {
                                    (
                                        json.get("title")
                                            .and_then(serde_json::Value::as_str)
                                            .unwrap_or_default()
                                            .to_owned(),
                                        json.get("subtitle")
                                            .and_then(serde_json::Value::as_str)
                                            .unwrap_or_default()
                                            .to_owned(),
                                        json.get("composer")
                                            .and_then(serde_json::Value::as_str)
                                            .unwrap_or_default()
                                            .to_owned(),
                                    )
                                })
                                .unwrap_or_default();
                            let (title, subtitle, composer) = match which {
                                0 => (value, current_subtitle, current_composer),
                                1 => (current_title, value, current_composer),
                                _ => (current_title, current_subtitle, value),
                            };
                            Some(core.set_score_publication(&title, &subtitle, &composer))
                        };
                        let make_field = |which: u8,
                                          initial: String,
                                          placeholder: &'static str,
                                          action: &'static str,
                                          core: Option<
                            std::rc::Rc<hirari_core_bridge::HirariCore>,
                        >,
                                          status: ame_ui::app::State<String>| {
                            let change_commit = commit_field.clone();
                            let change_core = core.clone();
                            let submit_commit = commit_field.clone();
                            let submit_core = core.clone();
                            let submit_status = status.clone();
                            TextFieldView::new(initial, placeholder)
                                .change_action_id(action)
                                .submit_action_id(action)
                                .on_change(move |value| {
                                    let _ = change_commit(which, value, change_core.clone());
                                })
                                .on_submit_value(move |value| {
                                    let outcome = submit_commit(which, value, submit_core.clone());
                                    submit_status.set(match outcome {
                                        Some(true) => "SCORE PDF INFO SAVED".to_owned(),
                                        Some(false) => {
                                            "SCORE PDF INFO INVALID (80 CHARS MAX, NO CONTROL CHARS)"
                                                .to_owned()
                                        }
                                        None => "SCORE PDF INFO UNAVAILABLE".to_owned(),
                                    });
                                })
                        };
                        let title_field = make_field(
                            0,
                            title.clone(),
                            "score PDF title",
                            "score_publication.title",
                            self.core.clone(),
                            self.status.clone(),
                        );
                        let subtitle_field = make_field(
                            1,
                            subtitle.clone(),
                            "score PDF subtitle",
                            "score_publication.subtitle",
                            self.core.clone(),
                            self.status.clone(),
                        );
                        let composer_field = make_field(
                            2,
                            composer.clone(),
                            "score PDF composer",
                            "score_publication.composer",
                            self.core.clone(),
                            self.status.clone(),
                        );
                        View::Wrap {
                            item_spacing: 6,
                            line_spacing: 4,
                            children: vec![
                                View::Caption("SCORE PDF INFO".to_owned()),
                                View::from(title_field).frame(Some(190), Some(30)),
                                View::from(subtitle_field).frame(Some(170), Some(30)),
                                View::from(composer_field).frame(Some(180), Some(30)),
                            ],
                        }
                    };
View::Card(vec![View::VStack(vec![
                        View::HStack(vec![
                            icon("note"),
                            View::Text("MIDI NOTATION".to_owned()),
                            View::Caption("EDITABLE".to_owned()),
                            View::Spacer,
                            scroll_left.into(),
                            scroll_right.into(),
                            follow_button,
                            zoom_button.into(),
                            key_caption,
                            View::HStack(key_buttons),
                        ]),
                        // Notation editing buttons (voice, articulations,
                        // repeat sections) get their own wrapping row so
                        // the crowded header cannot clip trailing controls.
                        View::Wrap {
                            item_spacing: 4,
                            line_spacing: 4,
                            children: notation_voice_views,
                        },
                        // Batch 540: exports ride their own row —
                        // the crowded notation header ellipsizes
                        // trailing buttons to unreadable stubs.
                        View::HStack(vec![
                            View::Spacer,
                            self.window_detach_button("score", "DETACH SCORE"),
                            View::from(paper_button).frame(Some(84), Some(30)),
                            View::from(systems_button).frame(Some(64), Some(30)),
                            View::from(justify_button).frame(Some(84), Some(30)),
                            View::from(score_export_button).frame(Some(84), Some(30)),
                            View::from(score_pdf_export_button).frame(Some(84), Some(30)),
                            View::from(score_all_button).frame(Some(96), Some(30)),
                            View::from(score_vec_button).frame(Some(96), Some(30)),
                            View::from(score_vecall_button).frame(Some(96), Some(30)),
                            View::from(score_parts_button).frame(Some(72), Some(30)),
                        ]),
                        publication_row,
                        View::canvas("notation").frame(None, Some(260)),
                    ])])
    
})()
