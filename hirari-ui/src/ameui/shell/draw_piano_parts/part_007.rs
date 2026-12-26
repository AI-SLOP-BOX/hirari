

/// Applies a notation-voice assignment to the effective selection
/// (primary plus Shift extras) through the shared whole-list
/// `replace_notes` commit — one undo transaction for the whole
/// assign (batch 455). Shared by the piano-roll toolbar buttons
/// and the notation header buttons, which operate on the same
/// note list, track and selection. Refusals (locked arrangement,
/// no selection, nothing on this track, already in voice) report
/// through `feedback` and retain the selection untouched; a landed
/// assign relocates the selection by value in the republished
/// list (which re-sorts) and reports through `status`.
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn assign_voice_to_selected_notes(
    core: &HirariCore,
    notes_state: &State<Vec<PianoNote>>,
    selected_note: &State<Option<usize>>,
    selected_notes: &State<Vec<usize>>,
    piano_track: &State<u32>,
    arrange_locked: &State<bool>,
    feedback: &State<Option<String>>,
    status: &State<String>,
    voice: u8,
) {
    let voice = voice.min(3);
    if arrange_locked.get() {
        feedback.set(Some("Arrange locked: voice assign refused".to_owned()));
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
    let Some(outcome) = assign_voice_to_selection(&notes, track_id, &indexes, voice) else {
        let has_current_selected = indexes.iter().any(|index| {
            notes
                .get(*index)
                .is_some_and(|note| note.track_id == track_id)
        });
        let message = if !has_current_selected {
            format!(
                "No selected note on this track; \
                 {skipped_note} selected on other tracks skipped"
            )
        } else if skipped_note == 0 {
            format!("Selected notes already in voice {}", voice + 1)
        } else {
            format!(
                "Selected notes already in voice {}; \
                 {skipped_note} selected on other tracks skipped",
                voice + 1
            )
        };
        feedback.set(Some(message));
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
                "Voice assign FAILED".to_owned()
            } else {
                format!(
                    "Voice assign FAILED; \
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
        status.set(if skipped_note == 0 {
            format!("VOICE {} ASSIGNED TO {changed_count} NOTES", voice + 1)
        } else {
            format!(
                "VOICE {} ASSIGNED TO {changed_count} NOTES; \
                 {skipped_note} SELECTED ON OTHER TRACKS SKIPPED",
                voice + 1
            )
        });
    }
}

/// Outcome of [`set_grace_on_selection`]: the new list plus the
/// indexes whose grace flag actually changed.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoGraceOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
}

/// Sets (or clears) the grace flag (batch 456) on every selected
/// note on `track_id`. Other-track selections are carried over
/// untouched (callers report them via
/// [`selected_other_track_indexes`]). Returns `None` when nothing
/// would change, so the caller can refuse without minting an
/// undo entry (the voice-assign precedent).
pub(in crate::ameui) fn set_grace_on_selection(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
    grace: bool,
) -> Option<PianoGraceOutcome> {
    if track_id == 0 || selected.is_empty() {
        return None;
    }
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    for &index in selected {
        if let Some(note) = out.get_mut(index) {
            if note.track_id == track_id && note.grace != grace {
                note.grace = grace;
                changed_indexes.push(index);
            }
        }
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoGraceOutcome {
            notes: out,
            changed_indexes,
        })
    }
}

/// Outcome of [`set_repeat_on_selection`]: the new list plus the
/// indexes whose repeat count actually changed.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoRepeatOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
}

/// Next repeat count in the toolbar cycle (batch 471):
/// 1 -> 2 -> 3 -> 4 -> 8 -> 16 -> 1. Values outside the table
/// advance to the next table step above them (or wrap to 1).
pub(in crate::ameui) fn next_repeat_count(current: u16) -> u16 {
    const STEPS: [u16; 6] = [1, 2, 3, 4, 8, 16];
    STEPS
        .iter()
        .copied()
        .find(|step| *step > current)
        .unwrap_or(STEPS[0])
}

/// Sets the playback repeat count (batch 471; clamped 1..=16) on
/// every selected note on `track_id`. Other-track selections are
/// carried over untouched. Returns `None` when nothing would
/// change, so the caller can refuse without minting an undo
/// entry (the grace-toggle precedent).
pub(in crate::ameui) fn set_repeat_on_selection(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
    repeat_count: u16,
) -> Option<PianoRepeatOutcome> {
    if track_id == 0 || selected.is_empty() {
        return None;
    }
    let repeat_count = repeat_count.clamp(1, 16);
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    for &index in selected {
        if let Some(note) = out.get_mut(index) {
            if note.track_id == track_id && note.repeat_count != repeat_count {
                note.repeat_count = repeat_count;
                changed_indexes.push(index);
            }
        }
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoRepeatOutcome {
            notes: out,
            changed_indexes,
        })
    }
}

/// Outcome of [`set_stem_override_on_selection`]: the new list
/// plus the indexes whose override actually changed.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoStemOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
}

/// Next stem override in the toolbar cycle (batch 479):
/// auto -> up -> down -> auto.
pub(in crate::ameui) fn next_stem_override(current: Option<bool>) -> Option<bool> {
    match current {
        None => Some(true),
        Some(true) => Some(false),
        Some(false) => None,
    }
}

/// Sets the stem override on every selected note on `track_id`.
/// Other-track selections pass through untouched. Returns
/// `None` when nothing would change (the grace precedent).
pub(in crate::ameui) fn set_stem_override_on_selection(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
    stem_up: Option<bool>,
) -> Option<PianoStemOutcome> {
    if track_id == 0 || selected.is_empty() {
        return None;
    }
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    for &index in selected {
        if let Some(note) = out.get_mut(index) {
            if note.track_id == track_id && note.stem_up != stem_up {
                note.stem_up = stem_up;
                changed_indexes.push(index);
            }
        }
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoStemOutcome {
            notes: out,
            changed_indexes,
        })
    }
}

/// Cycles the stem override on the effective selection through
/// the shared whole-list `replace_notes` commit — one undo
/// transaction (batch 479; the grace-toggle sibling below). The
/// cycle advances from the first on-track selected note's
/// current override. Same refusal, other-track reporting and
/// selection-relocation semantics as the grace toggle.
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn cycle_stem_override_on_selected_notes(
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
        feedback.set(Some("Arrange locked: stem cycle refused".to_owned()));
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
    let primary_override = indexes
        .iter()
        .filter_map(|index| notes.get(*index))
        .find(|note| note.track_id == track_id)
        .map(|note| note.stem_up);
    let Some(primary_override) = primary_override else {
        feedback.set(Some(format!(
            "No selected note on this track; \
             {skipped_note} selected on other tracks skipped"
        )));
        return;
    };
    let target = next_stem_override(primary_override);
    let Some(outcome) = set_stem_override_on_selection(&notes, track_id, &indexes, target) else {
        feedback.set(Some("Stem override already set".to_owned()));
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
                "Stem cycle FAILED".to_owned()
            } else {
                format!(
                    "Stem cycle FAILED; \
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
        let verb = match target {
            Some(true) => "STEM UP ON",
            Some(false) => "STEM DOWN ON",
            None => "STEM AUTO ON",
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

/// Toggles the grace flag on the effective selection through the
/// shared whole-list `replace_notes` commit — one undo
/// transaction (batch 456; the voice-assign sibling above). The
/// target is `true` unless every selected note on this track is
/// already grace, in which case it clears. Same refusal,
/// other-track reporting and selection-relocation semantics as
/// the voice assign.
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn toggle_grace_on_selected_notes(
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
        feedback.set(Some("Arrange locked: grace toggle refused".to_owned()));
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
    let target_grace = !on_track.iter().all(|note| note.grace);
    let Some(outcome) = set_grace_on_selection(&notes, track_id, &indexes, target_grace) else {
        // Unreachable by construction (the target differs for at
        // least one on-track note); refuse honestly anyway.
        feedback.set(Some("Grace toggle FAILED".to_owned()));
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
                "Grace toggle FAILED".to_owned()
            } else {
                format!(
                    "Grace toggle FAILED; \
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
        let verb = if target_grace {
            "GRACE MARKED ON"
        } else {
            "GRACE CLEARED FROM"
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

/// Outcome of [`set_fermata_on_selection`]: the new list plus
/// the indexes whose fermata flag actually changed.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoFermataOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
}

/// Sets (or clears) the fermata flag (batch 495) on every
/// selected note on `track_id`. Other-track selections pass
/// through untouched. Returns `None` when nothing would change
/// (the grace precedent).
pub(in crate::ameui) fn set_fermata_on_selection(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
    fermata: bool,
) -> Option<PianoFermataOutcome> {
    if track_id == 0 || selected.is_empty() {
        return None;
    }
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    for &index in selected {
        if let Some(note) = out.get_mut(index) {
            if note.track_id == track_id && note.fermata != fermata {
                note.fermata = fermata;
                changed_indexes.push(index);
            }
        }
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoFermataOutcome {
            notes: out,
            changed_indexes,
        })
    }
}

/// Toggles the fermata flag on the effective selection through
/// the shared whole-list `replace_notes` commit — one undo
/// transaction (batch 495; the grace-toggle sibling). The target
/// is `true` unless every selected note on this track already
/// carries the mark, in which case it clears.
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn toggle_fermata_on_selected_notes(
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
        feedback.set(Some("Arrange locked: fermata toggle refused".to_owned()));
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
    let target_fermata = !on_track.iter().all(|note| note.fermata);
    let Some(outcome) = set_fermata_on_selection(&notes, track_id, &indexes, target_fermata) else {
        feedback.set(Some("Fermata toggle FAILED".to_owned()));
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
                "Fermata toggle FAILED".to_owned()
            } else {
                format!(
                    "Fermata toggle FAILED; \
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
        let verb = if target_fermata {
            "FERMATA MARKED ON"
        } else {
            "FERMATA CLEARED FROM"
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

/// Outcome of [`set_volta_on_selection`]: the new list plus
/// the indexes whose volta role actually changed.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoVoltaOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
}

/// Sets (or clears) the volta ending role (batch 566) on
/// every selected note on `track_id`. Other-track selections
/// pass through untouched. Returns `None` when nothing would
/// change (the fermata precedent).
pub(in crate::ameui) fn set_volta_on_selection(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
    volta: u8,
) -> Option<PianoVoltaOutcome> {
    if track_id == 0 || selected.is_empty() {
        return None;
    }
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    for &index in selected {
        if let Some(note) = out.get_mut(index) {
            if note.track_id == track_id && note.volta != volta {
                note.volta = volta;
                changed_indexes.push(index);
            }
        }
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoVoltaOutcome {
            notes: out,
            changed_indexes,
        })
    }
}
