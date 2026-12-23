//! View cards for the AmeUI shell.
use crate::ameui::*;
use crate::ui_shared::arrange_model::ArrangeClip;

/// Every palette special, in paint order. Shared by the button
/// builder and Enter-to-run-first-match (batch 435).
const SPOTLIGHT_COMMANDS: [(&str, SpotlightCommand); 13] = [
    ("TOGGLE PLAY", SpotlightCommand::TogglePlay),
    ("TOGGLE LOOP", SpotlightCommand::ToggleLoop),
    ("TOGGLE METRONOME", SpotlightCommand::ToggleMetronome),
    ("SAVE PROJECT", SpotlightCommand::Save),
    ("NEW PROJECT", SpotlightCommand::New),
    ("CYCLE SNAP", SpotlightCommand::SnapCycle),
    ("ZOOM IN", SpotlightCommand::ZoomIn),
    ("ZOOM OUT", SpotlightCommand::ZoomOut),
    ("FIT ARRANGEMENT", SpotlightCommand::Fit),
    ("RENDER MASTER", SpotlightCommand::RenderMaster),
    ("EXPORT MIDI", SpotlightCommand::ExportMidi),
    ("TOGGLE AUTO-LOCK", SpotlightCommand::LockToggle),
    ("UNDO", SpotlightCommand::Undo),
];

/// Menu action ids the palette specials already cover (directly or via
/// their `spotlight.*` aliases), so the palette paints and enters each
/// of them once, as its special. Shared by the button builder and
/// palette Enter below.
const SPOTLIGHT_COVERED_MENU_IDS: [&str; 5] = [
    "project.save",
    "project.new",
    "export.render",
    "transport.loop_toggle",
    "project.undo",
];

/// How many recently run palette entries are kept for the RECENT
/// section and the empty-query Enter shortcut.
const SPOTLIGHT_RECENT_LIMIT: usize = 6;

/// A DAW tool panel reachable from the omnibox: the palette switches
/// to the tool's workspace and opens it, so every editing tool has one
/// keyboard entry point without hunting through page toggles.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SpotlightTool {
    Chords,
    StepSeq,
    MidiLearn,
    Notation,
    Mpe,
    NoteExpr,
    Modifiers,
    ChordPads,
    Arpeggiator,
    Sampler,
    Sends,
    ControlRoom,
    Vca,
    Snapshots,
    NativeMixerControls,
    Diagnostics,
    MoufuHub,
    Video,
}

impl SpotlightTool {
    fn label(self) -> &'static str {
        match self {
            Self::Chords => "CHORDS",
            Self::StepSeq => "STEP SEQ",
            Self::MidiLearn => "MIDI LEARN",
            Self::Notation => "NOTATION",
            Self::Mpe => "MPE",
            Self::NoteExpr => "NOTE EXPR",
            Self::Modifiers => "MODIFIERS",
            Self::ChordPads => "CHORD PADS",
            Self::Arpeggiator => "ARPEG",
            Self::Sampler => "SMPL",
            Self::Sends => "SENDS",
            Self::ControlRoom => "CONTROL ROOM",
            Self::Vca => "VCA",
            Self::Snapshots => "SNAPSHOTS",
            Self::NativeMixerControls => "CHANNEL CONTROLS",
            Self::Diagnostics => "SYSTEMS",
            Self::MoufuHub => "MOUFU HUB",
            Self::Video => "VIDEO",
        }
    }

    fn summary(self) -> &'static str {
        match self {
            Self::Chords => "Chord lane and harmony tools",
            Self::StepSeq => "Step sequencer pattern editor",
            Self::MidiLearn => "MIDI learn mappings",
            Self::Notation => "Score and notation editor",
            Self::Mpe => "MPE voice routing",
            Self::NoteExpr => "Note expression curves",
            Self::Modifiers => "MIDI transpose and velocity modifiers",
            Self::ChordPads => "Chord pads and progressions",
            Self::Arpeggiator => "Arpeggiator patterns",
            Self::Sampler => "Sampler instrument pads",
            Self::Sends => "Mixer sends and sidechain",
            Self::ControlRoom => "Control Room monitoring",
            Self::Vca => "VCA groups",
            Self::Snapshots => "Mix snapshots",
            Self::NativeMixerControls => "Native mixer channel controls",
            Self::Diagnostics => "Diagnostics and system state",
            Self::MoufuHub => "Moufu Hub remote",
            Self::Video => "Video playback and sync",
        }
    }

    fn glyph(self) -> &'static str {
        match self {
            Self::Chords | Self::ChordPads => "chord",
            Self::StepSeq => "drum",
            Self::MidiLearn | Self::Mpe | Self::Modifiers | Self::Arpeggiator => "midi",
            Self::Notation | Self::NoteExpr => "note",
            Self::Sampler => "synth",
            Self::Sends => "send",
            Self::ControlRoom => "headphones",
            Self::Vca => "audio",
            Self::Snapshots => "save",
            Self::NativeMixerControls => "automation",
            Self::Diagnostics => "cpu",
            Self::MoufuHub => "plugin",
            Self::Video => "video",
        }
    }

    fn workspace(self) -> &'static str {
        match self {
            Self::Chords
            | Self::StepSeq
            | Self::MidiLearn
            | Self::Notation
            | Self::Mpe
            | Self::NoteExpr
            | Self::Modifiers
            | Self::ChordPads
            | Self::Arpeggiator
            | Self::Sampler => "MIDI",
            Self::Sends
            | Self::ControlRoom
            | Self::Vca
            | Self::Snapshots
            | Self::NativeMixerControls => "MIXER",
            Self::Diagnostics | Self::MoufuHub | Self::Video => "PROJECT",
        }
    }
}

const SPOTLIGHT_TOOLS: [SpotlightTool; 18] = [
    SpotlightTool::Chords,
    SpotlightTool::StepSeq,
    SpotlightTool::MidiLearn,
    SpotlightTool::Notation,
    SpotlightTool::Mpe,
    SpotlightTool::NoteExpr,
    SpotlightTool::Modifiers,
    SpotlightTool::ChordPads,
    SpotlightTool::Arpeggiator,
    SpotlightTool::Sampler,
    SpotlightTool::Sends,
    SpotlightTool::ControlRoom,
    SpotlightTool::Vca,
    SpotlightTool::Snapshots,
    SpotlightTool::NativeMixerControls,
    SpotlightTool::Diagnostics,
    SpotlightTool::MoufuHub,
    SpotlightTool::Video,
];

/// Workspace destinations reachable from the omnibox ("go to"); the
/// screen code is the workspace_screen value, the label is the word
/// users type and see.
const SPOTLIGHT_SCREENS: [(&str, &str, &str, &str); 7] = [
    (
        "ARRANGE",
        "Arrange",
        "arrangement",
        "Compose and edit the complete timeline",
    ),
    (
        "MIXER",
        "Mix",
        "mixer",
        "Balance tracks, routing and monitor levels",
    ),
    (
        "MIDI",
        "Edit",
        "piano",
        "Shape notes, rhythm and performance",
    ),
    (
        "AUDIO",
        "Sound",
        "waveform",
        "Inspect waveforms, edit clips and browse sounds",
    ),
    ("PLUGINS", "Browse", "library", "Instruments and effects"),
    ("MASTER", "Master", "meter", "Master and monitoring"),
    (
        "PROJECT",
        "Session",
        "project",
        "Tempo, media, exports and system state",
    ),
];

/// What palette Enter runs for a query: a palette special, a menu
/// action, a jump to a project object, a workspace destination, or a
/// tool panel to open.
#[derive(Clone)]
enum SpotlightEnterMatch {
    Special(SpotlightCommand),
    MenuAction(String),
    Track(u32),
    Clip(u32, i32),
    Marker(u32),
    Screen(String),
    Tool(SpotlightTool),
}

/// One menu-table entry painted in the palette, kept with its menu
/// section so results group under File, Edit, View, ... like a launcher.
#[derive(Clone)]
struct SpotlightMenuEntry {
    section: String,
    label: String,
    action_id: String,
    disabled: bool,
    checked: bool,
}

/// Palette search: every whitespace-separated token has to match the
/// label either as a substring or as a character subsequence, so
/// "tl" finds TOGGLE LOOP and "save proj" finds Save Project.
fn spotlight_matches(query: &str, label: &str) -> bool {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return true;
    }
    let label = label.to_lowercase();
    query.split_whitespace().all(|token| {
        if label.contains(token) {
            return true;
        }
        let mut chars = label.chars();
        token
            .chars()
            .all(|needle| chars.by_ref().any(|c| c == needle))
    })
}

/// First palette entry Enter runs for `query`, in paint order: the
/// specials first (an empty query matches the first special, as
/// before), then the menu entries in table order, skipping covered
/// ids (entered as their special) and disabled entries (their buttons
/// paint but cannot be clicked). `None` means no painted entry
/// matches. Pure so Enter's first-match order can be pinned without a
/// harness.
fn spotlight_enter_match(
    query: &str,
    menu_entries: &[(String, String, bool, bool)],
) -> Option<SpotlightEnterMatch> {
    for (label, command) in SPOTLIGHT_COMMANDS {
        if spotlight_matches(query, label) {
            return Some(SpotlightEnterMatch::Special(command));
        }
    }
    for (label, action_id, disabled, _checked) in menu_entries {
        if *disabled || SPOTLIGHT_COVERED_MENU_IDS.contains(&action_id.as_str()) {
            continue;
        }
        if spotlight_matches(query, label) {
            return Some(SpotlightEnterMatch::MenuAction(action_id.clone()));
        }
    }
    None
}

/// Omnibox Enter target: specials first (as before), then project
/// objects for non-empty queries in the same order the palette paints
/// them (tracks, clips, markers, tools, workspaces), then menu entries.
/// Kept separate from `spotlight_enter_match` so the command-only
/// ordering tests stay pinned without a harness.
fn spotlight_search_target(
    query: &str,
    menu_entries: &[(String, String, bool, bool)],
    tracks: &[ArrangeTrack],
    markers: &[ArrangeMarker],
) -> Option<SpotlightEnterMatch> {
    let mut specials: Vec<(&str, SpotlightCommand)> = SPOTLIGHT_COMMANDS
        .into_iter()
        .filter(|(label, _)| spotlight_matches(query, label))
        .collect();
    specials.sort_by_key(|(label, _)| std::cmp::Reverse(spotlight_match_score(query, label)));
    if let Some((_, command)) = specials.first() {
        return Some(SpotlightEnterMatch::Special(*command));
    }
    if !query.trim().is_empty() {
        let mut track_hits: Vec<(u32, i32)> = tracks
            .iter()
            .filter(|track| !track.name.trim().is_empty() && spotlight_matches(query, &track.name))
            .map(|track| (track.id, spotlight_match_score(query, &track.name)))
            .collect();
        track_hits.sort_by_key(|(_, score)| std::cmp::Reverse(*score));
        if let Some(&(track_id, _)) = track_hits.first() {
            return Some(SpotlightEnterMatch::Track(track_id));
        }
        let mut clip_hits: Vec<(u32, i32, i32)> = tracks
            .iter()
            .flat_map(|track| {
                track.clips.iter().filter_map(move |clip| {
                    (!clip.name.trim().is_empty() && spotlight_matches(query, &clip.name))
                        .then_some((track.id, clip.id, spotlight_match_score(query, &clip.name)))
                })
            })
            .collect();
        clip_hits.sort_by_key(|(_, _, score)| std::cmp::Reverse(*score));
        if let Some(&(track_id, clip_id, _)) = clip_hits.first() {
            return Some(SpotlightEnterMatch::Clip(track_id, clip_id));
        }
        let mut marker_hits: Vec<(u32, i32)> = markers
            .iter()
            .filter(|marker| {
                !marker.label.trim().is_empty() && spotlight_matches(query, &marker.label)
            })
            .map(|marker| (marker.id, spotlight_match_score(query, &marker.label)))
            .collect();
        marker_hits.sort_by_key(|(_, score)| std::cmp::Reverse(*score));
        if let Some(&(marker_id, _)) = marker_hits.first() {
            return Some(SpotlightEnterMatch::Marker(marker_id));
        }
        let mut tool_hits: Vec<(SpotlightTool, i32)> = SPOTLIGHT_TOOLS
            .into_iter()
            .filter_map(|tool| {
                let score = spotlight_match_score(query, tool.label())
                    .max(spotlight_match_score(query, tool.summary()));
                (score > 0).then_some((tool, score))
            })
            .collect();
        tool_hits.sort_by_key(|(_, score)| std::cmp::Reverse(*score));
        if let Some(&(tool, _)) = tool_hits.first() {
            return Some(SpotlightEnterMatch::Tool(tool));
        }
        let mut screen_hits: Vec<(&str, i32)> = SPOTLIGHT_SCREENS
            .into_iter()
            .filter_map(|(screen, label, _glyph, summary)| {
                let score = spotlight_match_score(query, label)
                    .max(spotlight_match_score(query, screen))
                    .max(spotlight_match_score(query, summary));
                (score > 0).then_some((screen, score))
            })
            .collect();
        screen_hits.sort_by_key(|(_, score)| std::cmp::Reverse(*score));
        if let Some(&(screen, _)) = screen_hits.first() {
            return Some(SpotlightEnterMatch::Screen(screen.to_owned()));
        }
    }
    for (label, action_id, disabled, _checked) in menu_entries {
        if *disabled || SPOTLIGHT_COVERED_MENU_IDS.contains(&action_id.as_str()) {
            continue;
        }
        if spotlight_matches(query, label) {
            return Some(SpotlightEnterMatch::MenuAction(action_id.clone()));
        }
    }
    None
}

/// Relevance score for one palette label: exact match, prefix, word
/// prefix, substring, word substring and finally the fuzzy subsequence
/// from `spotlight_matches`. Higher scores paint and Enter first, so
/// typing "drums" puts the DRUMS track above an incidental subsequence.
fn spotlight_match_score(query: &str, label: &str) -> i32 {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return 0;
    }
    let label = label.to_lowercase();
    if label == query {
        1_000
    } else if label.starts_with(&query) {
        800
    } else if label
        .split_whitespace()
        .any(|word| word.starts_with(&query))
    {
        700
    } else if label.contains(&query) {
        600
    } else if label.split_whitespace().any(|word| word.contains(&query)) {
        500
    } else if spotlight_matches(&query, &label) {
        // Fuzzy fallback: compact matches score higher than scattered
        // character hits, but always below every literal match.
        200 - (label.chars().count() as i32 / 4).min(150)
    } else {
        0
    }
}

fn spotlight_special_key(command: SpotlightCommand) -> Option<String> {
    SPOTLIGHT_COMMANDS
        .iter()
        .position(|(_, candidate)| *candidate == command)
        .map(|index| format!("special:{index}"))
}

fn spotlight_menu_key(action_id: &str) -> String {
    format!("menu:{action_id}")
}

fn resolve_spotlight_recent(
    key: &str,
    menu_entries: &[SpotlightMenuEntry],
) -> Option<SpotlightEnterMatch> {
    if let Some(index) = key.strip_prefix("special:") {
        let index: usize = index.parse().ok()?;
        let (_, command) = SPOTLIGHT_COMMANDS.get(index)?;
        return Some(SpotlightEnterMatch::Special(*command));
    }
    if let Some(action_id) = key.strip_prefix("menu:") {
        let entry = menu_entries.iter().find(|entry| {
            entry.action_id == action_id
                && !entry.disabled
                && !SPOTLIGHT_COVERED_MENU_IDS.contains(&entry.action_id.as_str())
        })?;
        return Some(SpotlightEnterMatch::MenuAction(entry.action_id.clone()));
    }
    None
}

/// Moves `key` to the front of the RECENT list, de-duplicating and
/// keeping only the newest `SPOTLIGHT_RECENT_LIMIT` entries.
fn push_spotlight_recent(recent: &ame_ui::app::State<Vec<String>>, key: String) {
    let mut list = recent.get();
    list.retain(|existing| existing != &key);
    list.insert(0, key);
    list.truncate(SPOTLIGHT_RECENT_LIMIT);
    recent.set(list);
}

/// Splits a menu-table label like `Undo Set Tempo  Ctrl+Z` into the
/// visible name and its shortcut suffix when one is present.
fn split_spotlight_label(label: &str) -> (String, Option<String>) {
    if let Some((name, shortcut)) = label.rsplit_once("  ") {
        let shortcut = shortcut.trim();
        if !shortcut.is_empty() && (shortcut.contains('+') || shortcut.starts_with('⌘')) {
            return (name.trim().to_owned(), Some(shortcut.to_owned()));
        }
    }
    (label.to_owned(), None)
}

/// Shortcut hints for menu actions whose bindings are wired in
/// `on_shortcut` even though the menu label carries no suffix.
fn spotlight_shortcut_for(action_id: &str) -> Option<&'static str> {
    match action_id {
        "project.save" => Some("Ctrl+S"),
        "project.save_as" => Some("Ctrl+Shift+S"),
        "project.undo" => Some("Ctrl+Z"),
        "project.redo" => Some("Ctrl+Shift+Z"),
        _ => None,
    }
}

/// Shortcut hints for palette specials whose global keys are wired in
/// `on_shortcut`.
fn spotlight_special_shortcut(command: SpotlightCommand) -> Option<&'static str> {
    match command {
        SpotlightCommand::TogglePlay => Some("Space"),
        SpotlightCommand::ToggleLoop => Some("L"),
        SpotlightCommand::Undo => Some("Ctrl+Z"),
        SpotlightCommand::Save => Some("Ctrl+S"),
        _ => None,
    }
}

/// One full-width palette row: optional checked mark, name, and a
/// right-aligned shortcut hint.
fn spotlight_row_content(
    title: &str,
    shortcut: Option<&str>,
    checked: bool,
    row_width: u32,
) -> View {
    let mut children = Vec::with_capacity(4);
    if checked {
        children.push(icons::sized_icon("check", 14));
    }
    children.push(View::Text(title.to_owned()).font_size(13));
    children.push(View::Spacer);
    if let Some(shortcut) = shortcut {
        children.push(View::Caption(shortcut.to_owned()));
    }
    View::AlignedStack {
        axis: ame_ui::view::StackAxis::Horizontal,
        spacing: 8,
        align_items: ame_ui::view::CrossAlignment::Center,
        children,
    }
    .frame(Some(row_width), Some(30))
}

fn spotlight_short_detail(detail: &str) -> String {
    if detail.chars().count() <= 40 {
        detail.to_owned()
    } else {
        let kept: String = detail.chars().take(39).collect();
        format!("{}…", kept.trim_end())
    }
}

/// One navigation result row: glyph, object name, and a dim right-hand
/// context detail (track kind, clip position, tool workspace, ...).
fn spotlight_nav_row(glyph: &str, title: &str, detail: &str, row_width: u32) -> View {
    View::AlignedStack {
        axis: ame_ui::view::StackAxis::Horizontal,
        spacing: 10,
        align_items: ame_ui::view::CrossAlignment::Center,
        children: vec![
            icons::sized_icon(glyph, 16),
            View::Text(title.to_owned()).font_size(13),
            View::Spacer,
            View::Caption(spotlight_short_detail(detail)),
        ],
    }
    .frame(Some(row_width), Some(30))
}

/// Owned handles spotlight command execution needs. Button
/// closures and the palette-Enter dispatch share
/// `run_local_spotlight_command` (batch 435) instead of each
/// cloning a dozen states into its own closure.
#[derive(Clone)]
struct SpotlightDeps {
    core: Option<std::rc::Rc<hirari_core_bridge::HirariCore>>,
    transport_commands: std::rc::Rc<std::cell::RefCell<Vec<TransportCommand>>>,
    loop_enabled: ame_ui::app::State<bool>,
    metronome_enabled: ame_ui::app::State<bool>,
    transport_feedback: ame_ui::app::State<Option<String>>,
    arrange_snap_division: ame_ui::app::State<f32>,
    arrange_zoom: ame_ui::app::State<f32>,
    arrange_locked: ame_ui::app::State<bool>,
    dirty_layout: std::rc::Rc<std::cell::Cell<u64>>,
    pending_midi: DialogSlot,
    save_dialog_open: ame_ui::app::State<bool>,
    spotlight_recent: ame_ui::app::State<Vec<String>>,
}

/// Executes a locally dispatched spotlight command. Save, New and
/// RenderMaster never reach here from their buttons (they are
/// ActionOnly and dispatch centrally); their arms stay empty for
/// exhaustiveness, as before.
fn run_local_spotlight_command(deps: &SpotlightDeps, command: SpotlightCommand) {
    let Some(core) = &deps.core else { return };
    if let Some(key) = spotlight_special_key(command) {
        push_spotlight_recent(&deps.spotlight_recent, key);
    }
    match command {
        SpotlightCommand::TogglePlay => {
            deps.transport_commands
                .borrow_mut()
                .push(TransportCommand::TogglePlay);
        }
        SpotlightCommand::ToggleLoop => {
            // Transport-bar pattern: `set_loop` is
            // void (and refuses during a recording
            // preview), so re-read the engine truth
            // after the set and only move the local
            // mirror on a match.
            let target = !deps.loop_enabled.get();
            let accepted = {
                core.set_loop(target);
                core.is_loop_enabled() == target
            };
            let report = deps.transport_feedback.clone();
            if engine_checked(accepted, "Toggle loop", move |msg| {
                report.set(Some(msg));
            }) {
                deps.loop_enabled.set(target);
            }
        }
        SpotlightCommand::ToggleMetronome => {
            // Same re-read-verify as transport:
            // `set_metronome_enabled` is void, so
            // only move the mirror when the engine
            // readback matches the target.
            let target = !deps.metronome_enabled.get();
            let accepted = {
                core.set_metronome_enabled(target);
                core.is_metronome_enabled() == target
            };
            let report = deps.transport_feedback.clone();
            if engine_checked(accepted, "Toggle metronome", move |msg| {
                report.set(Some(msg));
            }) {
                deps.metronome_enabled.set(target);
            }
        }
        // Intentionally empty here: these dispatch
        // centrally via the "spotlight.save project"
        // / "spotlight.new project" action aliases in
        // `view.rs`, which the framework fires
        // alongside this press.
        SpotlightCommand::Save | SpotlightCommand::New => {}
        SpotlightCommand::SnapCycle => {
            const DIVISIONS: [u32; 5] = [1, 2, 4, 8, 16];
            let current = deps.arrange_snap_division.get() as u32;
            let next = DIVISIONS
                .iter()
                .find(|division| **division > current)
                .copied()
                .unwrap_or(DIVISIONS[0]);
            deps.arrange_snap_division.set(next as f32);
        }
        SpotlightCommand::ZoomIn => {
            deps.arrange_zoom
                .set((deps.arrange_zoom.get() * 1.25).min(ARRANGE_ZOOM_MAX));
        }
        SpotlightCommand::ZoomOut => {
            deps.arrange_zoom
                .set((deps.arrange_zoom.get() / 1.25).max(ARRANGE_ZOOM_MIN));
        }
        SpotlightCommand::Fit => {
            deps.arrange_zoom.set(1.0);
        }
        // Intentionally empty here: this dispatches
        // centrally via the "spotlight.render master"
        // action alias in `view.rs`, which the
        // framework fires alongside this press.
        SpotlightCommand::RenderMaster => {}
        SpotlightCommand::ExportMidi => {
            // Same wired flow as the export card's
            // MIDI button: defer while a save dialog
            // is already open or a MIDI dialog is
            // pending, otherwise launch into the
            // shared pending slot the poll drains.
            // A busy deferral reports on the feedback
            // line (the loop/metronome failure channel
            // above) instead of dead-clicking quietly.
            if deps.save_dialog_open.get() || dialog_slot_pending(&deps.pending_midi) {
                deps.transport_feedback
                    .set(Some("EXPORT MIDI: ANOTHER FILE DIALOG IS OPEN".to_owned()));
                return;
            }
            let dialog = ame_ui::platform::NativeFileDialog::new()
                .set_file_name("project.mid")
                .add_filter("MIDI file", &["mid", "midi"]);
            store_dialog_handle(&deps.pending_midi, dialog.save_file_handle());
        }
        SpotlightCommand::LockToggle => {
            deps.arrange_locked.set(!deps.arrange_locked.get());
            deps.dirty_layout
                .set(deps.dirty_layout.get().wrapping_add(1));
        }
        SpotlightCommand::Undo => {
            let _ = core.undo();
        }
    }
}

impl HirariAmeApp {
    fn spotlight_deps(&self) -> SpotlightDeps {
        SpotlightDeps {
            core: self.core.clone(),
            transport_commands: self.transport_commands.clone(),
            loop_enabled: self.loop_enabled.clone(),
            metronome_enabled: self.metronome_enabled.clone(),
            transport_feedback: self.transport_feedback.clone(),
            arrange_snap_division: self.arrange_snap_division.clone(),
            arrange_zoom: self.arrange_zoom.clone(),
            arrange_locked: self.arrange_locked.clone(),
            dirty_layout: self.dirty_layout.clone(),
            pending_midi: self.pending_midi.clone(),
            save_dialog_open: self.save_dialog_open.clone(),
            spotlight_recent: self.spotlight_recent.clone(),
        }
    }

    /// Records a palette special dispatched through the central
    /// action aliases (Save/New/RenderMaster) as a recent entry.
    pub(in crate::ameui) fn note_spotlight_special_recent(&self, command: SpotlightCommand) {
        if let Some(key) = spotlight_special_key(command) {
            push_spotlight_recent(&self.spotlight_recent, key);
        }
    }

    /// The State<bool> that opens one omnibox tool panel.
    fn spotlight_tool_state(&self, tool: SpotlightTool) -> ame_ui::app::State<bool> {
        match tool {
            SpotlightTool::Chords => self.show_chords.clone(),
            SpotlightTool::StepSeq => self.show_step_seq.clone(),
            SpotlightTool::MidiLearn => self.show_midi.clone(),
            SpotlightTool::Notation => self.show_notation.clone(),
            SpotlightTool::Mpe => self.show_mpe.clone(),
            SpotlightTool::NoteExpr => self.show_note_expr.clone(),
            SpotlightTool::Modifiers => self.show_midi_modifiers.clone(),
            SpotlightTool::ChordPads => self.show_chord_pads.clone(),
            SpotlightTool::Arpeggiator => self.show_arpeggiator.clone(),
            SpotlightTool::Sampler => self.show_sampler.clone(),
            SpotlightTool::Sends => self.show_sends.clone(),
            SpotlightTool::ControlRoom => self.show_control_room.clone(),
            SpotlightTool::Vca => self.show_vca.clone(),
            SpotlightTool::Snapshots => self.show_snapshots.clone(),
            SpotlightTool::NativeMixerControls => self.show_native_mixer_controls.clone(),
            SpotlightTool::Diagnostics => self.show_diagnostics.clone(),
            SpotlightTool::MoufuHub => self.show_moufu.clone(),
            SpotlightTool::Video => self.show_video.clone(),
        }
    }

    pub(in crate::ameui) fn open_spotlight_tool(&mut self, tool: SpotlightTool) {
        self.workspace_screen.set(tool.workspace().to_owned());
        self.spotlight_tool_state(tool).set(true);
        self.show_spotlight.set(false);
        self.spotlight_query.set(String::new());
        self.status.set(format!("{} PANEL OPEN", tool.label()));
    }

    pub(in crate::ameui) fn go_to_spotlight_track(&mut self, track_id: u32) {
        let name = self.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|track| track.id == track_id)
                .map(|track| track.name.clone())
        });
        if name.is_none() {
            return;
        }
        self.piano_track.set(track_id);
        self.selected_clip.set(None);
        self.selected_clips.set(Vec::new());
        self.workspace_screen.set("ARRANGE".to_owned());
        self.show_spotlight.set(false);
        self.spotlight_query.set(String::new());
        if let Some(name) = name {
            self.status.set(format!("TRACK {name} SELECTED"));
        }
    }

    pub(in crate::ameui) fn go_to_spotlight_clip(&mut self, track_id: u32, clip_id: i32) {
        let found = self.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|track| track.id == track_id)
                .and_then(|track| {
                    track
                        .clips
                        .iter()
                        .find(|clip| clip.id == clip_id)
                        .map(|clip| (clip.name.clone(), clip.start_beat))
                })
        });
        let Some((name, start)) = found else { return };
        self.piano_track.set(track_id);
        self.selected_clip.set(Some((track_id, clip_id)));
        self.selected_clips.set(vec![(track_id, clip_id)]);
        self.playhead_beats.set(f64::from(start));
        if let Some(core) = &self.core {
            core.set_playhead(core.beats_to_samples(f64::from(start)));
        }
        self.workspace_screen.set("ARRANGE".to_owned());
        self.show_spotlight.set(false);
        self.spotlight_query.set(String::new());
        self.status.set(format!("CLIP {name} AT BEAT {start:.2}"));
    }

    pub(in crate::ameui) fn go_to_spotlight_marker(&mut self, marker_id: u32) {
        let found = self.markers.with(|markers| {
            markers
                .iter()
                .find(|marker| marker.id == marker_id)
                .map(|marker| (marker.label.clone(), marker.beat))
        });
        let Some((label, beat)) = found else { return };
        self.playhead_beats.set(beat);
        if let Some(core) = &self.core {
            core.set_playhead(core.beats_to_samples(beat));
        }
        self.workspace_screen.set("ARRANGE".to_owned());
        self.show_spotlight.set(false);
        self.spotlight_query.set(String::new());
        self.status.set(format!("MARKER {label} AT BEAT {beat:.2}"));
    }

    pub(in crate::ameui) fn go_to_spotlight_screen(&mut self, screen: &str) {
        self.workspace_screen.set(screen.to_owned());
        self.show_spotlight.set(false);
        self.spotlight_query.set(String::new());
        self.status.set(format!("WORKSPACE {screen}"));
    }

    /// Palette Enter: runs the first painted entry matching the
    /// submitted query and closes the palette, in the same order the
    /// buttons paint (recent on an empty query, then specials, then
    /// menu entries). Save/New/RenderMaster take the same central
    /// dispatch their buttons use; other specials run locally; a menu
    /// entry forwards its action id into the central dispatch its
    /// button relies on. No match keeps the palette open and reports
    /// through the transport feedback.
    pub(in crate::ameui) fn run_first_spotlight_match(&mut self, query: &str) {
        // Menu entries in the same collection order the palette
        // paints them below the specials, so Enter's first match is
        // the first matching painted button.
        let snapshot = self.menu_snapshot();
        let mut section_entries: Vec<SpotlightMenuEntry> = Vec::new();
        for (section, items) in Self::build_menu_table(&snapshot) {
            collect_menu_section_items(&section, &items, &mut section_entries);
        }
        let mut menu_entries: Vec<(String, String, bool, bool)> = Vec::new();
        for entry in &section_entries {
            menu_entries.push((
                entry.label.clone(),
                entry.action_id.clone(),
                entry.disabled,
                entry.checked,
            ));
        }
        let tracks = self.tracks.get();
        let markers = self.markers.get();
        let recent_match = if query.trim().is_empty() {
            self.spotlight_recent
                .get()
                .iter()
                .find_map(|key| resolve_spotlight_recent(key, &section_entries))
        } else {
            None
        };
        let Some(command) = recent_match
            .or_else(|| spotlight_search_target(query, &menu_entries, &tracks, &markers))
        else {
            self.transport_feedback
                .set(Some("SPOTLIGHT: NO MATCHING COMMAND".to_owned()));
            return;
        };
        match &command {
            SpotlightEnterMatch::Special(special) => {
                if let Some(key) = spotlight_special_key(*special) {
                    push_spotlight_recent(&self.spotlight_recent, key);
                }
            }
            SpotlightEnterMatch::MenuAction(action_id) => {
                push_spotlight_recent(&self.spotlight_recent, spotlight_menu_key(action_id));
            }
            SpotlightEnterMatch::Track(_)
            | SpotlightEnterMatch::Clip(..)
            | SpotlightEnterMatch::Marker(_)
            | SpotlightEnterMatch::Screen(_)
            | SpotlightEnterMatch::Tool(_) => {}
        }
        self.show_spotlight.set(false);
        self.spotlight_query.set(String::new());
        match command {
            SpotlightEnterMatch::Special(SpotlightCommand::Save) => self.request_project_save(),
            SpotlightEnterMatch::Special(SpotlightCommand::New) => {
                self.request_project_transition(ProjectTransition::New)
            }
            SpotlightEnterMatch::Special(SpotlightCommand::RenderMaster) => {
                self.choose_audio_export(AudioExportKind::Mix)
            }
            SpotlightEnterMatch::Special(other) => {
                let deps = self.spotlight_deps();
                run_local_spotlight_command(&deps, other);
            }
            SpotlightEnterMatch::MenuAction(action_id) => {
                // Menu buttons carry no on_press, so central dispatch
                // is their only path; forward exactly once, the same
                // synthetic ActionInvoked the native-menu path uses.
                <HirariAmeApp as ame_ui::app::App>::on_event(
                    self,
                    &ame_ui::event::AmeEvent::ActionInvoked {
                        target: ame_ui::view::ViewId(0),
                        action_id,
                        value: None,
                    },
                );
            }
            SpotlightEnterMatch::Track(track_id) => self.go_to_spotlight_track(track_id),
            SpotlightEnterMatch::Clip(track_id, clip_id) => {
                self.go_to_spotlight_clip(track_id, clip_id)
            }
            SpotlightEnterMatch::Marker(marker_id) => self.go_to_spotlight_marker(marker_id),
            SpotlightEnterMatch::Screen(screen) => self.go_to_spotlight_screen(&screen),
            SpotlightEnterMatch::Tool(tool) => self.open_spotlight_tool(tool),
        }
    }

    /// Quick command palette as an Arc-style modal launcher: a
    /// frosted, pointer-lit panel over a dimmed scrim with the query
    /// field pinned on top, a scrollable grouped result list
    /// (RECENT, QUICK ACTIONS, then each menu section) with shortcut
    /// hints and the top Enter target highlighted, and an empty state
    /// when nothing matches.
    pub(crate) fn spotlight_card_view(&self) -> View {
        let palette_width = self
            .viewport_width
            .get()
            .saturating_sub(120)
            .clamp(520, 760);
        let row_width = palette_width.saturating_sub(64);
        let query_state = self.spotlight_query.clone();
        let query_field = TextFieldView::new(
            self.spotlight_query.get(),
            "Search tracks, clips, tools, commands...",
        )
        .change_action_id("spotlight.query")
        .submit_action_id("spotlight.query")
        // #129: the palette field takes focus when the
        // spotlight opens (upstream focuses an autofocus field
        // once per mount), so typing filters immediately
        // instead of needing a click first.
        .autofocus(true)
        .on_change(move |value| query_state.set(value));
        // Enter submits via submit_action_id above; the central
        // "spotlight.query" arm runs the first match (batch 435).
        let deps = self.spotlight_deps();
        let filter = self.spotlight_query.get();
        let snapshot = self.menu_snapshot();
        let mut menu_entries: Vec<SpotlightMenuEntry> = Vec::new();
        for (section, items) in Self::build_menu_table(&snapshot) {
            collect_menu_section_items(&section, &items, &mut menu_entries);
        }
        let mut flat_menu_entries: Vec<(String, String, bool, bool)> = Vec::new();
        for entry in &menu_entries {
            flat_menu_entries.push((
                entry.label.clone(),
                entry.action_id.clone(),
                entry.disabled,
                entry.checked,
            ));
        }
        let tracks_state = self.tracks.get();
        let markers_state = self.markers.get();
        let recent_keys = self.spotlight_recent.get();
        let enter_target = if filter.trim().is_empty() {
            recent_keys
                .iter()
                .find_map(|key| resolve_spotlight_recent(key, &menu_entries))
                .or_else(|| spotlight_enter_match(&filter, &flat_menu_entries))
        } else {
            spotlight_search_target(&filter, &flat_menu_entries, &tracks_state, &markers_state)
        };
        let top_key = enter_target.as_ref().map(|target| match target {
            SpotlightEnterMatch::Special(command) => {
                spotlight_special_key(*command).unwrap_or_default()
            }
            SpotlightEnterMatch::MenuAction(action_id) => spotlight_menu_key(action_id),
            SpotlightEnterMatch::Track(id) => format!("track:{id}"),
            SpotlightEnterMatch::Clip(track, clip) => format!("clip:{track}:{clip}"),
            SpotlightEnterMatch::Marker(id) => format!("marker:{id}"),
            SpotlightEnterMatch::Screen(screen) => format!("screen:{screen}"),
            SpotlightEnterMatch::Tool(tool) => format!("tool:{}", tool.label()),
        });
        let special_button = |label: &str, command: SpotlightCommand, is_top: bool| -> View {
            let deps = deps.clone();
            let (title, suffix) = split_spotlight_label(label);
            let shortcut =
                suffix.or_else(|| spotlight_special_shortcut(command).map(str::to_owned));
            let content = spotlight_row_content(&title, shortcut.as_deref(), false, row_width);
            let button = ButtonView::new(label.to_owned())
                .content(content)
                .action_id(format!("spotlight.{}", label.to_lowercase()))
                .press_scale(0.985)
                // #131: exactly one dispatch path per entry.
                // Save/New/RenderMaster dispatch centrally (their
                // on_press arms above are intentionally empty), so
                // they are ActionOnly; every other special runs
                // locally and its spotlight.* id is not handled
                // centrally, so it is LocalOnly.
                .press_handling(
                    if matches!(
                        command,
                        SpotlightCommand::Save
                            | SpotlightCommand::New
                            | SpotlightCommand::RenderMaster
                    ) {
                        ame_ui::view::ButtonPressHandling::ActionOnly
                    } else {
                        ame_ui::view::ButtonPressHandling::LocalOnly
                    },
                )
                .on_press(move |_| run_local_spotlight_command(&deps, command));
            if is_top {
                button.primary().into()
            } else {
                button.ghost().into()
            }
        };
        let menu_button = |entry: &SpotlightMenuEntry, is_top: bool| -> View {
            let (title, suffix) = split_spotlight_label(&entry.label);
            let shortcut =
                suffix.or_else(|| spotlight_shortcut_for(&entry.action_id).map(str::to_owned));
            let content =
                spotlight_row_content(&title, shortcut.as_deref(), entry.checked, row_width);
            let recent_state = self.spotlight_recent.clone();
            let key = spotlight_menu_key(&entry.action_id);
            let button = ButtonView::new(entry.label.clone())
                .content(content)
                .action_id(entry.action_id.clone())
                .press_scale(0.985)
                .disabled(entry.disabled)
                // Default press handling (Both) keeps central
                // dispatch on the menu action id while this local
                // handler only remembers the command as recent.
                .on_press(move |_| push_spotlight_recent(&recent_state, key.clone()));
            if is_top && !entry.disabled {
                button.primary().into()
            } else {
                button.ghost().into()
            }
        };

        let mut result_rows: Vec<View> = Vec::new();
        let mut result_count = 0usize;
        // Only the first row matching the Enter target gets the primary
        // highlight, so a recent command that also appears under Quick
        // Actions is lit once instead of twice.
        let mut top_highlighted = false;
        if filter.trim().is_empty() && !recent_keys.is_empty() {
            let mut rows: Vec<View> = Vec::new();
            for key in recent_keys.iter().take(SPOTLIGHT_RECENT_LIMIT) {
                match resolve_spotlight_recent(key, &menu_entries) {
                    Some(SpotlightEnterMatch::Special(command)) => {
                        let label = SPOTLIGHT_COMMANDS
                            .iter()
                            .find(|(_, candidate)| *candidate == command)
                            .map(|(label, _)| *label)
                            .unwrap_or("COMMAND");
                        let is_top = !top_highlighted
                            && top_key.as_deref() == spotlight_special_key(command).as_deref();
                        top_highlighted |= is_top;
                        rows.push(special_button(label, command, is_top));
                    }
                    Some(SpotlightEnterMatch::MenuAction(action_id)) => {
                        if let Some(entry) = menu_entries
                            .iter()
                            .find(|entry| entry.action_id == action_id)
                        {
                            let is_top = !top_highlighted
                                && top_key.as_deref()
                                    == Some(spotlight_menu_key(&entry.action_id).as_str());
                            top_highlighted |= is_top;
                            rows.push(menu_button(entry, is_top));
                        }
                    }
                    Some(_) => {}
                    None => {}
                }
            }
            if !rows.is_empty() {
                result_count += rows.len();
                result_rows.push(View::HStack(vec![
                    icons::sized_icon("recent", 14),
                    View::Caption("RECENT".to_owned()),
                ]));
                result_rows.extend(rows);
            }
        }
        let mut special_matches: Vec<(&str, SpotlightCommand)> = SPOTLIGHT_COMMANDS
            .into_iter()
            .filter(|(label, _)| spotlight_matches(&filter, label))
            .collect();
        special_matches
            .sort_by_key(|(label, _)| std::cmp::Reverse(spotlight_match_score(&filter, label)));
        if !special_matches.is_empty() {
            result_rows.push(View::HStack(vec![
                icons::sized_icon("command", 14),
                View::Caption("QUICK ACTIONS".to_owned()),
            ]));
            for (label, command) in special_matches {
                let is_top = !top_highlighted
                    && top_key.as_deref() == spotlight_special_key(command).as_deref();
                top_highlighted |= is_top;
                result_rows.push(special_button(label, command, is_top));
                result_count += 1;
            }
        }
        if !filter.trim().is_empty() {
            let workspace_state = self.workspace_screen.clone();
            let show_state = self.show_spotlight.clone();
            let reset_query = self.spotlight_query.clone();
            let status_state = self.status.clone();
            let piano_track_state = self.piano_track.clone();
            let selected_clip_state = self.selected_clip.clone();
            let selected_clips_state = self.selected_clips.clone();
            let playhead_state = self.playhead_beats.clone();
            let core_nav = self.core.clone();
            let mut track_rows: Vec<&ArrangeTrack> = tracks_state
                .iter()
                .filter(|track| {
                    !track.name.trim().is_empty() && spotlight_matches(&filter, &track.name)
                })
                .collect();
            track_rows.sort_by_key(|track| {
                std::cmp::Reverse(spotlight_match_score(&filter, &track.name))
            });
            if !track_rows.is_empty() {
                result_rows.push(View::HStack(vec![
                    icons::sized_icon("arrangement", 14),
                    View::Caption("TRACKS".to_owned()),
                ]));
                for track in track_rows {
                    let key = format!("track:{}", track.id);
                    let is_top = !top_highlighted && top_key.as_deref() == Some(key.as_str());
                    top_highlighted |= is_top;
                    let title = track.name.clone();
                    let detail = format!(
                        "TRACK · {} · {} CLIPS",
                        track.kind.to_uppercase(),
                        track.clips.len()
                    );
                    let content = spotlight_nav_row("arrangement", &title, &detail, row_width);
                    let piano = piano_track_state.clone();
                    let workspace = workspace_state.clone();
                    let show = show_state.clone();
                    let reset = reset_query.clone();
                    let status = status_state.clone();
                    let selected_clip = selected_clip_state.clone();
                    let selected_clips = selected_clips_state.clone();
                    let track_id = track.id;
                    let track_name = title.clone();
                    let button = ButtonView::new(title)
                        .content(content)
                        .action_id(format!("spotlight.track.{track_id}"))
                        .press_scale(0.985)
                        .press_handling(ame_ui::view::ButtonPressHandling::LocalOnly)
                        .on_press(move |_| {
                            piano.set(track_id);
                            selected_clip.set(None);
                            selected_clips.set(Vec::new());
                            workspace.set("ARRANGE".to_owned());
                            status.set(format!("TRACK {track_name} SELECTED"));
                            show.set(false);
                            reset.set(String::new());
                        });
                    let button: View = if is_top {
                        button.primary().into()
                    } else {
                        button.ghost().into()
                    };
                    result_rows.push(button);
                    result_count += 1;
                }
            }
            let mut clip_rows: Vec<(&ArrangeTrack, &ArrangeClip)> = tracks_state
                .iter()
                .flat_map(|track| track.clips.iter().map(move |clip| (track, clip)))
                .filter(|(_, clip)| {
                    !clip.name.trim().is_empty() && spotlight_matches(&filter, &clip.name)
                })
                .collect();
            clip_rows.sort_by_key(|(_, clip)| {
                std::cmp::Reverse(spotlight_match_score(&filter, &clip.name))
            });
            if !clip_rows.is_empty() {
                result_rows.push(View::HStack(vec![
                    icons::sized_icon("waveform", 14),
                    View::Caption("CLIPS".to_owned()),
                ]));
                for (track, clip) in clip_rows {
                    let key = format!("clip:{}:{}", track.id, clip.id);
                    let is_top = !top_highlighted && top_key.as_deref() == Some(key.as_str());
                    top_highlighted |= is_top;
                    let title = clip.name.clone();
                    let detail = format!("CLIP · {} · BEAT {:.2}", track.name, clip.start_beat);
                    let content = spotlight_nav_row("waveform", &title, &detail, row_width);
                    let piano = piano_track_state.clone();
                    let workspace = workspace_state.clone();
                    let show = show_state.clone();
                    let reset = reset_query.clone();
                    let status = status_state.clone();
                    let selected_clip = selected_clip_state.clone();
                    let selected_clips = selected_clips_state.clone();
                    let playhead = playhead_state.clone();
                    let core = core_nav.clone();
                    let track_id = track.id;
                    let clip_id = clip.id;
                    let clip_name = title.clone();
                    let start = clip.start_beat;
                    let button = ButtonView::new(title)
                        .content(content)
                        .action_id(format!("spotlight.clip.{track_id}.{clip_id}"))
                        .press_scale(0.985)
                        .press_handling(ame_ui::view::ButtonPressHandling::LocalOnly)
                        .on_press(move |_| {
                            piano.set(track_id);
                            selected_clip.set(Some((track_id, clip_id)));
                            selected_clips.set(vec![(track_id, clip_id)]);
                            playhead.set(f64::from(start));
                            if let Some(core) = &core {
                                core.set_playhead(core.beats_to_samples(f64::from(start)));
                            }
                            workspace.set("ARRANGE".to_owned());
                            status.set(format!("CLIP {clip_name} AT BEAT {start:.2}"));
                            show.set(false);
                            reset.set(String::new());
                        });
                    let button: View = if is_top {
                        button.primary().into()
                    } else {
                        button.ghost().into()
                    };
                    result_rows.push(button);
                    result_count += 1;
                }
            }
            let mut marker_rows: Vec<&ArrangeMarker> = markers_state
                .iter()
                .filter(|marker| {
                    !marker.label.trim().is_empty() && spotlight_matches(&filter, &marker.label)
                })
                .collect();
            marker_rows.sort_by_key(|marker| {
                std::cmp::Reverse(spotlight_match_score(&filter, &marker.label))
            });
            if !marker_rows.is_empty() {
                result_rows.push(View::HStack(vec![
                    icons::sized_icon("marker", 14),
                    View::Caption("MARKERS".to_owned()),
                ]));
                for marker in marker_rows {
                    let key = format!("marker:{}", marker.id);
                    let is_top = !top_highlighted && top_key.as_deref() == Some(key.as_str());
                    top_highlighted |= is_top;
                    let title = marker.label.clone();
                    let detail = format!("MARKER · BEAT {:.2}", marker.beat);
                    let content = spotlight_nav_row("marker", &title, &detail, row_width);
                    let workspace = workspace_state.clone();
                    let show = show_state.clone();
                    let reset = reset_query.clone();
                    let status = status_state.clone();
                    let playhead = playhead_state.clone();
                    let core = core_nav.clone();
                    let marker_id = marker.id;
                    let marker_label = title.clone();
                    let beat = marker.beat;
                    let button = ButtonView::new(title)
                        .content(content)
                        .action_id(format!("spotlight.marker.{marker_id}"))
                        .press_scale(0.985)
                        .press_handling(ame_ui::view::ButtonPressHandling::LocalOnly)
                        .on_press(move |_| {
                            playhead.set(beat);
                            if let Some(core) = &core {
                                core.set_playhead(core.beats_to_samples(beat));
                            }
                            workspace.set("ARRANGE".to_owned());
                            status.set(format!("MARKER {marker_label} AT BEAT {beat:.2}"));
                            show.set(false);
                            reset.set(String::new());
                        });
                    let button: View = if is_top {
                        button.primary().into()
                    } else {
                        button.ghost().into()
                    };
                    result_rows.push(button);
                    result_count += 1;
                }
            }
            let mut tool_rows: Vec<(SpotlightTool, i32)> = SPOTLIGHT_TOOLS
                .into_iter()
                .filter_map(|tool| {
                    let score = spotlight_match_score(&filter, tool.label())
                        .max(spotlight_match_score(&filter, tool.summary()));
                    (score > 0).then_some((tool, score))
                })
                .collect();
            tool_rows.sort_by_key(|(_, score)| std::cmp::Reverse(*score));
            if !tool_rows.is_empty() {
                result_rows.push(View::HStack(vec![
                    icons::sized_icon("synth", 14),
                    View::Caption("TOOLS".to_owned()),
                ]));
                for (tool, _score) in tool_rows {
                    let key = format!("tool:{}", tool.label());
                    let is_top = !top_highlighted && top_key.as_deref() == Some(key.as_str());
                    top_highlighted |= is_top;
                    let detail = format!("OPEN · {}", tool.workspace());
                    let content = spotlight_nav_row(tool.glyph(), tool.label(), &detail, row_width);
                    let workspace = workspace_state.clone();
                    let show = show_state.clone();
                    let reset = reset_query.clone();
                    let status = status_state.clone();
                    let tool_state = self.spotlight_tool_state(tool);
                    let label = tool.label();
                    let button = ButtonView::new(label)
                        .content(content)
                        .action_id(format!("spotlight.tool.{}", label.to_lowercase()))
                        .press_scale(0.985)
                        .press_handling(ame_ui::view::ButtonPressHandling::LocalOnly)
                        .on_press(move |_| {
                            workspace.set(tool.workspace().to_owned());
                            tool_state.set(true);
                            status.set(format!("{label} PANEL OPEN"));
                            show.set(false);
                            reset.set(String::new());
                        });
                    let button: View = if is_top {
                        button.primary().into()
                    } else {
                        button.ghost().into()
                    };
                    result_rows.push(button);
                    result_count += 1;
                }
            }
            let mut screen_rows: Vec<(&str, &str, &str, &str, i32)> = SPOTLIGHT_SCREENS
                .into_iter()
                .filter_map(|(screen, label, glyph, summary)| {
                    let score = spotlight_match_score(&filter, label)
                        .max(spotlight_match_score(&filter, screen))
                        .max(spotlight_match_score(&filter, summary));
                    (score > 0).then_some((screen, label, glyph, summary, score))
                })
                .collect();
            screen_rows.sort_by_key(|(_, _, _, _, score)| std::cmp::Reverse(*score));
            if !screen_rows.is_empty() {
                result_rows.push(View::HStack(vec![
                    icons::sized_icon("command", 14),
                    View::Caption("GO TO".to_owned()),
                ]));
                for (screen, label, glyph, _summary, _score) in screen_rows {
                    let key = format!("screen:{screen}");
                    let is_top = !top_highlighted && top_key.as_deref() == Some(key.as_str());
                    top_highlighted |= is_top;
                    let content = spotlight_nav_row(glyph, label, "WORKSPACE", row_width);
                    let workspace = workspace_state.clone();
                    let show = show_state.clone();
                    let reset = reset_query.clone();
                    let status = status_state.clone();
                    let screen_value = screen.to_owned();
                    let button = ButtonView::new(label)
                        .content(content)
                        .action_id(format!("spotlight.screen.{}", screen.to_lowercase()))
                        .press_scale(0.985)
                        .press_handling(ame_ui::view::ButtonPressHandling::LocalOnly)
                        .on_press(move |_| {
                            workspace.set(screen_value.clone());
                            status.set(format!("WORKSPACE {screen_value}"));
                            show.set(false);
                            reset.set(String::new());
                        });
                    let button: View = if is_top {
                        button.primary().into()
                    } else {
                        button.ghost().into()
                    };
                    result_rows.push(button);
                    result_count += 1;
                }
            }
        }
        let mut grouped: Vec<(String, Vec<SpotlightMenuEntry>)> = Vec::new();
        for entry in &menu_entries {
            if SPOTLIGHT_COVERED_MENU_IDS.contains(&entry.action_id.as_str()) {
                continue;
            }
            if !spotlight_matches(&filter, &entry.label) {
                continue;
            }
            if let Some((_, rows)) = grouped
                .iter_mut()
                .find(|(section, _)| section == &entry.section)
            {
                rows.push(entry.clone());
            } else {
                grouped.push((entry.section.clone(), vec![entry.clone()]));
            }
        }
        for (section, entries) in grouped {
            result_rows.push(View::HStack(vec![
                icons::sized_icon("list", 14),
                View::Caption(section.to_uppercase()),
            ]));
            for entry in &entries {
                let is_top = !top_highlighted
                    && top_key.as_deref() == Some(spotlight_menu_key(&entry.action_id).as_str());
                top_highlighted |= is_top;
                result_rows.push(menu_button(entry, is_top));
                result_count += 1;
            }
        }
        if result_count == 0 {
            result_rows.push(
                View::VStack(vec![
                    View::Center(vec![icons::sized_icon("search", 28)]),
                    View::Text("No matching commands".to_owned()).font_size(14),
                    View::Caption(
                        "Try a shorter keyword, or press Esc to close the palette.".to_owned(),
                    ),
                ])
                .padding(18),
            );
        }
        let results_height = self
            .viewport_height
            .get()
            .saturating_sub(240)
            .clamp(240, 560);
        let results = View::ScrollView {
            height: results_height,
            follow_bottom: false,
            scroll_to: None,
            children: vec![View::VStack(result_rows)],
        }
        .scrollbar(ame_ui::view::ScrollbarVisibility::Auto);
        let footer = View::HStack(vec![
            View::Caption(format!("{result_count} RESULTS")),
            View::Spacer,
            View::Caption("ENTER RUN · ESC CLOSE · CTRL+K TOGGLE".to_owned()),
        ]);
        let palette = View::VStack(vec![
            View::HStack(vec![
                icons::sized_icon("command", 18),
                View::Text("HIRARI COMMAND".to_owned())
                    .font_size(15)
                    .weight(ame_ui::view::TextWeight::Bold),
                View::Spacer,
                View::Caption("CTRL+K".to_owned()),
            ]),
            query_field.into(),
            results.into(),
            footer,
        ]);
        crate::ameui::view::frosted_frame(vec![palette], "#161322F5", "#5C517A", 16.0, 16, 10, 20)
            .frame(Some(palette_width), None)
            .pointer_lighting(true)
    }

    /// Wraps the shell in the palette modal overlay when the palette is
    /// open (and not in focus mode): a 55% dim scrim from `Overlay`,
    /// Escape/backdrop dismissal routed through `spotlight.dismiss`,
    /// and the dialog centered over the workspace.
    pub(in crate::ameui) fn with_spotlight_overlay(&self, base: View) -> View {
        if !self.show_spotlight.get() || self.focus_mode.get() {
            return base;
        }
        let palette = self.spotlight_card_view();
        View::Overlay {
            base: Box::new(base),
            foreground: Box::new(View::Center(vec![palette])),
            dismiss_action_id: Some("spotlight.dismiss".to_owned()),
        }
    }
}

/// Flatten a menu table (recursing into submenus) into leaf entries of
/// (label, action_id, disabled, checked), skipping separators. Pure so
/// the palette's menu coverage can be pinned without a harness.
fn collect_menu_action_items(
    items: &[ame_ui::view::ContextMenuItem],
    out: &mut Vec<(String, String, bool, bool)>,
) {
    for item in items {
        if item.separator {
            continue;
        }
        if !item.submenu.is_empty() {
            collect_menu_action_items(&item.submenu, out);
            continue;
        }
        if item.action_id.is_empty() {
            continue;
        }
        out.push((
            item.label.clone(),
            item.action_id.clone(),
            item.disabled,
            item.checked,
        ));
    }
}

/// Same walk as `collect_menu_action_items`, keeping the top-level menu
/// section each leaf belongs to for the palette's grouped results.
fn collect_menu_section_items(
    section: &str,
    items: &[ame_ui::view::ContextMenuItem],
    out: &mut Vec<SpotlightMenuEntry>,
) {
    for item in items {
        if item.separator {
            continue;
        }
        if !item.submenu.is_empty() {
            collect_menu_section_items(section, &item.submenu, out);
            continue;
        }
        if item.action_id.is_empty() {
            continue;
        }
        out.push(SpotlightMenuEntry {
            section: section.to_owned(),
            label: item.label.clone(),
            action_id: item.action_id.clone(),
            disabled: item.disabled,
            checked: item.checked,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_sine_wav(path: &std::path::Path, frequency: f64, frames: u32) {
        let sample_rate = 48_000.0_f64;
        let mut wav = Vec::with_capacity(44 + frames as usize * 2);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + frames * 2).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&48_000u32.to_le_bytes());
        wav.extend_from_slice(&96_000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(frames * 2).to_le_bytes());
        for frame in 0..frames {
            let time = f64::from(frame) / sample_rate;
            let sample = (2.0 * std::f64::consts::PI * frequency * time).sin() * 0.6;
            wav.extend_from_slice(&((sample * 32_767.0) as i16).to_le_bytes());
        }
        std::fs::write(path, wav).expect("palette test wav must be writable");
    }

    #[test]
    fn export_midi_launches_once_and_defers_while_save_dialog_open() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("MASTER".to_owned());
        app.show_spotlight.set(true);
        // The spectrum panel defaults on and would push the spotlight
        // card below the test viewport fold.
        app.show_spectrum.set(false);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 2200,
                height: 1400,
            },
        )
        .unwrap();
        let button = harness
            .find_button_by_action("spotlight.export midi")
            .expect("EXPORT MIDI button must paint while spotlight is shown");
        // Synthetic save-dialog outcome so the launch spawns no real
        // OS dialog (same test-hook pattern as the render tests).
        ame_ui::platform::test_hooks::set_next_save_dialog(std::env::temp_dir().join(format!(
                "hirari-spotlight-midi-{}-{}.mid",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos()
            )));
        let _ = harness.click_button(button);
        assert_eq!(
            harness.app().pending_midi.borrow().len(),
            1,
            "EXPORT MIDI must occupy the pending MIDI slot"
        );
        assert!(dialog_slot_pending(&harness.app().pending_midi));

        // A second activation while the save dialog is already open
        // must not double-launch behind the pending one, and the
        // deferral reports on the feedback line instead of
        // dead-clicking quietly.
        harness.app().save_dialog_open.set(true);
        harness.app().transport_feedback.set(None);
        let _ = harness.refresh();
        let button = harness
            .find_button_by_action("spotlight.export midi")
            .expect("EXPORT MIDI button must still paint");
        let _ = harness.click_button(button);
        assert_eq!(
            harness.app().pending_midi.borrow().len(),
            1,
            "a second launch must not stack behind the pending dialog"
        );
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("EXPORT MIDI: ANOTHER FILE DIALOG IS OPEN"),
            "a busy EXPORT MIDI activation must report instead of silently deferring"
        );
    }

    #[test]
    fn loop_and_metronome_toggles_mirror_the_engine_readback() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        core.set_loop(false);
        core.set_metronome_enabled(false);
        app.loop_enabled.set(false);
        app.metronome_enabled.set(false);
        app.show_genesis.set(false);
        app.workspace_screen.set("MASTER".to_owned());
        app.show_spotlight.set(true);
        app.show_spectrum.set(false);
        app.transport_feedback.set(None);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 2200,
                height: 1400,
            },
        )
        .unwrap();

        // Loop on, then off: the mirror equals the engine readback
        // after each activation.
        let button = harness
            .find_button_by_action("spotlight.toggle loop")
            .expect("TOGGLE LOOP button must paint while spotlight is shown");
        let _ = harness.click_button(button);
        assert!(core.is_loop_enabled());
        assert_eq!(harness.app().loop_enabled.get(), core.is_loop_enabled());
        assert_eq!(
            harness.app().transport_feedback.get(),
            None,
            "an accepted loop toggle reports no failure"
        );

        harness.refresh().unwrap();
        let button = harness
            .find_button_by_action("spotlight.toggle loop")
            .expect("TOGGLE LOOP button must repaint");
        let _ = harness.click_button(button);
        assert!(!core.is_loop_enabled());
        assert_eq!(harness.app().loop_enabled.get(), core.is_loop_enabled());

        // Metronome on: mirror and readback agree.
        harness.refresh().unwrap();
        let button = harness
            .find_button_by_action("spotlight.toggle metronome")
            .expect("TOGGLE METRONOME button must paint while spotlight is shown");
        let _ = harness.click_button(button);
        assert!(core.is_metronome_enabled());
        assert_eq!(
            harness.app().metronome_enabled.get(),
            core.is_metronome_enabled()
        );
        assert_eq!(harness.app().transport_feedback.get(), None);

        // Forced refusal, when the recording preview can be started
        // headless: `set_loop` refuses during a preview, so the
        // mirror must stay at the engine truth (loop currently off)
        // instead of following the requested toggle.
        if core.start_recording_preview(48_000.0, 1, 4_800, 0).is_ok()
            && core.recording_preview_active()
        {
            harness.app().transport_feedback.set(None);
            harness.refresh().unwrap();
            let button = harness
                .find_button_by_action("spotlight.toggle loop")
                .expect("TOGGLE LOOP button must repaint");
            let _ = harness.click_button(button);
            assert!(
                !core.is_loop_enabled(),
                "set_loop must refuse during a recording preview"
            );
            assert_eq!(
                harness.app().loop_enabled.get(),
                core.is_loop_enabled(),
                "a refused toggle must not move the loop mirror"
            );
            assert_eq!(
                harness.app().transport_feedback.get().as_deref(),
                Some("Toggle loop FAILED")
            );
            let _ = core.stop_recording_preview();
        }
    }

    #[test]
    fn palette_covers_menu_table_commands() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("MASTER".to_owned());
        app.show_spotlight.set(true);
        app.show_spectrum.set(false);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 2200,
                height: 1400,
            },
        )
        .unwrap();
        // Menu-table commands paint as palette entries carrying the menu
        // action ids (central dispatch does the work). Asserted on
        // menu-only ids (no transport/project-bar button carries them):
        // the F2 import items and Help → About.
        for action in [
            "project.import_midi",
            "project.import_musicxml",
            "help.about",
        ] {
            assert!(
                harness.find_button_by_action(action).is_some(),
                "palette must carry menu action {action}"
            );
        }
        // The pre-existing specials still paint alongside.
        assert!(harness
            .find_button_by_action("spotlight.export midi")
            .is_some());
        let _ = harness.refresh();
    }

    #[test]
    fn spotlight_query_autofocuses_on_open() {
        // Batch 433 (#129): opening the palette focuses the query
        // field, so keystrokes filter without a preliminary click.
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("MASTER".to_owned());
        app.show_spotlight.set(true);
        let harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 2200,
                height: 1400,
            },
        )
        .unwrap();
        let field = harness
            .find_text_field("Search tracks, clips, tools, commands...")
            .expect("spotlight query field must paint while shown");
        assert_eq!(
            harness.focused_widget_id(),
            Some(field),
            "spotlight query must hold focus on open"
        );
    }

    #[test]
    fn spotlight_enter_runs_first_match_and_closes() {
        // Batch 435: Enter in the palette runs the first matching
        // command (same execution as its button) and closes.
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        core.set_loop(false);
        app.loop_enabled.set(false);
        app.show_genesis.set(false);
        app.workspace_screen.set("MASTER".to_owned());
        app.show_spotlight.set(true);
        app.show_spectrum.set(false);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 2200,
                height: 1400,
            },
        )
        .unwrap();
        harness.type_text("toggle loop").unwrap();
        harness.press_enter().unwrap();
        assert!(core.is_loop_enabled(), "Enter must run TOGGLE LOOP");
        assert_eq!(
            harness.app().loop_enabled.get(),
            core.is_loop_enabled(),
            "mirror must follow the engine readback"
        );
        assert!(
            !harness.app().show_spotlight.get(),
            "a matched Enter closes the palette"
        );
    }

    #[test]
    fn spotlight_enter_no_match_stays_open_and_reports() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("MASTER".to_owned());
        app.show_spotlight.set(true);
        app.show_spectrum.set(false);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 2200,
                height: 1400,
            },
        )
        .unwrap();
        harness.type_text("zzz-no-such-command").unwrap();
        harness.press_enter().unwrap();
        assert!(
            harness.app().show_spotlight.get(),
            "no-match Enter keeps the palette open for editing"
        );
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("SPOTLIGHT: NO MATCHING COMMAND")
        );
    }

    #[test]
    fn spotlight_enter_match_prefers_specials_then_enabled_menu_entries() {
        let menu_entries: Vec<(String, String, bool, bool)> = vec![
            (
                "About Hirari".to_owned(),
                "help.about".to_owned(),
                false,
                false,
            ),
            (
                "Open Project".to_owned(),
                "project.open".to_owned(),
                true,
                false,
            ),
            (
                "Save Everything".to_owned(),
                "project.save".to_owned(),
                false,
                false,
            ),
        ];
        // Specials win in paint order, and an empty query still
        // enters the first special (the pre-existing Enter behavior).
        assert!(matches!(
            spotlight_enter_match("toggle loop", &menu_entries),
            Some(SpotlightEnterMatch::Special(SpotlightCommand::ToggleLoop))
        ));
        assert!(matches!(
            spotlight_enter_match("", &menu_entries),
            Some(SpotlightEnterMatch::Special(SpotlightCommand::TogglePlay))
        ));
        // A menu-only query reaches the first enabled, uncovered menu
        // entry in table order.
        assert!(matches!(
            spotlight_enter_match("about hirari", &menu_entries),
            Some(SpotlightEnterMatch::MenuAction(action_id)) if action_id == "help.about"
        ));
        // A disabled entry paints but cannot be clicked, so Enter
        // skips it; a query matching only it has no match.
        assert!(spotlight_enter_match("open project", &menu_entries).is_none());
        // A covered id is entered as its special, never as the menu
        // entry, so a query matching only its menu label has no match.
        assert!(spotlight_enter_match("save everything", &menu_entries).is_none());
        assert!(spotlight_enter_match("zzz-no-such-command", &menu_entries).is_none());
    }

    #[test]
    fn spotlight_enter_runs_menu_only_match_and_closes() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("MASTER".to_owned());
        app.show_spotlight.set(true);
        app.show_spectrum.set(false);
        app.about_open.set(false);
        app.transport_feedback.set(None);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 2200,
                height: 1400,
            },
        )
        .unwrap();
        // "About Hirari" exists only as a menu-table entry (Help),
        // painted below the specials: Enter must forward it through
        // the same central dispatch its button uses, not report no
        // match.
        harness.type_text("about hirari").unwrap();
        harness.press_enter().unwrap();
        assert!(
            harness.app().about_open.get(),
            "Enter must run the menu-only About match"
        );
        assert!(
            !harness.app().show_spotlight.get(),
            "a matched Enter closes the palette"
        );
        assert_eq!(harness.app().transport_feedback.get(), None);
    }

    #[test]
    fn spotlight_fuzzy_matches_tokens_and_subsequences() {
        assert!(spotlight_matches("", "TOGGLE LOOP"));
        assert!(spotlight_matches("toggle loop", "TOGGLE LOOP"));
        assert!(spotlight_matches("tl", "TOGGLE LOOP"));
        assert!(spotlight_matches("save proj", "Save Project"));
        assert!(!spotlight_matches("zzz", "TOGGLE LOOP"));
        assert!(!spotlight_matches("loop play", "TOGGLE LOOP"));
        let (name, shortcut) = split_spotlight_label("Undo Set Tempo  Ctrl+Z");
        assert_eq!(name, "Undo Set Tempo");
        assert_eq!(shortcut.as_deref(), Some("Ctrl+Z"));
        assert_eq!(split_spotlight_label("Open...").1, None);
        assert_eq!(spotlight_shortcut_for("project.save"), Some("Ctrl+S"));
        assert_eq!(spotlight_shortcut_for("project.redo"), Some("Ctrl+Shift+Z"));
        assert_eq!(
            spotlight_special_shortcut(SpotlightCommand::TogglePlay),
            Some("Space")
        );
        assert_eq!(
            spotlight_special_shortcut(SpotlightCommand::ToggleLoop),
            Some("L")
        );
    }

    #[test]
    fn spotlight_remembers_recent_and_empty_enter_repeats_it() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        core.set_loop(false);
        app.loop_enabled.set(false);
        app.show_genesis.set(false);
        app.workspace_screen.set("MASTER".to_owned());
        app.show_spotlight.set(true);
        app.show_spectrum.set(false);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 2200,
                height: 1400,
            },
        )
        .unwrap();
        harness.type_text("toggle loop").unwrap();
        harness.press_enter().unwrap();
        assert!(core.is_loop_enabled());
        assert!(!harness.app().show_spotlight.get());
        assert_eq!(
            harness
                .app()
                .spotlight_recent
                .get()
                .first()
                .map(String::as_str),
            Some("special:1"),
            "running a palette special must remember it as recent"
        );
        // Reopen with an empty query: Enter repeats the most recent
        // command instead of jumping back to the first special.
        harness.app().show_spotlight.set(true);
        harness.refresh().unwrap();
        assert!(harness
            .find_button_by_action("spotlight.toggle loop")
            .is_some());
        harness.press_enter().unwrap();
        assert!(
            !core.is_loop_enabled(),
            "empty Enter must repeat the recent loop toggle"
        );
        assert_eq!(harness.app().loop_enabled.get(), core.is_loop_enabled());
    }

    #[test]
    fn omnibox_jumps_to_track_clip_marker_tool_and_screen() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.set_track_name(track, "Drums"));
        let path = std::env::temp_dir().join(format!(
            "hirari-nav-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 440.0, 4_800);
        assert!(core.add_region(track, path.to_str().expect("path"), 4.0));
        assert!(core.upsert_marker(1, "Chorus", 8.0, "#646496"));
        app.refresh_arrange_state(&core);
        app.markers.set(parse_markers(&core.markers_json()));
        let (clip_id, clip_name, clip_start) = app
            .tracks
            .with(|tracks| {
                tracks.iter().find(|t| t.id == track).and_then(|t| {
                    t.clips
                        .first()
                        .map(|clip| (clip.id, clip.name.clone(), clip.start_beat))
                })
            })
            .expect("new region must publish a clip");
        app.show_genesis.set(false);
        app.workspace_screen.set("MASTER".to_owned());
        app.show_spotlight.set(true);
        app.show_spectrum.set(false);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1600,
                height: 1400,
            },
        )
        .unwrap();

        harness.type_text("drums").unwrap();
        harness.press_enter().unwrap();
        assert!(!harness.app().show_spotlight.get());
        assert_eq!(harness.app().piano_track.get(), track);
        assert_eq!(harness.app().workspace_screen.get(), "ARRANGE");
        assert!(harness
            .app()
            .status
            .get()
            .starts_with("TRACK Drums SELECTED"));

        harness.app().show_spotlight.set(true);
        harness.refresh().unwrap();
        harness.type_text("chorus").unwrap();
        harness.press_enter().unwrap();
        assert!((harness.app().playhead_beats.get() - 8.0).abs() < 0.001);
        assert_eq!(harness.app().workspace_screen.get(), "ARRANGE");
        assert!(harness
            .app()
            .status
            .get()
            .starts_with("MARKER Chorus AT BEAT 8.00"));

        harness.app().show_spotlight.set(true);
        harness.refresh().unwrap();
        harness.type_text("sampler").unwrap();
        harness.press_enter().unwrap();
        assert_eq!(harness.app().workspace_screen.get(), "MIDI");
        assert!(harness.app().show_sampler.get());
        assert_eq!(harness.app().status.get(), "SMPL PANEL OPEN");

        harness.app().show_spotlight.set(true);
        harness.refresh().unwrap();
        harness.type_text("mix").unwrap();
        harness.press_enter().unwrap();
        assert_eq!(harness.app().workspace_screen.get(), "MIXER");

        // Clip results select the clip and seek to its start; the clip
        // name comes from the temp region file stem.
        if !clip_name.trim().is_empty() {
            harness.app().show_spotlight.set(true);
            harness.refresh().unwrap();
            harness.type_text(&clip_name).unwrap();
            harness.press_enter().unwrap();
            assert_eq!(harness.app().selected_clip.get(), Some((track, clip_id)));
            assert!((harness.app().playhead_beats.get() - f64::from(clip_start)).abs() < 0.001);
        }
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn spotlight_ranking_prefers_exact_then_prefix_then_subsequence() {
        assert!(spotlight_match_score("mix", "Mix") > spotlight_match_score("mix", "Show Mixer"));
        assert!(
            spotlight_match_score("drums", "DRUMS") > spotlight_match_score("drums", "Drums Sub")
        );
        assert!(spotlight_match_score("drums", "Drums Sub") >= 600);
        assert!(spotlight_match_score("tl", "TOGGLE LOOP") > 0);
        assert!(spotlight_match_score("tl", "TOGGLE LOOP") < 500);
        assert_eq!(spotlight_match_score("", "anything"), 0);
        assert_eq!(spotlight_match_score("zzz", "TOGGLE LOOP"), 0);
    }

    #[test]
    fn previews_spotlight_palette() {
        let Ok(output) = std::env::var("HIRARI_SPOTLIGHT_SHOT") else {
            return;
        };
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("MASTER".to_owned());
        app.show_spotlight.set(true);
        app.spotlight_query.set(String::new());
        app.spotlight_recent.set(vec![
            "special:1".to_owned(),
            "menu:project.import_midi".to_owned(),
        ]);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1440,
                height: 900,
            },
        )
        .unwrap();
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
    }
}
