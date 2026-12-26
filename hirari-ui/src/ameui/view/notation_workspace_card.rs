

impl HirariAmeApp {

    fn notation_workspace_card(&self) -> View {


                    // Notation window controls (round-16 P2-8): manual
                    // scroll by 16 beats, FOLLOW toggle and the
                    // 32/64/128-beat zoom cycler. The view state lives
                    // in draw_notation's thread-local stash (the press
                    // closures below cannot borrow the app, so they
                    // drive it through those free functions and capture
                    // only the status State for feedback/rebuild; the
                    // repaint itself rides notation_scene_revision).
                    use crate::ameui::shell::draw_notation::{
                        notation_resolved_window_start, notation_view_cycle_zoom,
                        notation_view_scroll_by, notation_view_snapshot,
                        notation_view_toggle_follow,
                    };
                    let notation_view = notation_view_snapshot();
                    let scroll_left_status = self.status.clone();
                    let scroll_left = ButtonView::new("<")
                        .small()
                        .ghost()
                        .disabled(notation_resolved_window_start() <= 0.0)
                        .tooltip("Scroll notation window left 16 beats (breaks FOLLOW)")
                        .action_id("notation.scroll_left")
                        .on_press(move |_| {
                            let start = notation_view_scroll_by(-16.0);
                            scroll_left_status
                                .set(format!("NOTATION WINDOW FROM {start:.0} BEATS"));
                        });
                    let scroll_right_status = self.status.clone();
                    let scroll_right = ButtonView::new(">")
                        .small()
                        .ghost()
                        .tooltip("Scroll notation window right 16 beats (breaks FOLLOW)")
                        .action_id("notation.scroll_right")
                        .on_press(move |_| {
                            let start = notation_view_scroll_by(16.0);
                            scroll_right_status
                                .set(format!("NOTATION WINDOW FROM {start:.0} BEATS"));
                        });
                    let follow_status = self.status.clone();
                    let follow_button = ButtonView::new(if notation_view.follow {
                        "FOLLOW ON"
                    } else {
                        "FOLLOW OFF"
                    })
                    .small()
                    .tooltip("Notation window follows the playhead")
                    .action_id("notation.follow_toggle")
                    .on_press(move |_| {
                        let follow = notation_view_toggle_follow();
                        follow_status.set(if follow {
                            "NOTATION FOLLOW ON".to_owned()
                        } else {
                            "NOTATION FOLLOW OFF".to_owned()
                        });
                    });
                    let follow_button: View = if notation_view.follow {
                        follow_button.primary().into()
                    } else {
                        follow_button.secondary().into()
                    };
                    let zoom_status = self.status.clone();
                    let zoom_button =
                        ButtonView::new(format!("ZOOM {:.0}", notation_view.window_beats))
                            .small()
                            .ghost()
                            .tooltip("Notation window span (click to cycle 32 / 64 / 128 beats)")
                            .action_id("notation.zoom_cycle")
                            .on_press(move |_| {
                                let beats = notation_view_cycle_zoom();
                                zoom_status.set(format!("NOTATION WINDOW {beats:.0} BEATS"));
                            });
                    // Key-signature timeline edit (batch 478):
                    // KEY-/KEY+ move the signature active at the
                    // playhead bar by one fifth (wrap -7..=7),
                    // written as a timeline event at that bar.
                    let key_bar = crate::ameui::shell::draw_notation::bar_start_at_or_before(
                        f64::from(self.playhead_beats.get()),
                        &self.measure_starts.get(),
                    );
                    let key_events_now = self.key_signature_events.get();
                    let key_fallback = self.core.as_ref().map_or_else(
                        hirari_core_bridge::project_contracts::KeySignatureContract::default,
                        |core| core.key_signature(),
                    );
                    let active_key = hirari_core_bridge::project_contracts::key_signature_at(
                        &key_events_now,
                        key_bar,
                        key_fallback,
                    );
                    let key_caption = View::Caption(format!("KEY {}", active_key.tonic_name()));
                    let mut key_buttons: Vec<View> = Vec::new();
                    for (label, down) in [("-", true), ("+", false)] {
                        let key_core = self.core.clone();
                        let key_status = self.status.clone();
                        let active_minor = active_key.mode
                            == hirari_core_bridge::project_contracts::KeySignatureMode::Minor;
                        let active_fifths = active_key.fifths;
                        key_buttons.push(
                            ButtonView::new(label)
                                .small()
                                .secondary()
                                .tooltip("Shift the key signature at the playhead bar by one fifth")
                                .action_id(if down {
                                    "notation.key_down"
                                } else {
                                    "notation.key_up"
                                })
                                .on_press(move |_| {
                                    let Some(core) = &key_core else { return };
                                    let next_fifths = if down {
                                        if active_fifths <= -7 {
                                            7
                                        } else {
                                            active_fifths - 1
                                        }
                                    } else if active_fifths >= 7 {
                                        -7
                                    } else {
                                        active_fifths + 1
                                    };
                                    if core.set_key_signature_event(
                                        key_bar,
                                        next_fifths,
                                        active_minor,
                                    ) {
                                        let name = hirari_core_bridge::project_contracts::KeySignatureContract::from_fifths(
                                            next_fifths,
                                            if active_minor {
                                                hirari_core_bridge::project_contracts::KeySignatureMode::Minor
                                            } else {
                                                hirari_core_bridge::project_contracts::KeySignatureMode::Major
                                            },
                                        )
                                        .map(|sig| sig.tonic_name())
                                        .unwrap_or_default();
                                        key_status.set(format!(
                                            "KEY SIGNATURE {name} AT BAR {key_bar:.0}"
                                        ));
                                    }
                                })
                                .into(),
                        );
                    }
                    // Notation voice assign (batch 455): the same
                    // V1..V4 buttons as the piano-roll toolbar, over
                    // the same note list/track/selection (one undo
                    // entry; other-track selections skipped loudly).
                    let mut notation_voice_views: Vec<View> = Vec::new();
                    // Input-voice selector (batch 459): cycles the
                    // voice stamped on notes added from the score.
                    {
                        let input_voice_state = self.notation_input_voice.clone();
                        let input_voice_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new(format!(
                                "IN V{}",
                                self.notation_input_voice.get().min(3) + 1
                            ))
                            .small()
                            .secondary()
                            .tooltip("Notation input voice for new notes (click to cycle V1-V4)")
                            .action_id("notation.input_voice_cycle")
                            .on_press(move |_| {
                                let next = (input_voice_state.get().min(3) + 1) % 4;
                                input_voice_state.set(next);
                                input_voice_status
                                    .set(format!("NOTATION INPUT VOICE {}", next + 1));
                            })
                            .into(),
                        );
                    }
                    for voice in 0..4u8 {
                        let voice_core = self.core.clone();
                        let voice_notes = self.piano_notes.clone();
                        let voice_selected = self.selected_note.clone();
                        let voice_multi = self.selected_notes.clone();
                        let voice_track = self.piano_track.clone();
                        let voice_locked = self.arrange_locked.clone();
                        let voice_feedback = self.transport_feedback.clone();
                        let voice_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new(format!("V{}", voice + 1))
                                .small()
                                .secondary()
                                .tooltip("Assign the selected note(s) on this track to this notation voice (one undo entry)")
                                .action_id(format!("notation.assign_voice.{}", voice + 1))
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
                                })
                                .into(),
                        );
                    }
                    // Grace toggle (batch 456): same button and
                    // semantics as the piano-roll toolbar's GRACE.
                    {
                        let grace_core = self.core.clone();
                        let grace_notes = self.piano_notes.clone();
                        let grace_selected = self.selected_note.clone();
                        let grace_multi = self.selected_notes.clone();
                        let grace_track = self.piano_track.clone();
                        let grace_locked = self.arrange_locked.clone();
                        let grace_feedback = self.transport_feedback.clone();
                        let grace_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new("GRACE")
                                .small()
                                .secondary()
                                .tooltip("Mark the selected note(s) on this track as grace notes (press again to clear; one undo entry)")
                                .action_id("notation.toggle_grace")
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
                                })
                                .into(),
                        );
                    }
                    // Stem override cycle (batch 479): same button
                    // and semantics as the piano-roll toolbar's.
                    {
                        let stem_core = self.core.clone();
                        let stem_notes = self.piano_notes.clone();
                        let stem_selected = self.selected_note.clone();
                        let stem_multi = self.selected_notes.clone();
                        let stem_track = self.piano_track.clone();
                        let stem_locked = self.arrange_locked.clone();
                        let stem_feedback = self.transport_feedback.clone();
                        let stem_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new("STEM")
                                .small()
                                .secondary()
                                .tooltip("Cycle stem direction override for the selected note(s): auto/up/down (one undo entry)")
                                .action_id("notation.stem_cycle")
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
                                })
                                .into(),
                        );
                    }
                    // Fermata toggle (batch 495): same button and
                    // semantics as the piano-roll toolbar's.
                    {
                        let fermata_core = self.core.clone();
                        let fermata_notes = self.piano_notes.clone();
                        let fermata_selected = self.selected_note.clone();
                        let fermata_multi = self.selected_notes.clone();
                        let fermata_track = self.piano_track.clone();
                        let fermata_locked = self.arrange_locked.clone();
                        let fermata_feedback = self.transport_feedback.clone();
                        let fermata_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new("FERMATA")
                                .small()
                                .secondary()
                                .tooltip("Mark the selected note(s) on this track with fermata holds (press again to clear; one undo entry)")
                                .action_id("notation.toggle_fermata")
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
                                })
                                .into(),
                        );
                    }
                    // Volta ending toggles (batch 566): same
                    // buttons and semantics as the piano roll.
                    for (volta_ending, volta_label, volta_action) in [
                        (1u8, "1ST END", "notation.toggle_volta1"),
                        (2u8, "2ND END", "notation.toggle_volta2"),
                    ] {
                        let volta_core = self.core.clone();
                        let volta_notes = self.piano_notes.clone();
                        let volta_selected = self.selected_note.clone();
                        let volta_multi = self.selected_notes.clone();
                        let volta_track = self.piano_track.clone();
                        let volta_locked = self.arrange_locked.clone();
                        let volta_feedback = self.transport_feedback.clone();
                        let volta_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new(volta_label)
                                .small()
                                .secondary()
                                .tooltip("Mark the selected note(s) on this track as the start of this numbered ending (press again to clear; one undo entry)")
                                .action_id(volta_action)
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
                                })
                                .into(),
                        );
                    }
                    // Authored repeat sections (batch 573): add
                    // the current cycle range as a persisted
                    // authored section, or clear all of them.
                    // Both are single repeat-history entries.
                    {
                        let repeat_core = self.core.clone();
                        let repeat_start = self.cycle_start_beats.clone();
                        let repeat_end = self.cycle_end_beats.clone();
                        let repeat_locked = self.arrange_locked.clone();
                        let repeat_feedback = self.transport_feedback.clone();
                        let repeat_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new("ADD REPEAT")
                                .small()
                                .secondary()
                                .tooltip("Author the current cycle range as a persisted repeat section (one undo entry)")
                                .action_id("notation.add_repeat_section")
                                .on_press(move |_| {
                                    let Some(core) = &repeat_core else { return };
                                    if repeat_locked.get() {
                                        repeat_feedback.set(Some(
                                            "Arrange locked: repeat section refused".to_owned(),
                                        ));
                                        return;
                                    }
                                    let start = f64::from(repeat_start.get());
                                    let end = f64::from(repeat_end.get());
                                    if !(end > start) {
                                        repeat_feedback.set(Some(
                                            "No active cycle range to author as a repeat section"
                                                .to_owned(),
                                        ));
                                        return;
                                    }
                                    let id = core.next_repeat_section_id();
                                    if core.upsert_repeat_section(id, start, end) {
                                        repeat_status.set(format!(
                                            "REPEAT SECTION ADDED {start:.0}-{end:.0}"
                                        ));
                                    } else {
                                        repeat_feedback.set(Some(
                                            "Repeat section refused (overlaps an authored section)"
                                                .to_owned(),
                                        ));
                                    }
                                })
                                .into(),
                        );
                        let clear_core = self.core.clone();
                        let clear_locked = self.arrange_locked.clone();
                        let clear_feedback = self.transport_feedback.clone();
                        let clear_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new("CLR REPEAT")
                                .small()
                                .secondary()
                                .tooltip("Clear every authored repeat section (one undo entry)")
                                .action_id("notation.clear_repeat_sections")
                                .on_press(move |_| {
                                    let Some(core) = &clear_core else { return };
                                    if clear_locked.get() {
                                        clear_feedback.set(Some(
                                            "Arrange locked: repeat clear refused".to_owned(),
                                        ));
                                        return;
                                    }
                                    let count = serde_json::from_str::<Vec<serde_json::Value>>(
                                        &core.repeat_sections_json(),
                                    )
                                    .map(|sections| sections.len())
                                    .unwrap_or(0);
                                    if count == 0 || !core.clear_repeat_sections() {
                                        clear_feedback.set(Some(
                                            "No authored repeat sections to clear".to_owned(),
                                        ));
                                        return;
                                    }
                                    clear_status.set(format!("REPEAT SECTIONS CLEARED ({count})"));
                                })
                                .into(),
                        );
                    }
                    // Slur toggle (batch 496): same button and
                    // semantics as the piano-roll toolbar's.
                    {
                        let slur_core = self.core.clone();
                        let slur_notes = self.piano_notes.clone();
                        let slur_selected = self.selected_note.clone();
                        let slur_multi = self.selected_notes.clone();
                        let slur_track = self.piano_track.clone();
                        let slur_locked = self.arrange_locked.clone();
                        let slur_feedback = self.transport_feedback.clone();
                        let slur_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new("SLUR")
                                .small()
                                .secondary()
                                .tooltip("Toggle a slur over the selected note(s) on this track (one undo entry)")
                                .action_id("notation.toggle_slur")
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
                                })
                                .into(),
                        );
                    }
                    // Hairpin toggles (batch 498): same buttons and
                    // semantics as the piano-roll toolbar's.
                    for (label, action, crescendo) in [
                        ("CRESC", "notation.toggle_cresc", true),
                        ("DECRESC", "notation.toggle_decresc", false),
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
                        notation_voice_views.push(
                            ButtonView::new(label)
                                .small()
                                .secondary()
                                .tooltip(&format!(
                                    "Toggle a {direction} hairpin over the selected notes on this track (one undo entry)"
                                ))
                                .action_id(action)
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
                                })
                                .into(),
                        );
                    }
                    // Breath-mark toggle (batch 499): same button
                    // and semantics as the piano-roll toolbar's.
                    {
                        let breath_core = self.core.clone();
                        let breath_notes = self.piano_notes.clone();
                        let breath_selected = self.selected_note.clone();
                        let breath_multi = self.selected_notes.clone();
                        let breath_track = self.piano_track.clone();
                        let breath_locked = self.arrange_locked.clone();
                        let breath_feedback = self.transport_feedback.clone();
                        let breath_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new("BREATH")
                                .small()
                                .secondary()
                                .tooltip("Mark the selected note(s) on this track with breath marks (press again to clear; one undo entry)")
                                .action_id("notation.toggle_breath")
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
                                })
                                .into(),
                        );
                    }
                    // Ottava toggles (batch 502): same buttons and
                    // semantics as the piano-roll toolbar's.
                    for (label, action, above) in [
                        ("8VA", "notation.toggle_8va", true),
                        ("8VB", "notation.toggle_8vb", false),
                    ] {
                        let ottava_core = self.core.clone();
                        let ottava_notes = self.piano_notes.clone();
                        let ottava_selected = self.selected_note.clone();
                        let ottava_multi = self.selected_notes.clone();
                        let ottava_track = self.piano_track.clone();
                        let ottava_locked = self.arrange_locked.clone();
                        let ottava_feedback = self.transport_feedback.clone();
                        let ottava_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new(label)
                                .small()
                                .secondary()
                                .tooltip(&format!(
                                    "Toggle an {} ottava display span over the selected notes on this track (one undo entry)",
                                    label.to_lowercase()
                                ))
                                .action_id(action)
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
                                })
                                .into(),
                        );
                    }
                    // Ornament cycler (batch 511): same button and
                    // semantics as the piano-roll toolbar's.
                    {
                        let ornament_core = self.core.clone();
                        let ornament_notes = self.piano_notes.clone();
                        let ornament_selected = self.selected_note.clone();
                        let ornament_multi = self.selected_notes.clone();
                        let ornament_track = self.piano_track.clone();
                        let ornament_locked = self.arrange_locked.clone();
                        let ornament_feedback = self.transport_feedback.clone();
                        let ornament_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new("ORNAMENT")
                                .small()
                                .secondary()
                                .tooltip("Cycle the ornament on the selected note(s) on this track: none, trill, turn, inverted turn, mordent, inverted mordent (one undo entry)")
                                .action_id("notation.cycle_ornament")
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
                                })
                                .into(),
                        );
                    }
                    // Arpeggio toggle (batch 514): same button and
                    // semantics as the piano-roll toolbar's.
                    {
                        let arpeggio_core = self.core.clone();
                        let arpeggio_notes = self.piano_notes.clone();
                        let arpeggio_selected = self.selected_note.clone();
                        let arpeggio_multi = self.selected_notes.clone();
                        let arpeggio_track = self.piano_track.clone();
                        let arpeggio_locked = self.arrange_locked.clone();
                        let arpeggio_feedback = self.transport_feedback.clone();
                        let arpeggio_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new("ARPEGGIO")
                                .small()
                                .secondary()
                                .tooltip("Mark the selected note(s) on this track with an arpeggio line (press again to clear; one undo entry)")
                                .action_id("notation.toggle_arpeggio")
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
                                })
                                .into(),
                        );
                    }
                    // Tremolo cycler (batch 516): same button and
                    // semantics as the piano-roll toolbar's.
                    {
                        let tremolo_core = self.core.clone();
                        let tremolo_notes = self.piano_notes.clone();
                        let tremolo_selected = self.selected_note.clone();
                        let tremolo_multi = self.selected_notes.clone();
                        let tremolo_track = self.piano_track.clone();
                        let tremolo_locked = self.arrange_locked.clone();
                        let tremolo_feedback = self.transport_feedback.clone();
                        let tremolo_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new("TREMOLO")
                                .small()
                                .secondary()
                                .tooltip("Cycle the tremolo slashes on the selected note(s) on this track: none, 1, 2, 3 (one undo entry)")
                                .action_id("notation.cycle_tremolo")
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
                                })
                                .into(),
                        );
                    }
                    // Glissando toggle (batch 517): same button
                    // and semantics as the piano-roll toolbar's.
                    {
                        let gliss_core = self.core.clone();
                        let gliss_notes = self.piano_notes.clone();
                        let gliss_selected = self.selected_note.clone();
                        let gliss_multi = self.selected_notes.clone();
                        let gliss_track = self.piano_track.clone();
                        let gliss_locked = self.arrange_locked.clone();
                        let gliss_feedback = self.transport_feedback.clone();
                        let gliss_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new("GLISS")
                                .small()
                                .secondary()
                                .tooltip("Toggle a glissando from the first to the last selected note on this track (one undo entry)")
                                .action_id("notation.toggle_gliss")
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
                                })
                                .into(),
                        );
                    }
                    // Cue toggle (batch 518): same button and
                    // semantics as the piano-roll toolbar's.
                    {
                        let cue_core = self.core.clone();
                        let cue_notes = self.piano_notes.clone();
                        let cue_selected = self.selected_note.clone();
                        let cue_multi = self.selected_notes.clone();
                        let cue_track = self.piano_track.clone();
                        let cue_locked = self.arrange_locked.clone();
                        let cue_feedback = self.transport_feedback.clone();
                        let cue_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new("CUE")
                                .small()
                                .secondary()
                                .tooltip("Mark the selected note(s) on this track as cue notes (smaller heads; press again to clear; one undo entry)")
                                .action_id("notation.toggle_cue")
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
                                })
                                .into(),
                        );
                    }
    include!("notation_workspace_harmonic_toggle.rs")
    }

}
