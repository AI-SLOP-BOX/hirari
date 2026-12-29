use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use ame_ui::app::{
    App, CanvasAccessibilityItem, CanvasBounds, CanvasContext, CanvasGestureEvent,
    CanvasGestureKind, CanvasItemRole, CanvasPointerEvent, CanvasPointerPhase, CanvasScrollEvent,
    CanvasTextVAlign, State, StateContext, Viewport, WindowConfig,
};
use ame_ui::event::{AmeEvent, KeyModifiers};
use ame_ui::platform::{DialogOutcome, FileDialogHandle};
use ame_ui::theme::Theme;
use ame_ui::view::{
    ButtonView as NativeButtonView, CheckboxView, SelectOption, SelectView, SliderView,
    TextFieldView, TimelineMarker, TimelineView, View, ViewTree,
};
use ame_ui::CanvasTexture;
use hirari_core_bridge::HirariCore;
use vello::kurbo::{Affine, Circle, Line, Rect, RoundedRect, Stroke};
use vello::peniko::{Color, Fill};
use vello::wgpu;

use crate::ui_shared::arrange_model::ArrangeSection;
use crate::ui_shared::arrange_model::{
    arrange_canvas_geometry, arrangement_measure_starts, arrangement_timeline_end, clip_at,
    clip_fade_handle_at, clip_gain_handle_at, clip_gain_line_y, cycle_range_from_drag,
    last_clip_end, midi_pitch_label, note_at, parse_arrange_tracks, parse_audio_devices,
    parse_comping_crossfade, parse_markers, parse_midi_notes, parse_preview_catalog,
    parse_track_stacks, piano_roll_geometry, plugin_name, snap_beats, time_signature_at,
    trim_edge_at, valid_time_signatures, visible_arrange_tracks, ArrangeCanvasGeometry,
    ArrangeDrumLaneName, ArrangeMarker, ArrangeRepeatSection, ArrangeTrack, AudioDevice,
    ClipFadeEdge, CompTake, LibraryAsset, MeasureStart, PianoNote, PianoRollGeometry, TrimEdge,
    ARRANGE_ZOOM_MAX, ARRANGE_ZOOM_MIN,
};
use crate::ui_shared::gpu_canvas::PlotFrameStore;
use crate::ui_shared::moufu_connection::{load_moufu_address, save_moufu_address};
use crate::ui_shared::moufu_preview::{accept_moufu_version, linked_project_preview};
use crate::ui_shared::plot_raster;
use crate::ui_shared::render_ops::{
    kick_stem, prepare_rejected, render_format_for_extension, render_format_label,
    render_tail_seconds, single_export_codec, stem_step, StemStep,
};
use crate::ui_shared::template_starter::create_template_project;
use hirari_core_bridge::project_contracts::MidiLearnMappingContract;
use hirari_core_bridge::project_contracts::MidiNoteContract;
use hirari_moufu_adapter::{
    LinkStatus, MoufuEvent, HIRARI_PROJECT_DATA_TYPE, HIRARI_PROJECT_ENTITY,
};
use std::sync::atomic::Ordering;

#[path = "../canvas_impl.rs"]
mod canvas_impl;
#[path = "../cards/mod.rs"]
mod cards;
#[path = "../icons.rs"]
mod icons;
pub(crate) use icons::{brand_mark, icon, tinted_icon};
#[path = "../midi_learn.rs"]
mod midi_learn;
#[path = "../shell/mod.rs"]
mod shell;
#[path = "../view.rs"]
mod view;

/// Every conventional action button gets SVG artwork by default. The original
/// label remains the accessible name and tooltip; dynamic values remain text.
pub(crate) struct ButtonView;

impl ButtonView {
    pub(crate) fn new(label: impl Into<String>) -> NativeButtonView {
        let label = label.into();
        let button = NativeButtonView::new(label.clone()).press_scale(0.95);
        match icons::button_icon(&label) {
            Some(glyph) => button
                .content(ame_kit::button_glyph(icons::icon(glyph)))
                .tooltip(label),
            None => button,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SpotlightCommand {
    TogglePlay,
    ToggleLoop,
    ToggleMetronome,
    Save,
    New,
    SnapCycle,
    ZoomIn,
    ZoomOut,
    Fit,
    RenderMaster,
    ExportMidi,
    LockToggle,
    Undo,
}

/// Shared FIFO slot holding the handles of every async file dialog
/// launched (#110, adoption round 9 A1). Producers APPEND the handle
/// returned by `NativeFileDialog::*_handle` with `store_dialog_handle`
/// (never replace it, so a second launch while the first dialog is
/// still open cannot orphan the first outcome); the poll drains
/// completions in launch order with `drain_dialog_outcomes`.
/// `Rc<RefCell<…>>` because view closures capture a clone and launch
/// dialogs from `&self` methods.
pub(in crate::ameui) type DialogSlot = Rc<RefCell<VecDeque<FileDialogHandle<DialogOutcome>>>>;

pub(in crate::ameui) fn new_dialog_slot() -> DialogSlot {
    Rc::new(RefCell::new(VecDeque::new()))
}

/// Appends a freshly launched dialog's completion handle to `slot`,
/// behind every earlier launch still awaiting its outcome.
pub(in crate::ameui) fn store_dialog_handle(
    slot: &DialogSlot,
    handle: FileDialogHandle<DialogOutcome>,
) {
    slot.borrow_mut().push_back(handle);
}

/// Pushes a synthetic outcome (recent-project buttons, tests) on its
/// OWN handle, appended behind every earlier launch. Routing it into
/// the front (real, still-pending) dialog's handle would misroute the
/// synthetic pick onto that dialog's completion queue; as its own
/// group it drains in launch order after the pending handle.
pub(in crate::ameui) fn push_dialog_outcome(slot: &DialogSlot, outcome: DialogOutcome) {
    let handle = FileDialogHandle::new();
    handle.push(outcome);
    slot.borrow_mut().push_back(handle);
}

/// True while any dialog handle is queued in the slot (a launch is
/// still awaiting its outcome). Launch sites guard on this so a
/// second launch cannot stack behind a pending dialog and replay
/// later.
pub(in crate::ameui) fn dialog_slot_pending(slot: &DialogSlot) -> bool {
    !slot.borrow().is_empty()
}

/// Drops every handle queued in the slot, including still-pending
/// ones (round-10 R2: a pending second handle must not survive a
/// consumed pick and replay after the load/save it was queued
/// behind). Orphaned dialog threads keep pushing into their dead
/// handles, which nobody drains again — intended.
pub(in crate::ameui) fn clear_dialog_slot(slot: &DialogSlot) {
    slot.borrow_mut().clear();
}

/// Drains every ready outcome per launched handle, in launch order:
/// `try_take` pulls each handle's queued completions, handles whose
/// queue is empty afterwards (exhausted) are dropped, and handles
/// still pending (or raced by a fresh push) keep their launch
/// position. Each returned group pairs its outcomes with the handle
/// they arrived on, so callers that must discard the rest of one
/// handle's queue (project open/save) can act per handle. Callers
/// that must not consume yet (open while the save dialog is up) skip
/// the drain entirely instead of requeueing a drained group.
pub(in crate::ameui) fn drain_dialog_outcome_groups(
    slot: &DialogSlot,
) -> Vec<(FileDialogHandle<DialogOutcome>, Vec<DialogOutcome>)> {
    let mut guard = slot.borrow_mut();
    let mut pending = VecDeque::new();
    let mut groups = Vec::new();
    while let Some(handle) = guard.pop_front() {
        let mut outcomes = Vec::new();
        while let Some(outcome) = handle.try_take() {
            outcomes.push(outcome);
        }
        if outcomes.is_empty() || !handle.is_empty() {
            // Still pending (no completion yet, or the dialog thread
            // pushed again between the last take and this check):
            // keep the handle at its launch position.
            pending.push_back(handle.clone());
        }
        if !outcomes.is_empty() {
            groups.push((handle, outcomes));
        }
    }
    *guard = pending;
    groups
}

/// All ready dialog outcomes in launch order (see
/// `drain_dialog_outcome_groups` for the per-handle form).
pub(in crate::ameui) fn drain_dialog_outcomes(slot: &DialogSlot) -> Vec<DialogOutcome> {
    drain_dialog_outcome_groups(slot)
        .into_iter()
        .flat_map(|(_, outcomes)| outcomes)
        .collect()
}

/// Discards whatever remains queued on one dialog handle (used after
/// a Picked outcome has been consumed, so a second completion queued
/// on the same handle can never replay later).
pub(in crate::ameui) fn discard_dialog_queue(handle: &FileDialogHandle<DialogOutcome>) {
    let _ = handle.drain();
}

/// Takes the first ready dialog outcome in launch order, if any.
/// Single-outcome call sites that cannot loop use this; the poll
/// sites loop `drain_dialog_outcomes` instead.
#[allow(dead_code)]
pub(in crate::ameui) fn take_dialog_outcome(slot: &DialogSlot) -> Option<DialogOutcome> {
    let mut guard = slot.borrow_mut();
    let mut pending = VecDeque::new();
    let mut taken = None;
    while let Some(handle) = guard.pop_front() {
        if taken.is_none() {
            taken = handle.try_take();
            if taken.is_some() {
                if !handle.is_empty() {
                    // More completions stay queued under this handle.
                    pending.push_back(handle);
                }
                continue;
            }
        }
        pending.push_back(handle);
    }
    *guard = pending;
    taken
}

/// In-flight plugin-preset dialogs: `(save, track_id, plugin_index,
/// handle)` per launch, in launch order. The poll pairs each
/// outcome with the intent captured at its own launch, so a preset
/// load that completes before an earlier preset save still loads
/// (and the save still saves) instead of cross-applying.
pub(in crate::ameui) type PendingPreset =
    Rc<RefCell<VecDeque<(bool, u32, u32, FileDialogHandle<DialogOutcome>)>>>;

/// Drains ready preset outcomes in launch order, each paired with
/// its launch-time `(save, track_id, plugin_index)` intent.
/// Exhausted entries drop; pending entries keep their position.
pub(in crate::ameui) fn drain_pending_preset_outcomes(
    pending: &PendingPreset,
) -> Vec<(bool, u32, u32, DialogOutcome)> {
    let mut guard = pending.borrow_mut();
    let mut keep = VecDeque::new();
    let mut drained = Vec::new();
    while let Some((save, track_id, plugin_index, handle)) = guard.pop_front() {
        let mut outcomes = Vec::new();
        while let Some(outcome) = handle.try_take() {
            outcomes.push(outcome);
        }
        if outcomes.is_empty() || !handle.is_empty() {
            keep.push_back((save, track_id, plugin_index, handle.clone()));
        }
        for outcome in outcomes {
            drained.push((save, track_id, plugin_index, outcome));
        }
    }
    *guard = keep;
    drained
}

/// True while any preset dialog launch is still queued (the preset
/// analogue of `dialog_slot_pending` for the paired-intent queue, so
/// a second preset launch cannot stack behind a pending one).
pub(in crate::ameui) fn pending_preset_pending(pending: &PendingPreset) -> bool {
    !pending.borrow().is_empty()
}

/// Classifies a dialog outcome for drain sites: `Ok(Some(path))` is a
/// pick (`PickedMultiple` yields its first path), `Ok(None)` is a
/// cancellation, and `Err(msg)` is a dialog failure.
pub(in crate::ameui) fn dialog_picked_path(
    outcome: DialogOutcome,
) -> Result<Option<std::path::PathBuf>, String> {
    match outcome {
        DialogOutcome::Picked(path) => Ok(Some(path)),
        DialogOutcome::PickedMultiple(mut paths) => {
            if paths.is_empty() {
                Ok(None)
            } else {
                Ok(Some(paths.remove(0)))
            }
        }
        DialogOutcome::Cancelled => Ok(None),
        DialogOutcome::Error(error) => Err(error),
    }
}

#[derive(Clone, Copy)]
enum AudioExportKind {
    Mix,
    Cycle,
    Stems,
}

struct AudioExportRequest {
    kind: AudioExportKind,
    format: u32,
    tail_seconds: f32,
    range: Option<std::ops::Range<u64>>,
}

enum ProjectTransition {
    Close,
    New,
    Open(std::path::PathBuf),
    Recover(std::path::PathBuf),
    Template(String),
}

/// Snap divisions offered by the toolbar picker (`snap_val`
/// denominators; the step is 4 beats / division, so 1/16 snaps to 0.25).
/// Triplet grids use division 6/12/24/48 (quarter/eighth/sixteenth/
/// thirty-second triplets).
const SNAP_DIVISIONS: [f32; 10] = [
    1.0, 2.0, 4.0, 6.0, 8.0, 12.0, 16.0, 24.0, 32.0, 48.0,
];

/// Human label for one snap division value (e.g. 16 -> "1/16",
/// 12 -> "1/8T").
pub(crate) fn snap_division_label(division: u32) -> String {
    match division {
        6 => "1/4T".to_owned(),
        12 => "1/8T".to_owned(),
        24 => "1/16T".to_owned(),
        48 => "1/32T".to_owned(),
        other => format!("1/{other}"),
    }
}

/// Sends of one channel into the two fixed aux return slots (slot order
/// matches the mixer's A/B strips). Gain is the routing send 0..1 value.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct StripSendSummary {
    pub(crate) track_id: u32,
    pub(crate) gains: [(f32, bool); 2],
}

/// One channel's EQ thumbnail payload from the REQ-669 batch read: the
/// normalized parametric-EQ parameters to feed the analytic response.
#[derive(Clone, PartialEq)]
pub(crate) struct StripEqSummary {
    pub(crate) track_id: u32,
    pub(crate) plugin_index: u32,
    pub(crate) bypassed: bool,
    pub(crate) parameters: [f32; 20],
    /// The strip's lowest smoothed gain-reduction amplitude across its
    /// plugins (1.0 = no reduction; dynamics publish this live).
    pub(crate) gain_reduction: f32,
}

/// What a lane press turned into once it crossed the click threshold.
#[derive(Clone, Copy, PartialEq)]
enum LaneDrag {
    /// Empty lane space: drag seeks the playhead.
    Seek,
    /// A non-MIDI clip: drag moves it, commit on release.
    Move,
    /// An Audio/Vocal clip edge: drag trims it, commit on release.
    TrimLeft,
    TrimRight,
    /// An audio clip's fade handle: drag reshapes the fade, applied live.
    FadeDrag,
    /// An audio clip's gain line: drag rides the clip gain, applied live.
    GainDrag,
    /// Alt-drag on an audio clip body: the source media slips inside the
    /// fixed clip body (Cubase convention). Committed on release.
    Slip,
    /// A MIDI clip: select on press, drag does nothing (parity).
    Hold,
}

/// In-progress piano-roll gesture; previewed in the canvas and committed
/// to the engine as one full note-list replace on release.
enum PianoEditKind {
    Add,
    Move,
    Resize,
}

struct PianoEdit {
    kind: PianoEditKind,
    /// Index into the full `piano_notes` list; `None` for an added note.
    note_index: Option<usize>,
    down_x: f64,
    down_y: f64,
    orig_pitch: u8,
    orig_start: f32,
    orig_length: f32,
    delta_beats: f32,
    delta_pitches: i32,
    /// Ctrl/Cmd held at press: release clones the note instead of
    /// moving it (Move kind only).
    copy: bool,
    /// Additional selected notes dragged along with the primary note
    /// (global index, orig pitch, orig start); empty for single-note
    /// edits and for Resize/Add.
    others: Vec<(usize, u8, f32)>,
    /// Notation voice for an Add (batch 459): stamped at press
    /// from the notation input-voice selector (score presses) or
    /// 0 (piano-roll presses, which have no input-voice concept).
    /// Ignored for Move/Resize.
    voice: u8,
}

/// External-sync cycler tables: `(configure_external_sync_json protocol
/// string, button label)`.
pub(in crate::ameui) const EXT_SYNC_PROTOCOLS: [(&str, &str); 3] =
    [("midi_clock", "MIDI CLOCK"), ("mtc", "MTC"), ("ltc", "LTC")];

/// The AUDIO card's static sync-source tail (after Internal and the
/// enumerated MIDI endpoints): `(configure_external_sync_json source
/// string, button label)`. The full entry list is built dynamically
/// (see `sync_source_entries` in shell::polling_engine) because MIDI
/// endpoint ids are host-assigned unique ids, not stable 1/2 slots.

/// The live arranger-lane gesture. `id == 0` means a new segment being
/// created; otherwise an existing segment is moved or resized.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct ArrangerLaneDrag {
    pub id: u32,
    pub name: String,
    /// 0 = move (anchored at `grab_offset`), 1 = resize left edge,
    /// 2 = resize right edge.
    pub edge: u8,
    pub start_beat: f32,
    pub end_beat: f32,
    pub grab_offset: f32,
}

/// In-progress automation gesture on one lane.
struct AutoEdit {
    track_id: u32,
    lane: u32,
    /// Point index in the lane's point list; `None` for an added point.
    point_index: Option<usize>,
    down_x: f64,
    down_y: f64,
    orig_beat: f32,
    orig_value: f32,
    delta_beats: f32,
    delta_value: f32,
    /// Additional selected points dragged along with the primary point
    /// (point index, original beat, original value); empty for
    /// single-point edits and for an added point. Mirrors
    /// `PianoEdit.others`.
    others: Vec<(usize, f32, f32)>,
}

/// The effective automation-point selection: the primary index
/// (`auto_point`, kept for the existing single-index readers) unioned
/// with the multi-selection extras (`auto_points`), sorted and deduped.
/// The selection is scoped to one track/lane by the callers via
/// `auto_track` / `auto_lane` (the same scoping the single-index
/// readers always used).
pub(in crate::ameui) fn effective_auto_points(
    primary: Option<usize>,
    extras: &[usize],
) -> Vec<usize> {
    let mut effective = extras.to_vec();
    if let Some(primary) = primary {
        if !effective.contains(&primary) {
            effective.push(primary);
        }
    }
    effective.sort_unstable();
    effective.dedup();
    effective
}

/// One automation point on the internal automation clipboard: its
/// offset in beats from the earliest copied point, value and curve.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct AutoClipboardPoint {
    pub offset_beats: f32,
    pub value: f32,
    pub curve: hirari_core_bridge::project_contracts::Curve,
}

/// Checked engine result: on failure, warn and report `"{what} FAILED"`
/// through `report`; on success the report closure is never called.
/// Full-width caption line for explanatory / empty-state text inside
/// cards. Flex-grow stretches the text box to the row width so AmeUI's
/// wrapped text measurement does not clip trailing words at the intrinsic
/// width.
pub(in crate::ameui) fn readable_caption(text: impl Into<String>) -> View {
    View::HStack(vec![View::Caption(text.into()).font_size(12).grow(1)])
}

pub(in crate::ameui) fn engine_checked(ok: bool, what: &str, report: impl FnOnce(String)) -> bool {
    if ok {
        return true;
    }
    log::warn!("{what} FAILED");
    report(format!("{what} FAILED"));
    false
}

/// Checked undo commit: on failure the edit has already applied, so warn
/// and report `"{what} applied but undo commit FAILED"`.
pub(in crate::ameui) fn end_undo_checked(
    core: &HirariCore,
    what: &str,
    report: impl FnOnce(String),
) -> bool {
    if core.end_undo_transaction() {
        return true;
    }
    log::warn!("{what} applied but undo commit FAILED");
    report(format!("{what} applied but undo commit FAILED"));
    false
}

/// Checked undo abort: on failure, warn and report
/// `"{what} FAILED: undo abort FAILED"`. Callers that already wrote a
/// primary refusal message should pass an append closure (read the
/// current feedback and append ` · UNDO ABORT FAILED`) so the primary
/// message is never overwritten.
pub(in crate::ameui) fn abort_undo_checked(
    core: &HirariCore,
    what: &str,
    report: impl FnOnce(String),
) -> bool {
    if core.abort_undo_transaction() {
        return true;
    }
    log::warn!("{what} FAILED: undo abort FAILED");
    report(format!("{what} FAILED: undo abort FAILED"));
    false
}

/// Full note-list replace in one undo transaction, then republish from
/// the engine (mirrors `sync_midi_notes_to_core`). Free function so view
/// closures (which cannot borrow the app) can commit too. Returns false
/// when the replace is refused (after a checked abort) or when the undo
/// commit fails; the notes republish from the engine either way. When
/// `feedback` is given, undo commit/abort failures are reported there
/// (abort failures append to any existing message).
fn replace_notes(
    core: &HirariCore,
    notes_state: &State<Vec<PianoNote>>,
    notes: Vec<PianoNote>,
    feedback: Option<&State<Option<String>>>,
) -> bool {
    core.begin_undo_transaction("Edit MIDI Notes");
    let applied = core.replace_midi_note_contracts(notes_to_contracts(core, &notes), true);
    let ok = if applied {
        end_undo_checked(core, "MIDI edit", |msg| {
            if let Some(slot) = feedback {
                slot.set(Some(msg));
            }
        })
    } else {
        abort_undo_checked(core, "MIDI edit", |msg| {
            if let Some(slot) = feedback {
                let current = slot.get();
                slot.set(Some(match current {
                    Some(existing) => format!("{existing} · UNDO ABORT FAILED"),
                    None => msg,
                }));
            }
        });
        false
    };
    notes_state.set(parse_midi_notes(&core.midi_notes_json(), |samples| {
        core.samples_to_beats(samples)
    }));
    ok
}

#[cfg(test)]
mod undo_checked_tests {
    use super::*;

    #[test]
    fn engine_checked_reports_only_on_failure() {
        let context = StateContext::default();
        let fb: State<Option<String>> = context.state(Some("keep".to_owned()));
        assert!(engine_checked(true, "TRIM", |msg| fb.set(Some(msg))));
        assert_eq!(fb.get().as_deref(), Some("keep"));
        assert!(!engine_checked(false, "TRIM", |msg| fb.set(Some(msg))));
        assert_eq!(fb.get().as_deref(), Some("TRIM FAILED"));
    }

    #[test]
    fn end_and_abort_checked_report_only_on_failure() {
        let context = StateContext::default();
        let fb: State<Option<String>> = context.state(Some("keep".to_owned()));
        let core = HirariCore::new_offline().expect("offline core must initialize");

        // Undo commit with no active transaction fails and reports.
        assert!(!end_undo_checked(&core, "TRIM", |msg| fb.set(Some(msg))));
        assert_eq!(
            fb.get().as_deref(),
            Some("TRIM applied but undo commit FAILED")
        );

        // Successful commit/abort leave the feedback slot untouched.
        core.begin_undo_transaction("Trim Selected Clips");
        assert!(end_undo_checked(&core, "TRIM", |msg| fb.set(Some(msg))));
        assert_eq!(
            fb.get().as_deref(),
            Some("TRIM applied but undo commit FAILED")
        );
        core.begin_undo_transaction("Trim Selected Clips");
        assert!(abort_undo_checked(&core, "TRIM", |msg| fb.set(Some(msg))));
        assert_eq!(
            fb.get().as_deref(),
            Some("TRIM applied but undo commit FAILED")
        );
    }

    #[test]
    fn replace_notes_refusal_returns_false_and_republishes_unchanged() {
        let context = StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        let notes_state: State<Vec<PianoNote>> = context.state(Vec::new());
        let valid = PianoNote {
            track_id: 1,
            region_id: 0,
            pitch: 60,
            midi_channel: 0,
            articulation: 0,
            velocity: 100,
            start_beat: 0.0,
            length_beats: 1.0,
            lyric: "base".to_owned(),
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
        
            muted: false,};
        assert!(replace_notes(
            &core,
            &notes_state,
            vec![valid.clone()],
            None
        ));
        let before = notes_state.get();
        assert_eq!(before.len(), 1);

        // A NUL in the lyric passes the UI-side clamping but fails core
        // contract validation, so the replace is refused.
        let mut refused = valid;
        refused.pitch = 61;
        refused.lyric = "bad\0lyric".to_owned();
        assert!(!replace_notes(&core, &notes_state, vec![refused], None));
        assert_eq!(notes_state.get(), before);
    }
}
