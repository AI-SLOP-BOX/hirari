(|| {
        #[derive(Clone, Copy)]
        enum SelectionTransform {
            Retrograde,
            InvertPitch,
            DoubleLength,
            HalveLength,
            FixedLength,
            VelocityUp,
            VelocityDown,
            Crescendo,
            Diminuendo,
            TransposeDown,
            TransposeUp,
            DeleteDoubles,
            ResetVelocity,
            HumanizeSelection,
            QuantizeStarts,
            QuantizeEnds,
            DuplicateSelection,
        }
        for (label, action_id, tooltip, kind) in [
            (
                "RETRO",
                "piano.retrograde_selection",
                "Reverse the selected notes in time within their combined span (one undo entry)",
                SelectionTransform::Retrograde,
            ),
            (
                "INVERT",
                "piano.invert_selection_pitch",
                "Invert the selected notes' pitch contour around their center (one undo entry)",
                SelectionTransform::InvertPitch,
            ),
            (
                "LEN x2",
                "piano.double_selection_length",
                "Double the length of every selected note (one undo entry)",
                SelectionTransform::DoubleLength,
            ),
            (
                "LEN /2",
                "piano.halve_selection_length",
                "Halve the length of every selected note, never below one sample (one undo entry)",
                SelectionTransform::HalveLength,
            ),
            (
                "FIXED",
                "piano.fixed_selection_length",
                "Set every selected note to one step at the current snap division (one undo entry)",
                SelectionTransform::FixedLength,
            ),
            (
                "VEL +10",
                "piano.raise_selection_velocity",
                "Raise the velocity of every selected note by 10 (clamped to 127, one undo entry)",
                SelectionTransform::VelocityUp,
            ),
            (
                "VEL -10",
                "piano.lower_selection_velocity",
                "Lower the velocity of every selected note by 10 (clamped to 1, one undo entry)",
                SelectionTransform::VelocityDown,
            ),
            (
                "CRESC",
                "piano.crescendo_selection",
                "Ramp the selected notes' velocities from 40 to 120 in time order (one undo entry)",
                SelectionTransform::Crescendo,
            ),
            (
                "DIMIN",
                "piano.diminuendo_selection",
                "Ramp the selected notes' velocities from 120 down to 40 in time order (one undo entry)",
                SelectionTransform::Diminuendo,
            ),
            (
                "OCT-",
                "piano.transpose_octave_down",
                "Transpose every selected note down an octave (clamped to 0, one undo entry)",
                SelectionTransform::TransposeDown,
            ),
            (
                "OCT+",
                "piano.transpose_octave_up",
                "Transpose every selected note up an octave (clamped to 127, one undo entry)",
                SelectionTransform::TransposeUp,
            ),
            (
                "DEDUPE",
                "piano.delete_selection_doubles",
                "Delete selected duplicate notes sharing pitch and start, keeping the longest then loudest (one undo entry)",
                SelectionTransform::DeleteDoubles,
            ),
            (
                "VEL=100",
                "piano.reset_selection_velocity",
                "Set every selected note's velocity to the default 100 (one undo entry)",
                SelectionTransform::ResetVelocity,
            ),
            (
                "H-SEL",
                "piano.humanize_selection",
                "Apply deterministic timing and velocity humanization to selected notes (one undo entry)",
                SelectionTransform::HumanizeSelection,
            ),
            (
                "Q-ALL",
                "piano.quantize_selection_starts",
                "Snap every selected note's start to the current grid (one undo entry)",
                SelectionTransform::QuantizeStarts,
            ),
            (
                "Q-END",
                "piano.quantize_selection_ends",
                "Snap every selected note's end to the current grid (one undo entry)",
                SelectionTransform::QuantizeEnds,
            ),
            (
                "DUP +",
                "piano.duplicate_selection",
                "Duplicate selected notes one grid step later (one undo entry)",
                SelectionTransform::DuplicateSelection,
            ),
        ] {
            let transform_core = self.core.clone();
            let transform_notes = self.piano_notes.clone();
            let transform_selected = self.selected_note.clone();
            let transform_multi = self.selected_notes.clone();
            let transform_track = self.piano_track.clone();
            let transform_locked = self.arrange_locked.clone();
            let transform_snap = self.arrange_snap_division.clone();
            let transform_status = self.status.clone();
            let transform_feedback = self.transport_feedback.clone();
            let transform_button = ButtonView::new(label)
                .action_id(action_id)
                .secondary()
                .tooltip(tooltip)
                .on_press(move |_| {
                    if transform_locked.get() {
                        transform_feedback.set(Some("Arrange is locked".to_owned()));
                        return;
                    }
                    let Some(core) = &transform_core else { return };
                    let track_id = transform_track.get();
                    if track_id == 0 {
                        transform_feedback.set(Some("No track selected".to_owned()));
                        return;
                    }
                    let mut indexes = transform_multi.get();
                    if let Some(primary) = transform_selected.get() {
                        if !indexes.contains(&primary) {
                            indexes.push(primary);
                        }
                    }
                    indexes.sort_unstable();
                    indexes.dedup();
                    if indexes.is_empty() {
                        transform_feedback.set(Some("No note selected".to_owned()));
                        return;
                    }
                    let mut dedupe_removed = 0usize;
                    let mut humanized_notes = 0usize;
                    let mut quantized_notes = 0usize;
                    let mut duplicated_notes = 0usize;
                    let applied = match kind {
                        SelectionTransform::Retrograde => {
                            core.retrograde_selected_notes(track_id, &indexes)
                        }
                        SelectionTransform::InvertPitch => {
                            core.invert_selected_notes_pitch(track_id, &indexes)
                        }
                        SelectionTransform::DoubleLength => {
                            core.scale_selected_notes_length(track_id, &indexes, 2, 1)
                        }
                        SelectionTransform::HalveLength => {
                            core.scale_selected_notes_length(track_id, &indexes, 1, 2)
                        }
                        SelectionTransform::FixedLength => {
                            let step_beats = 4.0 / f64::from(transform_snap.get().max(1.0));
                            let length_samples = core.beats_to_samples(step_beats).max(1);
                            core.set_selected_notes_length(track_id, &indexes, length_samples)
                        }
                        SelectionTransform::VelocityUp => {
                            core.nudge_selected_notes_velocity(track_id, &indexes, 10)
                        }
                        SelectionTransform::VelocityDown => {
                            core.nudge_selected_notes_velocity(track_id, &indexes, -10)
                        }
                        SelectionTransform::Crescendo => {
                            core.ramp_selected_notes_velocity(track_id, &indexes, 40, 120)
                        }
                        SelectionTransform::Diminuendo => {
                            core.ramp_selected_notes_velocity(track_id, &indexes, 120, 40)
                        }
                        SelectionTransform::TransposeDown => {
                            core.transpose_selected_notes(track_id, &indexes, -12)
                        }
                        SelectionTransform::TransposeUp => {
                            core.transpose_selected_notes(track_id, &indexes, 12)
                        }
                        SelectionTransform::DeleteDoubles => {
                            dedupe_removed = core.delete_selected_double_notes(track_id, &indexes);
                            dedupe_removed > 0
                        }
                        SelectionTransform::ResetVelocity => {
                            core.set_selected_notes_velocity(track_id, &indexes, 100)
                        }
                        SelectionTransform::HumanizeSelection => {
                            let timing = core.beats_to_samples(0.01).max(1);
                            let seed = u64::from(track_id) * 131 + indexes.len() as u64;
                            humanized_notes = core.humanize_selected_notes(
                                track_id,
                                &indexes,
                                timing,
                                3,
                                seed,
                            );
                            humanized_notes > 0
                        }
                        SelectionTransform::QuantizeStarts => {
                            let step_beats = 4.0 / f64::from(transform_snap.get().max(1.0));
                            let grid = core.beats_to_samples(step_beats).max(1);
                            quantized_notes =
                                core.quantize_selected_notes_starts(track_id, &indexes, grid);
                            quantized_notes > 0
                        }
                        SelectionTransform::QuantizeEnds => {
                            let step_beats = 4.0 / f64::from(transform_snap.get().max(1.0));
                            let grid = core.beats_to_samples(step_beats).max(1);
                            let min_length = core
                                .beats_to_samples(f64::from(
                                    crate::ameui::shell::draw_piano::PIANO_SPLIT_MIN_BEATS,
                                ))
                                .max(1);
                            quantized_notes = core.quantize_selected_notes_ends(
                                track_id,
                                &indexes,
                                grid,
                                min_length,
                            );
                            quantized_notes > 0
                        }
                        SelectionTransform::DuplicateSelection => {
                            let step_beats = 4.0 / f64::from(transform_snap.get().max(1.0));
                            let offset = core.beats_to_samples(step_beats).max(1);
                            duplicated_notes =
                                core.duplicate_selected_notes(track_id, &indexes, offset);
                            duplicated_notes > 0
                        }
                    };
                    if applied {
                        republish_notes_from_engine(core, &transform_notes);
                        if matches!(
                            kind,
                            SelectionTransform::DeleteDoubles | SelectionTransform::DuplicateSelection
                        ) {
                            transform_selected.set(None);
                            transform_multi.set(Vec::new());
                        }
                        transform_status.set(match kind {
                            SelectionTransform::Retrograde => "RETROGRADE APPLIED".to_owned(),
                            SelectionTransform::InvertPitch => "PITCH INVERTED".to_owned(),
                            SelectionTransform::DoubleLength => "LENGTH DOUBLED".to_owned(),
                            SelectionTransform::HalveLength => "LENGTH HALVED".to_owned(),
                            SelectionTransform::FixedLength => "FIXED LENGTH APPLIED".to_owned(),
                            SelectionTransform::VelocityUp => "VELOCITY +10".to_owned(),
                            SelectionTransform::VelocityDown => "VELOCITY -10".to_owned(),
                            SelectionTransform::Crescendo => "CRESCENDO APPLIED".to_owned(),
                            SelectionTransform::Diminuendo => "DIMINUENDO APPLIED".to_owned(),
                            SelectionTransform::TransposeDown => "TRANSPOSED -12".to_owned(),
                            SelectionTransform::TransposeUp => "TRANSPOSED +12".to_owned(),
                            SelectionTransform::DeleteDoubles => {
                                format!("DUPLICATE NOTES DELETED: {dedupe_removed}")
                            }
                            SelectionTransform::ResetVelocity => {
                                "VELOCITY RESET TO 100".to_owned()
                            }
                            SelectionTransform::HumanizeSelection => {
                                format!("{humanized_notes} NOTES HUMANIZED")
                            }
                            SelectionTransform::QuantizeStarts => {
                                format!("{quantized_notes} NOTE STARTS QUANTIZED")
                            }
                            SelectionTransform::QuantizeEnds => {
                                format!("{quantized_notes} NOTE ENDS QUANTIZED")
                            }
                            SelectionTransform::DuplicateSelection => {
                                format!("{duplicated_notes} NOTES DUPLICATED")
                            }
                        });
                    } else {
                        transform_feedback.set(Some(
                            match kind {
                                SelectionTransform::Retrograde => {
                                    "Retrograde needs 2+ selected notes on this track with a non-symmetric span"
                                }
                                SelectionTransform::InvertPitch => {
                                    "Invert needs 2+ selected notes with different pitches on this track"
                                }
                                SelectionTransform::DoubleLength
                                | SelectionTransform::HalveLength
                                | SelectionTransform::FixedLength => {
                                    "No selected note on this track would change length"
                                }
                                SelectionTransform::VelocityUp
                                | SelectionTransform::VelocityDown
                                | SelectionTransform::ResetVelocity => {
                                    "No selected note on this track would change velocity"
                                }
                                SelectionTransform::Crescendo
                                | SelectionTransform::Diminuendo => {
                                    "Crescendo/Diminuendo needs 2+ selected notes on this track whose velocities would change"
                                }
                                SelectionTransform::TransposeDown
                                | SelectionTransform::TransposeUp => {
                                    "No selected note on this track would change pitch"
                                }
                                SelectionTransform::DeleteDoubles => {
                                    "No duplicate selected notes on this track"
                                }
                                SelectionTransform::HumanizeSelection => {
                                    "No selected note on this track would change timing or velocity"
                                }
                                SelectionTransform::QuantizeStarts
                                | SelectionTransform::QuantizeEnds
                                | SelectionTransform::DuplicateSelection => {
                                    "No selected note on this track would change"
                                }
                            }
                            .to_owned(),
                        ));
                    }
                });
            piano_tool_buttons.push(transform_button.into());
        }

})()