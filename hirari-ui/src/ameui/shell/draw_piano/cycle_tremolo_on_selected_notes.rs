

/// Cycles the tremolo slash count on the effective selection
/// through the shared whole-list `replace_notes` commit — one
/// undo transaction (batch 516; the ornament sibling).
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn cycle_tremolo_on_selected_notes(
    core: &HirariCore,
    notes_state: &State<Vec<PianoNote>>,
    selected_note: &State<Option<usize>>,
    selected_notes: &State<Vec<usize>>,
    piano_track: &State<u32>,
    arrange_locked: &State<bool>,
    feedback: &State<Option<String>>,
    status: &State<String>,
) {
    if arrange_locked.get() {
        feedback.set(Some("Arrange locked: tremolo cycle refused".to_owned()));
        return;
    }
    let track_id = piano_track.get();
    if track_id == 0 {
        return;
    }
    let mut indexes = selected_notes.get();
    if let Some(primary) = selected_note.get() {
        if !indexes.contains(&primary) {
            indexes.push(primary);
        }
    }
    indexes.sort_unstable();
    indexes.dedup();
    if indexes.is_empty() {
        feedback.set(Some("No note selected".to_owned()));
        return;
    }
    let notes = notes_state.get();
    let skipped_note = selected_other_track_indexes(&notes, track_id, &indexes).len();
    let Some(outcome) = cycle_tremolo_on_selection(&notes, track_id, &indexes) else {
        feedback.set(Some(format!(
            "No selected note on this track; \
             {skipped_note} selected on other tracks skipped"
        )));
        return;
    };
    let target = outcome.target;
    let changed_count = outcome.changed_indexes.len();
    let primary_before = selected_note.get();
    let retained_indexes: Vec<usize> = indexes
        .iter()
        .copied()
        .filter(|index| *index < notes.len())
        .collect();
    let retained_expected: Vec<PianoNote> = retained_indexes
        .iter()
        .map(|index| outcome.notes[*index].clone())
        .collect();
    let feedback_before = feedback.get();
    let applied = replace_notes(core, notes_state, outcome.notes, Some(feedback));
    let undo_commit_failed = !applied
        && feedback.get() != feedback_before
        && feedback
            .get()
            .is_some_and(|msg| msg.contains("applied but undo commit FAILED"));
    if !applied && !undo_commit_failed {
        if feedback.get() == feedback_before {
            feedback.set(Some(if skipped_note == 0 {
                "Tremolo cycle FAILED".to_owned()
            } else {
                format!(
                    "Tremolo cycle FAILED; \
                     {skipped_note} selected on other tracks skipped"
                )
            }));
        }
        return;
    }
    let republished = notes_state.get();
    let located = locate_notes_by_value(&republished, &retained_expected);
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
    selected_note.set(new_primary);
    selected_notes.set(retained_new);
    if applied {
        status.set(if target == 0 {
            if skipped_note == 0 {
                format!("TREMOLO CLEARED FROM {changed_count} NOTES")
            } else {
                format!(
                    "TREMOLO CLEARED FROM {changed_count} NOTES; \
                     {skipped_note} SELECTED ON OTHER TRACKS SKIPPED"
                )
            }
        } else if skipped_note == 0 {
            format!("TREMOLO {target} SLASH ON {changed_count} NOTES")
        } else {
            format!(
                "TREMOLO {target} SLASH ON {changed_count} NOTES; \
                 {skipped_note} SELECTED ON OTHER TRACKS SKIPPED"
            )
        });
    }
}

/// Outcome of [`toggle_gliss_on_selection`]: the new list plus
/// the indexes whose gliss flags actually changed.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoGlissOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
    pub marked: bool,
}

/// Toggles a glissando pair over the selection (batch 517):
/// the first on-track selected note (onset order) gains
/// gliss_start and the last gains gliss_end (a single selected
/// note carries both); if that pair is already set, both flags
/// clear. Other-track selections pass through untouched.
/// Returns `None` when no selected note sits on `track_id`.
pub(in crate::ameui) fn toggle_gliss_on_selection(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
) -> Option<PianoGlissOutcome> {
    if track_id == 0 || selected.is_empty() {
        return None;
    }
    let mut on_track: Vec<usize> = selected
        .iter()
        .copied()
        .filter(|index| {
            notes
                .get(*index)
                .is_some_and(|note| note.track_id == track_id)
        })
        .collect();
    on_track.sort_by(|&a, &b| {
        notes[a]
            .start_beat
            .total_cmp(&notes[b].start_beat)
            .then_with(|| notes[b].pitch.cmp(&notes[a].pitch))
    });
    on_track.dedup();
    let first = *on_track.first()?;
    let last = *on_track.last()?;
    let already = notes[first].gliss_start && notes[last].gliss_end;
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    let target_start = !already;
    if out[first].gliss_start != target_start {
        out[first].gliss_start = target_start;
        changed_indexes.push(first);
    }
    if out[last].gliss_end != target_start {
        out[last].gliss_end = target_start;
        if last != first {
            changed_indexes.push(last);
        }
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoGlissOutcome {
            notes: out,
            changed_indexes,
            marked: target_start,
        })
    }
}

/// Toggles a glissando pair over the effective selection
/// through the shared whole-list `replace_notes` commit — one
/// undo transaction (batch 517; the slur sibling).
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn toggle_gliss_on_selected_notes(
    core: &HirariCore,
    notes_state: &State<Vec<PianoNote>>,
    selected_note: &State<Option<usize>>,
    selected_notes: &State<Vec<usize>>,
    piano_track: &State<u32>,
    arrange_locked: &State<bool>,
    feedback: &State<Option<String>>,
    status: &State<String>,
) {
    if arrange_locked.get() {
        feedback.set(Some("Arrange locked: glissando toggle refused".to_owned()));
        return;
    }
    let track_id = piano_track.get();
    if track_id == 0 {
        return;
    }
    let mut indexes = selected_notes.get();
    if let Some(primary) = selected_note.get() {
        if !indexes.contains(&primary) {
            indexes.push(primary);
        }
    }
    indexes.sort_unstable();
    indexes.dedup();
    if indexes.is_empty() {
        feedback.set(Some("No note selected".to_owned()));
        return;
    }
    let notes = notes_state.get();
    let skipped_note = selected_other_track_indexes(&notes, track_id, &indexes).len();
    let Some(outcome) = toggle_gliss_on_selection(&notes, track_id, &indexes) else {
        feedback.set(Some(format!(
            "No selected note on this track; \
             {skipped_note} selected on other tracks skipped"
        )));
        return;
    };
    let marked = outcome.marked;
    let changed_count = outcome.changed_indexes.len();
    let primary_before = selected_note.get();
    let retained_indexes: Vec<usize> = indexes
        .iter()
        .copied()
        .filter(|index| *index < notes.len())
        .collect();
    let retained_expected: Vec<PianoNote> = retained_indexes
        .iter()
        .map(|index| outcome.notes[*index].clone())
        .collect();
    let feedback_before = feedback.get();
    let applied = replace_notes(core, notes_state, outcome.notes, Some(feedback));
    let undo_commit_failed = !applied
        && feedback.get() != feedback_before
        && feedback
            .get()
            .is_some_and(|msg| msg.contains("applied but undo commit FAILED"));
    if !applied && !undo_commit_failed {
        if feedback.get() == feedback_before {
            feedback.set(Some(if skipped_note == 0 {
                "Glissando toggle FAILED".to_owned()
            } else {
                format!(
                    "Glissando toggle FAILED; \
                     {skipped_note} selected on other tracks skipped"
                )
            }));
        }
        return;
    }
    let republished = notes_state.get();
    let located = locate_notes_by_value(&republished, &retained_expected);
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
    selected_note.set(new_primary);
    selected_notes.set(retained_new);
    if applied {
        let verb = if marked {
            "GLISSANDO MARKED ON"
        } else {
            "GLISSANDO CLEARED FROM"
        };
        status.set(if skipped_note == 0 {
            format!("{verb} {changed_count} NOTES")
        } else {
            format!(
                "{verb} {changed_count} NOTES; \
                 {skipped_note} SELECTED ON OTHER TRACKS SKIPPED"
            )
        });
    }
}

/// Outcome of [`set_cue_on_selection`]: the new list plus the
/// indexes whose cue flag actually changed.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoCueOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
}

/// Sets (or clears) the cue flag (batch 518) on every selected
/// note on `track_id`. Other-track selections pass through
/// untouched. Returns `None` when nothing would change (the
/// fermata precedent).
pub(in crate::ameui) fn set_cue_on_selection(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
    cue: bool,
) -> Option<PianoCueOutcome> {
    if track_id == 0 || selected.is_empty() {
        return None;
    }
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    for &index in selected {
        if let Some(note) = out.get_mut(index) {
            if note.track_id == track_id && note.cue != cue {
                note.cue = cue;
                changed_indexes.push(index);
            }
        }
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoCueOutcome {
            notes: out,
            changed_indexes,
        })
    }
}

/// Toggles the cue flag on the effective selection through the
/// shared whole-list `replace_notes` commit — one undo
/// transaction (batch 518; the fermata sibling). The target
/// is `true` unless every selected note on this track already
/// carries the mark, in which case it clears.
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn toggle_cue_on_selected_notes(
    core: &HirariCore,
    notes_state: &State<Vec<PianoNote>>,
    selected_note: &State<Option<usize>>,
    selected_notes: &State<Vec<usize>>,
    piano_track: &State<u32>,
    arrange_locked: &State<bool>,
    feedback: &State<Option<String>>,
    status: &State<String>,
) {
    if arrange_locked.get() {
        feedback.set(Some("Arrange locked: cue toggle refused".to_owned()));
        return;
    }
    let track_id = piano_track.get();
    if track_id == 0 {
        return;
    }
    let mut indexes = selected_notes.get();
    if let Some(primary) = selected_note.get() {
        if !indexes.contains(&primary) {
            indexes.push(primary);
        }
    }
    indexes.sort_unstable();
    indexes.dedup();
    if indexes.is_empty() {
        feedback.set(Some("No note selected".to_owned()));
        return;
    }
    let notes = notes_state.get();
    let skipped_note = selected_other_track_indexes(&notes, track_id, &indexes).len();
    let on_track: Vec<&PianoNote> = indexes
        .iter()
        .filter_map(|index| notes.get(*index))
        .filter(|note| note.track_id == track_id)
        .collect();
    if on_track.is_empty() {
        feedback.set(Some(format!(
            "No selected note on this track; \
             {skipped_note} selected on other tracks skipped"
        )));
        return;
    }
    let target_cue = !on_track.iter().all(|note| note.cue);
    let Some(outcome) = set_cue_on_selection(&notes, track_id, &indexes, target_cue) else {
        feedback.set(Some("Cue toggle FAILED".to_owned()));
        return;
    };
    let changed_count = outcome.changed_indexes.len();
    let primary_before = selected_note.get();
    let retained_indexes: Vec<usize> = indexes
        .iter()
        .copied()
        .filter(|index| *index < notes.len())
        .collect();
    let retained_expected: Vec<PianoNote> = retained_indexes
        .iter()
        .map(|index| outcome.notes[*index].clone())
        .collect();
    let feedback_before = feedback.get();
    let applied = replace_notes(core, notes_state, outcome.notes, Some(feedback));
    let undo_commit_failed = !applied
        && feedback.get() != feedback_before
        && feedback
            .get()
            .is_some_and(|msg| msg.contains("applied but undo commit FAILED"));
    if !applied && !undo_commit_failed {
        if feedback.get() == feedback_before {
            feedback.set(Some(if skipped_note == 0 {
                "Cue toggle FAILED".to_owned()
            } else {
                format!(
                    "Cue toggle FAILED; \
                     {skipped_note} selected on other tracks skipped"
                )
            }));
        }
        return;
    }
    let republished = notes_state.get();
    let located = locate_notes_by_value(&republished, &retained_expected);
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
    selected_note.set(new_primary);
    selected_notes.set(retained_new);
    if applied {
        let verb = if target_cue {
            "CUE MARKED ON"
        } else {
            "CUE CLEARED FROM"
        };
        status.set(if skipped_note == 0 {
            format!("{verb} {changed_count} NOTES")
        } else {
            format!(
                "{verb} {changed_count} NOTES; \
                 {skipped_note} SELECTED ON OTHER TRACKS SKIPPED"
            )
        });
    }
}

/// Outcome of [`set_harmonic_on_selection`]: the new list plus
/// the indexes whose harmonic flag actually changed.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoHarmonicOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
}

/// Sets (or clears) the harmonic flag (batch 519) on every
/// selected note on `track_id`. Other-track selections pass
/// through untouched. Returns `None` when nothing would change
/// (the fermata precedent).
pub(in crate::ameui) fn set_harmonic_on_selection(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
    harmonic: bool,
) -> Option<PianoHarmonicOutcome> {
    if track_id == 0 || selected.is_empty() {
        return None;
    }
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    for &index in selected {
        if let Some(note) = out.get_mut(index) {
            if note.track_id == track_id && note.harmonic != harmonic {
                note.harmonic = harmonic;
                changed_indexes.push(index);
            }
        }
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoHarmonicOutcome {
            notes: out,
            changed_indexes,
        })
    }
}

/// Toggles the harmonic flag on the effective selection through
/// the shared whole-list `replace_notes` commit — one undo
/// transaction (batch 519; the fermata sibling). The target
/// is `true` unless every selected note on this track already
/// carries the mark, in which case it clears.
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn toggle_harmonic_on_selected_notes(
    core: &HirariCore,
    notes_state: &State<Vec<PianoNote>>,
    selected_note: &State<Option<usize>>,
    selected_notes: &State<Vec<usize>>,
    piano_track: &State<u32>,
    arrange_locked: &State<bool>,
    feedback: &State<Option<String>>,
    status: &State<String>,
) {
    if arrange_locked.get() {
        feedback.set(Some("Arrange locked: harmonic toggle refused".to_owned()));
        return;
    }
    let track_id = piano_track.get();
    if track_id == 0 {
        return;
    }
    let mut indexes = selected_notes.get();
    if let Some(primary) = selected_note.get() {
        if !indexes.contains(&primary) {
            indexes.push(primary);
        }
    }
    indexes.sort_unstable();
    indexes.dedup();
    if indexes.is_empty() {
        feedback.set(Some("No note selected".to_owned()));
        return;
    }
    let notes = notes_state.get();
    let skipped_note = selected_other_track_indexes(&notes, track_id, &indexes).len();
    let on_track: Vec<&PianoNote> = indexes
        .iter()
        .filter_map(|index| notes.get(*index))
        .filter(|note| note.track_id == track_id)
        .collect();
    if on_track.is_empty() {
        feedback.set(Some(format!(
            "No selected note on this track; \
             {skipped_note} selected on other tracks skipped"
        )));
        return;
    }
    let target_harmonic = !on_track.iter().all(|note| note.harmonic);
    let Some(outcome) = set_harmonic_on_selection(&notes, track_id, &indexes, target_harmonic)
    else {
        feedback.set(Some("Harmonic toggle FAILED".to_owned()));
        return;
    };
    let changed_count = outcome.changed_indexes.len();
    let primary_before = selected_note.get();
    let retained_indexes: Vec<usize> = indexes
        .iter()
        .copied()
        .filter(|index| *index < notes.len())
        .collect();
    let retained_expected: Vec<PianoNote> = retained_indexes
        .iter()
        .map(|index| outcome.notes[*index].clone())
        .collect();
    let feedback_before = feedback.get();
    let applied = replace_notes(core, notes_state, outcome.notes, Some(feedback));
    let undo_commit_failed = !applied
        && feedback.get() != feedback_before
        && feedback
            .get()
            .is_some_and(|msg| msg.contains("applied but undo commit FAILED"));
    if !applied && !undo_commit_failed {
        if feedback.get() == feedback_before {
            feedback.set(Some(if skipped_note == 0 {
                "Harmonic toggle FAILED".to_owned()
            } else {
                format!(
                    "Harmonic toggle FAILED; \
                     {skipped_note} selected on other tracks skipped"
                )
            }));
        }
        return;
    }
    let republished = notes_state.get();
    let located = locate_notes_by_value(&republished, &retained_expected);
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
    selected_note.set(new_primary);
    selected_notes.set(retained_new);
    if applied {
        let verb = if target_harmonic {
            "HARMONIC MARKED ON"
        } else {
            "HARMONIC CLEARED FROM"
        };
        status.set(if skipped_note == 0 {
            format!("{verb} {changed_count} NOTES")
        } else {
            format!(
                "{verb} {changed_count} NOTES; \
                 {skipped_note} SELECTED ON OTHER TRACKS SKIPPED"
            )
        });
    }
}

/// Outcome of [`cycle_fingering_on_selection`]: the new list,
/// the changed indexes, and the digit now applied.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoFingeringOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
    pub target: u8,
}

/// Cycles the fingering digit (batch 522) over the on-track
/// selection: the target is one past the first on-track
/// selected note's current digit in onset order (0 none ->
/// 1..=5 -> back to none), applied to every selected note on
/// the track. Other-track selections pass through untouched.
/// Returns `None` when no selected note sits on `track_id`.
pub(in crate::ameui) fn cycle_fingering_on_selection(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
) -> Option<PianoFingeringOutcome> {
    if track_id == 0 || selected.is_empty() {
        return None;
    }
    let mut on_track: Vec<usize> = selected
        .iter()
        .copied()
        .filter(|index| {
            notes
                .get(*index)
                .is_some_and(|note| note.track_id == track_id)
        })
        .collect();
    on_track.sort_by(|&a, &b| {
        notes[a]
            .start_beat
            .total_cmp(&notes[b].start_beat)
            .then_with(|| notes[b].pitch.cmp(&notes[a].pitch))
    });
    on_track.dedup();
    let first = *on_track.first()?;
    let target = (notes[first].fingering % 6 + 1) % 6;
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    for index in on_track {
        if out[index].fingering != target {
            out[index].fingering = target;
            changed_indexes.push(index);
        }
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoFingeringOutcome {
            notes: out,
            changed_indexes,
            target,
        })
    }
}
