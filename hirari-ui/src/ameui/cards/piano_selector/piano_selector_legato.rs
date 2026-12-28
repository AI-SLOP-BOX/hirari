(|| {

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
        piano_shape_buttons.push(legato_button.into());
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
        piano_shape_buttons.push(split_button.into());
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
            piano_nudge_buttons.push(button.into());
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
            piano_nudge_buttons.push(button.into());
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
            piano_notation_buttons.push(button.into());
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
            piano_notation_buttons.push(grace_button.into());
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
            piano_notation_buttons.push(repeat_button.into());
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
            piano_notation_buttons.push(stem_button.into());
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
            piano_notation_buttons.push(fermata_button.into());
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
            piano_notation_buttons.push(volta_button.into());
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
            piano_notation_buttons.push(slur_button.into());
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
            piano_notation_buttons.push(hairpin_button.into());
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
            piano_notation_buttons.push(breath_button.into());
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
            piano_notation_buttons.push(ornament_button.into());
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
            piano_notation_buttons.push(arpeggio_button.into());
        }
    include!("piano_selector_tremolo.rs")

})()
