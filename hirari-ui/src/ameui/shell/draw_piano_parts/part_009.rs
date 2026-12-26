

/// Clears the velocity lane on the piano track through the
/// shared whole-list `replace_notes` commit — one undo
/// transaction (the breath sibling): every note on the track
/// returns to [`PIANO_DEFAULT_VELOCITY`], and the effective
/// selection is retained across the republish. Unlike the
/// controller-lane CLEAR (a non-undo core mirror swap), this
/// edits note data, so it is undoable and the status says so.
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn clear_velocity_lane(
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
        feedback.set(Some("Arrange locked: velocity clear refused".to_owned()));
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
    let notes = notes_state.get();
    let skipped_note = selected_other_track_indexes(&notes, track_id, &indexes).len();
    let Some(outcome) = clear_velocity_on_track(&notes, track_id) else {
        feedback.set(Some("Velocity lane already at default".to_owned()));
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
                "Velocity clear FAILED".to_owned()
            } else {
                format!(
                    "Velocity clear FAILED; \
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
            format!("VELOCITY CLEARED: {changed_count} NOTES RESET TO {PIANO_DEFAULT_VELOCITY}")
        } else {
            format!(
                "VELOCITY CLEARED: {changed_count} NOTES RESET TO {PIANO_DEFAULT_VELOCITY}; \
                 {skipped_note} SELECTED ON OTHER TRACKS SKIPPED"
            )
        });
    }
}

/// Outcome of [`toggle_ottava_on_selection`]: the new list plus
/// the indexes whose ottava role actually changed. `marked`
/// reports the span's new state regardless of which edge
/// changed (batch 502; the hairpin sibling).
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoOttavaOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
    pub marked: bool,
}

/// Toggles an ottava span over the selection (batch 502): the
/// first on-track selected note (onset order) gains the start
/// role and the last gains the end role for `above` (8va) or
/// below (8vb); if that pair is already set, both roles clear
/// to none. Other-track selections pass through untouched.
/// Returns `None` when fewer than two selected notes sit on
/// `track_id` (an ottava spans at least two notes — declared).
pub(in crate::ameui) fn toggle_ottava_on_selection(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
    above: bool,
) -> Option<PianoOttavaOutcome> {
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
    let (start_code, end_code) = if above { (1u8, 2u8) } else { (3u8, 4u8) };
    let already = notes[first].ottava == start_code && notes[last].ottava == end_code;
    let (target_start, target_end) = if already {
        (0u8, 0u8)
    } else {
        (start_code, end_code)
    };
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    if out[first].ottava != target_start {
        out[first].ottava = target_start;
        changed_indexes.push(first);
    }
    if out[last].ottava != target_end {
        out[last].ottava = target_end;
        changed_indexes.push(last);
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoOttavaOutcome {
            notes: out,
            changed_indexes,
            marked: !already,
        })
    }
}

/// Toggles an 8va/8vb ottava span over the effective selection
/// through the shared whole-list `replace_notes` commit — one
/// undo transaction (batch 502; the hairpin sibling).
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn toggle_ottava_on_selected_notes(
    core: &HirariCore,
    notes_state: &State<Vec<PianoNote>>,
    selected_note: &State<Option<usize>>,
    selected_notes: &State<Vec<usize>>,
    piano_track: &State<u32>,
    arrange_locked: &State<bool>,
    feedback: &State<Option<String>>,
    status: &State<String>,
    above: bool,
) {
    let title = if above { "8va" } else { "8vb" };
    if arrange_locked.get() {
        feedback.set(Some(format!(
            "Arrange locked: {title} ottava toggle refused"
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
    let Some(outcome) = toggle_ottava_on_selection(&notes, track_id, &indexes, above) else {
        feedback.set(Some(if on_track_count == 0 {
            format!(
                "No selected note on this track; \
                 {skipped_note} selected on other tracks skipped"
            )
        } else if skipped_note == 0 {
            "Ottava needs at least two selected notes on this track".to_owned()
        } else {
            format!(
                "Ottava needs at least two selected notes on this track; \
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
                format!("{title} ottava toggle FAILED")
            } else {
                format!(
                    "{title} ottava toggle FAILED; \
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
            format!("{} MARKED ON", title.to_uppercase())
        } else {
            format!("{} CLEARED FROM", title.to_uppercase())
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

/// Outcome of [`cycle_ornament_on_selection`]: the new list,
/// the changed indexes, and the ornament every changed note
/// now carries.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoOrnamentOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
    pub target: u8,
}

/// Feedback display name for an ornament code (0 none and any
/// out-of-range code resolve to "" — the cleared path words its
/// status separately).
pub(in crate::ameui) fn ornament_display_name(code: u8) -> &'static str {
    match code {
        1 => "TRILL",
        2 => "TURN",
        3 => "INVERTED TURN",
        4 => "MORDENT",
        5 => "INVERTED MORDENT",
        6 => "SHAKE",
        7 => "SCHLEIFER",
        _ => "",
    }
}

/// Cycles the ornament (batch 511, extended to codes 6 shake /
/// 7 schleifer) over the on-track selection: the target is one
/// past the first on-track selected note's current ornament in
/// onset order (0 none -> 1 trill -> 2 turn -> 3 inverted turn
/// -> 4 mordent -> 5 inverted mordent -> 6 shake -> 7 schleifer
/// -> back to none), applied to every selected note on the
/// track. Other-track selections pass through untouched.
/// Returns `None` when no selected note sits on `track_id`.
/// Until the notation painter grows glyphs for codes 6/7 (its
/// ornament cap is still `> 5` in `draw_notation.rs`), shake /
/// schleifer notes paint unmarked there; cycling and feedback
/// already apply them.
pub(in crate::ameui) fn cycle_ornament_on_selection(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
) -> Option<PianoOrnamentOutcome> {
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
    let target = (notes[first].ornament % 8 + 1) % 8;
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    for index in on_track {
        if out[index].ornament != target {
            out[index].ornament = target;
            changed_indexes.push(index);
        }
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoOrnamentOutcome {
            notes: out,
            changed_indexes,
            target,
        })
    }
}

/// Cycles the ornament on the effective selection through the
/// shared whole-list `replace_notes` commit — one undo
/// transaction (batch 511).
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn cycle_ornament_on_selected_notes(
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
        feedback.set(Some("Arrange locked: ornament cycle refused".to_owned()));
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
    let Some(outcome) = cycle_ornament_on_selection(&notes, track_id, &indexes) else {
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
                "Ornament cycle FAILED".to_owned()
            } else {
                format!(
                    "Ornament cycle FAILED; \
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
        let name = ornament_display_name(target);
        status.set(if target == 0 {
            if skipped_note == 0 {
                format!("ORNAMENT CLEARED FROM {changed_count} NOTES")
            } else {
                format!(
                    "ORNAMENT CLEARED FROM {changed_count} NOTES; \
                     {skipped_note} SELECTED ON OTHER TRACKS SKIPPED"
                )
            }
        } else if skipped_note == 0 {
            format!("ORNAMENT {name} ON {changed_count} NOTES")
        } else {
            format!(
                "ORNAMENT {name} ON {changed_count} NOTES; \
                 {skipped_note} SELECTED ON OTHER TRACKS SKIPPED"
            )
        });
    }
}

/// Outcome of [`set_arpeggio_on_selection`]: the new list plus
/// the indexes whose arpeggio flag actually changed.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoArpeggioOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
}

/// Sets (or clears) the arpeggio flag (batch 514) on every
/// selected note on `track_id`. Other-track selections pass
/// through untouched. Returns `None` when nothing would change
/// (the fermata precedent).
pub(in crate::ameui) fn set_arpeggio_on_selection(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
    arpeggio: bool,
) -> Option<PianoArpeggioOutcome> {
    if track_id == 0 || selected.is_empty() {
        return None;
    }
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    for &index in selected {
        if let Some(note) = out.get_mut(index) {
            if note.track_id == track_id && note.arpeggio != arpeggio {
                note.arpeggio = arpeggio;
                changed_indexes.push(index);
            }
        }
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoArpeggioOutcome {
            notes: out,
            changed_indexes,
        })
    }
}

/// Toggles the arpeggio flag on the effective selection through
/// the shared whole-list `replace_notes` commit — one undo
/// transaction (batch 514; the fermata sibling). The target
/// is `true` unless every selected note on this track already
/// carries the mark, in which case it clears.
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn toggle_arpeggio_on_selected_notes(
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
        feedback.set(Some("Arrange locked: arpeggio toggle refused".to_owned()));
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
    let target_arpeggio = !on_track.iter().all(|note| note.arpeggio);
    let Some(outcome) = set_arpeggio_on_selection(&notes, track_id, &indexes, target_arpeggio)
    else {
        feedback.set(Some("Arpeggio toggle FAILED".to_owned()));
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
                "Arpeggio toggle FAILED".to_owned()
            } else {
                format!(
                    "Arpeggio toggle FAILED; \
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
        let verb = if target_arpeggio {
            "ARPEGGIO MARKED ON"
        } else {
            "ARPEGGIO CLEARED FROM"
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

/// Outcome of [`cycle_tremolo_on_selection`]: the new list,
/// the changed indexes, and the slash count now applied.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoTremoloOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
    pub target: u8,
}

/// Cycles the tremolo slash count (batch 516) over the
/// on-track selection: the target is one past the first
/// on-track selected note's current count in onset order
/// (0 none -> 1 -> 2 -> 3 -> back to none), applied to every
/// selected note on the track. Other-track selections pass
/// through untouched. Returns `None` when no selected note
/// sits on `track_id`.
pub(in crate::ameui) fn cycle_tremolo_on_selection(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
) -> Option<PianoTremoloOutcome> {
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
    let target = (notes[first].tremolo % 4 + 1) % 4;
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    for index in on_track {
        if out[index].tremolo != target {
            out[index].tremolo = target;
            changed_indexes.push(index);
        }
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoTremoloOutcome {
            notes: out,
            changed_indexes,
            target,
        })
    }
}
