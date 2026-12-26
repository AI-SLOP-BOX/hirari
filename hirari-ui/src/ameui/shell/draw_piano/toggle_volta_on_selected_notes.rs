

/// Toggles one volta ending (1 = first, 2 = second) on the
/// effective selection through the shared whole-list
/// `replace_notes` commit — one undo transaction (batch 566;
/// the fermata-toggle sibling). The target is `ending`
/// unless every selected note on this track already carries
/// it, in which case it clears to 0.
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn toggle_volta_on_selected_notes(
    core: &HirariCore,
    notes_state: &State<Vec<PianoNote>>,
    selected_note: &State<Option<usize>>,
    selected_notes: &State<Vec<usize>>,
    piano_track: &State<u32>,
    arrange_locked: &State<bool>,
    feedback: &State<Option<String>>,
    status: &State<String>,
    ending: u8,
) {
    if arrange_locked.get() {
        feedback.set(Some("Arrange locked: volta toggle refused".to_owned()));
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
    let target_volta = if on_track.iter().all(|note| note.volta == ending) {
        0
    } else {
        ending
    };
    let Some(outcome) = set_volta_on_selection(&notes, track_id, &indexes, target_volta) else {
        feedback.set(Some("Volta toggle FAILED".to_owned()));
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
                "Volta toggle FAILED".to_owned()
            } else {
                format!(
                    "Volta toggle FAILED; \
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
        let verb = match (target_volta, ending) {
            (0, 1) => "1ST ENDING CLEARED FROM",
            (0, _) => "2ND ENDING CLEARED FROM",
            (_, 1) => "1ST ENDING MARKED ON",
            _ => "2ND ENDING MARKED ON",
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

/// Outcome of [`toggle_slur_on_selection`]: the new list plus
/// the indexes whose slur flags actually changed. `marked`
/// reports the pair's new state regardless of which edge
/// actually changed (the first edge may already carry its flag).
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoSlurOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
    pub marked: bool,
}

/// Toggles a slur pair over the selection (batch 496): the
/// first on-track selected note (onset order) gains slur_start
/// and the last gains slur_end (a single selected note carries
/// both); if that pair is already set, both flags clear.
/// Other-track selections pass through untouched. Returns
/// `None` when no selected note sits on `track_id`.
pub(in crate::ameui) fn toggle_slur_on_selection(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
) -> Option<PianoSlurOutcome> {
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
    let already = notes[first].slur_start && notes[last].slur_end;
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    let target_start = !already;
    let mut changed_first = false;
    {
        let note = &mut out[first];
        if note.slur_start != target_start {
            note.slur_start = target_start;
            changed_first = true;
        }
    }
    if changed_first {
        changed_indexes.push(first);
    }
    let mut changed_last = false;
    {
        let note = &mut out[last];
        if note.slur_end != target_start {
            note.slur_end = target_start;
            changed_last = true;
        }
    }
    if changed_last && last != first {
        changed_indexes.push(last);
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoSlurOutcome {
            notes: out,
            changed_indexes,
            marked: target_start,
        })
    }
}

/// Toggles a slur pair over the effective selection through the
/// shared whole-list `replace_notes` commit — one undo
/// transaction (batch 496; the fermata sibling above).
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn toggle_slur_on_selected_notes(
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
        feedback.set(Some("Arrange locked: slur toggle refused".to_owned()));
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
    let Some(outcome) = toggle_slur_on_selection(&notes, track_id, &indexes) else {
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
                "Slur toggle FAILED".to_owned()
            } else {
                format!(
                    "Slur toggle FAILED; \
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
            "SLUR MARKED ON"
        } else {
            "SLUR CLEARED FROM"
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

/// Outcome of [`toggle_hairpin_on_selection`]: the new list plus
/// the indexes whose hairpin role actually changed. `marked`
/// reports the spans new state regardless of which edge changed
/// (batch 498; the slur sibling).
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoHairpinOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
    pub marked: bool,
}

/// Toggles a hairpin span over the selection (batch 498): the
/// first on-track selected note (onset order) gains the start
/// role and the last gains the end role for `crescendo`;
/// if that pair is already set, both roles clear to none.
/// Other-track selections pass through untouched. Returns
/// `None` when fewer than two selected notes sit on `track_id`
/// (a hairpin spans at least two notes — declared).
pub(in crate::ameui) fn toggle_hairpin_on_selection(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
    crescendo: bool,
) -> Option<PianoHairpinOutcome> {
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
    if on_track.len() < 2 {
        return None;
    }
    let first = on_track[0];
    let last = on_track[on_track.len() - 1];
    let (start_code, end_code) = if crescendo { (1u8, 2u8) } else { (3u8, 4u8) };
    let already = notes[first].hairpin == start_code && notes[last].hairpin == end_code;
    let (target_start, target_end) = if already {
        (0u8, 0u8)
    } else {
        (start_code, end_code)
    };
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    if out[first].hairpin != target_start {
        out[first].hairpin = target_start;
        changed_indexes.push(first);
    }
    if out[last].hairpin != target_end {
        out[last].hairpin = target_end;
        changed_indexes.push(last);
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoHairpinOutcome {
            notes: out,
            changed_indexes,
            marked: !already,
        })
    }
}

/// Toggles a crescendo/decrescendo hairpin over the effective
/// selection through the shared whole-list `replace_notes`
/// commit — one undo transaction (batch 498; the slur sibling).
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn toggle_hairpin_on_selected_notes(
    core: &HirariCore,
    notes_state: &State<Vec<PianoNote>>,
    selected_note: &State<Option<usize>>,
    selected_notes: &State<Vec<usize>>,
    piano_track: &State<u32>,
    arrange_locked: &State<bool>,
    feedback: &State<Option<String>>,
    status: &State<String>,
    crescendo: bool,
) {
    let title = if crescendo {
        "Crescendo"
    } else {
        "Decrescendo"
    };
    if arrange_locked.get() {
        feedback.set(Some(format!(
            "Arrange locked: {title} hairpin toggle refused"
        )));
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
    let on_track_count = indexes
        .iter()
        .filter(|index| {
            notes
                .get(**index)
                .is_some_and(|note| note.track_id == track_id)
        })
        .count();
    let Some(outcome) = toggle_hairpin_on_selection(&notes, track_id, &indexes, crescendo) else {
        feedback.set(Some(if on_track_count == 0 {
            format!(
                "No selected note on this track; \
                 {skipped_note} selected on other tracks skipped"
            )
        } else if skipped_note == 0 {
            "Hairpin needs at least two selected notes on this track".to_owned()
        } else {
            format!(
                "Hairpin needs at least two selected notes on this track; \
                 {skipped_note} selected on other tracks skipped"
            )
        }));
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
                format!("{title} hairpin toggle FAILED")
            } else {
                format!(
                    "{title} hairpin toggle FAILED; \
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
            format!("{title} MARKED ON")
        } else {
            format!("{title} CLEARED FROM")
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

/// Outcome of [`set_breath_on_selection`]: the new list plus
/// the indexes whose breath flag actually changed.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoBreathOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
}

/// Sets (or clears) the breath flag (batch 499) on every
/// selected note on `track_id`. Other-track selections pass
/// through untouched. Returns `None` when nothing would change
/// (the fermata precedent).
pub(in crate::ameui) fn set_breath_on_selection(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
    breath: bool,
) -> Option<PianoBreathOutcome> {
    if track_id == 0 || selected.is_empty() {
        return None;
    }
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    for &index in selected {
        if let Some(note) = out.get_mut(index) {
            if note.track_id == track_id && note.breath != breath {
                note.breath = breath;
                changed_indexes.push(index);
            }
        }
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoBreathOutcome {
            notes: out,
            changed_indexes,
        })
    }
}

/// Toggles the breath flag on the effective selection through
/// the shared whole-list `replace_notes` commit — one undo
/// transaction (batch 499; the fermata sibling). The target
/// is `true` unless every selected note on this track already
/// carries the mark, in which case it clears.
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn toggle_breath_on_selected_notes(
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
        feedback.set(Some("Arrange locked: breath toggle refused".to_owned()));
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
    let target_breath = !on_track.iter().all(|note| note.breath);
    let Some(outcome) = set_breath_on_selection(&notes, track_id, &indexes, target_breath) else {
        feedback.set(Some("Breath toggle FAILED".to_owned()));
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
                "Breath toggle FAILED".to_owned()
            } else {
                format!(
                    "Breath toggle FAILED; \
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
        let verb = if target_breath {
            "BREATH MARKED ON"
        } else {
            "BREATH CLEARED FROM"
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

/// Outcome of [`clear_velocity_on_track`]: the new list plus
/// the indexes whose velocity actually changed.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoVelocityClearOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
}

/// Resets every note on `track_id` to [`PIANO_DEFAULT_VELOCITY`]
/// — the velocity lane's clear: a velocity lane carries no
/// removable points (each note owns its velocity), so clearing
/// returns the whole track to the creation default. Other
/// tracks pass through untouched. Returns `None` when no note
/// on the track differs from the default (the fermata
/// precedent: a no-change edit mints no undo entry).
pub(in crate::ameui) fn clear_velocity_on_track(
    notes: &[PianoNote],
    track_id: u32,
) -> Option<PianoVelocityClearOutcome> {
    if track_id == 0 {
        return None;
    }
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    for (index, note) in out.iter_mut().enumerate() {
        if note.track_id == track_id && note.velocity != PIANO_DEFAULT_VELOCITY {
            note.velocity = PIANO_DEFAULT_VELOCITY;
            changed_indexes.push(index);
        }
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoVelocityClearOutcome {
            notes: out,
            changed_indexes,
        })
    }
}
