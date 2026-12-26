//! AmeUI application shell — the sole UI surface.
//!
//! Slice 1 boots the real engine inside an AmeUI window: a transport bar
//! (play/stop, tempo, playhead), a live master meter, the shared plot
//! Canvas, and the track list read from the native project layout.
//! Slice 3 adds the arrangement Canvas: lanes, clips, measure ruler,
//! markers and playhead drawn from the neutral arrange model. Slice 4
//! makes that canvas seekable (click/drag moves the playhead); slice 5
//! adds zoom (toolbar −/+/FIT) and ruler-drag panning; slice 6 adds
//! click clip selection; slice 7 adds clip drag-move (live preview,
//! commit on release via the engine undo transaction); slice 8 adds
//! edge-drag trim (Audio/Vocal only, fraction-clamped like the arrange dock); slice 9 draws clip waveform peaks from the async decode
//! queue; slice 10 adds the snap division picker; slice 11 adds the
//! edit lock; slice 12 turns the track list into mixer strips
//! (fader/pan/mute/solo/arm); slice 13 adds project open/save/new;
//! slice 14 adds loop/metronome toggles; slice 15 adds the read-only
//! piano roll; slice 16 adds its edit gestures (add/move/resize/delete
//! via a full note-list replace); slice 17 adds quantize and velocity
//! stepping; slice 18 adds chord insert and delete-all; slice 19 adds
//! note lyric editing; slice 20 adds the articulation stepper;
//! slice 21 adds keyboard shortcuts (Space plays, L loops); slice 22
//! adds progression insert; slice 23 adds articulation-map keyswitch
//! editing; slice 24 adds articulation-name editing; slice 25 adds the
//! selected-clip fade/gain inspector; slice 26 adds the per-track
//! plugin strip; slice 27 adopts canvas text (lane/clip names, measure
//! numbers, pitch labels); slice 28 adopts canvas wheel (scroll and
//! Ctrl-wheel zoom); slice 29 adopts the native file dialog (async,
//! delivered on the poll); slice 30 adds dropped-file audio import;
//! slice 31 adopts dirty-canvas redraw; slice 32 adopts pinch/pan
//! gestures; slice 33 adopts theme colors in the canvases; slice 34
//! adds the plugin parameter strip; slice 35 adds drum mode;
//! slice 36 adds read-only automation overlays; slice 37 adds
//! automation editing (AUTO mode); slice 38 adds audio settings;
//! slice 39 adds device selection; slice 40 adds plugin preset
//! save/load; slice 41 adds the master gain slider; slice 42 adopts
//! slider release callbacks; slice 43 adopts position-aware cursors;
//! slice 44 adds canvas accessibility regions; slice 45 fixes the
//! waveform canvas height; slice 46 adds the audio library;
//! engine E2 adds the measured I/O latency readout. Audio playback is
//! real; this is the default build.
//!
//! HirariCore is deliberately not `Send` (its engine stores raw pointers), so
//! every engine read happens on the UI thread. The framework tick (#104)
//! drives the poll via `App::on_tick`.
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

mod canvas_impl;
mod cards;
mod icons;
pub(crate) use icons::{brand_mark, icon, tinted_icon};
mod midi_learn;
mod shell;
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
const SNAP_DIVISIONS: [f32; 6] = [1.0, 2.0, 4.0, 8.0, 16.0, 32.0];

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
        };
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

#[cfg(test)]
mod dialog_slot_tests {
    use super::*;

    fn picked(name: &str) -> DialogOutcome {
        DialogOutcome::Picked(std::path::PathBuf::from(name))
    }

    #[test]
    fn fifo_drain_returns_outcomes_in_launch_order_and_drops_exhausted_handles() {
        let slot = new_dialog_slot();
        // A synthetic outcome creates the first handle; a later
        // launch appends BEHIND it instead of replacing it.
        push_dialog_outcome(&slot, picked("a.hirari"));
        let handle_b = FileDialogHandle::new();
        handle_b.push(picked("b.hirari"));
        store_dialog_handle(&slot, handle_b);

        assert_eq!(
            drain_dialog_outcomes(&slot),
            vec![picked("a.hirari"), picked("b.hirari")]
        );
        assert!(
            slot.borrow().is_empty(),
            "exhausted handles must be dropped, not kept for a replay"
        );
        assert!(drain_dialog_outcomes(&slot).is_empty());
    }

    #[test]
    fn pending_handle_survives_a_drain_until_its_outcome_arrives() {
        let slot = new_dialog_slot();
        let handle = FileDialogHandle::new();
        let completion = handle.clone();
        store_dialog_handle(&slot, handle);

        assert!(drain_dialog_outcomes(&slot).is_empty());
        assert_eq!(slot.borrow().len(), 1, "pending handle must be kept");

        completion.push(picked("late.hirari"));
        assert_eq!(drain_dialog_outcomes(&slot), vec![picked("late.hirari")]);
        assert!(slot.borrow().is_empty());
    }

    #[test]
    fn synthetic_push_gets_own_group_behind_a_pending_real_dialog() {
        let slot = new_dialog_slot();
        // A real dialog launch is still pending at the front.
        let real = FileDialogHandle::new();
        let real_completion = real.clone();
        store_dialog_handle(&slot, real);
        assert!(dialog_slot_pending(&slot));

        // The synthetic outcome must NOT land on the front handle:
        // it becomes its own group appended behind the pending one.
        push_dialog_outcome(&slot, picked("synthetic.hirari"));
        assert_eq!(slot.borrow().len(), 2);

        let groups = drain_dialog_outcome_groups(&slot);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].1, vec![picked("synthetic.hirari")]);
        assert_eq!(
            slot.borrow().len(),
            1,
            "the pending real handle keeps its launch position"
        );

        // The real completion still drains on its own handle.
        real_completion.push(picked("real.hirari"));
        assert_eq!(drain_dialog_outcomes(&slot), vec![picked("real.hirari")]);
        assert!(!dialog_slot_pending(&slot));
    }

    #[test]
    fn clear_dialog_slot_drops_pending_handles_for_good() {
        let slot = new_dialog_slot();
        assert!(!dialog_slot_pending(&slot));
        let orphan = FileDialogHandle::new();
        let completion = orphan.clone();
        store_dialog_handle(&slot, orphan);
        assert!(dialog_slot_pending(&slot));

        clear_dialog_slot(&slot);
        assert!(!dialog_slot_pending(&slot));

        // The orphaned dialog thread pushes into the dead handle;
        // nothing replays from it.
        completion.push(picked("orphan.hirari"));
        assert!(drain_dialog_outcomes(&slot).is_empty());
    }

    #[test]
    fn launch_guard_appends_one_handle_for_a_double_launch() {
        let slot = new_dialog_slot();
        // Mirror of every guarded launch site: a second launch while
        // a handle is queued is an early-return no-op.
        for _ in 0..2 {
            if dialog_slot_pending(&slot) {
                continue;
            }
            store_dialog_handle(&slot, FileDialogHandle::new());
        }
        assert_eq!(slot.borrow().len(), 1);
    }

    #[test]
    fn preset_pairing_survives_reverse_completion() {
        let pending: PendingPreset = Rc::new(RefCell::new(VecDeque::new()));
        let save_handle = FileDialogHandle::new();
        let load_handle = FileDialogHandle::new();
        pending
            .borrow_mut()
            .push_back((true, 7, 1, save_handle.clone()));
        pending
            .borrow_mut()
            .push_back((false, 9, 2, load_handle.clone()));

        // The load dialog completes first chronologically; each
        // outcome must still pair with its own launch intent, and
        // draining reports launch order (save, then load).
        load_handle.push(picked("load.aupreset"));
        save_handle.push(picked("save.aupreset"));

        assert_eq!(
            drain_pending_preset_outcomes(&pending),
            vec![
                (true, 7, 1, picked("save.aupreset")),
                (false, 9, 2, picked("load.aupreset")),
            ]
        );
        assert!(pending.borrow().is_empty());
    }
}

impl HirariAmeApp {
    /// The device sample rate the EQ response math should assume: the stored
    /// audio preference when one exists, otherwise the live engine rate (the
    /// headless audit never runs the poll thread that refreshes the state).
    pub(in crate::ameui) fn effective_sample_rate(&self) -> f64 {
        let stored = self.sample_rate.get();
        if stored > 0.0 {
            return stored;
        }
        self.core
            .as_ref()
            .map(|core| {
                let live = core.get_sample_rate();
                if live > 0.0 {
                    live
                } else {
                    48_000.0
                }
            })
            .unwrap_or(48_000.0)
    }
}

/// Republishes the engine's canonical authoring notes into the UI state
/// after an engine-side MIDI transform (quantize/humanize/swing), which
/// owns its own undo entry and needs no UI-side transaction.
pub(in crate::ameui) fn republish_notes_from_engine(
    core: &HirariCore,
    notes_state: &State<Vec<PianoNote>>,
) {
    notes_state.set(parse_midi_notes(&core.midi_notes_json(), |samples| {
        core.samples_to_beats(samples)
    }));
}

/// Re-alphas a theme color for canvas fills/strokes, so canvases follow
/// the active theme instead of hard-coded RGB values.
fn themed(color: vello::peniko::Color, alpha: u8) -> Color {
    let rgba = color.to_rgba8().to_u8_array();
    Color::from_rgba8(rgba[0], rgba[1], rgba[2], alpha)
}

/// Converts the parsed notes back to engine contracts for a full-list
/// replace, with the same field clamping as the commit path.
fn notes_to_contracts(core: &HirariCore, notes: &[PianoNote]) -> Vec<MidiNoteContract> {
    notes
        .iter()
        .map(|note| {
            let pitch = note.pitch.clamp(0, 127);
            let start = core.beats_to_samples(f64::from(note.start_beat.max(0.0)));
            let end = core.beats_to_samples(f64::from(
                note.start_beat.max(0.0) + note.length_beats.max(0.015625),
            ));
            let length = end.saturating_sub(start).max(1);
            // The UI mirror carries the note's own expression curves; only
            // points past a shortened note are dropped (an emptied curve is
            // removed from the contract).
            let note_expression: Vec<_> = note
                .note_expression
                .iter()
                .filter_map(|(parameter, points)| {
                    let kept: Vec<_> = points
                        .iter()
                        .copied()
                        .take_while(|point| point.offset_samples <= length)
                        .collect();
                    (!kept.is_empty()).then_some((*parameter, kept))
                })
                .collect();
            MidiNoteContract {
                track_id: note.track_id,
                region_id: note.region_id,
                pitch,
                midi_channel: note.midi_channel.clamp(0, 15),
                articulation: note.articulation.clamp(0, 127),
                velocity: note.velocity.clamp(1, 127),
                start_sample: start,
                length_samples: length,
                lyric: note.lyric.clone(),
                phoneme: note.phoneme.clone(),
                pitch_curve_cents: note.pitch_curve_cents.clone(),
                vibrato_depth_cents: note.vibrato_depth_cents,
                vibrato_rate_millihz: note.vibrato_rate_millihz.clamp(500, 20_000),
                portamento_samples: note
                    .portamento_samples
                    .min(length.min(u64::from(u32::MAX)) as u32),
                probability: note.probability.clamp(0, 100),
                repeat_count: note.repeat_count.max(1),
                take_id: note.take_id,
                voice: note.voice.min(3),
                grace: note.grace,
                stem_up: note.stem_up,
                fermata: note.fermata,
                volta: note.volta,
                slur_start: note.slur_start,
                slur_end: note.slur_end,
                hairpin: note.hairpin,
                breath: note.breath,
                ottava: note.ottava,
                ornament: note.ornament,
                arpeggio: note.arpeggio,
                tremolo: note.tremolo,
                gliss_start: note.gliss_start,
                gliss_end: note.gliss_end,
                cue: note.cue,
                harmonic: note.harmonic,
                fingering: note.fingering,
                let_ring: note.let_ring,
                slash_head: note.slash_head,
                string_number: note.string_number,
                parenthesized: note.parenthesized,
                note_expression,
            }
        })
        .collect()
}

enum RecordingRecoveryResult {
    Candidates {
        paths: Vec<std::path::PathBuf>,
        dropped_count: usize,
    },
    ScanError {
        paths: Vec<std::path::PathBuf>,
        error: String,
        dropped_count: usize,
    },
    Prepared {
        source: std::path::PathBuf,
        target: u32,
        layout_revision: u64,
        start_sample: u64,
        result: Result<hirari_core_bridge::PreparedRecordingRecovery, String>,
    },
}

struct PendingRecordingRecovery {
    source: std::path::PathBuf,
    layout_revision: u64,
    ticket: u64,
    prepared: hirari_core_bridge::PreparedRecordingRecovery,
    started: std::time::Instant,
}

#[derive(Clone, Copy)]
enum TransportCommand {
    TogglePlay,
    Stop,
    ToggleRecord,
}

/// Minimal arrange-clip clipboard snapshot (Ctrl+C in the arrangement):
/// just the source reference paste needs to duplicate from later — the
/// track, the clip/region id (a native region id for audio, the
/// synthesized negative id for MIDI), the MIDI flag and onset range,
/// and the clip's span for reporting. Paste re-resolves the clip from
/// the live arrangement by onset range (MIDI) or id (audio) before
/// duplicating, so a moved/deleted source fails instead of pasting
/// stale geometry.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ArrangeClipClipboardEntry {
    pub(crate) track_id: u32,
    pub(crate) clip_id: i32,
    pub(crate) is_midi: bool,
    pub(crate) midi_onsets: Option<(u64, u64)>,
    pub(crate) start_beat: f32,
    pub(crate) len_beats: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ArrangeClipClipboard {
    pub(crate) track_id: u32,
    pub(crate) clip_id: i32,
    pub(crate) is_midi: bool,
    pub(crate) midi_onsets: Option<(u64, u64)>,
    pub(crate) start_beat: f32,
    pub(crate) len_beats: f32,
    pub(crate) group: Vec<ArrangeClipClipboardEntry>,
}

/// Copied channel-strip settings (track-header "Copy Strip Settings"):
/// the in-memory track-preset JSON captured from the source track
/// (insert chain plus gain/pan/mute/solo) and the source facts the
/// paste feedback names. Paste re-validates the JSON through the core
/// preset machinery, so a stale snapshot fails by code instead of
/// applying half a chain.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct StripSettingsClipboard {
    pub(crate) source_track_id: u32,
    pub(crate) source_track_name: String,
    pub(crate) kind: String,
    pub(crate) plugin_count: usize,
    pub(crate) preset_json: String,
}

pub struct HirariAmeApp {
    core: Option<Rc<HirariCore>>,
    show_genesis: State<bool>,
    exit_requested: State<bool>,
    plots: PlotFrameStore,
    playing: State<bool>,
    transport_commands: Rc<RefCell<Vec<TransportCommand>>>,
    recording_routes: Option<Vec<(u32, Vec<u16>)>>,
    recording_inputs: State<Vec<hirari_core_bridge::project::TrackAudioInputAssignment>>,
    recording_active: State<bool>,
    recording_processing: State<bool>,
    /// Pending audio placement plus the MIDI notes already committed
    /// alongside it (mixed armed takes; 0 for audio-only takes),
    /// whether those notes were input-quantized at commit, and how many
    /// cycle passes they folded from.
    pending_recording: Option<(
        hirari_core_bridge::PendingRecordingBatch,
        usize,
        Option<String>,
        usize,
        bool,
        usize,
    )>,
    transport_feedback: State<Option<String>>,
    /// Last poll-mirror parse error per source, so a repeated failure is
    /// surfaced only once (see `note_poll_mirror_error`).
    poll_mirror_errors: RefCell<HashMap<&'static str, String>>,
    /// Transport readout mode: 0 bars/beat/tick, 1 minutes:seconds
    /// (tempo-map accurate), 2 samples. Clicking the readout cycles it.
    transport_time_mode: State<u32>,
    loop_enabled: State<bool>,
    /// Cycle range in beats, mirrored from the engine so the arrange
    /// ruler paints the loop brace from real transport state.
    arranger_sections: State<Vec<ArrangeSection>>,
    cycle_start_beats: State<f32>,
    cycle_end_beats: State<f32>,
    metronome_enabled: State<bool>,
    /// Bars of metronome count-in before a record start (0 disables it).
    precount_bars: State<u32>,
    /// Input quantize for transport MIDI recording: when on, the
    /// record commit quantizes captured note starts to the snap
    /// grid at the `quantize_strength` cycler's fraction, inside
    /// the same single undo step as the take itself.
    input_quantize_midi: State<bool>,
    tempo: State<f32>,
    playhead_beats: State<f64>,
    sample_rate: State<f64>,
    device_sample_rate: State<f64>,
    audio_buffer: State<u32>,
    audio_ready: State<bool>,
    io_latency_ms: State<f32>,
    device_count: State<u32>,
    audio_devices: State<Vec<AudioDevice>>,
    device_index: State<u32>,
    master_peak: State<f32>,
    mixer_peaks: State<Vec<f32>>,
    /// Peak-hold envelopes over the real engine peaks: one held amplitude
    /// per strip plus the age of the hold in poll frames. A display
    /// envelope (hold then fall) never invents level — it only remembers
    /// real peaks longer.
    mixer_peak_holds: State<Vec<f32>>,
    mixer_peak_hold_ages: State<Vec<u32>>,
    master_peak_holds: State<Vec<f32>>,
    master_peak_hold_ages: State<Vec<u32>>,
    /// VCA groups as (id, gain, member track ids), refreshed by the poll
    /// loop; the rack card renders these and edits gain in place.
    vca_groups: State<Vec<(u32, f32, Vec<u32>)>>,
    show_vca: State<bool>,
    /// Session-only mixer snapshots: (name, serialized Snapshot JSON).
    mixer_snapshots: State<Vec<(String, String)>>,
    /// Last snapshot index recalled by the Mixer keyboard shortcuts.
    mixer_snapshot_recall_index: State<Option<u32>>,
    show_snapshots: State<bool>,
    show_native_mixer_controls: State<bool>,
    master_gain: State<f32>,
    tracks: State<Vec<ArrangeTrack>>,
    markers: State<Vec<ArrangeMarker>>,
    /// Authored repeat sections mirror (batch 572).
    repeat_sections: State<Vec<ArrangeRepeatSection>>,
    /// Custom drum-lane name overrides mirror (batch 602).
    drum_lane_names: State<Vec<ArrangeDrumLaneName>>,
    measure_starts: State<Vec<MeasureStart>>,
    timeline_end_beats: State<f32>,
    arrange_zoom: State<f32>,
    arrange_scroll_beats: State<f32>,
    arrange_grid_visible: State<bool>,
    /// Active arrangement tool: select, draw, split, duplicate, or link clips.
    arrange_tool: State<u32>,
    /// First region awaiting a second click in the link tool.
    sync_link_source: State<Option<(u32, u32)>>,
    /// Snap division denominator (default 16); step is 4/division.
    arrange_snap_division: State<f32>,
    /// Edit lock (`is_locked`): while on, clip drags select only and
    /// never move or trim. Seek and pan still work.
    arrange_locked: State<bool>,
    /// Automation edit mode: lane gestures edit the active automation lane
    /// instead of seeking/moving. Lane 0 = volume, 1 = pan.
    auto_mode: State<bool>,
    auto_lane: State<u32>,
    /// Automation record mode wire value (0=Read .. 4=AutoPunch),
    /// mirrored after successful engine applies.
    auto_record_mode: State<u32>,
    /// Selected automation point index (primary) in the active lane.
    /// Kept as the single-index home so existing readers (toolbar curve
    /// cycler, keyboard Delete in `view.rs`) keep compiling/behaving;
    /// multi-selection mirrors are built beside it (piano/clip
    /// precedent), not by replacing it.
    auto_point: State<Option<usize>>,
    /// Additional selected automation points (Shift-marquee extras),
    /// excluding the primary `auto_point`. The effective selection is
    /// their union (see `effective_auto_points`). The keyboard Delete
    /// path in `view.rs` reads/clears only the primary, so it deletes
    /// just that point and leaves these extras stale — the toolbar
    /// DEL PT is the group-aware path.
    auto_points: State<Vec<usize>>,
    /// Track of the selected automation point (for DELETE).
    auto_track: State<u32>,
    /// Automation points copied with Ctrl+C in automation mode; pasted
    /// at the playhead on the active lane with Ctrl+V.
    auto_clipboard: State<Vec<AutoClipboardPoint>>,
    /// Earliest beat of the last copied automation selection, used by paste at original position.
    auto_clipboard_origin: State<f32>,
    /// Export format (engine native numbering: 0=PCM16, 1=Wave64,
    /// 2=Float32, 3=PCM24).
    export_format: State<u32>,
    /// Auto-split bounced WAV mixes into four classical stem
    /// files on single-export completion (batch 557, opt-in).
    export_auto_separate: State<bool>,
    /// Effect-tail preset index into `[0, 1, 2, 5, 10, 30]`f32 seconds.
    export_tail_index: State<u32>,
    /// Set while the stems queue is armed; the poll then watches for
    /// engine bounce completion and advances the batch, like the
    /// render telemetry.
    stem_export_active: State<bool>,
    /// Caption shown inside the export card (render state / progress /
    /// stem counts).
    render_caption: State<String>,
    /// Export-queue job count mirrored from the engine each refresh.
    export_queue_count: State<u32>,
    /// Export-queue readout line mirrored each refresh.
    export_queue_readout: State<String>,
    /// Folder picked for executing the export queue; the poll runs it.
    pending_export_queue: DialogSlot,
    /// Currently selected track-stack id for the STACKS card (0 = none).
    stack_selected_id: State<u32>,
    /// Gain in the persisted stack, mirrored from `track_stacks_json()`.
    stack_gain: State<f32>,
    /// Collapsed state mirrored from `track_stacks_json()`.
    stack_collapsed: State<bool>,
    /// Folder-track mute/solo state mirrored from `track_stacks_json()`.
    stack_muted: State<bool>,
    stack_solo: State<bool>,
    /// Label of the currently selected stack from `track_stacks_json()`.
    stack_name: State<String>,
    /// Sync-group input text for flex-pitch.
    flex_sync_group_text: State<String>,
    /// Strength for the quantize-region-sync-group operation (0..1).
    flex_quantize_strength: State<f32>,
    /// Grid index fed to the engine (index into the GRID_BEATS table).
    flex_quantize_grid: State<u32>,
    /// Swing ratio for the quantize call.
    flex_quantize_swing: State<f32>,
    /// The last comping snapshot, refreshed each poll tick.
    comping_takes: State<Vec<CompTake>>,
    /// Crossfade (0..1 normalized) applied by the COMPING card's slider.
    comp_crossfade: State<f32>,
    /// MIDI LEARN panel toggle (CoreMIDI poll + CC-to-macro bindings).
    show_midi: State<bool>,
    /// 1..=8 = the matching engine macro is armed to learn the next CC;
    /// 0 = not armed.
    midi_armed_macro: State<u32>,
    /// Status line for the MIDI LEARN card.
    midi_status: State<String>,
    /// MPE voice router panel toggle on the MIDI page.
    show_mpe: State<bool>,
    /// Status line for the MPE card.
    mpe_status: State<String>,
    /// NOTE EXPRESSION card panel toggle on the MIDI page.
    show_note_expr: State<bool>,
    /// Status line for the NOTE EXPRESSION card.
    note_expr_status: State<String>,
    /// OpenUtau tuning values mirrored from the engine's vocal contract; all normalized 0..=1.
    openutau_scoop: State<f32>,
    openutau_vibrato: State<f32>,
    openutau_dynamics: State<f32>,
    openutau_consonants: State<f32>,
    /// Notated staff view (grand staff for the selected MIDI track).
    show_notation: State<bool>,
    /// Control-room panel toggle (monitor bus only).
    show_chords: State<bool>,
    show_control_room: State<bool>,
    /// Speaker names registered in the control room this session, in order.
    control_room_speakers: State<Vec<String>>,
    /// Selected speaker index within the session list.
    control_room_speaker_index: State<u32>,
    /// Speaker gains mirrored from the engine each refresh, parallel
    /// to `control_room_speakers`.
    control_room_speaker_gains: State<Vec<f32>>,
    /// Dim state mirrored from the engine each refresh.
    control_room_dim: State<bool>,
    /// Dim depth in dB.
    control_room_dim_db: State<f32>,
    /// Talkback state mirrored from the engine each refresh.
    talkback_enabled: State<bool>,
    /// Talkback gain (0..4).
    talkback_gain: State<f32>,
    /// Test-tone oscillator state mirrored from the engine each refresh.
    test_tone_enabled: State<bool>,
    /// Constrain-PDC low-latency mode mirrored from the engine each
    /// refresh and persisted in the audio settings.
    low_latency_mode: State<bool>,
    /// External-sync protocol index into `EXT_SYNC_PROTOCOLS`, mirrored
    /// from the engine each refresh.
    ext_sync_protocol: State<u32>,
    /// External-sync source index into the dynamic entry list
    /// (`sync_source_entries`), mirrored (known sources only) from
    /// the engine each refresh.
    ext_sync_source: State<u32>,
    /// External-sync enabled flag mirrored from the engine each refresh.
    ext_sync_enabled: State<bool>,
    /// Human-readable external-sync readout mirrored each refresh.
    ext_sync_readout: State<String>,
    /// Enumerated MIDI input endpoints `(unique_id, name)` mirrored
    /// on the poll cadence (batch 423): the sync source cycler binds
    /// `MidiPort(unique_id)` entries from this list.
    ext_sync_midi_endpoints: State<Vec<(u32, String)>>,
    /// Whether the endpoint enumeration has run at least once
    /// (batch 443): an empty result is a filled answer (no devices),
    /// not "never enumerated" — the 425 bootstrap gate keys on this
    /// instead of emptiness so headless/device-less environments do
    /// not re-open the host MIDI client every cadence tick.
    ext_sync_endpoints_filled: State<bool>,
    /// Control-room cue mixes mirrored from the engine each refresh.
    control_room_cues: State<Vec<hirari_core_bridge::control_room::ControlRoomCueState>>,
    /// Active (selected) cue id mirrored from the engine.
    control_room_active_cue: State<Option<u32>>,
    /// Step-sequencer panel toggle.
    show_step_seq: State<bool>,
    /// Key-signature timeline mirror (batch 477/478), refreshed
    /// from the core on the 10-tick poll cadence.
    key_signature_events:
        State<Vec<hirari_core_bridge::project_contracts::KeySignatureEventContract>>,
    /// Persisted step-sequencer patterns (from the engine each refresh).
    step_seq_patterns: State<Vec<hirari_core_bridge::project::StepSequencerPatternContract>>,
    /// Page index within the pattern (1..=8).
    step_page: State<u32>,
    /// Velocity for newly inserted step notes.
    step_velocity: State<f32>,
    /// Probability for newly inserted step notes (percent).
    step_probability: State<f32>,
    /// Gate percent for newly inserted step notes.
    step_gate: State<f32>,
    /// Scale-generator index for lane pitches (batch 474):
    /// 0 = off, 1.. = STEP_SEQ_SCALES index-1.
    step_seq_scale: State<u32>,
    /// Synth engine selector: 0=SYNTH, 1=WAVETABLE, 2=SAMPLER.
    synth_engine: State<u32>,
    /// Local echo of the 8 engine macro values (no engine getter exists).
    synth_macros: State<[f32; 8]>,
    /// Focus mode toggle: hide the editor dock and utilities, keeping the
    /// arrange surface. Mirrors the focus setting exactly.
    /// Spotlight palette: toggled with Cmd/Ctrl+K or the project-bar button.
    show_spotlight: State<bool>,
    spotlight_query: State<String>,
    spotlight_recent: State<Vec<String>>,
    /// Keys chosen in the AmeUI command palette, drained at the next
    /// describe so the host dispatch runs after the palette's callback.
    spotlight_pending: State<Vec<String>>,
    /// Bumped after every chosen palette command so the next open mounts a
    /// fresh AmeUI palette node with an empty query instead of appending to
    /// the previous search text.
    spotlight_generation: State<u32>,
    /// Workspace transition fade: a page switch fades the new page in from
    /// 0 to 1 over 160ms while the tick drive is active.
    screen_fade: State<f32>,
    screen_fade_from: State<String>,
    /// Active workspace page shown below the global transport.
    workspace_screen: State<String>,
    /// Current logical window height used to size the page scroller.
    viewport_height: State<u32>,
    /// Current logical window width used to size the arrange dock viewport.
    viewport_width: State<u32>,
    /// Measured arrange canvas dimensions shared with the separate timeline
    /// ruler so its zoom and left indent match the canvas after first layout.
    arrange_canvas_width: State<u32>,
    arrange_header_width: State<u32>,
    /// Write mirror of the selected track's monitor mode (track id,
    /// mode), updated only by successful inspector writes. Display
    /// truth is the engine runtime's stored mode, read live on every
    /// inspector build (`inspector_monitor_mode` in clip_inspector.rs);
    /// this tuple is only the no-core fallback, never the source when
    /// an engine is attached.
    monitor_mode: State<(u32, u32)>,
    focus_mode: State<bool>,
    /// Mixer visibility override (persisted in preferences): when true
    /// the desk also draws strips for hidden tracks; when false hidden
    /// tracks are excluded (Cubase default). Mirrored into
    /// `draw_mixer`'s column enumeration on every paint so the pointer
    /// mapping in `mixer_pointer` agrees with the drawn strips.
    mixer_show_hidden: State<bool>,
    /// Requested mixer scroll offset in logical strip units (63 per
    /// channel column), set by CENTER SELECTED. `scrollable_mixer_view`
    /// (cards/mixer_strips) passes it × scale as the framework
    /// HorizontalScrollView's `scroll_to` pixel command (AmeUI #121):
    /// the framework applies it on value change, clamped to
    /// [0, max_offset], and exposes no offset getter — so a manual
    /// pan does not update this cell, and repeated CENTER presses
    /// nudge it by ~1px to re-fire the command (see
    /// `on_mixer_header_action` in draw_mixer).
    mixer_scroll_offset: State<f64>,
    /// Preferred mixer strip width percent (persisted, 60..=180,
    /// default 100 = historical auto-fit). Applied in
    /// `scrollable_mixer_view` (cards/mixer_strips) as a multiplier on
    /// the fit scale and published to the paint as an effective scale
    /// percent, so canvas layout, hit-testing (via
    /// `mixer_canvas_scale_x`) and CENTER SELECTED scroll math all
    /// share the same effective scale.
    mixer_strip_width_percent: State<u32>,
    /// Gain-link set: track ids whose LK chip is lit. A fader drag on
    /// a linked track applies its delta to every other linked track
    /// (Cubase link-groups subset). Transient session state like the
    /// selection: not persisted, ids of deleted tracks are ignored
    /// (existence-filtered) at drag start.
    mixer_linked_tracks: State<Vec<u32>>,
    /// Core `load_generation` the link set above belongs to, stamped
    /// by the capture/toggle reconcile in `mixer_pointer` (round-34
    /// P2-7): track ids restart per project, so a set built in
    /// project A must never drive project B's same-id strips. The
    /// generation bumps only at project-commit points (load, new
    /// project, backup restore, rollback), never on in-project edits,
    /// so within-project links are unaffected. A stale-generation set
    /// is cleared at the next capture or LK toggle; until then the
    /// paint may still light the chips (the paint reads the raw set).
    mixer_linked_generation: Cell<u64>,
    /// Arc-style vertical workspace rail: swaps the horizontal
    /// workspace tab strip for a slim left icon column.
    vertical_rail: State<bool>,
    /// Compact workspace sizing for shorter viewports.
    compact_layout: State<bool>,
    /// Narrow workspace sizing for transport/master controls.
    narrow_layout: State<bool>,
    /// System diagnostics panel toggle (diagnostics page).
    show_diagnostics: State<bool>,
    /// Accumulated AU watchdog trips (engine polls since connect).
    watchdog_trips: State<u32>,
    /// Moufu Hub current address typed in the link card; empty until
    /// configured. Persisted via ui_shared::moufu_connection.
    moufu_address: State<String>,
    moufu_status: State<String>,
    moufu_entity_labels: State<Vec<String>>,
    moufu_entity_ids: State<Vec<String>>,
    moufu_entity_selected: State<u32>,
    moufu_link_labels: State<Vec<String>>,
    moufu_link_ids: State<Vec<String>>,
    moufu_link_selected: State<u32>,
    moufu_preview: State<String>,
    moufu_remote_source: State<String>,
    /// Moufu connector; None in smoke/headless mode.
    moufu_publisher: Option<hirari_moufu_adapter::MoufuPublisher>,
    moufu_outbound_link_ids: std::sync::Mutex<std::collections::HashSet<String>>,
    moufu_last_revision: std::sync::Mutex<Option<u64>>,
    moufu_remote_versions: std::sync::Mutex<std::collections::HashMap<String, (u64, bool)>>,
    /// Outbound link gating the cadenced snapshot publication.
    /// Pending video load; set by the LOAD VIDEO dialog, drained by the
    /// poll via `core.load_video`.
    pending_video_load: DialogSlot,
    /// Path picked via LOAD VIDEO (or a dropped video file), kept
    /// regardless of whether the preview decoder accepted it: clip
    /// placement needs only the file plus a container-probed
    /// duration, and platforms without a decoder (Linux) fail the
    /// preview load while placement still works. Set by the dialog
    /// drain in `poll_engine` and the video drop route; consumed by
    /// the VIDEO card's PLACE AT PLAYHEAD button. (Round-15 P3-14
    /// deviation: no existing state retained the picked path — the
    /// core service tracks only successful preview decodes.)
    video_asset: State<Option<String>>,
    moufu_has_outbound: std::sync::atomic::AtomicBool,
    ticker_started: std::sync::atomic::AtomicBool,
    /// Moufu card toggle.
    show_moufu: State<bool>,
    show_insights: State<bool>,
    /// Selected tempo-event index in the engine's tempo map.
    tempo_event_selected: State<u32>,
    /// Ramp mode for the next ADD EVT: true = linear ramp, false = step.
    tempo_event_ramp: State<bool>,
    /// Quantize strength cycler: 100/75/50/25% toward the grid; the engine
    /// applies the fraction so repeated presses walk notes in iteratively.
    quantize_strength: State<u32>,
    /// Groove templates mirrored from `grooves_json()` each refresh.
    groove_templates: State<Vec<hirari_core_bridge::project_contracts::GrooveMapContract>>,
    /// Selected groove template id (0 = none).
    groove_selected: State<u32>,
    /// Tempo-graph drag: the original event beat plus its bpm; the drag
    /// edits through the engine (upsert/remove), the paint mirrors the
    /// engine's own tempo list.
    tempo_drag: Option<(f64, f64)>,
    tempo_graph_click: Option<(f64, std::time::Instant)>,
    tempo_graph_bounds: Option<(f32, f32, f32, f32)>,
    /// Tap-tempo samples, newest last, capped at five.
    tempo_taps: std::rc::Rc<std::cell::RefCell<std::collections::VecDeque<std::time::Instant>>>,
    /// Loudness snapshots polled from the engine (mastering readouts).
    integrated_lufs: State<f32>,
    true_peak_l: State<f32>,
    true_peak_r: State<f32>,
    /// Selected clip as `(track_id, clip_id)`, mirroring the dock
    /// selection the later drag/trim slice will mutate through.
    selected_clip: State<Option<(u32, i32)>>,
    /// Additional clips in a multi-selection (Shift-click / Shift-drag
    /// marquee). `selected_clip` stays the primary clip; the effective
    /// selection is the union of the two.
    selected_clips: State<Vec<(u32, i32)>>,
    /// Arrange-clip clipboard snapshot (Ctrl+C/Ctrl+V in the arrangement).
    arrange_clip_clipboard: State<Option<ArrangeClipClipboard>>,
    /// Copied channel-strip settings ("Copy Strip Settings" in the track
    /// header menu / mixer strip), pasted by the sibling menu items.
    strip_settings_clipboard: State<Option<StripSettingsClipboard>>,
    selected_midi_onsets: Cell<Option<(u64, u64)>>,
    /// Decoded peak vectors per clip, keyed by `(track_id, clip_id)`.
    /// Filled asynchronously; see `poll_waveforms`.
    clip_peaks: State<HashMap<(u32, i32), Arc<[f32]>>>,
    /// Piano roll track (0 = unset; defaults to the first track with
    /// notes) and its parsed notes.
    piano_track: State<u32>,
    /// MIDI-page Sampler panel toggle, status line, envelope preset and
    /// filter mirrors (mode OFF=0/LP=1/HP=2/BP=3, normalized cutoff and
    /// resonance; the Core sampler state is authoritative).
    show_sampler: State<bool>,
    sampler_status: State<String>,
    sampler_env_preset: State<u32>,
    sampler_filter_mode: State<u32>,
    sampler_cutoff: State<f32>,
    sampler_resonance: State<f32>,
    sampler_start: State<f32>,
    sampler_end: State<f32>,
    sampler_reverse: State<bool>,
    sampler_round_robin: State<bool>,
    sampler_velocity: State<f32>,
    sampler_velocity_split: State<bool>,
    sampler_key_split: State<bool>,
    sampler_gain: State<f32>,
    sampler_tune: State<f32>,
    /// MIDI-page Arpeggiator panel toggle, status line and pattern settings.
    show_arpeggiator: State<bool>,
    arpeggiator_status: State<String>,
    arp_rate_index: State<u32>,
    arp_pattern_index: State<u32>,
    arp_gate_percent: State<u32>,
    /// MIDI-page Chord Pads panel toggle and status line.
    show_chord_pads: State<bool>,
    chord_pad_status: State<String>,
    chord_pad_voicing: State<u32>,
    /// MIDI-page MIDI modifiers panel toggle and status line.
    show_midi_modifiers: State<bool>,
    midi_modifier_status: State<String>,
    /// Spatial audio speaker layout cycler (stereo / quad / 5.1 / 7.1 / 7.1.4).
    spatial_layout: State<String>,
    /// Spatial card status line (position moves, HRTF install/clear).
    spatial_status: State<String>,
    /// Add-track footer kind cycler index:
    /// 0=Audio, 1=MIDI, 2=Instrument, 3=Vocal, 4=Bus, 5=Aux.
    add_track_kind: State<u32>,
    piano_notes: State<Vec<PianoNote>>,
    /// Piano-note clipboard (Ctrl+C/X/V in the roll): clones with beats
    /// relative to the copied selection's minimum start.
    piano_notes_clipboard: State<Vec<PianoNote>>,
    /// Earliest start beat of the last copied note selection, used by paste at original position.
    piano_notes_clipboard_origin: State<f32>,
    /// Drum mode: the roll shows GM drum lanes instead of pitch rows.
    drum_mode: State<bool>,
    /// Notation input voice (batch 459): voice 0..=3 stamped on
    /// notes added from the score. The piano roll always adds
    /// voice 1.
    notation_input_voice: State<u8>,
    /// Chord-insert settings (piano roll chord controls).
    chord_root: State<u32>,
    chord_quality: State<u32>,
    chord_length: State<f32>,
    chord_inversion: State<u32>,
    progression_preset: State<u32>,
    /// Arpeggio placement pattern (0=Up, 1=Down, 2=UpDown, 3=Random).
    arp_pattern: State<u32>,
    /// Arpeggio placement step count (4/8/12/16).
    arp_steps: State<u32>,
    /// Arpeggio placement octave span (1..=4).
    arp_octaves: State<u32>,
    /// Articulation-map id being edited (1..255).
    map_articulation_id: State<u32>,
    /// Plugin type the ADD button installs (built-in chain 0..=11).
    add_plugin_type: State<u32>,
    /// Plugin whose parameters are shown (index into the chain).
    selected_plugin: State<u32>,
    /// Native parent window handle for ARA/VST3 editor attach,
    /// resolved from AmeUI's registered window (0 = unavailable).
    ara_editor_parent: State<u64>,
    /// Whether the parent handle was already published to a sandbox
    /// plug-in slot this session (auto-publish on poll).
    ara_editor_parent_published: bool,
    /// Last window content scale published to a sandbox plug-in
    /// slot this session (0 = none yet); the poll republishes only
    /// on change, mirroring the parent-handle once-per-session gate.
    ara_editor_content_scale_published: f32,
    /// Latest primary-window content scale delivered by AmeUI
    /// (#128: the ScaleFactorChanged event + on_scale_factor_changed
    /// hook; 0 = not delivered yet — the poll seeds it once from
    /// the native window, after which the hook is authoritative
    /// and the window is no longer polled per tick).
    editor_content_scale: f64,
    /// Parameter page for the last explicitly paged track and insert.
    plugin_parameter_page: State<Option<(u32, u32, usize)>>,
    plugin_parameter_query: State<String>,
    /// Selected note index into `piano_notes` (for delete).
    selected_note: State<Option<usize>>,
    /// Additional notes in a multi-selection (Shift-click toggles,
    /// Shift-drag marquee adds). `selected_note` stays the primary
    /// note; the effective selection is the union of the two.
    selected_notes: State<Vec<usize>>,
    /// VariAudio segments of the selected audio clip, mirrored from
    /// the engine each refresh:
    /// `(start_seconds, end_seconds, detected_pitch_cents, pitch_offset_cents)`.
    variaudio_segments: State<Vec<(f64, f64, f64, f64)>>,
    /// VariAudio segment cycler position into `variaudio_segments`.
    variaudio_cursor: State<usize>,
    /// VariAudio ops apply to every segment while on; otherwise only
    /// the cycler segment.
    variaudio_all: State<bool>,
    /// Anchors of the cycler segment, mirrored each refresh:
    /// `(position_seconds, pitch_cents, formant_cents)`.
    variaudio_anchors: State<Vec<(f64, f64, f64)>>,
    /// Anchor cycler position into `variaudio_anchors`.
    variaudio_anchor_cursor: State<usize>,
    /// VariAudio pitch-target value (MIDI note number) for SET TGT.
    variaudio_target_pitch: State<f32>,
    /// VariAudio formant-target value (cents) for SET FTGT.
    variaudio_formant_target: State<f32>,
    status: State<String>,
    waveform_image: Option<CanvasTexture>,
    /// Persistent waveform upload texture (#105): created once at the
    /// plot size, rewritten in place each frame, and re-registered /
    /// updated by borrow so a failed upload keeps both the texture and
    /// the registered image for the next draw.
    waveform_texture: Option<wgpu::Texture>,
    spectrum_image: Option<CanvasTexture>,
    spectrum_texture: Option<wgpu::Texture>,
    /// Spectrum analyser toggle (FFT-derived, drawn on its own canvas).
    show_spectrum: State<bool>,
    /// MusicXML export pending path; the poll writes it via the engine
    /// and refreshes the status.
    pending_musicxml: DialogSlot,
    /// OpenUtau vocal score orchestration (P13). Source and render are
    /// picked independently because the engine's import flow requires both
    /// the score and the rendered stem; importing runs through the poll.
    openutau_caption: State<String>,
    openutau_source: DialogSlot,
    openutau_render: DialogSlot,
    pending_openutau: Rc<RefCell<Option<(std::path::PathBuf, std::path::PathBuf)>>>,
    /// Resolved score/render picks drained from the dialog handles by
    /// the poll; launch/import/tuning read these.
    openutau_source_path: State<Option<std::path::PathBuf>>,
    openutau_render_path: State<Option<std::path::PathBuf>>,
    /// Send matrix panel (aux sends / audio routing parity):
    /// source/bus selectors, gain, pre/post, enable.
    show_sends: State<bool>,
    send_source: State<u32>,
    send_dest: State<u32>,
    send_gain: State<f32>,
    send_pre: State<bool>,
    send_enabled: State<bool>,
    /// Sidechain key-source track index (into the full track list).
    sidechain_source: State<u32>,
    /// Sidechain destination track index (hosts the keyed plugin).
    sidechain_dest: State<u32>,
    /// Sidechain plugin slot index on the destination track.
    sidechain_plugin: State<u32>,
    /// Sidechain tap point: 0=PreFX, 1=PostFX, 2=PostFader.
    sidechain_tap: State<u32>,
    /// Video monitor (Z_VideoMonitor parity): raw RGBA frames from
    /// the engine, uploaded to a persistent canvas texture on the draw
    /// path (not on the poll), revision-tracked like the waveform upload.
    video_image: Option<CanvasTexture>,
    video_texture: Option<wgpu::Texture>,
    video_frame: Option<Vec<u8>>,
    video_size: Option<(u32, u32)>,
    video_revision: std::sync::Mutex<u64>,
    /// Last canvas draw error surfaced per canvas id (`Canvas {id}
    /// error: …`), so a repeating texture failure is surfaced once per
    /// distinct error per canvas until a successful upload of THAT
    /// canvas clears only its entry (see `on_canvas_draw_error`).
    /// Per-canvas (round-11 B1): a shared single slot let a spectrum
    /// success clear a video error's dedupe, re-surfacing the video
    /// failure every cycle.
    canvas_draw_errors: HashMap<String, String>,
    show_video: State<bool>,
    /// Last drawn arrange layout, used to map pointer x back to a beat.
    arrange_geometry: ArrangeCanvasGeometry,
    /// Active mixer gesture keeps a stable engine target throughout drags.
    mixer_gesture: Option<crate::ameui::shell::mixer_pointer::MixerGesture>,
    /// Gain-link partners captured on fader press ((track id, press
    /// drag value) per linked track); empty outside a linked drag.
    /// A plain field, not on the `Copy` gesture enum: toggling links
    /// mid-drag must not change the running gesture's reach.
    mixer_active_linked: Vec<(u32, f32)>,
    /// EQ dock: the grabbed band/filter handle and the canvas frame the
    /// pointer gestures hit-test against (painted each frame).
    eq_dock_drag: Option<crate::ameui::shell::draw_eq::EqDockDrag>,
    eq_dock_bounds: Option<(f32, f32, f32, f32)>,
    /// Last EQ dock press (target + instant) for double-click detection.
    eq_dock_click: Option<(
        crate::ameui::shell::draw_eq::EqDockTarget,
        std::time::Instant,
    )>,
    /// Mixer-strip EQ thumbnail drag: the strip's mini curve is itself a
    /// direct-manipulation surface (nearest node wins; x sets frequency,
    /// y sets gain), separate state from the big dock drag.
    strip_eq_drag: Option<crate::ameui::shell::draw_eq::EqDockDrag>,
    strip_eq_click: Option<(
        crate::ameui::shell::draw_eq::EqDockTarget,
        std::time::Instant,
    )>,
    /// Warp tool drag state: working marker list plus the owned index.
    warp_working: Option<crate::ameui::shell::warp_pointer::WarpDrag>,
    /// The live arranger-lane gesture (create / move / resize); None when
    /// idle. Committed through `upsert_arranger_section` on release.
    arranger_lane_drag: Option<ArrangerLaneDrag>,
    mixer_canvas_height: f32,
    mixer_canvas_scale_x: f32,
    /// Effective mixer scale percent (fit x user strip width) the
    /// last `scrollable_mixer_view` build computed for this app;
    /// `0` until the mixer view first builds. A plain `Cell` (not a
    /// `State`): it is written during view build and read by the
    /// paint as a cap, with no reactivity of its own.
    mixer_effective_scale_percent: Cell<u32>,
    piano_geometry: PianoRollGeometry,
    piano_edit: Option<PianoEdit>,
    /// Velocity lane drag: (last pointer y, last lane x). Values get
    /// written to the mirrored note list live; one `replace_notes` commit
    /// on release.
    piano_velocity_drag: Option<(f64, f64)>,
    /// Live Shift-drag marquee on the piano roll: (down_x, down_y,
    /// current_x, current_y) in canvas-local pixels.
    piano_marquee: Option<(f64, f64, f64, f64)>,
    /// Live Shift-drag marquee on the notation canvas, same shape
    /// (batch 448; shares the piano mirrors, not the piano slot).
    notation_marquee: Option<(f64, f64, f64, f64)>,
    /// Live Shift-drag marquee on the arrange canvas, same shape.
    arrange_marquee: Option<(f64, f64, f64, f64)>,
    /// The roll canvas height the last paint used (pointer events are
    /// canvas-local; the lane membership test needs the painted height).
    piano_canvas_height: f32,
    auto_edit: Option<AutoEdit>,
    seeking: bool,
    panning: bool,
    /// Latched once a ruler press crosses the click threshold: the
    /// release must never seek after a pan (drag-out-and-back), and
    /// the crossing move pans the full travel from the press point.
    panning_crossed: bool,
    pan_last_x: f64,
    down_x: f64,
    down_y: f64,
    down_clip: Option<(u32, i32)>,
    down_mode: LaneDrag,
    /// Owner of the live arrange-canvas gesture (round-28 P3-5):
    /// `None` when no pointer owns one, `Some(Some(id))` for the
    /// tracked touch/stylus `pointer_id` that armed it, and
    /// `Some(None)` for a legacy mouse arm (`pointer_id: None` is
    /// always treated as the owner, single-pointer path). Claimed on
    /// the Down that enters the arrange handler; released by the
    /// owner's Up/Cancelled, or when no gesture state remains armed
    /// (instantaneous tool clicks, Escape-cancel). Other canvases are
    /// out of scope for this guard.
    arrange_active_pointer_id: Option<Option<u64>>,
    /// Clip being dragged, with its original start and snapped delta for
    /// the live preview; committed to the engine on release.
    move_clip: Option<(u32, i32)>,
    /// Ctrl/Cmd held at drag start: release duplicates instead of moving.
    move_copy: bool,
    move_start_beat: f32,
    move_midi_onsets: Option<(u64, u64)>,
    move_destination: Option<u32>,
    move_audio_across_tracks: bool,
    move_delta_beats: f32,
    /// Clip being trimmed, its edge, and the snapped beat delta for the
    /// live preview; committed on release like the move.
    trim_clip: Option<(u32, i32)>,
    trim_edge: TrimEdge,
    trim_delta_beats: f32,
    /// Alt-drag slip: the source media shifts inside a fixed timeline
    /// footprint. Preview shifts the waveform only; the engine call and
    /// undo entry land on release like the move/trim committers.
    slip_clip: Option<(u32, i32)>,
    slip_down_x: f64,
    slip_delta_beats: f32,
    /// Clip, edge, original fade pair, press x and clip width in pixels.
    clip_fade_drag: Option<(u32, i32, ClipFadeEdge, (f32, f32), f64, f32)>,
    clip_fade_preview: Option<(u32, i32, f32, f32)>,
    /// Clip, original gain, press y and the gain line's vertical range.
    clip_gain_drag: Option<(u32, i32, f32, f64, f32)>,
    clip_gain_preview: Option<(u32, i32, f32)>,
    /// In-flight decodes: request id -> (track, region, audio revision).
    waveform_requests: HashMap<u64, (u32, u32, u64)>,
    failed_waveforms: HashSet<(u32, u32, u64)>,
    waveform_sources: HashMap<(u32, i32), u64>,
    /// Last opened/saved project path, for save-without-dialog.
    project_path: Rc<RefCell<Option<String>>>,
    untitled_project_name: State<&'static str>,
    /// Paths chosen in async native dialogs, delivered to the UI thread
    /// by the poll (the engine is not `Send`, so dialogs never touch it).
    pending_open: DialogSlot,
    pending_save: DialogSlot,
    save_dialog_open: State<bool>,
    /// Score-PNG export dialog slot + open flag (batch 429): a
    /// dedicated channel so PNG picks never collide with project
    /// save/open sessions.
    pending_score_export: DialogSlot,
    score_export_dialog_open: State<bool>,
    /// Format chosen for the pending score-export dialog (batch 540):
    /// false = PNG, true = PDF. Written by the header buttons before
    /// the dialog opens and consumed by the poll drain.
    score_export_pdf: State<bool>,
    /// All-pages variant of the PDF export (batch 542): only
    /// consulted when `score_export_pdf` is set.
    score_export_all_pages: State<bool>,
    /// Vector variant of the PDF export (batch 544): geometry
    /// paths + image strips decoded from the vello encoding;
    /// only consulted when `score_export_pdf` is set.
    score_export_vector: State<bool>,
    /// Center-stem separation input dialog (batch 556): a WAV
    /// pick slot + open flag, drained in poll_project_dialogs.
    pending_center_stem: DialogSlot,
    center_stem_dialog_open: State<bool>,
    recovery_results: std::sync::mpsc::Receiver<RecordingRecoveryResult>,
    recovery_sender: std::sync::mpsc::Sender<RecordingRecoveryResult>,
    recovery_import: RefCell<Option<PendingRecordingRecovery>>,
    recovery_candidates: State<Vec<std::path::PathBuf>>,
    recovery_target: State<Option<u32>>,
    recovery_source: State<Option<usize>>,
    recovery_busy: State<bool>,
    recovery_initial_scan: Cell<bool>,
    recovery_caption: State<String>,
    /// In-flight preset dialogs in launch order: `(save, track_id,
    /// plugin_index, handle)` each; the poll pairs every outcome
    /// with the intent captured at its own launch.
    pending_preset: PendingPreset,
    /// Chosen library folder; the poll queues a worker-thread scan.
    pending_library: DialogSlot,
    /// Ranged-marker export folder; a pick-folder dialog drops its path
    /// here and the poll renders one WAV per ranged marker.
    pending_marker_export: DialogSlot,
    marker_export_dialog_open: State<bool>,
    /// Template snapshot destination; the Save-as-Template save dialog
    /// drops its path here and the poll writes an independent snapshot
    /// of the live project without changing the current project path.
    pending_template: DialogSlot,
    /// MIDI export path; a .mid save dialog drops its path here and the
    /// poll executes the engine export.
    pending_midi: DialogSlot,
    /// MIDI import path; a .mid/.midi pick-file dialog drops its path
    /// here and the poll runs the engine import.
    pending_midi_import: DialogSlot,
    /// MusicXML import path; a .musicxml/.xml/.mxl pick-file dialog
    /// drops its path here and the poll runs the engine import.
    pending_musicxml_import: DialogSlot,
    /// REAPER migration import path; a .rpp pick-file dialog drops its
    /// path here and the poll runs the core import + report overlay.
    pending_daw_import: DialogSlot,
    /// JSON report of the latest migration import shown in the
    /// completion overlay (empty when no report is open).
    migration_report: State<String>,
    /// Archive destination folder; a folder-pick dialog drops its path
    /// here and the poll runs the engine project archive into it.
    pending_archive: DialogSlot,
    audio_export_request: RefCell<Option<AudioExportRequest>>,
    render_in_place: RefCell<Option<shell::render_in_place::RenderInPlaceJob>>,
    freeze_track_name: State<Option<String>>,
    freeze_progress: State<u8>,
    freeze_cancelling: State<bool>,
    project_load_request: State<Option<(std::path::PathBuf, bool)>>,
    /// Async project save in flight (batch 490): the core save
    /// worker owns the thread; this records what completion must
    /// do on harvest (manual saves stamp path/clean/transition,
    /// autosaves only log).
    save_request: State<Option<crate::ameui::shell::close_guard::SaveRequest>>,
    /// Async project archive in flight (batch 491).
    archive_request: State<Option<crate::ameui::shell::close_guard::ArchiveRequest>>,
    /// Async MusicXML/MIDI file export in flight (batch 492).
    pending_export: State<Option<crate::ameui::shell::close_guard::PendingExport>>,
    /// Async MIDI/MusicXML import in flight (batch 493): the
    /// kind label ("MIDI"/"MusicXML") for the harvest report.
    note_import_request: State<Option<&'static str>>,
    project_load_progress: State<(u32, u32)>,
    project_load_cancelling: State<bool>,
    /// Backup generations of the open project, mirrored from the
    /// engine each refresh: (generation, bytes, modified_unix_seconds).
    backup_generations: State<Vec<(u32, u64, u64)>>,
    backup_restore_request: State<Option<(std::path::PathBuf, u32)>>,
    backup_restore_cancelling: State<bool>,
    backup_restore_progress: State<(u32, u32)>,
    audio_export_dialog_result: DialogSlot,
    audio_export_destination: State<Option<std::path::PathBuf>>,
    /// Scratch WAV of an in-flight single (non-queue) FLAC/AIFF/MP3/
    /// AAC export: the bounce renders here, then the settle encodes
    /// it to `audio_export_destination`. Cleared at every settle.
    audio_export_scratch: State<Option<std::path::PathBuf>>,
    audio_export_active: State<bool>,
    audio_export_cancelling: State<bool>,
    /// In-flight single-WAV loudness settle (batch 439):
    /// (generation, result receiver). The settle (decode + measure
    /// + remeasure + rewrite) runs on a worker thread instead of
    /// freezing the poll; completion is honoured only while its
    /// generation is current, and `audio_export_busy` stays true
    /// while the slot is occupied.
    single_loudness_settle: Rc<
        RefCell<
            Option<(
                u64,
                std::sync::mpsc::Receiver<
                    Result<hirari_core_bridge::export::LoudnessNormalizeOutcome, (bool, String)>,
                >,
            )>,
        >,
    >,
    single_loudness_generation: Cell<u64>,
    library_assets: State<Vec<LibraryAsset>>,
    library_query: State<String>,
    /// Last arrange canvas bounds, to map a file drop to lane/beat.
    arrange_bounds: (f32, f32, f32, f32),
    arrange_canvas_scrolls: bool,
    arrange_overview_width: f32,
    arrange_overview_grab: Option<f32>,
    /// Last drawn inputs for the dirty-canvas check (see
    /// `canvas_scene_dirty`). Bumped on layout refreshes and piano edits.
    dirty_playhead: Cell<f64>,
    dirty_zoom: Cell<f32>,
    dirty_scroll: Cell<f32>,
    dirty_selected: Cell<Option<(u32, i32)>>,
    dirty_piano: Cell<(u32, u64)>,
    // Rc-shared (batch 435): toolbar/spotlight closures clone this
    // cell to bump it; a plain Cell clone copied the value, so those
    // bumps never reached the app (latent lost-update).
    dirty_layout: Rc<Cell<u64>>,
    dirty_layout_seen: Cell<u64>,
    /// Seen-state cells for the extended poll snapshot (round 9 A3):
    /// drum mode, note selection (primary + len/first/last), cycle
    /// range, multi-selection (len + first clip id) and the arrange
    /// move/slip drag previews (`(clip, delta_beats * 1000)` rounded,
    /// delta zeroed while no drag is active).
    dirty_drum_mode: Cell<bool>,
    dirty_note_selection: Cell<(Option<usize>, usize, Option<usize>, Option<usize>)>,
    dirty_cycle: Cell<(f32, f32)>,
    dirty_selected_clips: Cell<(usize, Option<i32>)>,
    dirty_move_drag: Cell<(Option<(u32, i32)>, i32)>,
    dirty_slip_drag: Cell<(Option<(u32, i32)>, i32)>,
    /// Scene revisions for `canvas_scene_revision` (#111), bumped by the
    /// poll-time snapshot comparison (see `refresh_canvas_scene_revisions`).
    arrange_scene_revision: Cell<u64>,
    piano_scene_revision: Cell<u64>,
    /// Layout revision of the last published arrange state; an empty
    /// parse at this same revision keeps the last good tracks.
    arrange_layout_revision: Cell<u64>,
    /// In-flight dropped-file audio import: (ticket, path, track).
    pending_import: Option<(u64, String, u32)>,
    /// Library import ticket slot (dialog/async path shares the poll).
    library_ticket: std::sync::Arc<std::sync::Mutex<Option<(u64, String, u32)>>>,
    /// MIDI LEARN: true once `core.start_midi_input()` has succeeded; false
    /// after we deliberately stopped input or the device was unavailable.
    midi_input_started: bool,
    /// Per-source running-status byte for the CoreMIDI decoder.
    midi_running_status: HashMap<i32, Option<u8>>,
    /// Last ~30 s of Note On/Off events on the MIDI input, used by the
    /// "Insert buffered MIDI" path.
    midi_retrospective: Rc<std::cell::RefCell<VecDeque<midi_learn::BufferedMidiEvent>>>,
    /// Track id to run a retrospective insert for, requested by the MIDI
    /// LEARN card; the poll performs the insert so it can borrow `self`.
    midi_insert_pending: Rc<std::cell::RefCell<Option<u32>>>,
    tick: u64,
    /// Next wall-clock instant the poll should write the session autosave.
    autosave_due: Cell<std::time::Instant>,
    /// Persisted timed-autosave interval in seconds (0 = off), mirrored
    /// from `ui_shared::preferences` at startup like `focus_mode` /
    /// `mixer_show_hidden` and moved only by the settings card after a
    /// successful persist-first store (round-15 P3-12). The poll reads
    /// this mirror instead of touching the settings file per tick.
    autosave_interval_secs: State<u64>,
    /// Persisted undo history depth (entries), mirrored from
    /// `ui_shared::preferences` at startup and moved only by the
    /// settings card after a successful persist-first store plus live
    /// engine apply (round-15 P3-12). The engine also reads the same
    /// key at creation, so the mirror and a fresh engine agree.
    undo_max_depth: State<usize>,
    /// Path surfaced once when a previous session's autosave was preserved.
    recovery_notice: Option<std::path::PathBuf>,
    /// Newest crash report from previous sessions, surfaced once at startup.
    crash_notice: Option<std::path::PathBuf>,
    recovery_seen: Cell<bool>,
    /// A recovered copy has no explicit save baseline.
    dirty_baseline: Cell<Option<u64>>,
    project_transition: RefCell<Option<ProjectTransition>>,
    close_confirm: State<bool>,
    /// Keyboard shortcut cheatsheet overlay (`help.shortcuts`, Ctrl/Cmd+/).
    show_shortcut_help: State<bool>,
    /// Undo History overlay visibility (Edit menu / Ctrl+Alt+H).
    show_undo_history_overlay: State<bool>,
    /// Follow the playhead by scrolling the arrangement while playing.
    arrange_auto_scroll: State<bool>,
    /// Hovered arrange clip (track id, clip id; (0,0) none) and hovered
    /// lane header track id (0 none).
    arrange_hover_clip: State<(u32, i32)>,
    arrange_hover_track: State<u32>,
    /// Hovered arrange marker chip id (0 none).
    arrange_hover_marker: State<u32>,
    /// Hovered automation point on the active lane: (track id, point index + 1; (0,0) none).
    arrange_hover_auto: State<(u32, u32)>,
    /// Hovered tempo graph event index (-1 none).
    tempo_hover_event: State<i32>,
    /// Hovered notation note global index (None when none).
    notation_hover_note: State<Option<usize>>,
    /// Hovered clip handle: (track id, clip id, kind; 1 fade in, 2 fade out, 3 gain; (0,0,0) none).
    arrange_hover_handle: State<(u32, i32, u8)>,
    /// Hovered controller-lane (CC / pitch-bend) event index (None when none).
    piano_hover_controller: State<Option<usize>>,
    /// Hovered arranger section id (0 none).
    arrange_hover_section: State<u32>,
    /// Hovered mixer strip: track id, 0 none, `MIXER_HOVER_MASTER` master.
    mixer_hover_track: State<u32>,
    /// Hovered piano-roll note index (None when none).
    piano_hover_note: State<Option<usize>>,
    /// Entrance fade for the app's frosted modal overlays (0..1).
    modal_fade: State<f32>,
    modal_open_prev: State<bool>,
    /// Track rename overlay: target track id (0 = closed) and draft name.
    track_rename_target: State<u32>,
    track_rename_text: State<String>,
    /// Marker rename overlay: target marker id (0 = closed) and draft label.
    marker_rename_target: State<u32>,
    marker_rename_text: State<String>,
    /// Clip rename overlay: target (track id, clip id; clip id 0 = closed) and draft name.
    clip_rename_track: State<u32>,
    clip_rename_clip: State<i32>,
    clip_rename_text: State<String>,
    /// Go to Position modal: bar.beat.tick text field visibility and draft.
    goto_position_open: State<bool>,
    goto_position_text: State<String>,
    /// About modal visibility (`help.about`). Separate from
    /// `close_confirm`: that cell's overlay is the close-specific
    /// save/discard prompt, so it cannot generalize to About.
    about_open: State<bool>,
}

// Session autosave cadence (round-15 P3-12) is the persisted
// `autosave_interval_secs` preference (`ui_shared::preferences`,
// default 300s, 0 = off), mirrored into `autosave_interval_secs` state
// at startup and read by `poll_autosave`. The autosave is atomic
// (`save_project` writes through the same transactional path as a
// manual save) and cheap compared to playback, so the poll can afford
// it on the UI thread.

// Tests must never race the machine's physical audio device; the bridge
// honors cfg!(test) the same way for its own unit tests.
#[cfg(test)]
fn core_for_headless() -> Option<Rc<HirariCore>> {
    hirari_core_bridge::HirariCore::new_offline()
        .ok()
        .map(Rc::new)
}

/// Build the app on the event-loop (main) thread, where the engine must live.
/// In unit test builds this never opens a physical audio device.
pub fn create_app(
    context: &StateContext,
    recovery_notice: Option<std::path::PathBuf>,
    crash_notice: Option<std::path::PathBuf>,
) -> HirariAmeApp {
    let (recovery_sender, recovery_results) = std::sync::mpsc::channel();
    let preview_screen = std::env::var("HIRARI_PREVIEW_SCREEN").unwrap_or_default();
    let preview_screen = match preview_screen.as_str() {
        "ARRANGE" | "MIXER" | "MIDI" | "AUDIO" | "PLUGINS" | "MASTER" | "PROJECT" => preview_screen,
        _ => "ARRANGE".to_owned(),
    };
    #[cfg(test)]
    let (core, status) = match core_for_headless() {
        Some(core) => (Some(core), String::from("ENGINE READY")),
        None => (None, String::from("ENGINE INIT FAILED")),
    };
    #[cfg(not(test))]
    let (core, status) = match HirariCore::new() {
        Ok(core) => (Some(Rc::new(core)), String::from("ENGINE READY")),
        Err(error) => {
            log::error!("native engine init failed: {error}");
            (None, format!("ENGINE INIT FAILED: {error}"))
        }
    };
    // Durable audio preferences apply once, right after the engine exists and
    // before the first poll: the stored device UID is matched against the
    // live catalog (runtime IDs are not stable), and rate/buffer preferences
    // fall back to `apply_audio_config` when the device is absent.
    let applied_settings_status = core.as_ref().and_then(|core| {
        let stored = crate::settings::load_audio()?;
        let catalog = core.list_audio_devices_json();
        let devices = parse_audio_devices(&catalog);
        let target = devices
            .iter()
            .find(|device| device.uid == stored.device_uid)
            .cloned();
        let applied = match &target {
            Some(device) => {
                core.select_audio_device(device.id, stored.sample_rate, stored.buffer_size)
            }
            None => core.apply_audio_config(stored.sample_rate, stored.buffer_size),
        };
        if applied {
            if stored.low_latency_mode {
                core.set_low_latency_mode(true);
            }
            let index = target
                .as_ref()
                .and_then(|device| devices.iter().position(|entry| entry.id == device.id))
                .unwrap_or(0) as u32;
            Some((stored, index))
        } else {
            log::warn!("stored audio settings were rejected by the engine; defaults stay active");
            None
        }
    });
    // Stored external-sync settings restore the same way: any
    // stored block — enabled or disabled — configures the engine
    // once, right after the audio preferences and before the first
    // poll mirrors it into the AUDIO card. A disabled block still
    // routes through `configure_external_sync_from_settings_json`:
    // the per-core sync adopts the stored protocol/source with
    // `enabled: false` (and the host follower resets), so the
    // poll-mirrored cycler paint shows the stored choices instead
    // of the engine defaults — otherwise the first press would
    // overwrite the stored protocol/source with painted defaults.
    // Only an absent (or corrupt, already warned about in
    // `settings`) block configures nothing, leaving the legacy
    // auto-detect fallback as the absent-settings behavior.
    if let Some(core) = &core {
        if let Some(stored) = crate::settings::load_external_sync() {
            match stored.to_json() {
                Ok(json) => {
                    let response = core.configure_external_sync_from_settings_json(&json);
                    let accepted: serde_json::Value =
                        serde_json::from_str(&response).unwrap_or_default();
                    if !accepted["ok"].as_bool().unwrap_or(false) {
                        log::warn!(
                            "stored external sync settings were rejected by the engine; defaults stay active"
                        );
                    }
                }
                Err(error) => {
                    log::warn!(
                        "stored external sync settings invalid ({error}); defaults stay active"
                    );
                }
            }
        }
    }
    // Round-15 P3-12 persisted mirrors: the engine already read the
    // undo depth from the same file at creation; the autosave due
    // instant starts one interval out (immediately past-due when off,
    // where the poll's interval gate keeps it inert until re-enabled).
    let initial_autosave_interval_secs =
        crate::ui_shared::preferences::load_autosave_interval_secs();
    let initial_undo_max_depth = crate::ui_shared::preferences::load_undo_max_depth();
    let app = HirariAmeApp {
        core,
        plots: PlotFrameStore::default(),
        playing: context.state(false),
        transport_commands: Rc::new(RefCell::new(Vec::new())),
        recording_routes: None,
        recording_inputs: context.state(Vec::new()),
        recording_active: context.state(false),
        recording_processing: context.state(false),
        pending_recording: None,
        transport_feedback: context.state(None),
        poll_mirror_errors: RefCell::new(HashMap::new()),
        transport_time_mode: context.state(0u32),
        loop_enabled: context.state(false),
        arranger_sections: context.state(Vec::<ArrangeSection>::new()),
        cycle_start_beats: context.state(0.0f32),
        cycle_end_beats: context.state(0.0f32),
        metronome_enabled: context.state(false),
        precount_bars: context.state(1u32),
        input_quantize_midi: context.state(false),
        tempo: context.state(120.0f32),
        playhead_beats: context.state(0.0f64),
        device_sample_rate: context.state(0.0),
        sample_rate: context.state(
            applied_settings_status
                .as_ref()
                .map(|(settings, _)| f64::from(settings.sample_rate))
                .unwrap_or(0.0),
        ),
        audio_buffer: context.state(
            applied_settings_status
                .as_ref()
                .map(|(settings, _)| settings.buffer_size)
                .unwrap_or(256),
        ),
        low_latency_mode: context.state(
            applied_settings_status
                .as_ref()
                .is_some_and(|(settings, _)| settings.low_latency_mode),
        ),
        ext_sync_protocol: context.state(0),
        ext_sync_source: context.state(0),
        ext_sync_enabled: context.state(false),
        ext_sync_readout: context.state("EXTERNAL SYNC OFF".to_owned()),
        ext_sync_midi_endpoints: context.state(Vec::new()),
        ext_sync_endpoints_filled: context.state(false),
        audio_ready: context.state(false),
        io_latency_ms: context.state(0.0f32),
        device_count: context.state(0u32),
        audio_devices: context.state(Vec::<AudioDevice>::new()),
        device_index: context.state(
            applied_settings_status
                .as_ref()
                .map(|(_, index)| *index)
                .unwrap_or(0),
        ),
        master_peak: context.state(0.0f32),
        mixer_peaks: context.state(Vec::new()),
        mixer_peak_holds: context.state(Vec::new()),
        mixer_peak_hold_ages: context.state(Vec::new()),
        master_peak_holds: context.state(Vec::new()),
        master_peak_hold_ages: context.state(Vec::new()),
        vca_groups: context.state(Vec::<(u32, f32, Vec<u32>)>::new()),
        show_vca: context.state(false),
        mixer_snapshots: context.state(Vec::<(String, String)>::new()),
        mixer_snapshot_recall_index: context.state(Option::<u32>::None),
        show_snapshots: context.state(false),
        show_native_mixer_controls: context.state(false),
        master_gain: context.state(1.0f32),
        show_genesis: context.state(true),
        exit_requested: context.state(false),
        tracks: context.state(Vec::<ArrangeTrack>::new()),
        markers: context.state(Vec::<ArrangeMarker>::new()),
        repeat_sections: context.state(Vec::<ArrangeRepeatSection>::new()),
        drum_lane_names: context.state(Vec::<ArrangeDrumLaneName>::new()),
        measure_starts: context.state(Vec::<MeasureStart>::new()),
        timeline_end_beats: context.state(128.0f32),
        arrange_zoom: context.state(1.0f32),
        arrange_scroll_beats: context.state(0.0f32),
        arrange_grid_visible: context.state(true),
        arrange_tool: context.state(0u32),
        sync_link_source: context.state(None),
        arrange_snap_division: context.state(16.0f32),
        arrange_locked: context.state(false),
        auto_mode: context.state(false),
        auto_lane: context.state(0u32),
        auto_record_mode: context.state(0u32),
        auto_point: context.state(None),
        auto_points: context.state(Vec::new()),
        auto_track: context.state(0u32),
        auto_clipboard: context.state(Vec::new()),
        auto_clipboard_origin: context.state(0.0f32),
        export_format: context.state(0u32),
        export_auto_separate: context.state(false),
        export_tail_index: context.state(2u32),
        stem_export_active: context.state(false),
        render_caption: context.state(String::new()),
        export_queue_count: context.state(0),
        export_queue_readout: context.state("QUEUE · 0 JOBS".to_owned()),
        pending_export_queue: new_dialog_slot(),
        stack_selected_id: context.state(0u32),
        stack_gain: context.state(1.0f32),
        stack_collapsed: context.state(false),
        stack_muted: context.state(false),
        stack_solo: context.state(false),
        stack_name: context.state(String::new()),
        flex_sync_group_text: context.state("0".to_owned()),
        flex_quantize_strength: context.state(1.0f32),
        flex_quantize_grid: context.state(2u32),
        flex_quantize_swing: context.state(0.0f32),
        comping_takes: context.state(Vec::new()),
        comp_crossfade: context.state(0.01f32),
        show_midi: context.state(false),
        midi_armed_macro: context.state(0u32),
        midi_status: context.state("MIDI INPUT OFF".to_owned()),
        show_mpe: context.state(false),
        mpe_status: context.state("MPE READY".to_owned()),
        show_note_expr: context.state(false),
        note_expr_status: context.state("NOTE EXPRESSION READY".to_owned()),
        show_spotlight: context.state(false),
        spotlight_query: context.state(String::new()),
        spotlight_recent: context.state(Vec::new()),
        spotlight_pending: context.state(Vec::new()),
        spotlight_generation: context.state(0u32),
        screen_fade: context.state(1.0f32),
        screen_fade_from: context.state("ARRANGE".to_owned()),
        workspace_screen: context.state(preview_screen.clone()),
        viewport_height: context.state(800u32),
        viewport_width: context.state(1440u32),
        arrange_canvas_width: context.state(0u32),
        arrange_header_width: context.state(0u32),
        monitor_mode: context.state((0u32, 0u32)),
        focus_mode: context.state(crate::ui_shared::preferences::load_focus_mode()),
        mixer_show_hidden: context.state(crate::ui_shared::preferences::load_mixer_show_hidden()),
        mixer_scroll_offset: context.state(0.0f64),
        mixer_strip_width_percent: context
            .state(crate::ui_shared::preferences::load_mixer_strip_width_percent()),
        mixer_linked_tracks: context.state(Vec::new()),
        mixer_linked_generation: Cell::new(0),
        vertical_rail: context.state(false),
        compact_layout: context.state(false),
        narrow_layout: context.state(false),
        openutau_scoop: context.state(0.35f32),
        openutau_vibrato: context.state(0.45f32),
        openutau_dynamics: context.state(0.60f32),
        openutau_consonants: context.state(0.50f32),
        show_notation: context.state(false),
        show_chords: context.state(false),
        show_control_room: context.state(false),
        control_room_speakers: context.state(Vec::new()),
        control_room_speaker_index: context.state(0u32),
        control_room_speaker_gains: context.state(Vec::new()),
        control_room_dim: context.state(false),
        control_room_dim_db: context.state(-20.0f32),
        talkback_enabled: context.state(false),
        talkback_gain: context.state(1.0f32),
        test_tone_enabled: context.state(false),
        control_room_cues: context.state(Vec::new()),
        control_room_active_cue: context.state(None),
        show_step_seq: context.state(false),
        key_signature_events: context.state(Vec::new()),
        step_seq_patterns: context.state(Vec::new()),
        step_page: context.state(1u32),
        step_velocity: context.state(100.0f32),
        step_probability: context.state(100.0f32),
        step_gate: context.state(80.0f32),
        step_seq_scale: context.state(0u32),
        synth_engine: context.state(1u32),
        synth_macros: context.state([0.5f32; 8]),
        show_diagnostics: context.state(false),
        watchdog_trips: context.state(0u32),
        moufu_address: context.state(load_moufu_address().unwrap_or_default()),
        moufu_status: context.state("MOUFU NOT CONFIGURED".to_owned()),
        moufu_entity_labels: context.state(Vec::new()),
        moufu_entity_ids: context.state(Vec::new()),
        moufu_entity_selected: context.state(0u32),
        moufu_link_labels: context.state(Vec::new()),
        moufu_link_ids: context.state(Vec::new()),
        moufu_link_selected: context.state(0u32),
        moufu_preview: context.state("No linked project state received.".to_owned()),
        moufu_remote_source: context.state(String::new()),
        // The connector is started with the same env var+settings the dock
        // app honors (HIRARI_MOUFU_ADDR, else the persisted address).
        moufu_publisher: hirari_moufu_adapter::MoufuPublisher::start_from_env().map(|publisher| {
            let address = load_moufu_address().unwrap_or_default();
            if !address.trim().is_empty() {
                let _ = publisher.set_address(Some(address.trim()));
            }
            publisher
        }),
        moufu_outbound_link_ids: std::sync::Mutex::new(std::collections::HashSet::new()),
        moufu_last_revision: std::sync::Mutex::new(None),
        moufu_remote_versions: std::sync::Mutex::new(std::collections::HashMap::new()),
        pending_video_load: new_dialog_slot(),
        video_asset: context.state(None),
        moufu_has_outbound: std::sync::atomic::AtomicBool::new(false),
        ticker_started: std::sync::atomic::AtomicBool::new(false),
        show_moufu: context.state(false),
        show_insights: context.state(false),
        tempo_event_selected: context.state(0u32),
        tempo_event_ramp: context.state(true),
        quantize_strength: context.state(0u32),
        groove_templates: context.state(Vec::new()),
        groove_selected: context.state(0u32),
        tempo_drag: None,
        tempo_graph_click: None,
        tempo_graph_bounds: None,
        tempo_taps: std::rc::Rc::new(std::cell::RefCell::new(std::collections::VecDeque::new())),
        integrated_lufs: context.state(-120.0f32),
        true_peak_l: context.state(0.0f32),
        true_peak_r: context.state(0.0f32),
        selected_clip: context.state(None),
        selected_clips: context.state(Vec::new()),
        arrange_clip_clipboard: context.state(None),
        strip_settings_clipboard: context.state(None),
        selected_midi_onsets: Cell::new(None),
        clip_peaks: context.state(HashMap::new()),
        piano_track: context.state(0u32),
        show_sampler: context.state(false),
        sampler_status: context.state("SAMPLER READY".to_owned()),
        sampler_env_preset: context.state(0u32),
        sampler_filter_mode: context.state(0u32),
        sampler_cutoff: context.state(1.0f32),
        sampler_resonance: context.state(0.0f32),
        sampler_start: context.state(0.0f32),
        sampler_end: context.state(1.0f32),
        sampler_reverse: context.state(false),
        sampler_round_robin: context.state(false),
        sampler_velocity: context.state(100.0f32),
        sampler_velocity_split: context.state(false),
        sampler_key_split: context.state(false),
        sampler_gain: context.state(0.0f32),
        sampler_tune: context.state(0.0f32),
        show_arpeggiator: context.state(false),
        arpeggiator_status: context.state("ARPEGGIATOR READY".to_owned()),
        arp_rate_index: context.state(2u32),
        arp_pattern_index: context.state(0u32),
        arp_gate_percent: context.state(75u32),
        show_chord_pads: context.state(false),
        chord_pad_status: context.state("CHORD PADS READY".to_owned()),
        chord_pad_voicing: context.state(0u32),
        show_midi_modifiers: context.state(false),
        midi_modifier_status: context.state("MIDI MODIFIERS READY".to_owned()),
        spatial_layout: context.state("7.1.4".to_owned()),
        spatial_status: context.state("SPATIAL READY".to_owned()),
        add_track_kind: context.state(0u32),
        piano_notes: context.state(Vec::<PianoNote>::new()),
        piano_notes_clipboard: context.state(Vec::<PianoNote>::new()),
        piano_notes_clipboard_origin: context.state(0.0f32),
        drum_mode: context.state(false),
        notation_input_voice: context.state(0u8),
        chord_root: context.state(60u32),
        chord_quality: context.state(0u32),
        chord_length: context.state(4.0f32),
        chord_inversion: context.state(0u32),
        progression_preset: context.state(0u32),
        arp_pattern: context.state(0u32),
        arp_steps: context.state(8u32),
        arp_octaves: context.state(1u32),
        map_articulation_id: context.state(1u32),
        add_plugin_type: context.state(0u32),
        selected_plugin: context.state(0u32),
        ara_editor_parent: context.state(0u64),
        ara_editor_parent_published: false,
        ara_editor_content_scale_published: 0.0,
        editor_content_scale: 0.0,
        plugin_parameter_page: context.state(None),
        plugin_parameter_query: context.state(String::new()),
        selected_note: context.state(None),
        selected_notes: context.state(Vec::new()),
        variaudio_segments: context.state(Vec::new()),
        variaudio_cursor: context.state(0),
        variaudio_all: context.state(false),
        variaudio_anchors: context.state(Vec::new()),
        variaudio_anchor_cursor: context.state(0),
        variaudio_target_pitch: context.state(69.0),
        variaudio_formant_target: context.state(0.0),
        status: context.state(status),
        waveform_image: None,
        waveform_texture: None,
        spectrum_image: None,
        spectrum_texture: None,
        show_spectrum: context.state(true),
        video_image: None,
        video_texture: None,
        video_frame: None,
        video_size: None,
        video_revision: std::sync::Mutex::new(0),
        canvas_draw_errors: HashMap::new(),
        openutau_caption: context.state(String::new()),
        openutau_source: new_dialog_slot(),
        openutau_render: new_dialog_slot(),
        pending_openutau: Rc::new(RefCell::new(None)),
        openutau_source_path: context.state(None),
        openutau_render_path: context.state(None),
        pending_musicxml: new_dialog_slot(),
        show_sends: context.state(false),
        send_source: context.state(0u32),
        send_dest: context.state(0u32),
        send_gain: context.state(0.5f32),
        send_pre: context.state(false),
        send_enabled: context.state(false),
        sidechain_source: context.state(0u32),
        sidechain_dest: context.state(0u32),
        sidechain_plugin: context.state(0u32),
        sidechain_tap: context.state(2u32),
        show_video: context.state(false),
        arrange_geometry: arrange_canvas_geometry(0.0, 0.0, 128.0, 0, 1.0, 0.0),
        mixer_gesture: None,
        mixer_active_linked: Vec::new(),
        eq_dock_drag: None,
        eq_dock_bounds: None,
        eq_dock_click: None,
        strip_eq_drag: None,
        strip_eq_click: None,
        warp_working: None,
        arranger_lane_drag: None,
        mixer_canvas_height: 0.0,
        mixer_canvas_scale_x: 1.0,
        mixer_effective_scale_percent: Cell::new(0),
        piano_geometry: piano_roll_geometry(0.0, 0.0, 128.0, &[]),
        piano_edit: None,
        piano_velocity_drag: None,
        piano_marquee: None,
        notation_marquee: None,
        arrange_marquee: None,
        piano_canvas_height: 0.0,
        auto_edit: None,
        seeking: false,
        panning: false,
        panning_crossed: false,
        pan_last_x: 0.0,
        down_x: 0.0,
        down_y: 0.0,
        down_clip: None,
        down_mode: LaneDrag::Seek,
        arrange_active_pointer_id: None,
        move_clip: None,
        move_copy: false,
        move_start_beat: 0.0,
        move_midi_onsets: None,
        move_destination: None,
        move_audio_across_tracks: false,
        move_delta_beats: 0.0,
        trim_clip: None,
        trim_edge: TrimEdge::Left,
        trim_delta_beats: 0.0,
        slip_clip: None,
        slip_down_x: 0.0,
        slip_delta_beats: 0.0,
        clip_fade_drag: None,
        clip_fade_preview: None,
        clip_gain_drag: None,
        clip_gain_preview: None,
        waveform_requests: HashMap::new(),
        failed_waveforms: HashSet::new(),
        waveform_sources: HashMap::new(),
        project_path: Rc::new(RefCell::new(None)),
        untitled_project_name: context.state("UNTITLED SESSION"),
        pending_open: new_dialog_slot(),
        pending_save: new_dialog_slot(),
        save_dialog_open: context.state(false),
        pending_score_export: new_dialog_slot(),
        score_export_dialog_open: context.state(false),
        score_export_pdf: context.state(false),
        score_export_all_pages: context.state(false),
        score_export_vector: context.state(false),
        pending_center_stem: new_dialog_slot(),
        center_stem_dialog_open: context.state(false),
        recovery_results,
        recovery_sender,
        recovery_import: RefCell::new(None),
        recovery_candidates: context.state(Vec::new()),
        recovery_target: context.state(None),
        recovery_source: context.state(None),
        recovery_busy: context.state(false),
        recovery_initial_scan: Cell::new(false),
        recovery_caption: context.state("Looking for recordings to recover…".to_owned()),
        pending_preset: Rc::new(RefCell::new(VecDeque::new())),
        pending_library: new_dialog_slot(),
        pending_marker_export: new_dialog_slot(),
        marker_export_dialog_open: context.state(false),
        pending_template: new_dialog_slot(),
        pending_midi: new_dialog_slot(),
        pending_midi_import: new_dialog_slot(),
        pending_musicxml_import: new_dialog_slot(),
        pending_daw_import: new_dialog_slot(),
        migration_report: context.state(String::new()),
        pending_archive: new_dialog_slot(),
        audio_export_request: RefCell::new(None),
        render_in_place: RefCell::new(None),
        freeze_track_name: context.state(None),
        freeze_progress: context.state(0),
        freeze_cancelling: context.state(false),
        project_load_request: context.state(None),
        save_request: context.state(None),
        archive_request: context.state(None),
        pending_export: context.state(None),
        note_import_request: context.state(None),
        project_load_progress: context.state((0, 0)),
        project_load_cancelling: context.state(false),
        backup_generations: context.state(Vec::new()),
        backup_restore_request: context.state(None),
        backup_restore_cancelling: context.state(false),
        backup_restore_progress: context.state((0, 0)),
        audio_export_dialog_result: new_dialog_slot(),
        audio_export_destination: context.state(None),
        audio_export_scratch: context.state(None),
        audio_export_active: context.state(false),
        audio_export_cancelling: context.state(false),
        single_loudness_settle: Rc::new(RefCell::new(None)),
        single_loudness_generation: Cell::new(0),
        library_assets: context.state(Vec::<LibraryAsset>::new()),
        library_query: context.state(String::new()),
        arrange_bounds: (0.0, 0.0, 0.0, 0.0),
        arrange_canvas_scrolls: false,
        arrange_overview_width: 0.0,
        arrange_overview_grab: None,
        library_ticket: std::sync::Arc::new(std::sync::Mutex::new(None)),
        dirty_playhead: Cell::new(f64::NAN),
        dirty_zoom: Cell::new(-1.0),
        dirty_scroll: Cell::new(-1.0),
        dirty_selected: Cell::new(Some((u32::MAX, 0))),
        dirty_piano: Cell::new((0, 424_242)),
        dirty_layout: Rc::new(Cell::new(424_242)),
        dirty_layout_seen: Cell::new(424_243),
        // Sentinels differ from every plausible first snapshot, so
        // the first poll bumps both scene revisions (as the cells
        // above already guarantee for playhead/zoom/layout).
        dirty_drum_mode: Cell::new(true),
        dirty_note_selection: Cell::new((
            Some(usize::MAX),
            usize::MAX,
            Some(usize::MAX),
            Some(usize::MAX),
        )),
        dirty_cycle: Cell::new((f32::NAN, f32::NAN)),
        dirty_selected_clips: Cell::new((usize::MAX, Some(i32::MAX))),
        dirty_move_drag: Cell::new((Some((u32::MAX, i32::MAX)), i32::MAX)),
        dirty_slip_drag: Cell::new((Some((u32::MAX, i32::MAX)), i32::MAX)),
        arrange_scene_revision: Cell::new(0),
        piano_scene_revision: Cell::new(0),
        arrange_layout_revision: Cell::new(0),
        pending_import: None,
        midi_input_started: false,
        midi_running_status: HashMap::new(),
        midi_retrospective: Rc::new(std::cell::RefCell::new(VecDeque::new())),
        midi_insert_pending: Rc::new(std::cell::RefCell::new(None)),
        tick: 0,
        autosave_due: Cell::new(
            std::time::Instant::now()
                + std::time::Duration::from_secs(initial_autosave_interval_secs),
        ),
        autosave_interval_secs: context.state(initial_autosave_interval_secs),
        undo_max_depth: context.state(initial_undo_max_depth),
        recovery_notice,
        crash_notice,
        recovery_seen: Cell::new(false),
        dirty_baseline: Cell::new(None),
        project_transition: RefCell::new(None),
        close_confirm: context.state(false),
        show_shortcut_help: context.state(false),
        show_undo_history_overlay: context.state(false),
        arrange_auto_scroll: context.state(true),
        arrange_hover_clip: context.state((0u32, 0i32)),
        arrange_hover_track: context.state(0u32),
        arrange_hover_marker: context.state(0u32),
        arrange_hover_auto: context.state((0u32, 0u32)),
        tempo_hover_event: context.state(-1i32),
        notation_hover_note: context.state(None),
        arrange_hover_handle: context.state((0u32, 0i32, 0u8)),
        piano_hover_controller: context.state(None),
        arrange_hover_section: context.state(0u32),
        mixer_hover_track: context.state(0u32),
        piano_hover_note: context.state(None),
        modal_fade: context.state(1.0f32),
        modal_open_prev: context.state(false),
        track_rename_target: context.state(0u32),
        track_rename_text: context.state(String::new()),
        marker_rename_target: context.state(0u32),
        marker_rename_text: context.state(String::new()),
        clip_rename_track: context.state(0u32),
        clip_rename_clip: context.state(0i32),
        clip_rename_text: context.state(String::new()),
        goto_position_open: context.state(false),
        goto_position_text: context.state(String::new()),
        about_open: context.state(false),
    };
    // The initial project state is clean by definition; every later durable
    // save/open/new updates the baseline again (close_guard).
    app.mark_project_clean();
    // A bundled starter arrangement can be opened directly for visual review
    // without changing the normal first-run Genesis flow.
    if let Ok(template) = std::env::var("HIRARI_PREVIEW_TEMPLATE") {
        if let Some(core) = app.core.as_ref() {
            match create_template_project(core, template.trim()) {
                Ok(()) => {
                    let tracks = parse_arrange_tracks(&core.get_project_layout_json(), |samples| {
                        core.samples_to_beats(samples)
                    });
                    if template.trim() == "ELECTRONIC" {
                        app.untitled_project_name.set("Mesa Bloom");
                        let preview_track = if preview_screen == "MIDI" {
                            "Chords"
                        } else {
                            "Vocals"
                        };
                        if let Some(track) = tracks.iter().find(|track| track.name == preview_track)
                        {
                            app.piano_track.set(track.id);
                            if preview_screen == "AUDIO" {
                                if let Some(clip) = track.clips.iter().find(|clip| !clip.midi) {
                                    app.selected_clip.set(Some((track.id, clip.id)));
                                }
                            }
                        }
                    }
                    app.refresh_arrange_state(core);
                    app.playhead_beats
                        .set(core.samples_to_beats(core.get_playhead()));
                    app.tempo.set(core.get_tempo());
                    app.sample_rate.set(core.get_sample_rate());
                    app.show_genesis.set(false);
                    app.mark_project_clean();
                    app.status.set(format!("{} PREVIEW", template.trim()));
                }
                Err(error) => eprintln!("Hirari preview template failed: {error}"),
            }
        }
    }
    app
}

/// Run the AmeUI shell. Called from `main` under the `ameui` feature.
pub fn run(recovery_notice: Option<std::path::PathBuf>, crash_notice: Option<std::path::PathBuf>) {
    if let Err(error) = ame_ui::app::run_with(move |context| {
        create_app(context, recovery_notice.clone(), crash_notice.clone())
    }) {
        eprintln!("Hirari AmeUI event loop failed: {error}");
    }
}

#[cfg(test)]
mod visual_audit;

#[cfg(test)]
impl HirariAmeApp {
    pub(crate) fn audit_track_count(&self) -> usize {
        self.tracks.get().len()
    }
}

#[cfg(test)]
mod headless_harness_tests {
    use super::*;

    #[test]
    fn workspace_tab_contents_are_centered_at_wide_and_compact_widths() {
        // Five viewports times five screens each lay out the full application
        // tree; the recursive bounds walk needs more stack than the 8 MiB
        // default test thread provides on Linux.
        let handle = std::thread::Builder::new()
            .stack_size(64 * 1024 * 1024)
            .spawn(centering_scenario_run)
            .unwrap();
        if let Err(panic) = handle.join() {
            std::panic::resume_unwind(panic);
        }
    }

    fn centering_scenario_run() {
        use ame_ui::testing::UiTestHarness;
        use ame_ui::view::ViewNode;

        fn content_bounds(
            harness: &UiTestHarness<HirariAmeApp>,
            node: &ViewNode,
            origin: (f32, f32),
            leaves: &mut Vec<[f32; 4]>,
        ) {
            let [x, y, width, height] = harness.layout_bounds(node.id).unwrap();
            let origin = (origin.0 + x, origin.1 + y);
            if node.children.is_empty() {
                leaves.push([origin.0, origin.1, origin.0 + width, origin.1 + height]);
            }
            for child in &node.children {
                content_bounds(harness, child, origin, leaves);
            }
        }

        let context = ame_ui::app::StateContext::default();
        for (width, expected_parts) in [(1586, 2), (1315, 2), (1314, 1), (1100, 1), (1024, 1)] {
            let app = create_app(&context, None, None);
            app.show_genesis.set(false);
            let viewport = ame_ui::app::Viewport { width, height: 800 };
            let mut harness = UiTestHarness::new(app, viewport).unwrap();
            harness.set_full_bleed(true).unwrap();
            harness.resize(viewport).unwrap();
            for screen in ["arrange", "mixer", "midi", "audio", "plugins"] {
                let id = harness.find_button(&format!("workspace.{screen}")).unwrap();
                let [_, _, button_width, button_height] = harness.layout_bounds(id).unwrap();
                let mut leaves = Vec::new();
                for child in &harness.tree().node(id).unwrap().children {
                    content_bounds(&harness, child, (0.0, 0.0), &mut leaves);
                }
                assert_eq!(leaves.len(), expected_parts, "{width}px {screen}");
                let left = leaves
                    .iter()
                    .map(|rect| rect[0])
                    .fold(f32::INFINITY, f32::min);
                let right = leaves
                    .iter()
                    .map(|rect| rect[2])
                    .fold(f32::NEG_INFINITY, f32::max);
                assert!(
                    left > 0.0 && right < button_width,
                    "{width}px {screen}: {leaves:?}",
                );
                assert!(
                    (left + right - button_width).abs() <= 2.0,
                    "{width}px {screen}: {leaves:?}, width {button_width}",
                );
                for [_, top, _, bottom] in leaves {
                    assert!(
                        (top + bottom - button_height).abs() <= 2.0,
                        "{width}px {screen}: {top}..{bottom}, height {button_height}",
                    );
                }
            }
        }
    }

    #[test]
    fn eq_dock_shows_chart_when_tracks_exist() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let Some(core) = app.core.as_ref() else {
            panic!("headless core must initialize");
        };
        core.add_track(0);
        app.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
        assert!(!app.tracks.get().is_empty());
        let harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1600,
                height: 1000,
            },
        )
        .expect("harness must build");
        fn walk_eq(node: &ame_ui::view::ViewNode, found: &mut bool) {
            if let ame_ui::view::ViewKind::Caption(text) = &node.kind {
                if text.contains("Create a track to add EQ") {
                    *found = true;
                }
            }
            for child in &node.children {
                walk_eq(child, found);
            }
        }
        let mut found = false;
        walk_eq(&harness.tree().root, &mut found);
        assert!(
            !found,
            "EQ dock must not show the empty state once tracks exist"
        );
    }

    #[test]
    fn app_builds_and_lays_out_at_default_viewport() {
        let (app, _context) = {
            let context = ame_ui::app::StateContext::default();
            let app = create_app(&context, None, None);
            (app, context)
        };
        let viewport = ame_ui::app::Viewport {
            width: 1280,
            height: 800,
        };
        let mut harness =
            ame_ui::testing::UiTestHarness::new(app, viewport).expect("harness must build");
        let tree = harness.tree();
        assert!(
            tree.root.children.len() > 0,
            "app must render a non-empty tree"
        );
        let snapshot = harness
            .capture_snapshot()
            .expect("headless capture must work");
        assert_eq!(snapshot.width(), 1280);
        assert_eq!(snapshot.height(), 800);
    }
}
