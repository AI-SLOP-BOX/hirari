//! Engine-bound shell methods for the AmeUI app, split out of ameui/mod.rs.
use crate::ameui::*;

/// Fixed visible window of the notation canvas, in beats from beat 0
/// (the paint has always been fit-to-width over exactly this span; there
/// is no window scrolling yet).
const NOTATION_WINDOW_BEATS: f64 = 64.0;

/// Diatonic step of a chromatic pitch, with C4 == 0 and 7 steps per
/// octave. Black keys share the step of the white key below them
/// (`DIATONIC` repeats each natural's step for its sharp), so the
/// painted row of e.g. C#4 is exactly C4's row plus the `#` glyph.
const DIATONIC: [i32; 12] = [0, 0, 1, 1, 2, 3, 3, 4, 4, 5, 5, 6];

fn diatonic_steps(pitch: u8) -> i32 {
    ((pitch / 12) as i32 - 5) * 7 + DIATONIC[(pitch % 12) as usize]
}

/// The natural (white-key) pitch on a diatonic step: step 0 -> C4 (60),
/// inverse of [`diatonic_steps`] restricted to natural pitches. Steps
/// clamp to the range whose naturals span MIDI 0..=127 (steps -35..=39),
/// so a click far above/below the staves clamps like the piano roll's
/// pitch window instead of wrapping.
fn natural_pitch_for_steps(steps: i32) -> u8 {
    const NATURAL_OFFSETS: [i32; 7] = [0, 2, 4, 5, 7, 9, 11]; // C D E F G A B
    let steps = steps.clamp(-35, 39);
    let octave = steps.div_euclid(7);
    let index = steps.rem_euclid(7) as usize;
    (60 + octave * 12 + NATURAL_OFFSETS[index]) as u8
}

/// Painted geometry of one notation canvas, shared by the painter and
/// the pointer hit-test so the two cannot drift. Scene coordinates are
/// absolute window pixels (offset by the canvas `bounds` origin);
/// pointer events are canvas-local, so the `*_at_local_*` inverses take
/// local coordinates and add the origin back.
#[derive(Debug, Clone, Copy, PartialEq)]
struct NotationGeometry {
    x0: f64,
    y0: f64,
    px_per_beat: f64,
    line_w: f64,
    treble_top: f64,
    bass_top: f64,
}

impl NotationGeometry {
    fn new(x0: f64, y0: f64, width: f64, height: f64) -> Self {
        let line_w = 6.0;
        let treble_bottom = y0 + height * 0.40;
        let bass_bottom = y0 + height * 0.90;
        Self {
            x0,
            y0,
            px_per_beat: width / NOTATION_WINDOW_BEATS,
            line_w,
            treble_top: treble_bottom - 4.0 * line_w,
            bass_top: bass_bottom - 4.0 * line_w,
        }
    }

    fn treble_bottom(&self) -> f64 {
        self.treble_top + 4.0 * self.line_w
    }

    /// Absolute y of a diatonic step, exactly as painted: steps >= 2
    /// ride the treble staff (step 2 = bottom line, step 10 = top line),
    /// steps below ride the bass staff (step -2 = top line, step -10 =
    /// bottom line), each step `line_w / 2` below the previous.
    fn y_for_steps(&self, steps: i32) -> f64 {
        if steps >= 2 {
            self.treble_top + (10.0 - steps as f64) * (self.line_w / 2.0)
        } else {
            self.bass_top + (-2.0 - steps as f64) * (self.line_w / 2.0)
        }
    }

    fn y_for_pitch(&self, pitch: u8) -> f64 {
        self.y_for_steps(diatonic_steps(pitch))
    }

    fn x_for_beat(&self, beat: f64) -> f64 {
        self.x0 + beat.max(0.0) * self.px_per_beat
    }

    /// Beat at a canvas-local x (inverse of [`Self::x_for_beat`]).
    fn beat_at_local_x(&self, x: f64) -> f32 {
        if self.px_per_beat > 0.0 && x.is_finite() {
            (x / self.px_per_beat).max(0.0) as f32
        } else {
            0.0
        }
    }

    /// Diatonic step at a canvas-local y (inverse of
    /// [`Self::y_for_steps`]). The staff split is the midpoint between
    /// the treble bottom line and the bass top line, so the gap between
    /// the staves resolves to the nearest staff's edge steps (D4/E4) and
    /// drags crossing the gap change pitch monotonically. The result
    /// clamps to the steps of MIDI 0..=127.
    fn steps_at_local_y(&self, y: f64) -> i32 {
        if !y.is_finite() {
            return 0;
        }
        let y_abs = self.y0 + y;
        let half_step = self.line_w / 2.0;
        let steps = if y_abs <= (self.treble_bottom() + self.bass_top) / 2.0 {
            (10.0 - (y_abs - self.treble_top) / half_step).round()
        } else {
            (-2.0 - (y_abs - self.bass_top) / half_step).round()
        };
        (steps as i32).clamp(-35, 39)
    }

    /// Pitch a click on an empty staff position adds: the natural pitch
    /// of the clicked step. Clicking a staff line/space cannot spell a
    /// sharp (accidentals are display-only `#` glyphs here), so black
    /// keys are added by dragging an existing note or in the piano roll,
    /// not from empty notation clicks — that is the shipped v1 scope.
    fn pitch_at_local_y(&self, y: f64) -> u8 {
        natural_pitch_for_steps(self.steps_at_local_y(y))
    }
}

/// The geometry of the last notation paint. The pointer handler runs
/// without the canvas bounds, so the paint stashes them here (the
/// thread-local precedents are the comp-lane drag in `canvas_impl` and
/// the ghost-notes toggle in `draw_piano`). A press before the first
/// paint falls back to a 640x260 canvas at the origin.
thread_local! {
    static NOTATION_GEOMETRY: std::cell::RefCell<Option<NotationGeometry>> =
        const { std::cell::RefCell::new(None) };
}

fn store_notation_geometry(geometry: NotationGeometry) {
    NOTATION_GEOMETRY.with(|cell| *cell.borrow_mut() = Some(geometry));
}

fn notation_geometry_snapshot() -> Option<NotationGeometry> {
    NOTATION_GEOMETRY.with(|cell| *cell.borrow())
}

/// Global `piano_notes` index of the painted note under a canvas-local
/// point, if any. `visible` carries `(global_index, note)` pairs for the
/// active track inside the 64-beat window (the notes the paint shows).
///
/// A note hits when the click resolves to its diatonic step (the
/// pitch-row mapping exactly as painted, so C# hits on C's row) and
/// either lands within half a beat of its painted head — the head is
/// drawn at the note start only, minimum 6px like the piano roll's other
/// tolerances — or inside its `[start, start + length)` span, the same
/// body test as the piano roll's `note_at`. The nearest head wins when
/// rows/notes overlap.
fn notation_note_at(
    geometry: &NotationGeometry,
    visible: &[(usize, PianoNote)],
    x: f64,
    y: f64,
) -> Option<usize> {
    if !x.is_finite() || !y.is_finite() {
        return None;
    }
    let click_step = geometry.steps_at_local_y(y);
    let beat = geometry.beat_at_local_x(x);
    let click_x = geometry.x0 + x;
    let head_half_width = (geometry.px_per_beat * 0.5).max(6.0);
    let mut best: Option<(f64, usize)> = None;
    for (index, note) in visible {
        if diatonic_steps(note.pitch) != click_step {
            continue;
        }
        let head_x = geometry.x_for_beat(f64::from(note.start_beat.max(0.0)));
        let dx = (click_x - head_x).abs();
        let in_head = dx <= head_half_width;
        let in_body = note.length_beats > 0.0
            && beat >= note.start_beat
            && beat < note.start_beat + note.length_beats;
        if (in_head || in_body) && best.is_none_or(|(best_dx, _)| dx < best_dx) {
            best = Some((dx, *index));
        }
    }
    best.map(|(_, index)| index)
}

/// Paints one notation notehead (ledger lines, filled/hollow head, stem
/// by the middle-line rule, `#` for black keys) at the given pitch and
/// start, exactly as the original inline loop did. `selected` adds the
/// piano roll's bright selection frame around the head.
#[allow(clippy::too_many_arguments)]
fn paint_notation_note(
    scene: &mut vello::Scene,
    context: &CanvasContext,
    bounds: &CanvasBounds,
    geometry: &NotationGeometry,
    pitch: u8,
    start_beat: f64,
    length_beats: f64,
    selected: bool,
) {
    let line_w = geometry.line_w;
    let treble_top = geometry.treble_top;
    let bass_top = geometry.bass_top;
    let x = geometry.x_for_beat(start_beat);
    let steps = diatonic_steps(pitch);
    let on_treble = steps >= 2;
    let y = geometry.y_for_steps(steps);
    let staff_color = themed(context.theme().surface_border, 200);
    // Ledger lines on even diatonic steps beyond each staff.
    let ledger = Stroke::new(1.25);
    let mut line_step = if on_treble { 12 } else { 0 };
    while line_step <= steps {
        let line_y = if on_treble {
            treble_top + (10.0 - line_step as f64) * (line_w / 2.0)
        } else {
            bass_top + (-2.0 - line_step as f64) * (line_w / 2.0)
        };
        scene.stroke(
            &ledger,
            Affine::IDENTITY,
            staff_color,
            None,
            &Line::new((x - 6.0, line_y), (x + 6.0, line_y)),
        );
        line_step += 2;
    }
    let mut line_step = if on_treble { 0 } else { -12 };
    while line_step >= steps {
        let line_y = if on_treble {
            treble_top + (10.0 - line_step as f64) * (line_w / 2.0)
        } else {
            bass_top + (-2.0 - line_step as f64) * (line_w / 2.0)
        };
        scene.stroke(
            &ledger,
            Affine::IDENTITY,
            staff_color,
            None,
            &Line::new((x - 6.0, line_y), (x + 6.0, line_y)),
        );
        line_step -= 2;
    }
    // Notehead: filled for < 1 beat, else hollow; whole notes drop the
    // stem entirely.
    let whole = length_beats >= 4.0;
    let filled = length_beats < 1.0;
    let head_radius = 4.5;
    let note_color = themed(context.theme().text, 235);
    let staff_background = themed(context.theme().background, 255);
    let note_stroke = Stroke::new(1.0);
    let ellipse = vello::kurbo::Ellipse::new(
        (x, y),
        vello::kurbo::Vec2::new(head_radius * 0.72, head_radius),
        0.0,
    );
    if filled {
        scene.fill(Fill::NonZero, Affine::IDENTITY, note_color, None, &ellipse);
    } else {
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            staff_background,
            None,
            &ellipse,
        );
        scene.stroke(&note_stroke, Affine::IDENTITY, note_color, None, &ellipse);
    }
    // Stem direction from the middle line down convention.
    let stem_up = if on_treble { steps < 6 } else { steps >= -6 };
    if !whole {
        let stem_len = 22.0;
        if stem_up {
            scene.stroke(
                &note_stroke,
                Affine::IDENTITY,
                note_color,
                None,
                &Line::new(
                    (x + head_radius * 0.7, y),
                    (x + head_radius * 0.7, y - stem_len),
                ),
            );
        } else {
            scene.stroke(
                &note_stroke,
                Affine::IDENTITY,
                note_color,
                None,
                &Line::new(
                    (x - head_radius * 0.7, y),
                    (x - head_radius * 0.7, y + stem_len),
                ),
            );
        }
    }
    // Accidental marker for black keys (ASCII #). Display-only: the
    // stored pitch was already chromatic before paint.
    if matches!(pitch % 12, 1 | 3 | 6 | 8 | 10) {
        context.draw_text(
            scene,
            bounds,
            "#",
            x - 12.0,
            y - 4.0,
            11.0,
            context.theme().text,
            None,
        );
    }
    if selected {
        scene.stroke(
            &Stroke::new(1.5),
            Affine::IDENTITY,
            themed(context.theme().text, 255),
            None,
            &RoundedRect::new(x - 7.0, y - 6.0, x + 7.0, y + 6.0, 3.0),
        );
    }
}

impl HirariAmeApp {
    /// Grand-staff renderer for the selected MIDI/Instrument track. Two
    /// staves with 4/4 barlines (from the engine's measure-starts list),
    /// diatonic noteheads with ledger lines and stem direction per rule,
    /// hollow heads for half+ notes, accidentals as ASCII `#`. Fontless
    /// glyphs only — no music font is required.
    /// Scene coordinates are absolute window pixels, offset by `bounds`.
    ///
    /// Editing (round-13 F6 score half, bounded v1): notes are the
    /// active piano track's (`piano_track`/`piano_notes`, the same list
    /// the piano roll edits) inside a fixed 64-beat window starting at
    /// beat 0. Clicking a notehead selects it (the shared
    /// `selected_note`/`selected_notes` mirrors, so the piano roll's
    /// Delete/Transpose keyboard paths act on it) and dragging moves it
    /// in pitch and time; clicking empty staff space adds a note at the
    /// snapped beat/pitch. All gestures arm the piano roll's own
    /// `PianoEdit` and commit through `commit_piano_edit` on release —
    /// one undo step per gesture, locked arrange refuses. Not shipped:
    /// ties, beams, voices, lyrics/note resizing, marquee selection and
    /// window scrolling/scales; empty clicks always add the natural
    /// pitch of the clicked staff step.
    pub(in crate::ameui) fn draw_notation(
        &mut self,
        scene: &mut vello::Scene,
        bounds: CanvasBounds,
        context: &CanvasContext,
    ) {
        let x0 = f64::from(bounds.x);
        let y0 = f64::from(bounds.y);
        let width = f64::from(bounds.width);
        let height = f64::from(bounds.height);
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        let geometry = NotationGeometry::new(x0, y0, width, height);
        store_notation_geometry(geometry);
        let px_per_beat = geometry.px_per_beat;
        let treble_top = geometry.treble_top;
        let bass_top = geometry.bass_top;
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            themed(context.theme().background, 255),
            None,
            &Rect::new(x0, y0, x0 + width, y0 + height),
        );
        let track_id = self.piano_track.get();
        let staff_color = themed(context.theme().surface_border, 200);
        let staff_s = Stroke::new(1.25);
        for line in 0..5 {
            let y = treble_top + f64::from(line) * geometry.line_w;
            scene.stroke(
                &staff_s,
                Affine::IDENTITY,
                staff_color,
                None,
                &Line::new((x0, y), (x0 + width, y)),
            );
        }
        for line in 0..5 {
            let y = bass_top + f64::from(line) * geometry.line_w;
            scene.stroke(
                &staff_s,
                Affine::IDENTITY,
                staff_color,
                None,
                &Line::new((x0, y), (x0 + width, y)),
            );
        }
        let bar_color = themed(context.theme().text, 130);
        let bar_s = Stroke::new(1.0);
        for measure in self.measure_starts.get() {
            let beat = f64::from(measure.beat);
            if beat <= 0.0 || beat >= NOTATION_WINDOW_BEATS {
                continue;
            }
            let x = x0 + beat * px_per_beat;
            scene.stroke(
                &bar_s,
                Affine::IDENTITY,
                bar_color,
                None,
                &Line::new((x, treble_top), (x, geometry.treble_bottom())),
            );
        }
        context.draw_text(
            scene,
            &bounds,
            "TREBLE",
            x0 + 3.0,
            treble_top - 11.0,
            10.0,
            context.theme().secondary_text,
            None,
        );
        context.draw_text(
            scene,
            &bounds,
            "BASS",
            x0 + 3.0,
            bass_top - 11.0,
            10.0,
            context.theme().secondary_text,
            None,
        );
        let step = 4.0 / self.arrange_snap_division.get().max(1.0);
        let selected_primary = self.selected_note.get();
        let selected_extras = self.selected_notes.get();
        let notes = self.piano_notes.get();
        for (global_index, note) in notes.iter().enumerate() {
            if note.track_id != track_id {
                continue;
            }
            let beat = f64::from(note.start_beat.max(0.0));
            if beat >= NOTATION_WINDOW_BEATS {
                continue;
            }
            // Same live preview arithmetic as the piano roll's paint
            // and `commit_piano_edit`: a Move drag paints the note at
            // orig+delta until release commits it (copy-drag ghosts
            // the original underneath).
            let mut pitch = note.pitch;
            let mut start_beat = note.start_beat;
            let mut length_beats = note.length_beats;
            if let Some(edit) = &self.piano_edit {
                if edit.note_index == Some(global_index) {
                    match edit.kind {
                        PianoEditKind::Move => {
                            start_beat = (edit.orig_start + edit.delta_beats).max(0.0);
                            pitch = (i32::from(edit.orig_pitch) + edit.delta_pitches)
                                .clamp(0, 127) as u8;
                        }
                        PianoEditKind::Resize => {
                            length_beats = (edit.orig_length + edit.delta_beats).max(step);
                        }
                        PianoEditKind::Add => {}
                    }
                    if edit.copy && matches!(edit.kind, PianoEditKind::Move) {
                        paint_notation_note(
                            scene,
                            context,
                            &bounds,
                            &geometry,
                            edit.orig_pitch,
                            f64::from(edit.orig_start.max(0.0)),
                            f64::from(length_beats),
                            false,
                        );
                    }
                } else if let Some((_, other_pitch, other_start)) = edit
                    .others
                    .iter()
                    .find(|(index, _, _)| *index == global_index)
                    .copied()
                {
                    if matches!(edit.kind, PianoEditKind::Move) {
                        if edit.copy {
                            paint_notation_note(
                                scene,
                                context,
                                &bounds,
                                &geometry,
                                other_pitch,
                                f64::from(other_start.max(0.0)),
                                f64::from(length_beats),
                                false,
                            );
                        }
                        start_beat = (other_start + edit.delta_beats).max(0.0);
                        pitch =
                            (i32::from(other_pitch) + edit.delta_pitches).clamp(0, 127) as u8;
                    }
                }
            }
            let selected =
                selected_primary == Some(global_index) || selected_extras.contains(&global_index);
            paint_notation_note(
                scene,
                context,
                &bounds,
                &geometry,
                pitch,
                f64::from(start_beat.max(0.0)),
                f64::from(length_beats),
                selected,
            );
        }
        // Add-drag preview: the in-flight note the commit will push,
        // snapped and lengthened exactly like `commit_piano_edit`.
        if let Some(edit) = &self.piano_edit {
            if matches!(edit.kind, PianoEditKind::Add) {
                let start = (edit.orig_start / step).round() * step;
                paint_notation_note(
                    scene,
                    context,
                    &bounds,
                    &geometry,
                    edit.orig_pitch,
                    f64::from(start.max(0.0)),
                    f64::from(edit.delta_beats.max(step)),
                    false,
                );
            }
        }
    }

    /// Notation gestures, mirroring `on_piano_pointer` arm for arm but
    /// resolved through [`NotationGeometry`]: press a notehead to select
    /// and drag-move it (pitch follows staff steps, snapped time like
    /// the roll), press empty staff space to add a note (the roll's
    /// default: velocity 100, length one snap step, extended by dragging
    /// right), Shift-click toggles the shared multi-selection. Release
    /// commits through the roll's own `commit_piano_edit` — one undo
    /// step, selection cleared by that committer like the roll — except
    /// a no-delta press, which keeps the click's selection so Delete can
    /// act on it. The arrange lock allows selection only and refuses
    /// moves/adds with status feedback, as on the roll.
    pub(in crate::ameui) fn on_notation_pointer(&mut self, event: CanvasPointerEvent) -> bool {
        let track_id = self.piano_track.get();
        let geometry = notation_geometry_snapshot()
            .unwrap_or_else(|| NotationGeometry::new(0.0, 0.0, 640.0, 260.0));
        // Edits and previews must redraw: bump the dirty generation and
        // the piano scene revision in lockstep, exactly like
        // `on_piano_pointer` (the notation canvas subscribes to the
        // same revision).
        self.dirty_piano
            .set((track_id, self.dirty_piano.get().1.wrapping_add(1)));
        self.piano_scene_revision
            .set(self.piano_scene_revision.get().wrapping_add(1));
        match event.phase {
            CanvasPointerPhase::Enter | CanvasPointerPhase::Leave => false,
            CanvasPointerPhase::Down => {
                let notes = self.piano_notes.get();
                let visible: Vec<(usize, PianoNote)> = notes
                    .iter()
                    .enumerate()
                    .filter(|(_, note)| {
                        note.track_id == track_id
                            && f64::from(note.start_beat.max(0.0)) < NOTATION_WINDOW_BEATS
                    })
                    .map(|(index, note)| (index, note.clone()))
                    .collect();
                match notation_note_at(&geometry, &visible, event.x, event.y) {
                    Some(global_index) => {
                        let Some(note) = notes.get(global_index).cloned() else {
                            return false;
                        };
                        // Effective multi-selection: primary + Shift extras.
                        let mut effective = self.selected_notes.get();
                        if let Some(primary) = self.selected_note.get() {
                            if !effective.contains(&primary) {
                                effective.push(primary);
                            }
                        }
                        effective.sort_unstable();
                        if event.modifiers.shift {
                            // Shift-click toggles this note in the
                            // selection and never arms a drag edit.
                            if effective.contains(&global_index) {
                                effective.retain(|index| *index != global_index);
                            } else {
                                effective.push(global_index);
                            }
                            effective.sort_unstable();
                            effective.dedup();
                            let primary = if effective.contains(&global_index) {
                                Some(global_index)
                            } else {
                                effective.first().copied()
                            };
                            self.selected_notes.set(effective);
                            self.selected_note.set(primary);
                            return true;
                        }
                        // A press on a note inside a multi-selection
                        // drags the whole group; any other press resets
                        // to single.
                        let group_drag =
                            effective.len() > 1 && effective.contains(&global_index);
                        if !group_drag {
                            self.selected_notes.set(Vec::new());
                        }
                        self.selected_note.set(Some(global_index));
                        if self.arrange_locked.get() {
                            self.status.set("NOTATION: ARRANGE LOCKED".to_owned());
                            return true;
                        }
                        let copy_drag = event.modifiers.control || event.modifiers.super_key;
                        let others = if group_drag {
                            effective
                                .iter()
                                .filter(|index| **index != global_index)
                                .filter_map(|index| {
                                    notes
                                        .get(*index)
                                        .map(|other| (*index, other.pitch, other.start_beat))
                                })
                                .collect()
                        } else {
                            Vec::new()
                        };
                        // Notation has no note-width resize (heads are
                        // points, not bars): a press anywhere on the
                        // head arms a Move, never a Resize.
                        self.piano_edit = Some(PianoEdit {
                            kind: PianoEditKind::Move,
                            note_index: Some(global_index),
                            down_x: event.x,
                            down_y: event.y,
                            orig_pitch: note.pitch,
                            orig_start: note.start_beat,
                            orig_length: note.length_beats,
                            delta_beats: 0.0,
                            delta_pitches: 0,
                            copy: copy_drag,
                            others,
                        });
                        true
                    }
                    None => {
                        if event.modifiers.shift {
                            // No marquee on the notation canvas in v1:
                            // a Shift press on empty space arms nothing
                            // (and must not accidentally add a note).
                            return true;
                        }
                        if self.arrange_locked.get() {
                            self.status.set("NOTATION: ARRANGE LOCKED".to_owned());
                            return true;
                        }
                        if track_id == 0 {
                            self.status.set("NOTATION: NO TRACK SELECTED".to_owned());
                            return true;
                        }
                        self.selected_notes.set(Vec::new());
                        let step = 4.0 / self.arrange_snap_division.get().max(1.0);
                        let beat = geometry
                            .beat_at_local_x(event.x)
                            .min((NOTATION_WINDOW_BEATS as f32 - step).max(0.0));
                        self.piano_edit = Some(PianoEdit {
                            kind: PianoEditKind::Add,
                            note_index: None,
                            down_x: event.x,
                            down_y: event.y,
                            orig_pitch: geometry.pitch_at_local_y(event.y),
                            orig_start: beat,
                            orig_length: 0.0,
                            delta_beats: 0.0,
                            delta_pitches: 0,
                            copy: false,
                            others: Vec::new(),
                        });
                        true
                    }
                }
            }
            CanvasPointerPhase::Moved => {
                let Some(edit) = self.piano_edit.as_mut() else {
                    return false;
                };
                let step = 4.0 / self.arrange_snap_division.get().max(1.0);
                let raw_beats = if geometry.px_per_beat > 0.0 {
                    ((event.x - edit.down_x) / geometry.px_per_beat) as f32
                } else {
                    0.0
                };
                edit.delta_beats = (raw_beats / step).round() * step;
                // Pitch delta through the staff-step mapping, not
                // pixels-per-semitone: the natural pitch of the current
                // row minus the natural pitch of the press row, added
                // to the note's own chromatic pitch at commit. A white
                // key source therefore lands on the destination row's
                // natural; a sharp source keeps its sharp offset.
                let down_pitch = i32::from(geometry.pitch_at_local_y(edit.down_y));
                edit.delta_pitches =
                    i32::from(geometry.pitch_at_local_y(event.y)) - down_pitch;
                true
            }
            CanvasPointerPhase::Up => {
                // A no-delta press is a click-select: discard the armed
                // edit without committing (a commit would clear the
                // selection the click just made), so the shared
                // selection mirrors survive for Delete. Real drags and
                // adds (and copy clicks) commit through the piano
                // roll's committer as one undo step.
                let click_select = self.piano_edit.as_ref().is_some_and(|edit| {
                    matches!(edit.kind, PianoEditKind::Move)
                        && !edit.copy
                        && edit.delta_beats == 0.0
                        && edit.delta_pitches == 0
                });
                if click_select {
                    self.piano_edit = None;
                } else if self.piano_edit.is_some() {
                    self.commit_piano_edit();
                }
                true
            }
            CanvasPointerPhase::Cancelled => {
                self.piano_edit = None;
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_geometry() -> NotationGeometry {
        // 640px over the 64-beat window = 10px per beat, at the origin.
        NotationGeometry::new(0.0, 0.0, 640.0, 260.0)
    }

    fn test_note(pitch: u8, start_beat: f32, length_beats: f32) -> PianoNote {
        PianoNote {
            track_id: 1,
            region_id: 0,
            pitch,
            midi_channel: 0,
            articulation: 0,
            velocity: 100,
            start_beat,
            length_beats,
            lyric: String::new(),
            phoneme: String::new(),
            pitch_curve_cents: Vec::new(),
            vibrato_depth_cents: 0,
            vibrato_rate_millihz: 5_000,
            portamento_samples: 0,
            probability: 100,
            repeat_count: 1,
        }
    }

    #[test]
    fn pitch_rows_round_trip_at_staff_positions() {
        // Non-zero origin proves the local/absolute conversion.
        let geometry = NotationGeometry::new(100.0, 50.0, 640.0, 260.0);
        // Every natural pitch in both staves (bass G2..B3, the C4/D4
        // ledger space above it, treble E4..F5) round-trips through its
        // painted row back to itself.
        for pitch in [
            43u8, 45, 47, 48, 50, 52, 53, 55, 57, 59, 60, 62, 64, 65, 67, 69, 71, 72, 74, 76, 77,
        ] {
            let local_y = geometry.y_for_pitch(pitch) - geometry.y0;
            assert_eq!(
                geometry.pitch_at_local_y(local_y),
                pitch,
                "natural pitch {pitch} must round-trip through its staff row"
            );
        }
        // The painted rows the round-trip stands on (treble_top = 50 +
        // 260*0.4 - 24 = 130): E4 bottom line, F5 top line, A3 bass top
        // line, G2 bass bottom line.
        assert_eq!(geometry.y_for_pitch(64), 130.0 + 24.0);
        assert_eq!(geometry.y_for_pitch(77), 130.0);
        assert_eq!(geometry.y_for_pitch(57), 50.0 + 260.0 * 0.9 - 24.0);
        assert_eq!(geometry.y_for_pitch(43), 50.0 + 260.0 * 0.9);
    }

    #[test]
    fn black_keys_share_the_natural_row_below() {
        let geometry = test_geometry();
        // Stored pitch is chromatic, the row is diatonic: C#4 paints on
        // C4's row (the `#` glyph is the only difference), and an empty
        // click on that row therefore adds the natural C4.
        assert_eq!(geometry.y_for_pitch(61), geometry.y_for_pitch(60));
        assert_eq!(geometry.y_for_pitch(63), geometry.y_for_pitch(62));
        assert_eq!(
            geometry.pitch_at_local_y(geometry.y_for_pitch(61) - geometry.y0),
            60
        );
        for pitch in [60u8, 72, 48] {
            assert_eq!(natural_pitch_for_steps(diatonic_steps(pitch)), pitch);
        }
    }

    #[test]
    fn beat_and_pitch_inverses_clamp_at_the_window_edges() {
        let geometry = test_geometry();
        for beat in [0.0f64, 1.5, 32.0, 63.0] {
            let local_x = geometry.x_for_beat(beat) - geometry.x0;
            assert!(
                (f64::from(geometry.beat_at_local_x(local_x)) - beat).abs() < 1.0e-9,
                "beat {beat} must round-trip"
            );
        }
        assert_eq!(geometry.pitch_at_local_y(-1000.0), 127);
        assert_eq!(geometry.pitch_at_local_y(1000.0), 0);
    }

    #[test]
    fn hit_test_finds_heads_and_bodies_but_not_neighboring_rows() {
        let geometry = test_geometry();
        let visible = vec![(7usize, test_note(64, 4.0, 1.0))];
        let head = (
            geometry.x_for_beat(4.0) - geometry.x0,
            geometry.y_for_pitch(64) - geometry.y0,
        );
        assert_eq!(notation_note_at(&geometry, &visible, head.0, head.1), Some(7));
        // Just left of the head still grabs it (painted-head tolerance).
        assert_eq!(
            notation_note_at(&geometry, &visible, head.0 - 5.0, head.1),
            Some(7)
        );
        // Inside the body's span on the same row.
        assert_eq!(
            notation_note_at(&geometry, &visible, head.0 + 5.0, head.1),
            Some(7)
        );
        // The next staff step up at the same beat is empty staff space
        // (a chord tone can be added there), not this note.
        let f_row = geometry.y_for_pitch(65) - geometry.y0;
        assert_eq!(notation_note_at(&geometry, &visible, head.0, f_row), None);
        // Same row, well past the note and its head: empty.
        assert_eq!(
            notation_note_at(&geometry, &visible, head.0 + 100.0, head.1),
            None
        );
    }

    fn pointer(phase: CanvasPointerPhase, x: f64, y: f64) -> CanvasPointerEvent {
        CanvasPointerEvent {
            phase,
            kind: ame_ui::app::CanvasPointerKind::Mouse,
            pointer_id: None,
            x,
            y,
            button: Some(ame_ui::event::PointerButton::Primary),
            pressure: None,
            tilt: None,
            coalesced_samples: Vec::new(),
            modifiers: Default::default(),
            click_count: 1,
            space_pressed: false,
            delta_x: 0.0,
            delta_y: 0.0,
            locked: false,
        }
    }

    /// App on the MIDI screen with one instrument track holding a single
    /// E4 (pitch 64) quarter note at beat 4, and the notation geometry
    /// stashed as a 640x260 paint at the origin would leave it.
    fn app_with_one_note() -> (HirariAmeApp, std::rc::Rc<HirariCore>, u32) {
        let context = StateContext::default();
        let app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline core must exist");
        let track = core.add_instrument_track();
        assert_ne!(track, 0);
        let start = core.beats_to_samples(4.0);
        let end = core.beats_to_samples(5.0);
        core.set_midi_note(track, 64, 100, start, end - start);
        app.workspace_screen.set("MIDI".to_owned());
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        assert_eq!(app.piano_notes.get().len(), 1);
        // Leak the context so the app's states outlive this helper (the
        // keyboard-shortcut tests' precedent).
        std::mem::forget(context);
        store_notation_geometry(test_geometry());
        (app, core, track)
    }

    fn head_at(geometry: &NotationGeometry, pitch: u8, beat: f64) -> (f64, f64) {
        (
            geometry.x_for_beat(beat) - geometry.x0,
            geometry.y_for_pitch(pitch) - geometry.y0,
        )
    }

    fn core_notes(core: &HirariCore, track: u32) -> Vec<PianoNote> {
        parse_midi_notes(&core.midi_notes_json(), |samples| {
            core.samples_to_beats(samples)
        })
        .into_iter()
        .filter(|note| note.track_id == track)
        .collect()
    }

    #[test]
    fn click_selects_note_and_delete_key_removes_it() {
        let (mut app, core, track) = app_with_one_note();
        let geometry = test_geometry();
        let (hx, hy) = head_at(&geometry, 64, 4.0);

        // A secondary press never engages the notation gestures.
        let mut secondary = pointer(CanvasPointerPhase::Down, hx, hy);
        secondary.button = Some(ame_ui::event::PointerButton::Secondary);
        assert!(!app.on_canvas_pointer_event("notation", secondary));
        assert!(app.piano_edit.is_none());

        // Plain click: press selects, release keeps the selection (no
        // commit on a no-delta press) and leaves the core untouched.
        assert!(app.on_canvas_pointer_event(
            "notation",
            pointer(CanvasPointerPhase::Down, hx, hy)
        ));
        assert_eq!(app.selected_note.get(), app.piano_notes.get().iter().position(|note| note.pitch == 64));
        assert!(app.on_canvas_pointer_event(
            "notation",
            pointer(CanvasPointerPhase::Up, hx, hy)
        ));
        assert!(app.piano_edit.is_none());
        let selected = app.selected_note.get();
        assert!(selected.is_some(), "click must leave the note selected");
        assert_eq!(core_notes(&core, track).len(), 1, "a click commits nothing");

        // The MIDI screen's Delete shortcut (the piano roll's keyboard
        // path, shared via the selection mirrors) removes it.
        assert!(<HirariAmeApp as ame_ui::app::App>::on_shortcut(
            &mut app,
            "Named(Delete)",
            KeyModifiers::default()
        ));
        assert!(core_notes(&core, track).is_empty(), "Delete must remove the notation-selected note from the core");
        assert_eq!(app.selected_note.get(), None);
        assert!(app.status.get().contains("DELETED"));
    }

    #[test]
    fn drag_moves_pitch_and_time_in_one_undo_step() {
        let (mut app, core, track) = app_with_one_note();
        let geometry = test_geometry();
        let (hx, hy) = head_at(&geometry, 64, 4.0);
        let (tx, ty) = head_at(&geometry, 65, 6.0);

        assert!(app.on_canvas_pointer_event(
            "notation",
            pointer(CanvasPointerPhase::Down, hx, hy)
        ));
        assert!(app.on_canvas_pointer_event(
            "notation",
            pointer(CanvasPointerPhase::Moved, tx, ty)
        ));
        let before = core_notes(&core, track);
        assert_eq!(before.len(), 1);
        assert_eq!(before[0].pitch, 64, "the drag previews; the core moves on release only");
        assert!(app.on_canvas_pointer_event(
            "notation",
            pointer(CanvasPointerPhase::Up, tx, ty)
        ));

        let after = core_notes(&core, track);
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].pitch, 65, "dragging E4 up one staff step lands on F4");
        assert!((after[0].start_beat - 6.0).abs() < 0.001);
        assert!((after[0].length_beats - 1.0).abs() < 0.001, "a move keeps the length");

        core.undo();
        let undone = core_notes(&core, track);
        assert_eq!(undone.len(), 1);
        assert_eq!(undone[0].pitch, 64, "one undo restores the pre-drag note");
        assert!((undone[0].start_beat - 4.0).abs() < 0.001);
    }

    #[test]
    fn empty_click_adds_snapped_note_and_drag_sets_length() {
        let (mut app, core, track) = app_with_one_note();
        let geometry = test_geometry();

        // Click at beat 8.1 on the G4 row: the commit snaps the start
        // to the division (16th -> 8.0) and the click's default length
        // is one snap step (0.25), the piano roll's Add default.
        let (ax, ay) = head_at(&geometry, 67, 8.1);
        assert!(app.on_canvas_pointer_event(
            "notation",
            pointer(CanvasPointerPhase::Down, ax, ay)
        ));
        assert!(app.on_canvas_pointer_event(
            "notation",
            pointer(CanvasPointerPhase::Up, ax, ay)
        ));
        let notes = core_notes(&core, track);
        assert_eq!(notes.len(), 2, "the added note must reach the core: {notes:?}");
        let added = notes.iter().find(|note| note.pitch == 67).expect("G4 added");
        assert!((added.start_beat - 8.0).abs() < 0.001, "start snaps to the division");
        assert!((added.length_beats - 0.25).abs() < 0.001, "click length is one snap step");
        assert_eq!(added.velocity, 100);
        core.undo();
        assert_eq!(core_notes(&core, track).len(), 1, "the add is one undo step");
        // Resync the mirrored note list the undo bypassed, so the next
        // press hit-tests against the undone state.
        app.refresh_arrange_state(&core);

        // Press-and-drag right extends the added note's length.
        let (bx, by) = head_at(&geometry, 67, 8.0);
        let (cx, _cy) = head_at(&geometry, 67, 9.0);
        assert!(app.on_canvas_pointer_event(
            "notation",
            pointer(CanvasPointerPhase::Down, bx, by)
        ));
        assert!(app.on_canvas_pointer_event(
            "notation",
            pointer(CanvasPointerPhase::Moved, cx, by)
        ));
        assert!(app.on_canvas_pointer_event(
            "notation",
            pointer(CanvasPointerPhase::Up, cx, by)
        ));
        let notes = core_notes(&core, track);
        let added = notes.iter().find(|note| note.pitch == 67).expect("G4 drag-added");
        assert!((added.start_beat - 8.0).abs() < 0.001);
        assert!((added.length_beats - 1.0).abs() < 0.001, "dragging right sets the length");
    }

    #[test]
    fn locked_arrange_refuses_move_and_add_but_allows_selection() {
        let (mut app, core, track) = app_with_one_note();
        app.arrange_locked.set(true);
        let geometry = test_geometry();
        let (hx, hy) = head_at(&geometry, 64, 4.0);

        // Pressing the note selects it but arms no edit.
        assert!(app.on_canvas_pointer_event(
            "notation",
            pointer(CanvasPointerPhase::Down, hx, hy)
        ));
        assert!(app.selected_note.get().is_some(), "locked press still selects");
        assert!(app.piano_edit.is_none(), "locked press arms no move");
        assert!(app.status.get().contains("LOCKED"));
        assert!(app.on_canvas_pointer_event(
            "notation",
            pointer(CanvasPointerPhase::Up, hx, hy)
        ));

        // Pressing empty space adds nothing.
        let (ax, ay) = head_at(&geometry, 67, 8.0);
        assert!(app.on_canvas_pointer_event(
            "notation",
            pointer(CanvasPointerPhase::Down, ax, ay)
        ));
        assert!(app.piano_edit.is_none(), "locked empty press arms no add");
        assert!(app.status.get().contains("LOCKED"));
        assert!(app.on_canvas_pointer_event(
            "notation",
            pointer(CanvasPointerPhase::Up, ax, ay)
        ));

        let notes = core_notes(&core, track);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].pitch, 64);
        assert!((notes[0].start_beat - 4.0).abs() < 0.001);
    }
}
