

/// Toggles the parenthesized flag on the effective selection
/// through the shared whole-list `replace_notes` commit — one
/// undo transaction (batch 533; the fermata sibling). The
/// target is `true` unless every selected note on this track
/// already carries the mark, in which case it clears.
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn toggle_parenthesized_on_selected_notes(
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
        feedback.set(Some(
            "Arrange locked: parenthesized toggle refused".to_owned(),
        ));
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
    let target_parenthesized = !on_track.iter().all(|note| note.parenthesized);
    let Some(outcome) =
        set_parenthesized_on_selection(&notes, track_id, &indexes, target_parenthesized)
    else {
        feedback.set(Some("Parenthesized toggle FAILED".to_owned()));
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
                "Parenthesized toggle FAILED".to_owned()
            } else {
                format!(
                    "Parenthesized toggle FAILED; \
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
        let verb = if target_parenthesized {
            "PARENTHESIZED MARKED ON"
        } else {
            "PARENTHESIZED CLEARED FROM"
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

/// The locator identity shared by [`locate_notes_by_value`] and the
/// split-produced reservation below: track, pitch, velocity and
/// articulation exactly, start and length within the 0.01-beat
/// tolerance the engine round-trip quantizes to.
fn note_matches_by_value(candidate: &PianoNote, expected: &PianoNote) -> bool {
    candidate.track_id == expected.track_id
        && candidate.pitch == expected.pitch
        && candidate.velocity == expected.velocity
        && candidate.articulation == expected.articulation
        && (candidate.start_beat - expected.start_beat).abs() < 0.01
        && (candidate.length_beats - expected.length_beats).abs() < 0.01
}

/// Stricter reservation identity for a split-produced half: the
/// locator identity plus every other field equal (lyric, region,
/// curves, … all carried into the half by the split), with only
/// start/length allowed their 0.01-beat round-trip tolerance. Used
/// first when reserving produced halves so a retained twin that
/// merely shares the locator identity (a different lyric, say) is
/// not the occurrence reserved while the real half stays claimable.
fn produced_note_matches(candidate: &PianoNote, produced: &PianoNote) -> bool {
    if !note_matches_by_value(candidate, produced) {
        return false;
    }
    let mut exact = produced.clone();
    exact.start_beat = candidate.start_beat;
    exact.length_beats = candidate.length_beats;
    *candidate == exact
}

/// Locates each `expected` note in `republished` by value, claiming
/// matches so duplicates stay distinct (the paste/duplicate
/// relocation precedent in view.rs): the republish sorts by
/// track/start/pitch, so pre-edit indexes do not carry over, but an
/// unsplit note's identity does. One result per expected note, in
/// order; `None` when no unclaimed match remains.
pub(in crate::ameui) fn locate_notes_by_value(
    republished: &[PianoNote],
    expected: &[PianoNote],
) -> Vec<Option<usize>> {
    locate_notes_by_value_excluding_split_produced(republished, expected, &[])
}

/// [`locate_notes_by_value`] for split retention, additionally
/// reserving one republished occurrence per note in
/// `split_produced` (the halves [`split_notes_at_beat_detailed`]
/// minted, threaded through
/// [`PianoSplitOutcome::split_produced_notes`]) so a produced half
/// can never be claimed in place of a retained note. Without this a
/// retained note starting exactly at the cut with the split note's
/// pitch/velocity/articulation — and the second half's length —
/// matches the half by value and, appearing earlier in scan order,
/// steals the claim, landing the retained selection on the half.
///
/// Reservation is a multiset exclusion, not a blanket ban on the
/// halves' identity: exactly one occurrence per produced half is
/// reserved, so a retained note value-identical to a half still
/// claims the *other* identical occurrence. Reservation prefers an
/// exact produced match ([`produced_note_matches`]) and falls back
/// to the locator identity ([`note_matches_by_value`]) for halves
/// whose other fields the round-trip altered. Identical-duplicate
/// claiming semantics are otherwise unchanged from
/// [`locate_notes_by_value`].
pub(in crate::ameui) fn locate_notes_by_value_excluding_split_produced(
    republished: &[PianoNote],
    expected: &[PianoNote],
    split_produced: &[PianoNote],
) -> Vec<Option<usize>> {
    let mut claimed = vec![false; republished.len()];
    let mut reserved = vec![false; republished.len()];
    let mut produced_reserved = vec![false; split_produced.len()];
    for exact_pass in [true, false] {
        for (produced_index, produced) in split_produced.iter().enumerate() {
            if produced_reserved[produced_index] {
                continue;
            }
            let hit = republished.iter().enumerate().find(|(index, note)| {
                !reserved[*index]
                    && if exact_pass {
                        produced_note_matches(note, produced)
                    } else {
                        note_matches_by_value(note, produced)
                    }
            });
            if let Some((index, _)) = hit {
                reserved[index] = true;
                produced_reserved[produced_index] = true;
            }
        }
    }
    expected
        .iter()
        .map(|expected| {
            let hit = republished.iter().enumerate().find(|(index, note)| {
                !claimed[*index] && !reserved[*index] && note_matches_by_value(note, expected)
            });
            hit.map(|(index, _)| {
                claimed[index] = true;
                index
            })
        })
        .collect()
}

/// Which controller lane occupies the strip below the roll
/// (round-13 F5 UI). Exactly ONE lane is visible at a time in this
/// wave — there are no stacked lanes: the strip (sized by
/// [`PIANO_VELOCITY_LANE`]) becomes the selected lane, with velocity
/// remaining the default (today's lane).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ameui) enum PianoControllerLane {
    Velocity,
    PitchBend,
    Mod,
    Expression,
    /// Sustain pedal controller (CC64) clip lane.
    Sustain,
    /// Channel volume controller (CC7) clip lane.
    Volume,
    /// Channel pan controller (CC10) clip lane.
    Pan,
    /// The selected note's own expression curve for the cycled parameter
    /// (a graphical Note Expression editor lane, not a clip controller
    /// lane: dragging writes the note's expression points through the core).
    NoteExpression,
}

impl PianoControllerLane {
    pub(in crate::ameui) const ALL: [Self; 8] = [
        Self::Velocity,
        Self::PitchBend,
        Self::Mod,
        Self::Expression,
        Self::Sustain,
        Self::Volume,
        Self::Pan,
        Self::NoteExpression,
    ];

    pub(in crate::ameui) fn label(self) -> &'static str {
        match self {
            Self::Velocity => "VELOCITY",
            Self::PitchBend => "PITCHBEND",
            Self::Mod => "MOD",
            Self::Expression => "EXPRESSION",
            Self::Sustain => "SUSTAIN",
            Self::Volume => "VOLUME",
            Self::Pan => "PAN",
            Self::NoteExpression => "NOTE EXPR",
        }
    }

    /// Name used in commit feedback; CC lanes name their controller.
    pub(in crate::ameui) fn commit_label(self) -> &'static str {
        match self {
            Self::Velocity => "VELOCITY",
            Self::PitchBend => "PITCHBEND",
            Self::Mod => "MOD CC1",
            Self::Expression => "EXPRESSION CC11",
            Self::Sustain => "SUSTAIN CC64",
            Self::Volume => "VOLUME CC7",
            Self::Pan => "PAN CC10",
            Self::NoteExpression => "NOTE EXPRESSION",
        }
    }

    pub(in crate::ameui) fn kind(
        self,
    ) -> Option<hirari_core_bridge::project_contracts::ClipControllerKind> {
        use hirari_core_bridge::project_contracts::ClipControllerKind;
        match self {
            Self::Velocity | Self::NoteExpression => None,
            Self::PitchBend => Some(ClipControllerKind::PitchBend),
            Self::Mod => Some(ClipControllerKind::Cc { number: 1 }),
            Self::Expression => Some(ClipControllerKind::Cc { number: 11 }),
            Self::Sustain => Some(ClipControllerKind::Cc { number: 64 }),
            Self::Volume => Some(ClipControllerKind::Cc { number: 7 }),
            Self::Pan => Some(ClipControllerKind::Cc { number: 10 }),
        }
    }

    pub(in crate::ameui) fn next(self) -> Self {
        let index = Self::ALL.iter().position(|lane| *lane == self).unwrap_or(0);
        Self::ALL[(index + 1) % Self::ALL.len()]
    }

    pub(in crate::ameui) fn selector_action(self) -> &'static str {
        match self {
            Self::Velocity => "piano.controller_lane.velocity",
            Self::PitchBend => "piano.controller_lane.pitchbend",
            Self::Mod => "piano.controller_lane.mod_cc1",
            Self::Expression => "piano.controller_lane.expression_cc11",
            Self::Sustain => "piano.controller_lane.sustain_cc64",
            Self::Volume => "piano.controller_lane.volume_cc7",
            Self::Pan => "piano.controller_lane.pan_cc10",
            Self::NoteExpression => "piano.controller_lane.note_expression",
        }
    }
}

// Selected controller lane. Thread-local like the ghost-notes toggle
// above (editor-local display choice, single UI thread); switching it
// repaints via the feedback-set idiom at the selector site. Default
// VELOCITY, i.e. today's lane.
thread_local! {
    static PIANO_CONTROLLER_LANE: std::cell::Cell<PianoControllerLane> =
        const { std::cell::Cell::new(PianoControllerLane::Velocity) };
    /// In-flight controller-lane stroke (preview only until release).
    static PIANO_CONTROLLER_DRAG: std::cell::RefCell<Option<PianoControllerDrag>> =
        const { std::cell::RefCell::new(None) };
}

pub(in crate::ameui) fn piano_controller_lane() -> PianoControllerLane {
    PIANO_CONTROLLER_LANE.with(|cell| cell.get())
}

pub(in crate::ameui) fn set_piano_controller_lane(
    lane: PianoControllerLane,
) -> PianoControllerLane {
    PIANO_CONTROLLER_LANE.with(|cell| cell.set(lane));
    lane
}

/// One drawn point of a controller-lane stroke. `column_x` is the
/// canvas-local pixel column it was drawn at: thinning keeps at most
/// one point per column, and the commit merge drops pre-existing
/// events in a touched column (see `apply_controller_stroke`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::ameui) struct PianoControllerStrokePoint {
    pub(in crate::ameui) column_x: i32,
    pub(in crate::ameui) beat: f64,
    pub(in crate::ameui) value: i32,
}

/// In-flight click-drag in a controller lane (pitch bend / CC), held
/// until release commits it as one whole-lane core replace. The
/// velocity lane keeps its own live-note drag; this state serves the
/// non-velocity lanes only.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoControllerDrag {
    pub(in crate::ameui) track_id: u32,
    pub(in crate::ameui) region_id: u32,
    pub(in crate::ameui) lane: PianoControllerLane,
    pub(in crate::ameui) last_x: f64,
    pub(in crate::ameui) last_y: f64,
    pub(in crate::ameui) points: Vec<PianoControllerStrokePoint>,
}

impl PianoControllerDrag {
    pub(in crate::ameui) fn new(
        track_id: u32,
        region_id: u32,
        lane: PianoControllerLane,
        x: f64,
        y: f64,
        point: PianoControllerStrokePoint,
    ) -> Self {
        Self {
            track_id,
            region_id,
            lane,
            last_x: x,
            last_y: y,
            points: vec![point],
        }
    }
}

pub(in crate::ameui) fn piano_controller_drag_snapshot() -> Option<PianoControllerDrag> {
    PIANO_CONTROLLER_DRAG.with(|cell| cell.borrow().clone())
}

pub(in crate::ameui) fn begin_piano_controller_drag(drag: PianoControllerDrag) {
    PIANO_CONTROLLER_DRAG.with(|cell| *cell.borrow_mut() = Some(drag));
}

pub(in crate::ameui) fn take_piano_controller_drag() -> Option<PianoControllerDrag> {
    PIANO_CONTROLLER_DRAG.with(|cell| cell.borrow_mut().take())
}

pub(in crate::ameui) fn with_piano_controller_drag<R>(
    f: impl FnOnce(&mut PianoControllerDrag) -> R,
) -> Option<R> {
    PIANO_CONTROLLER_DRAG.with(|cell| cell.borrow_mut().as_mut().map(f))
}

/// The expression parameter the NOTE EXPRESSION lane edits (a UI display
/// choice; the EXPR PARAM button cycles it; default Timbre).
thread_local! {
    static PIANO_NOTE_EXPRESSION_PARAMETER: std::cell::Cell<
        hirari_core_bridge::mpe::NoteExpressionParameter,
    > = const { std::cell::Cell::new(hirari_core_bridge::mpe::NoteExpressionParameter::Timbre) };
    /// In-flight NOTE EXPRESSION lane stroke: previewed live and committed
    /// as one core expression-curve replace on release.
    static PIANO_NOTE_EXPRESSION_DRAG: std::cell::RefCell<Option<PianoNoteExpressionDrag>> =
        const { std::cell::RefCell::new(None) };
}

pub(in crate::ameui) fn piano_note_expression_parameter(
) -> hirari_core_bridge::mpe::NoteExpressionParameter {
    PIANO_NOTE_EXPRESSION_PARAMETER.with(|cell| cell.get())
}

pub(in crate::ameui) fn set_piano_note_expression_parameter(
    parameter: hirari_core_bridge::mpe::NoteExpressionParameter,
) {
    PIANO_NOTE_EXPRESSION_PARAMETER.with(|cell| cell.set(parameter));
}

pub(in crate::ameui) fn piano_note_expression_parameter_label(
    parameter: hirari_core_bridge::mpe::NoteExpressionParameter,
) -> String {
    use hirari_core_bridge::mpe::NoteExpressionParameter;
    match parameter {
        NoteExpressionParameter::Pitch => "PITCH".to_owned(),
        NoteExpressionParameter::Pressure => "PRESSURE".to_owned(),
        NoteExpressionParameter::Timbre => "TIMBRE".to_owned(),
        NoteExpressionParameter::Controller(controller) => format!("CC{controller}"),
    }
}

/// Cycles the NOTE EXPRESSION lane parameter: Pitch -> Pressure ->
/// Timbre -> Controller(74) -> Pitch.
pub(in crate::ameui) fn cycle_piano_note_expression_parameter(
) -> hirari_core_bridge::mpe::NoteExpressionParameter {
    use hirari_core_bridge::mpe::NoteExpressionParameter;
    let next = match piano_note_expression_parameter() {
        NoteExpressionParameter::Pitch => NoteExpressionParameter::Pressure,
        NoteExpressionParameter::Pressure => NoteExpressionParameter::Timbre,
        NoteExpressionParameter::Timbre => NoteExpressionParameter::Controller(74),
        NoteExpressionParameter::Controller(_) => NoteExpressionParameter::Pitch,
    };
    set_piano_note_expression_parameter(next);
    next
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::ameui) struct PianoNoteExpressionStrokePoint {
    pub(in crate::ameui) column_x: i32,
    pub(in crate::ameui) beat: f64,
    pub(in crate::ameui) value: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoNoteExpressionDrag {
    pub(in crate::ameui) track_id: u32,
    pub(in crate::ameui) start_sample: u64,
    pub(in crate::ameui) pitch: u8,
    pub(in crate::ameui) length_samples: u64,
    pub(in crate::ameui) parameter: hirari_core_bridge::mpe::NoteExpressionParameter,
    /// Shift-drag draws a straight line from the press point to the
    /// pointer instead of a freehand stroke.
    pub(in crate::ameui) line: bool,
    pub(in crate::ameui) last_x: f64,
    pub(in crate::ameui) points: Vec<PianoNoteExpressionStrokePoint>,
}

pub(in crate::ameui) fn piano_note_expression_drag_snapshot() -> Option<PianoNoteExpressionDrag> {
    PIANO_NOTE_EXPRESSION_DRAG.with(|cell| cell.borrow().clone())
}

pub(in crate::ameui) fn begin_piano_note_expression_drag(drag: PianoNoteExpressionDrag) {
    PIANO_NOTE_EXPRESSION_DRAG.with(|cell| *cell.borrow_mut() = Some(drag));
}

pub(in crate::ameui) fn take_piano_note_expression_drag() -> Option<PianoNoteExpressionDrag> {
    PIANO_NOTE_EXPRESSION_DRAG.with(|cell| cell.borrow_mut().take())
}

pub(in crate::ameui) fn with_piano_note_expression_drag<R>(
    f: impl FnOnce(&mut PianoNoteExpressionDrag) -> R,
) -> Option<R> {
    PIANO_NOTE_EXPRESSION_DRAG.with(|cell| cell.borrow_mut().as_mut().map(f))
}

/// Lane y for a normalized note-expression value (-1 at the bottom, +1 at
/// the top).
pub(in crate::ameui) fn lane_y_for_note_expression(canvas_height: f32, value: f32) -> f32 {
    let rect = piano_lane_rect(canvas_height);
    let normalized = value.clamp(-1.0, 1.0) * 0.5 + 0.5;
    rect.span_top + (1.0 - normalized) * rect.travel
}

/// Normalized note-expression value at a lane y (inverse of
/// `lane_y_for_note_expression`), clamped to -1..=1.
pub(in crate::ameui) fn note_expression_at_lane_y(canvas_height: f32, y: f32) -> f32 {
    let rect = piano_lane_rect(canvas_height);
    if !(rect.travel > 0.0) {
        return if y <= rect.span_top { 1.0 } else { -1.0 };
    }
    let normalized = (1.0 - (y - rect.span_top) / rect.travel).clamp(0.0, 1.0);
    (normalized * 2.0 - 1.0).clamp(-1.0, 1.0)
}

/// Region scope for the controller lane painted under the roll.
///
/// Scoping decision (round-13 F5 UI): the roll itself is
/// track-scoped, not clip-scoped — `draw_piano` and the pointer
/// filters only ever match `track_id`, so notes from several
/// `region_id`s (and legacy track-scoped notes with `region_id == 0`)
/// coexist in one roll and are edited across regions. The lane
/// follows the notes: it is the track lane, `region_id == 0`.
/// Clip-bound lanes (`region_id > 0`) exist in core for a future
/// clip-scoped roll; this roll does not narrow to one clip, so it
/// must not paint or overwrite a single clip's lane either.
pub(in crate::ameui) fn piano_controller_lane_region(notes: &[PianoNote], track_id: u32) -> u32 {
    let _ = (notes, track_id);
    0
}

/// Lane y for a CC value (0 at the lane bottom, 127 at the top) — the
/// velocity-bar mapping, so a CC lane and the velocity lane share one
/// geometry.
pub(in crate::ameui) fn lane_y_for_cc(canvas_height: f32, value: i32) -> f32 {
    let rect = piano_lane_rect(canvas_height);
    rect.span_top + (1.0 - value.clamp(0, 127) as f32 / 127.0) * rect.travel
}

/// CC value a lane y maps to (the velocity inverse).
pub(in crate::ameui) fn cc_at_lane_y(canvas_height: f32, y: f32) -> i32 {
    i32::from(velocity_at_lane_y(canvas_height, y))
}

/// Lane y for a signed pitch-bend value: center-zero, `-8192` at the
/// lane bottom, `+8191` a hair below the top (one LSB short of the
/// exact top, keeping 0 at the exact center).
pub(in crate::ameui) fn lane_y_for_pitch_bend(canvas_height: f32, value: i32) -> f32 {
    let rect = piano_lane_rect(canvas_height);
    let normalized = value.clamp(-8192, 8191) as f32 / 8192.0 * 0.5 + 0.5;
    rect.span_top + (1.0 - normalized) * rect.travel
}

/// Pitch-bend value a lane y maps to (inverse of
/// `lane_y_for_pitch_bend`).
pub(in crate::ameui) fn pitch_bend_at_lane_y(canvas_height: f32, y: f32) -> i32 {
    let rect = piano_lane_rect(canvas_height);
    if !(rect.travel > 0.0) {
        // Collapsed lane (zero travel): saturate like
        // `velocity_at_lane_y` — +8191 at/above the span point,
        // -8192 below it; centre zero is unreachable with no travel.
        return if y <= rect.span_top { 8191 } else { -8192 };
    }
    let normalized = (1.0 - (y - rect.span_top) / rect.travel).clamp(0.0, 1.0);
    ((normalized * 2.0 - 1.0) * 8192.0)
        .round()
        .clamp(-8192.0, 8191.0) as i32
}

/// Lane y for `value` on `lane` (velocity values ride the CC mapping).
pub(in crate::ameui) fn controller_lane_y(
    canvas_height: f32,
    lane: PianoControllerLane,
    value: i32,
) -> f32 {
    match lane {
        PianoControllerLane::PitchBend => lane_y_for_pitch_bend(canvas_height, value),
        PianoControllerLane::Velocity
        | PianoControllerLane::Mod
        | PianoControllerLane::Expression
        | PianoControllerLane::Sustain
        | PianoControllerLane::Volume
        | PianoControllerLane::Pan
        | PianoControllerLane::NoteExpression => lane_y_for_cc(canvas_height, value),
    }
}

/// Lane value at a pointer y on `lane`.
pub(in crate::ameui) fn controller_value_at_lane_y(
    canvas_height: f32,
    lane: PianoControllerLane,
    y: f32,
) -> i32 {
    match lane {
        PianoControllerLane::PitchBend => pitch_bend_at_lane_y(canvas_height, y),
        PianoControllerLane::Velocity
        | PianoControllerLane::Mod
        | PianoControllerLane::Expression
        | PianoControllerLane::Sustain
        | PianoControllerLane::Volume
        | PianoControllerLane::Pan
        | PianoControllerLane::NoteExpression => cc_at_lane_y(canvas_height, y),
    }
}

/// Value the flat baseline paints at for `lane`: pitch-bend center
/// zero, CC/velocity zero. An empty lane draws this baseline across
/// the roll width so the lane still reads as present.
pub(in crate::ameui) fn controller_lane_baseline_value(_lane: PianoControllerLane) -> i32 {
    0
}

/// Converts stroke points (beat domain) to lane contracts (sample
/// domain) through `beats_to_samples`.
pub(in crate::ameui) fn controller_stroke_events(
    points: &[PianoControllerStrokePoint],
    track_id: u32,
    region_id: u32,
    kind: hirari_core_bridge::project_contracts::ClipControllerKind,
    beats_to_samples: impl Fn(f64) -> u64,
) -> Vec<hirari_core_bridge::project_contracts::ClipControllerEventContract> {
    points
        .iter()
        .map(
            |point| hirari_core_bridge::project_contracts::ClipControllerEventContract {
                track_id,
                region_id,
                kind,
                sample: beats_to_samples(point.beat.max(0.0)),
                value: point.value,
            },
        )
        .collect()
}

/// Merges a drawn stroke into the lane's existing events for the
/// whole-lane replace: existing events whose pixel column was
/// touched by the stroke are overwritten (dropped), untouched
/// events survive, and stroke events win on an exact sample too.
/// Sorted by sample, at most one event per sample.
pub(in crate::ameui) fn apply_controller_stroke(
    existing: Vec<hirari_core_bridge::project_contracts::ClipControllerEventContract>,
    stroke_events: Vec<hirari_core_bridge::project_contracts::ClipControllerEventContract>,
    stroke_columns: &[i32],
    column_for_existing: impl Fn(
        &hirari_core_bridge::project_contracts::ClipControllerEventContract,
    ) -> i32,
) -> Vec<hirari_core_bridge::project_contracts::ClipControllerEventContract> {
    let mut by_sample = std::collections::BTreeMap::<
        u64,
        hirari_core_bridge::project_contracts::ClipControllerEventContract,
    >::new();
    for event in existing {
        if !stroke_columns.contains(&column_for_existing(&event)) {
            by_sample.insert(event.sample, event);
        }
    }
    for event in stroke_events {
        by_sample.insert(event.sample, event);
    }
    by_sample.into_values().collect()
}

/// Font size for the pitch-row and bar-number overlay labels.
pub(in crate::ameui) const PIANO_LABEL_FONT_SIZE: f32 = 9.0;
/// Height of the dark backing pill behind an overlay label. The width is
/// measured from the actual text (`measure_text`) plus padding; the height
/// is capped at the spacing to the next label so a pill never reaches the
/// following labelled row.
pub(in crate::ameui) const PIANO_LABEL_BACKING_HEIGHT: f64 = 12.0;
/// Minimum horizontal spacing between drawn bar numbers. Below this the
/// numbers (plus their backing pills) would merge into each other, so the
/// helper keeps every Nth bar instead; the bar gridlines still draw for
/// every bar.
pub(in crate::ameui) const PIANO_BAR_LABEL_MIN_SPACING_PX: f32 = 16.0;

/// Bar numbers to draw inside the roll for a window of `timeline_end_beats`,
/// thinned so successive numbers stay at least
/// [`PIANO_BAR_LABEL_MIN_SPACING_PX`] apart at `px_per_beat`. Bars come from
/// `arrangement_measure_starts`, so meter changes already honour the active
/// numerator/denominator (via `time_signature_at` semantics upstream) and
/// numbering continues across them. Degenerate scales keep only the first
/// bar instead of painting an unreadable row of numbers.
pub(in crate::ameui) fn piano_bar_labels(
    bars: &[MeasureStart],
    timeline_end_beats: f32,
    px_per_beat: f32,
) -> Vec<(f32, i32)> {
    let end = if timeline_end_beats.is_finite() {
        timeline_end_beats.max(0.0)
    } else {
        0.0
    };
    let mut labels = Vec::new();
    let mut last_beat: Option<f32> = None;
    for bar in bars {
        if !bar.beat.is_finite() || bar.beat < 0.0 || bar.beat >= end || bar.number <= 0 {
            continue;
        }
        if let Some(previous) = last_beat {
            if bar.beat <= previous {
                continue;
            }
            let spacing_px = (bar.beat - previous) * px_per_beat.max(0.0);
            if spacing_px < PIANO_BAR_LABEL_MIN_SPACING_PX {
                continue;
            }
        }
        labels.push((bar.beat, bar.number));
        last_beat = Some(bar.beat);
    }
    labels
}

/// Pitch distance between successive row labels. MIDI labels only the C
/// rows (12 semitones apart) in every mode. Drum mode labels every row
/// while rows are at least 12px tall, and only every 4th row below that:
/// at ~7.5px rows a 9px label per row overlaps its neighbours into mush,
/// while every 4th row spaces the labels ~30px apart.
pub(in crate::ameui) fn piano_pitch_label_spacing_pitches(
    geometry: &PianoRollGeometry,
    drum: bool,
) -> u32 {
    if drum && geometry.px_per_pitch < 12.0 {
        4
    } else if drum {
        1
    } else {
        12
    }
}

/// `(pitch, label)` for every labelled row in the visible pitch window.
/// MIDI mode labels every C (`pitch % 12 == 0`, octave included) in the
/// window; drum mode follows
/// [`piano_pitch_label_spacing_pitches`], anchoring the every-4th-row
/// thinning at the bottom row of the window so labels stay evenly spaced
/// for the whole window.
pub(in crate::ameui) fn piano_pitch_labels(
    geometry: &PianoRollGeometry,
    drum: bool,
    drum_lane_names: &[crate::ui_shared::arrange_model::ArrangeDrumLaneName],
) -> Vec<(u8, String)> {
    let spacing = piano_pitch_label_spacing_pitches(geometry, drum);
    let mut labels = Vec::new();
    for pitch in geometry.bottom_pitch..=geometry.top_pitch {
        if drum {
            let row_index = u32::from(pitch - geometry.bottom_pitch);
            if row_index % spacing == 0 {
                // Batch 602: custom overrides win over the GM table.
                let label = drum_lane_names
                    .iter()
                    .find(|lane| lane.pitch == pitch)
                    .map(|lane| lane.name.clone())
                    .unwrap_or_else(|| {
                        hirari_core_bridge::piano_roll_editor::drum_lane_label(pitch).to_owned()
                    });
                labels.push((pitch, label));
            }
        } else if pitch % 12 == 0 {
            labels.push((pitch, midi_pitch_label(pitch)));
        }
    }
    labels
}include!("draw_piano.rs");


#[cfg(test)]
mod tests {
    include!("piano_note.rs");
    include!("set_stem_override_and_cycle_table.rs");
    include!("split_detailed_reports_split_indexes_and_other_track_skips.rs");
}
