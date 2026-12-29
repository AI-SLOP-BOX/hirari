//! Shared execution for the piano-roll selection transforms. Both the
//! tool-row buttons and the Edit > MIDI Selection menu / command-palette
//! entries call this single runner so the semantics, status text and
//! refusal feedback never drift between GUI entry points.

#[derive(Clone, Copy)]
pub(in crate::ameui) enum MidiSelectionTransform {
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
    OverlapTrim,
    MergeNotes,
    ThinShortNotes,
    TransposeSemitoneDown,
    TransposeSemitoneUp,
    VelocityScaleUp,
    VelocityScaleDown,
    DiatonicDown,
    DiatonicUp,
    SplitAtPlayhead,
    CropToCycle,
    ToggleMute,
    UnmuteAllNotes,
    DeleteMutedNotes,
    RepeatToCycle,
    MakeMonophonic,
    StrumUp,
    StrumDown,
    LegatoMono,
    SplitAtGrid,
    DivideBy2,
    DivideBy4,
    DuplicateNextBar,
    QuantizeLengths,
}

impl MidiSelectionTransform {
    pub(in crate::ameui) fn menu_action_id(self) -> &'static str {
        match self {
            Self::Retrograde => "edit.midi_transform.retrograde",
            Self::InvertPitch => "edit.midi_transform.invert_pitch",
            Self::DoubleLength => "edit.midi_transform.length_double",
            Self::HalveLength => "edit.midi_transform.length_halve",
            Self::FixedLength => "edit.midi_transform.length_fixed",
            Self::VelocityUp => "edit.midi_transform.velocity_up",
            Self::VelocityDown => "edit.midi_transform.velocity_down",
            Self::Crescendo => "edit.midi_transform.crescendo",
            Self::Diminuendo => "edit.midi_transform.diminuendo",
            Self::TransposeDown => "edit.midi_transform.octave_down",
            Self::TransposeUp => "edit.midi_transform.octave_up",
            Self::DeleteDoubles => "edit.midi_transform.delete_doubles",
            Self::ResetVelocity => "edit.midi_transform.reset_velocity",
            Self::HumanizeSelection => "edit.midi_transform.humanize",
            Self::QuantizeStarts => "edit.midi_transform.quantize_starts",
            Self::QuantizeEnds => "edit.midi_transform.quantize_ends",
            Self::DuplicateSelection => "edit.midi_transform.duplicate",
            Self::OverlapTrim => "edit.midi_transform.delete_overlaps",
            Self::MergeNotes => "edit.midi_transform.merge_notes",
            Self::ThinShortNotes => "edit.midi_transform.thin_short_notes",
            Self::TransposeSemitoneDown => "edit.midi_transform.semitone_down",
            Self::TransposeSemitoneUp => "edit.midi_transform.semitone_up",
            Self::VelocityScaleUp => "edit.midi_transform.velocity_scale_up",
            Self::VelocityScaleDown => "edit.midi_transform.velocity_scale_down",
            Self::DiatonicDown => "edit.midi_transform.diatonic_down",
            Self::DiatonicUp => "edit.midi_transform.diatonic_up",
            Self::SplitAtPlayhead => "edit.midi_transform.split_at_playhead",
            Self::CropToCycle => "edit.midi_transform.crop_to_cycle",
            Self::ToggleMute => "edit.midi_transform.toggle_mute",
            Self::UnmuteAllNotes => "edit.midi_transform.unmute_all_notes",
            Self::DeleteMutedNotes => "edit.midi_transform.delete_muted_notes",
            Self::RepeatToCycle => "edit.midi_transform.repeat_to_cycle",
            Self::MakeMonophonic => "edit.midi_transform.make_monophonic",
            Self::StrumUp => "edit.midi_transform.strum_up",
            Self::StrumDown => "edit.midi_transform.strum_down",
            Self::LegatoMono => "edit.midi_transform.legato_mono",
            Self::SplitAtGrid => "edit.midi_transform.split_at_grid",
            Self::DivideBy2 => "edit.midi_transform.divide_by_2",
            Self::DivideBy4 => "edit.midi_transform.divide_by_4",
            Self::DuplicateNextBar => "edit.midi_transform.duplicate_next_bar",
            Self::QuantizeLengths => "edit.midi_transform.quantize_lengths",
        }
    }

    /// Track-wide mute cleanups run without a note selection.
    pub(in crate::ameui) fn needs_selection(self) -> bool {
        !matches!(self, Self::UnmuteAllNotes | Self::DeleteMutedNotes)
    }

    pub(in crate::ameui) fn from_menu_action_id(action_id: &str) -> Option<Self> {
        Some(match action_id {
            "edit.midi_transform.retrograde" => Self::Retrograde,
            "edit.midi_transform.invert_pitch" => Self::InvertPitch,
            "edit.midi_transform.length_double" => Self::DoubleLength,
            "edit.midi_transform.length_halve" => Self::HalveLength,
            "edit.midi_transform.length_fixed" => Self::FixedLength,
            "edit.midi_transform.velocity_up" => Self::VelocityUp,
            "edit.midi_transform.velocity_down" => Self::VelocityDown,
            "edit.midi_transform.crescendo" => Self::Crescendo,
            "edit.midi_transform.diminuendo" => Self::Diminuendo,
            "edit.midi_transform.octave_down" => Self::TransposeDown,
            "edit.midi_transform.octave_up" => Self::TransposeUp,
            "edit.midi_transform.delete_doubles" => Self::DeleteDoubles,
            "edit.midi_transform.reset_velocity" => Self::ResetVelocity,
            "edit.midi_transform.humanize" => Self::HumanizeSelection,
            "edit.midi_transform.quantize_starts" => Self::QuantizeStarts,
            "edit.midi_transform.quantize_ends" => Self::QuantizeEnds,
            "edit.midi_transform.duplicate" => Self::DuplicateSelection,
            "edit.midi_transform.delete_overlaps" => Self::OverlapTrim,
            "edit.midi_transform.merge_notes" => Self::MergeNotes,
            "edit.midi_transform.thin_short_notes" => Self::ThinShortNotes,
            "edit.midi_transform.semitone_down" => Self::TransposeSemitoneDown,
            "edit.midi_transform.semitone_up" => Self::TransposeSemitoneUp,
            "edit.midi_transform.velocity_scale_up" => Self::VelocityScaleUp,
            "edit.midi_transform.velocity_scale_down" => Self::VelocityScaleDown,
            "edit.midi_transform.diatonic_down" => Self::DiatonicDown,
            "edit.midi_transform.diatonic_up" => Self::DiatonicUp,
            "edit.midi_transform.split_at_playhead" => Self::SplitAtPlayhead,
            "edit.midi_transform.crop_to_cycle" => Self::CropToCycle,
            "edit.midi_transform.toggle_mute" => Self::ToggleMute,
            "edit.midi_transform.unmute_all_notes" => Self::UnmuteAllNotes,
            "edit.midi_transform.delete_muted_notes" => Self::DeleteMutedNotes,
            "edit.midi_transform.repeat_to_cycle" => Self::RepeatToCycle,
            "edit.midi_transform.make_monophonic" => Self::MakeMonophonic,
            "edit.midi_transform.strum_up" => Self::StrumUp,
            "edit.midi_transform.strum_down" => Self::StrumDown,
            "edit.midi_transform.legato_mono" => Self::LegatoMono,
            "edit.midi_transform.split_at_grid" => Self::SplitAtGrid,
            "edit.midi_transform.divide_by_2" => Self::DivideBy2,
            "edit.midi_transform.divide_by_4" => Self::DivideBy4,
            "edit.midi_transform.duplicate_next_bar" => Self::DuplicateNextBar,
            "edit.midi_transform.quantize_lengths" => Self::QuantizeLengths,
            _ => return None,
        })
    }
}

pub(in crate::ameui) struct MidiSelectionTransformOutcome {
    pub status: String,
    pub clear_selection: bool,
}

fn applied(
    ok: bool,
    status: &str,
    feedback: &'static str,
) -> Result<MidiSelectionTransformOutcome, &'static str> {
    if ok {
        Ok(MidiSelectionTransformOutcome {
            status: status.to_owned(),
            clear_selection: false,
        })
    } else {
        Err(feedback)
    }
}

pub(in crate::ameui) fn run_midi_selection_transform(
    core: &hirari_core_bridge::HirariCore,
    track_id: u32,
    indexes: &[usize],
    snap_division: f32,
    playhead_beats: f64,
    kind: MidiSelectionTransform,
) -> Result<MidiSelectionTransformOutcome, &'static str> {
    let step_beats = 4.0 / f64::from(snap_division.max(1.0));
    match kind {
        MidiSelectionTransform::Retrograde => applied(
            core.retrograde_selected_notes(track_id, indexes),
            "RETROGRADE APPLIED",
            "Retrograde needs 2+ selected notes on this track with a non-symmetric span",
        ),
        MidiSelectionTransform::InvertPitch => applied(
            core.invert_selected_notes_pitch(track_id, indexes),
            "PITCH INVERTED",
            "Invert needs 2+ selected notes with different pitches on this track",
        ),
        MidiSelectionTransform::DoubleLength => applied(
            core.scale_selected_notes_length(track_id, indexes, 2, 1),
            "LENGTH DOUBLED",
            "No selected note on this track would change length",
        ),
        MidiSelectionTransform::HalveLength => applied(
            core.scale_selected_notes_length(track_id, indexes, 1, 2),
            "LENGTH HALVED",
            "No selected note on this track would change length",
        ),
        MidiSelectionTransform::FixedLength => {
            let length_samples = core.beats_to_samples(step_beats).max(1);
            applied(
                core.set_selected_notes_length(track_id, indexes, length_samples),
                "FIXED LENGTH APPLIED",
                "No selected note on this track would change length",
            )
        }
        MidiSelectionTransform::VelocityUp => applied(
            core.nudge_selected_notes_velocity(track_id, indexes, 10),
            "VELOCITY +10",
            "No selected note on this track would change velocity",
        ),
        MidiSelectionTransform::VelocityDown => applied(
            core.nudge_selected_notes_velocity(track_id, indexes, -10),
            "VELOCITY -10",
            "No selected note on this track would change velocity",
        ),
        MidiSelectionTransform::Crescendo => applied(
            core.ramp_selected_notes_velocity(track_id, indexes, 40, 120),
            "CRESCENDO APPLIED",
            "Crescendo/Diminuendo needs 2+ selected notes on this track whose velocities would change",
        ),
        MidiSelectionTransform::Diminuendo => applied(
            core.ramp_selected_notes_velocity(track_id, indexes, 120, 40),
            "DIMINUENDO APPLIED",
            "Crescendo/Diminuendo needs 2+ selected notes on this track whose velocities would change",
        ),
        MidiSelectionTransform::TransposeDown => applied(
            core.transpose_selected_notes(track_id, indexes, -12),
            "TRANSPOSED -12",
            "No selected note on this track would change pitch",
        ),
        MidiSelectionTransform::TransposeUp => applied(
            core.transpose_selected_notes(track_id, indexes, 12),
            "TRANSPOSED +12",
            "No selected note on this track would change pitch",
        ),
        MidiSelectionTransform::DeleteDoubles => {
            let removed = core.delete_selected_double_notes(track_id, indexes);
            if removed > 0 {
                Ok(MidiSelectionTransformOutcome {
                    status: format!("DUPLICATE NOTES DELETED: {removed}"),
                    clear_selection: true,
                })
            } else {
                Err("No duplicate selected notes on this track")
            }
        }
        MidiSelectionTransform::ResetVelocity => applied(
            core.set_selected_notes_velocity(track_id, indexes, 100),
            "VELOCITY RESET TO 100",
            "No selected note on this track would change velocity",
        ),
        MidiSelectionTransform::HumanizeSelection => {
            let timing = core.beats_to_samples(0.01).max(1);
            let seed = u64::from(track_id) * 131 + indexes.len() as u64;
            let changed = core.humanize_selected_notes(track_id, indexes, timing, 3, seed);
            if changed > 0 {
                Ok(MidiSelectionTransformOutcome {
                    status: format!("{changed} NOTES HUMANIZED"),
                    clear_selection: false,
                })
            } else {
                Err("No selected note on this track would change timing or velocity")
            }
        }
        MidiSelectionTransform::QuantizeStarts => {
            let grid = core.beats_to_samples(step_beats).max(1);
            let changed = core.quantize_selected_notes_starts(track_id, indexes, grid);
            if changed > 0 {
                Ok(MidiSelectionTransformOutcome {
                    status: format!("{changed} NOTE STARTS QUANTIZED"),
                    clear_selection: false,
                })
            } else {
                Err("No selected note on this track would change")
            }
        }
        MidiSelectionTransform::QuantizeEnds => {
            let grid = core.beats_to_samples(step_beats).max(1);
            let min_length = core
                .beats_to_samples(f64::from(
                    crate::ameui::shell::draw_piano::PIANO_SPLIT_MIN_BEATS,
                ))
                .max(1);
            let changed = core.quantize_selected_notes_ends(track_id, indexes, grid, min_length);
            if changed > 0 {
                Ok(MidiSelectionTransformOutcome {
                    status: format!("{changed} NOTE ENDS QUANTIZED"),
                    clear_selection: false,
                })
            } else {
                Err("No selected note on this track would change")
            }
        }
        MidiSelectionTransform::DuplicateSelection => {
            let offset = core.beats_to_samples(step_beats).max(1);
            let copied = core.duplicate_selected_notes(track_id, indexes, offset);
            if copied > 0 {
                Ok(MidiSelectionTransformOutcome {
                    status: format!("{copied} NOTES DUPLICATED"),
                    clear_selection: true,
                })
            } else {
                Err("No selected note on this track would change")
            }
        }
        MidiSelectionTransform::MergeNotes => {
            if core.merge_selected_notes(track_id, indexes) {
                Ok(MidiSelectionTransformOutcome {
                    status: "NOTES MERGED INTO ONE".to_owned(),
                    clear_selection: true,
                })
            } else {
                Err("Merge needs 2+ selected notes on this track")
            }
        }
        MidiSelectionTransform::ThinShortNotes => {
            let step = core.beats_to_samples(step_beats).max(1);
            let removed = core.delete_selected_short_notes(track_id, indexes, step);
            if removed > 0 {
                Ok(MidiSelectionTransformOutcome {
                    status: format!("SHORT NOTES DELETED: {removed}"),
                    clear_selection: true,
                })
            } else {
                Err("No selected notes shorter than the grid step on this track")
            }
        }
        MidiSelectionTransform::TransposeSemitoneDown => applied(
            core.transpose_selected_notes(track_id, indexes, -1),
            "TRANSPOSED -1",
            "No selected note on this track would change pitch",
        ),
        MidiSelectionTransform::TransposeSemitoneUp => applied(
            core.transpose_selected_notes(track_id, indexes, 1),
            "TRANSPOSED +1",
            "No selected note on this track would change pitch",
        ),
        MidiSelectionTransform::VelocityScaleUp => {
            let changed = core.scale_selected_notes_velocity(track_id, indexes, 110);
            if changed > 0 {
                Ok(MidiSelectionTransformOutcome {
                    status: format!("{changed} NOTES VELOCITY SCALED ×1.10"),
                    clear_selection: false,
                })
            } else {
                Err("No selected note on this track would change velocity")
            }
        }
        MidiSelectionTransform::VelocityScaleDown => {
            let changed = core.scale_selected_notes_velocity(track_id, indexes, 90);
            if changed > 0 {
                Ok(MidiSelectionTransformOutcome {
                    status: format!("{changed} NOTES VELOCITY SCALED ×0.90"),
                    clear_selection: false,
                })
            } else {
                Err("No selected note on this track would change velocity")
            }
        }
        MidiSelectionTransform::DiatonicDown => applied(
            core.transpose_selected_notes_diatonic(track_id, indexes, -1),
            "TRANSPOSED DIATONIC -1",
            "No selected note on this track can move to the previous scale note",
        ),
        MidiSelectionTransform::DiatonicUp => applied(
            core.transpose_selected_notes_diatonic(track_id, indexes, 1),
            "TRANSPOSED DIATONIC +1",
            "No selected note on this track can move to the next scale note",
        ),
        MidiSelectionTransform::SplitAtPlayhead => {
            let split_sample = core.beats_to_samples(playhead_beats.max(0.0));
            let split = core.split_selected_notes_at_sample(track_id, indexes, split_sample);
            if split > 0 {
                Ok(MidiSelectionTransformOutcome {
                    status: format!("SPLIT {split} NOTES AT PLAYHEAD"),
                    clear_selection: false,
                })
            } else {
                Err("No selected note crosses the playhead")
            }
        }
        MidiSelectionTransform::CropToCycle => {
            let range_start = core.cycle_start_sample();
            let range_end = core.cycle_end_sample();
            if range_end <= range_start {
                Err("No cycle range")
            } else {
                let cropped = core.crop_selected_notes_to_range(
                    track_id,
                    indexes,
                    range_start,
                    range_end,
                );
                if cropped > 0 {
                    Ok(MidiSelectionTransformOutcome {
                        status: format!("{cropped} NOTES CROPPED TO CYCLE"),
                        clear_selection: false,
                    })
                } else {
                    Err("No selected note extends outside the cycle")
                }
            }
        }
        MidiSelectionTransform::ToggleMute => match core.toggle_selected_notes_mute(track_id, indexes) {
            Some((count, true)) => Ok(MidiSelectionTransformOutcome {
                status: format!("MUTED {count} NOTES"),
                clear_selection: false,
            }),
            Some((count, false)) => Ok(MidiSelectionTransformOutcome {
                status: format!("UNMUTED {count} NOTES"),
                clear_selection: false,
            }),
            None => Err("No selected note on this track can change mute"),
        },
        MidiSelectionTransform::UnmuteAllNotes => {
            let changed = core.set_all_notes_muted(track_id, false);
            if changed > 0 {
                Ok(MidiSelectionTransformOutcome {
                    status: format!("UNMUTED {changed} NOTES"),
                    clear_selection: false,
                })
            } else {
                Err("All notes on this track are already unmuted")
            }
        }
        MidiSelectionTransform::DeleteMutedNotes => {
            let removed = core.delete_muted_notes(track_id);
            if removed > 0 {
                Ok(MidiSelectionTransformOutcome {
                    status: format!("MUTED NOTES DELETED: {removed}"),
                    clear_selection: true,
                })
            } else {
                Err("No muted notes on this track")
            }
        }
        MidiSelectionTransform::SplitAtGrid => {
            let grid = core.beats_to_samples(step_beats).max(1);
            let added = core.split_selected_notes_at_grid(track_id, indexes, grid);
            if added > 0 {
                Ok(MidiSelectionTransformOutcome {
                    status: format!("{added} NOTES ADDED BY GRID SPLIT"),
                    clear_selection: false,
                })
            } else {
                Err("No selected note crosses a grid line")
            }
        }
        MidiSelectionTransform::QuantizeLengths => {
            let grid = core.beats_to_samples(step_beats).max(1);
            let changed = core.quantize_selected_notes_lengths(track_id, indexes, grid);
            if changed > 0 {
                Ok(MidiSelectionTransformOutcome {
                    status: format!("{changed} NOTE LENGTHS QUANTIZED"),
                    clear_selection: false,
                })
            } else {
                Err("No selected note length would change")
            }
        }
        MidiSelectionTransform::DuplicateNextBar => {
            let copied = core.duplicate_selected_notes_to_next_bar(track_id, indexes);
            if copied > 0 {
                Ok(MidiSelectionTransformOutcome {
                    status: format!("{copied} NOTES DUPLICATED TO NEXT BAR"),
                    clear_selection: false,
                })
            } else {
                Err("Duplicate to next bar needs selected notes on this track")
            }
        }
        MidiSelectionTransform::DivideBy2 | MidiSelectionTransform::DivideBy4 => {
            let divisions = if matches!(kind, MidiSelectionTransform::DivideBy4) {
                4
            } else {
                2
            };
            let added = core.divide_selected_notes(track_id, indexes, divisions);
            if added > 0 {
                Ok(MidiSelectionTransformOutcome {
                    status: format!("{added} NOTES ADDED BY DIVIDE"),
                    clear_selection: false,
                })
            } else {
                Err("No selected note is long enough to divide")
            }
        }
        MidiSelectionTransform::LegatoMono => {
            let changed = core.legato_selected_notes_mono(track_id, indexes);
            if changed > 0 {
                Ok(MidiSelectionTransformOutcome {
                    status: format!("{changed} NOTES LEGATO (MONO)"),
                    clear_selection: false,
                })
            } else {
                Err("No selected note can be legato-filled to the next note")
            }
        }
        MidiSelectionTransform::StrumUp | MidiSelectionTransform::StrumDown => {
            let descending = matches!(kind, MidiSelectionTransform::StrumDown);
            let spread = core.beats_to_samples(0.0625).max(1);
            let moved = core.strum_selected_notes(track_id, indexes, spread, descending);
            if moved > 0 {
                Ok(MidiSelectionTransformOutcome {
                    status: format!(
                        "{moved} NOTES STRUMMED {}",
                        if descending { "DOWN" } else { "UP" }
                    ),
                    clear_selection: false,
                })
            } else {
                Err("Strum needs 2+ selected notes on this track")
            }
        }
        MidiSelectionTransform::MakeMonophonic => {
            let trimmed = core.make_selected_notes_monophonic(track_id, indexes);
            if trimmed > 0 {
                Ok(MidiSelectionTransformOutcome {
                    status: format!("{trimmed} NOTES MADE MONOPHONIC"),
                    clear_selection: false,
                })
            } else {
                Err("No selected note overlaps another note's start")
            }
        }
        MidiSelectionTransform::RepeatToCycle => {
            let range_start = core.cycle_start_sample();
            let range_end = core.cycle_end_sample();
            if range_end <= range_start {
                Err("No cycle range")
            } else {
                let added =
                    core.repeat_selected_notes_to_range(track_id, indexes, range_start, range_end);
                if added > 0 {
                    Ok(MidiSelectionTransformOutcome {
                        status: format!("REPEATED {added} NOTES TO CYCLE"),
                        clear_selection: true,
                    })
                } else {
                    Err("Selection already fills the cycle range")
                }
            }
        }
        MidiSelectionTransform::OverlapTrim => {
            let min_length = core
                .beats_to_samples(f64::from(
                    crate::ameui::shell::draw_piano::PIANO_SPLIT_MIN_BEATS,
                ))
                .max(1);
            let trimmed = core.trim_selected_note_overlaps(track_id, indexes, min_length);
            if trimmed > 0 {
                Ok(MidiSelectionTransformOutcome {
                    status: format!("{trimmed} NOTE OVERLAPS REMOVED"),
                    clear_selection: false,
                })
            } else {
                Err("No note overlaps on this track")
            }
        }
    }
}
