(|| {
        use crate::ameui::cards::midi_selection_transform_runner::{
            MidiSelectionTransform, run_midi_selection_transform,
        };
        for (label, action_id, tooltip, kind) in [
            (
                "RETRO",
                "piano.retrograde_selection",
                "Reverse the selected notes in time within their combined span (one undo entry)",
                MidiSelectionTransform::Retrograde,
            ),
            (
                "INVERT",
                "piano.invert_selection_pitch",
                "Invert the selected notes' pitch contour around their center (one undo entry)",
                MidiSelectionTransform::InvertPitch,
            ),
            (
                "LEN x2",
                "piano.double_selection_length",
                "Double the length of every selected note (one undo entry)",
                MidiSelectionTransform::DoubleLength,
            ),
            (
                "LEN /2",
                "piano.halve_selection_length",
                "Halve the length of every selected note, never below one sample (one undo entry)",
                MidiSelectionTransform::HalveLength,
            ),
            (
                "FIXED",
                "piano.fixed_selection_length",
                "Set every selected note to one step at the current snap division (one undo entry)",
                MidiSelectionTransform::FixedLength,
            ),
            (
                "VEL +10",
                "piano.raise_selection_velocity",
                "Raise the velocity of every selected note by 10 (clamped to 127, one undo entry)",
                MidiSelectionTransform::VelocityUp,
            ),
            (
                "VEL -10",
                "piano.lower_selection_velocity",
                "Lower the velocity of every selected note by 10 (clamped to 1, one undo entry)",
                MidiSelectionTransform::VelocityDown,
            ),
            (
                "CRESC",
                "piano.crescendo_selection",
                "Ramp the selected notes' velocities from 40 to 120 in time order (one undo entry)",
                MidiSelectionTransform::Crescendo,
            ),
            (
                "DIMIN",
                "piano.diminuendo_selection",
                "Ramp the selected notes' velocities from 120 down to 40 in time order (one undo entry)",
                MidiSelectionTransform::Diminuendo,
            ),
            (
                "OCT-",
                "piano.transpose_octave_down",
                "Transpose every selected note down an octave (clamped to 0, one undo entry)",
                MidiSelectionTransform::TransposeDown,
            ),
            (
                "OCT+",
                "piano.transpose_octave_up",
                "Transpose every selected note up an octave (clamped to 127, one undo entry)",
                MidiSelectionTransform::TransposeUp,
            ),
            (
                "DEDUPE",
                "piano.delete_selection_doubles",
                "Delete selected duplicate notes sharing pitch and start, keeping the longest then loudest (one undo entry)",
                MidiSelectionTransform::DeleteDoubles,
            ),
            (
                "VEL=100",
                "piano.reset_selection_velocity",
                "Set every selected note's velocity to the default 100 (one undo entry)",
                MidiSelectionTransform::ResetVelocity,
            ),
            (
                "H-SEL",
                "piano.humanize_selection",
                "Apply deterministic timing and velocity humanization to selected notes (one undo entry)",
                MidiSelectionTransform::HumanizeSelection,
            ),
            (
                "Q-ALL",
                "piano.quantize_selection_starts",
                "Snap every selected note's start to the current grid (one undo entry)",
                MidiSelectionTransform::QuantizeStarts,
            ),
            (
                "Q-END",
                "piano.quantize_selection_ends",
                "Snap every selected note's end to the current grid (one undo entry)",
                MidiSelectionTransform::QuantizeEnds,
            ),
            (
                "DUP +",
                "piano.duplicate_selection",
                "Duplicate selected notes one grid step later (one undo entry)",
                MidiSelectionTransform::DuplicateSelection,
            ),
            (
                "OVLAP",
                "piano.trim_selection_overlaps",
                "Trim overlapping same-pitch selected notes to the next start (one undo entry)",
                MidiSelectionTransform::OverlapTrim,
            ),
            (
                "GLUE",
                "piano.merge_selection",
                "Merge the selected notes into one note spanning their combined range (one undo entry)",
                MidiSelectionTransform::MergeNotes,
            ),
            (
                "THIN",
                "piano.thin_selection",
                "Delete the selected notes shorter than one snap step (one undo entry)",
                MidiSelectionTransform::ThinShortNotes,
            ),
            (
                "SEMI-",
                "piano.transpose_selection_down",
                "Transpose the selected notes down one semitone (one undo entry)",
                MidiSelectionTransform::TransposeSemitoneDown,
            ),
            (
                "SEMI+",
                "piano.transpose_selection_up",
                "Transpose the selected notes up one semitone (one undo entry)",
                MidiSelectionTransform::TransposeSemitoneUp,
            ),
            (
                "VEL x1.1",
                "piano.scale_selection_velocity_up",
                "Scale the selected notes' velocities up 10% (clamped to 127, one undo entry)",
                MidiSelectionTransform::VelocityScaleUp,
            ),
            (
                "VEL x0.9",
                "piano.scale_selection_velocity_down",
                "Scale the selected notes' velocities down 10% (clamped to 1, one undo entry)",
                MidiSelectionTransform::VelocityScaleDown,
            ),
            (
                "DIAT-",
                "piano.transpose_diatonic_down",
                "Move the selected notes to the previous note of the project scale (one undo entry)",
                MidiSelectionTransform::DiatonicDown,
            ),
            (
                "DIAT+",
                "piano.transpose_diatonic_up",
                "Move the selected notes to the next note of the project scale (one undo entry)",
                MidiSelectionTransform::DiatonicUp,
            ),
            (
                "SPLIT@",
                "piano.split_selection_at_playhead",
                "Split the selected notes crossing the playhead into two notes (one undo entry)",
                MidiSelectionTransform::SplitAtPlayhead,
            ),
            (
                "CROP",
                "piano.crop_selection_to_cycle",
                "Trim or remove the selected notes outside the cycle range (one undo entry)",
                MidiSelectionTransform::CropToCycle,
            ),
            (
                "MUTE",
                "piano.toggle_selection_mute",
                "Mute or unmute the selected notes: muted notes stay editable but play silent (one undo entry)",
                MidiSelectionTransform::ToggleMute,
            ),
            (
                "UNMUTE",
                "piano.unmute_all_notes",
                "Unmute every muted note on this track (one undo entry)",
                MidiSelectionTransform::UnmuteAllNotes,
            ),
            (
                "DEL MUTE",
                "piano.delete_muted_notes",
                "Delete every muted note on this track (one undo entry)",
                MidiSelectionTransform::DeleteMutedNotes,
            ),
            (
                "REPEAT",
                "piano.repeat_selection_to_cycle",
                "Repeat the selected notes to fill the cycle range (one undo entry)",
                MidiSelectionTransform::RepeatToCycle,
            ),
            (
                "MONO",
                "piano.make_selection_monophonic",
                "Trim the selected notes at the next note start so the track stays monophonic (one undo entry)",
                MidiSelectionTransform::MakeMonophonic,
            ),
            (
                "STRUM+",
                "piano.strum_selection_up",
                "Spread the selected notes into an ascending strum of 1/16-beat steps (one undo entry)",
                MidiSelectionTransform::StrumUp,
            ),
            (
                "STRUM-",
                "piano.strum_selection_down",
                "Spread the selected notes into a descending strum of 1/16-beat steps (one undo entry)",
                MidiSelectionTransform::StrumDown,
            ),
            (
                "LEG-M",
                "piano.legato_selection_mono",
                "Fill or trim the selected notes to the next note start on this track, any pitch (one undo entry)",
                MidiSelectionTransform::LegatoMono,
            ),
            (
                "SPLIT:G",
                "piano.split_selection_at_grid",
                "Split the selected notes at every interior grid line (one undo entry)",
                MidiSelectionTransform::SplitAtGrid,
            ),
            (
                "DIV2",
                "piano.divide_selection_by_2",
                "Divide the selected notes into two equal ratchet pieces (one undo entry)",
                MidiSelectionTransform::DivideBy2,
            ),
            (
                "DIV4",
                "piano.divide_selection_by_4",
                "Divide the selected notes into four equal ratchet pieces (one undo entry)",
                MidiSelectionTransform::DivideBy4,
            ),
            (
                "DUP BAR",
                "piano.duplicate_selection_next_bar",
                "Duplicate the selected notes one meter bar later (one undo entry)",
                MidiSelectionTransform::DuplicateNextBar,
            ),
            (
                "Q-LEN",
                "piano.quantize_selection_lengths",
                "Quantize the selected note lengths to the nearest snap step (one undo entry)",
                MidiSelectionTransform::QuantizeLengths,
            ),
        ] {
            let transform_core = self.core.clone();
            let transform_notes = self.piano_notes.clone();
            let transform_selected = self.selected_note.clone();
            let transform_multi = self.selected_notes.clone();
            let transform_track = self.piano_track.clone();
            let transform_locked = self.arrange_locked.clone();
            let transform_snap = self.arrange_snap_division.clone();
            let transform_playhead = self.playhead_beats.clone();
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
                    if indexes.is_empty() && kind.needs_selection() {
                        transform_feedback.set(Some("No note selected".to_owned()));
                        return;
                    }
                    match run_midi_selection_transform(
                        core,
                        track_id,
                        &indexes,
                        transform_snap.get(),
                        transform_playhead.get(),
                        kind,
                    ) {
                        Ok(done) => {
                            republish_notes_from_engine(core, &transform_notes);
                            if done.clear_selection {
                                transform_selected.set(None);
                                transform_multi.set(Vec::new());
                            }
                            transform_status.set(done.status);
                        }
                        Err(feedback) => {
                            transform_feedback.set(Some(feedback.to_owned()));
                        }
                    }
                });
            // SPLIT@ and MUTE match ButtonView icon keywords; keep their text.
            let transform_button = if matches!(
                kind,
                MidiSelectionTransform::SplitAtPlayhead
                    | MidiSelectionTransform::SplitAtGrid
                    | MidiSelectionTransform::ToggleMute
                    | MidiSelectionTransform::UnmuteAllNotes
                    | MidiSelectionTransform::DeleteMutedNotes
            ) {
                transform_button.content(View::Text(label.to_owned()).font_size(10))
            } else {
                transform_button
            };
            match kind {
                MidiSelectionTransform::Retrograde
                | MidiSelectionTransform::InvertPitch
                | MidiSelectionTransform::TransposeDown
                | MidiSelectionTransform::TransposeUp
                | MidiSelectionTransform::TransposeSemitoneDown
                | MidiSelectionTransform::TransposeSemitoneUp
                | MidiSelectionTransform::DiatonicDown
                | MidiSelectionTransform::DiatonicUp
                | MidiSelectionTransform::SplitAtPlayhead => {
                    piano_pitch_buttons.push(transform_button.into());
                }
                MidiSelectionTransform::VelocityUp
                | MidiSelectionTransform::VelocityDown
                | MidiSelectionTransform::Crescendo
                | MidiSelectionTransform::Diminuendo
                | MidiSelectionTransform::ResetVelocity
                | MidiSelectionTransform::VelocityScaleUp
                | MidiSelectionTransform::VelocityScaleDown
                | MidiSelectionTransform::HumanizeSelection => {
                    piano_velocity_buttons.push(transform_button.into());
                }
                MidiSelectionTransform::QuantizeStarts
                | MidiSelectionTransform::QuantizeEnds
                | MidiSelectionTransform::DuplicateSelection
                | MidiSelectionTransform::OverlapTrim
                | MidiSelectionTransform::DeleteDoubles
                | MidiSelectionTransform::CropToCycle
                | MidiSelectionTransform::SplitAtGrid
                | MidiSelectionTransform::ToggleMute
                | MidiSelectionTransform::UnmuteAllNotes
                | MidiSelectionTransform::DeleteMutedNotes
                | MidiSelectionTransform::MakeMonophonic => {
                    piano_clean_buttons.push(transform_button.into());
                }
                _ => piano_transform_buttons.push(transform_button.into()),
            }
        }
})()