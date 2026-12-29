use crate::ameui::*;
use crate::ui_shared::arrange_model::midi_pitch_label;
use ame_ui::event::KeyModifiers;

/// Step-input mode (Cubase parity): clicked note keys or the QWERTY
/// row A W S E D F T G Y H U J K insert a note at the playhead on the
/// edited MIDI track, then advance the playhead by the current snap
/// grid. Session-only editor state like ghost notes / advanced tools.
thread_local! {
    static PIANO_STEP_INPUT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static PIANO_STEP_OCTAVE: std::cell::Cell<i32> = const { std::cell::Cell::new(4) };
}

pub(in crate::ameui) fn piano_step_input_enabled() -> bool {
    PIANO_STEP_INPUT.with(|cell| cell.get())
}

pub(in crate::ameui) fn toggle_piano_step_input() -> bool {
    PIANO_STEP_INPUT.with(|cell| {
        let next = !cell.get();
        cell.set(next);
        next
    })
}

pub(in crate::ameui) fn set_piano_step_input(enabled: bool) {
    PIANO_STEP_INPUT.with(|cell| cell.set(enabled));
}

pub(in crate::ameui) fn piano_step_input_octave() -> i32 {
    PIANO_STEP_OCTAVE.with(|cell| cell.get())
}

pub(in crate::ameui) fn set_piano_step_input_octave(octave: i32) {
    PIANO_STEP_OCTAVE.with(|cell| cell.set(octave.clamp(0, 8)));
}

pub(in crate::ameui) fn step_piano_input_octave(delta: i32) -> i32 {
    PIANO_STEP_OCTAVE.with(|cell| {
        let next = (cell.get() + delta).clamp(0, 8);
        cell.set(next);
        next
    })
}

/// QWERTY piano key -> semitone offset from the octave's C. Matches
/// single letters only (so "Named(Space)" and friends pass through).
pub(in crate::ameui) fn piano_step_input_key_offset(key: &str) -> Option<u8> {
    let mut chars = key.chars();
    let ch = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    match ch.to_ascii_lowercase() {
        'a' => Some(0),
        'w' => Some(1),
        's' => Some(2),
        'e' => Some(3),
        'd' => Some(4),
        'f' => Some(5),
        't' => Some(6),
        'g' => Some(7),
        'y' => Some(8),
        'h' => Some(9),
        'u' => Some(10),
        'j' => Some(11),
        'k' => Some(12),
        _ => None,
    }
}

/// Base MIDI pitch of a step-input octave (octave 4 => C4 = 60).
fn piano_step_octave_base(octave: i32) -> u8 {
    ((octave.clamp(0, 8) + 1) * 12).min(127) as u8
}

/// Whether a key press belongs to the keyboard step-input mapping.
fn piano_step_key_consumed(key: &str, modifiers: KeyModifiers) -> Option<u8> {
    if modifiers.control || modifiers.super_key || modifiers.alt || modifiers.shift {
        return None;
    }
    let offset = piano_step_input_key_offset(key)?;
    let pitch = i32::from(piano_step_octave_base(piano_step_input_octave())) + i32::from(offset);
    (0..=127).contains(&pitch).then_some(pitch as u8)
}

/// A fresh note for step entry: default velocity, no ornament flags,
/// length equal to the step grid value.
fn piano_step_note(track_id: u32, pitch: u8, start_beat: f64, step: f64) -> PianoNote {
    PianoNote {
        track_id,
        region_id: 0,
        pitch,
        midi_channel: 0,
        articulation: 0,
        velocity: PIANO_DEFAULT_VELOCITY,
        start_beat: start_beat as f32,
        length_beats: step as f32,
        lyric: String::new(),
        phoneme: String::new(),
        pitch_curve_cents: Vec::new(),
        vibrato_depth_cents: 0,
        vibrato_rate_millihz: 5_000,
        portamento_samples: 0,
        probability: 100,
        repeat_count: 1,
        take_id: 0,
        voice: 0,
        grace: false,
        muted: false,
        stem_up: None,
        fermata: false,
        volta: 0,
        slur_start: false,
        slur_end: false,
        hairpin: 0,
        breath: false,
        ottava: 0,
        ornament: 0,
        arpeggio: false,
        tremolo: 0,
        gliss_start: false,
        gliss_end: false,
        cue: false,
        harmonic: false,
        fingering: 0,
        let_ring: false,
        slash_head: false,
        string_number: 0,
        parenthesized: false,
        note_expression: Vec::new(),
    }
}

/// The step size for a snap division (4 = quarter note): the same
/// `4 / division` grid used by Q-SEL and the quantize tools.
fn piano_step_beats(snap_division: f32) -> f64 {
    let division = f64::from(if snap_division.is_finite() {
        snap_division.max(1.0)
    } else {
        1.0
    });
    4.0 / division
}

/// Rounds a playhead position onto the step grid (never below zero).
fn piano_step_start(playhead: f64, step: f64) -> f64 {
    if !playhead.is_finite() || !step.is_finite() || step <= 0.0 {
        return 0.0;
    }
    ((playhead.max(0.0) / step).round() * step).max(0.0)
}

#[allow(clippy::too_many_arguments)]
fn step_insert_note(
    core: &Option<std::rc::Rc<HirariCore>>,
    notes_state: &State<Vec<PianoNote>>,
    playhead: &State<f64>,
    snap: &State<f32>,
    locked: &State<bool>,
    track: &State<u32>,
    selected_note: &State<Option<usize>>,
    selected_notes: &State<Vec<usize>>,
    feedback: &State<Option<String>>,
    status: &State<String>,
    pitch: u8,
) -> bool {
    if locked.get() {
        status.set("STEP INPUT: ARRANGE LOCKED".to_owned());
        return false;
    }
    let track_id = track.get();
    if track_id == 0 {
        status.set("STEP INPUT: NO TRACK".to_owned());
        return false;
    }
    if pitch > 127 {
        return false;
    }
    let Some(core) = core else {
        status.set("STEP INPUT FAILED".to_owned());
        return false;
    };
    let step = piano_step_beats(snap.get());
    let start = piano_step_start(playhead.get(), step);
    let next = start + step;
    let note = piano_step_note(track_id, pitch, start, step);
    let mut notes = notes_state.get();
    notes.push(note);
    if !super::super::replace_notes(core, notes_state, notes, Some(feedback)) {
        status.set("STEP INPUT FAILED".to_owned());
        return false;
    }
    let index = notes_state.get().iter().position(|note| {
        note.track_id == track_id
            && note.pitch == pitch
            && (f64::from(note.start_beat) - start).abs() < 1.0e-3
    });
    selected_note.set(index);
    selected_notes.set(Vec::new());
    playhead.set(next);
    core.set_playhead(core.beats_to_samples(next));
    status.set(format!(
        "STEP IN {} @ {:.2} → {:.2}",
        midi_pitch_label(pitch),
        start,
        next
    ));
    true
}

impl HirariAmeApp {
    /// Inserts one step-input note at the playhead pitch and advances.
    pub(in crate::ameui) fn piano_step_insert_note(&self, pitch: u8) -> bool {
        let ok = step_insert_note(
            &self.core,
            &self.piano_notes,
            &self.playhead_beats,
            &self.arrange_snap_division,
            &self.arrange_locked,
            &self.piano_track,
            &self.selected_note,
            &self.selected_notes,
            &self.transport_feedback,
            &self.status,
            pitch,
        );
        if ok {
            let track_id = self.piano_track.get();
            self.dirty_piano
                .set((track_id, self.dirty_piano.get().1.wrapping_add(1)));
            self.piano_scene_revision
                .set(self.piano_scene_revision.get().wrapping_add(1));
        }
        ok
    }

    /// QWERTY / on-screen step input key: consumes mapped letters while
    /// step mode is active in the MIDI editor, otherwise leaves the key
    /// to the regular shortcut table.
    pub(in crate::ameui) fn piano_step_input_key(
        &self,
        key: &str,
        modifiers: KeyModifiers,
    ) -> bool {
        if !piano_step_input_enabled()
            || self.workspace_screen.get() != "MIDI"
            || self.show_spotlight.get()
            || self.close_confirm.get()
        {
            return false;
        }
        let Some(pitch) = piano_step_key_consumed(key, modifiers) else {
            return false;
        };
        let _ = self.piano_step_insert_note(pitch);
        true
    }

    /// EDIT-group toggle for step input mode.
    pub(in crate::ameui) fn piano_step_input_toggle_button(&self) -> View {
        let enabled = piano_step_input_enabled();
        let label = if enabled { "STEP ON" } else { "STEP IN" };
        let status = self.status.clone();
        let button = ButtonView::new(label)
            .action_id("piano.step_input.toggle")
            .content(View::Text(label.to_owned()).font_size(11))
            .tooltip(
                "Step input: click notes below or press A W S E D F T G Y H U J K to enter a note at the playhead and advance",
            )
            .on_press(move |_| {
                let next = toggle_piano_step_input();
                status.set(if next {
                    "STEP INPUT ON".to_owned()
                } else {
                    "STEP INPUT OFF".to_owned()
                });
            });
        if enabled {
            button.primary().into()
        } else {
            button.secondary().into()
        }
    }

    /// Step-input strip shown under the piano tools while active: octave
    /// cyclers, REST and the current octave's twelve note keys.
    pub(in crate::ameui) fn piano_step_input_toolbar(&self) -> Option<View> {
        if !piano_step_input_enabled() {
            return None;
        }
        fn key_button(label: String, width: u32) -> ame_ui::view::ButtonView {
            ButtonView::new(label.clone())
                .content(
                    View::Center(vec![View::Text(label).font_size(10)])
                        .frame(Some(width), Some(22)),
                )
                .secondary()
        }
        let octave = piano_step_input_octave();
        let status = self.status.clone();
        let down_status = status.clone();
        let oct_down = key_button("OCT-".to_owned(), 52)
            .action_id("piano.step_input.octave_down")
            .tooltip("Step input octave down")
            .on_press(move |_| {
                let oct = step_piano_input_octave(-1);
                down_status.set(format!("STEP OCTAVE {oct}"));
            });
        let up_status = status.clone();
        let oct_up = key_button("OCT+".to_owned(), 52)
            .action_id("piano.step_input.octave_up")
            .tooltip("Step input octave up")
            .on_press(move |_| {
                let oct = step_piano_input_octave(1);
                up_status.set(format!("STEP OCTAVE {oct}"));
            });
        let rest_core = self.core.clone();
        let rest_playhead = self.playhead_beats.clone();
        let rest_snap = self.arrange_snap_division.clone();
        let rest_status = status.clone();
        let reset_button = key_button("REST".to_owned(), 48)
            .action_id("piano.step_input.rest")
            .tooltip("Advance the playhead one step without inserting a note")
            .on_press(move |_| {
                let step = piano_step_beats(rest_snap.get());
                let start = piano_step_start(rest_playhead.get(), step);
                let next = start + step;
                rest_playhead.set(next);
                if let Some(core) = &rest_core {
                    core.set_playhead(core.beats_to_samples(next));
                }
                rest_status.set(format!("STEP REST → {next:.2}"));
            });
        let base = piano_step_octave_base(octave);
        let mut children: Vec<View> = vec![
            View::Caption(format!("STEP IN · OCT {octave}")),
            oct_down.into(),
            oct_up.into(),
            reset_button.into(),
        ];
        for offset in 0..12u8 {
            let pitch = base.saturating_add(offset);
            if pitch > 127 {
                break;
            }
            let label = midi_pitch_label(pitch);
            let core = self.core.clone();
            let notes = self.piano_notes.clone();
            let playhead = self.playhead_beats.clone();
            let snap = self.arrange_snap_division.clone();
            let locked = self.arrange_locked.clone();
            let track = self.piano_track.clone();
            let selected_note = self.selected_note.clone();
            let selected_notes = self.selected_notes.clone();
            let feedback = self.transport_feedback.clone();
            let button_status = status.clone();
            let button = key_button(label, 34)
                .action_id(format!("piano.step_input.note.{pitch}"))
                .on_press(move |_| {
                    let _ = step_insert_note(
                        &core,
                        &notes,
                        &playhead,
                        &snap,
                        &locked,
                        &track,
                        &selected_note,
                        &selected_notes,
                        &feedback,
                        &button_status,
                        pitch,
                    );
                });
            children.push(button.into());
        }
        Some(View::wrap(10, 4, children))
    }
}

#[cfg(test)]
mod piano_step_input_tests {
    use super::*;

    #[test]
    fn step_input_key_offsets_cover_qwerty_piano_row() {
        for (key, offset) in [
            ("a", 0),
            ("W", 1),
            ("s", 2),
            ("e", 3),
            ("d", 4),
            ("f", 5),
            ("t", 6),
            ("g", 7),
            ("y", 8),
            ("h", 9),
            ("u", 10),
            ("j", 11),
            ("k", 12),
        ] {
            assert_eq!(piano_step_input_key_offset(key), Some(offset), "{key}");
        }
        assert_eq!(piano_step_input_key_offset("z"), None);
        assert_eq!(piano_step_input_key_offset("Named(Space)"), None);
        assert_eq!(piano_step_input_key_offset(""), None);
    }

    #[test]
    fn step_grid_and_start_follow_snap_division() {
        assert!((piano_step_beats(4.0) - 1.0).abs() < 1.0e-9);
        assert!((piano_step_beats(16.0) - 0.25).abs() < 1.0e-9);
        assert!((piano_step_beats(0.0) - 4.0).abs() < 1.0e-9);
        assert_eq!(piano_step_start(0.0, 0.25), 0.0);
        assert_eq!(piano_step_start(1.12, 0.25), 1.0);
        assert_eq!(piano_step_start(-3.0, 0.25), 0.0);
        assert_eq!(piano_step_start(f64::NAN, 0.25), 0.0);
    }

    #[test]
    fn octave_cycler_clamps_to_midi_range() {
        set_piano_step_input(false);
        PIANO_STEP_OCTAVE.with(|cell| cell.set(4));
        assert_eq!(piano_step_octave_base(4), 60);
        assert_eq!(piano_step_octave_base(0), 12);
        assert_eq!(piano_step_octave_base(8), 108);
        assert_eq!(step_piano_input_octave(100), 8);
        assert_eq!(step_piano_input_octave(-100), 0);
        PIANO_STEP_OCTAVE.with(|cell| cell.set(4));
    }
}
