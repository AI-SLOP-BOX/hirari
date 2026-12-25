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

/// Human-readable palette title for a tool panel, so the omnibox indexes
/// "Sampler", "Step Sequencer", "Note Expression" rather than only the
/// compact button abbreviations SMPL / STEP SEQ / NOTE EXPR.
fn spotlight_tool_title(tool: SpotlightTool) -> &'static str {
    match tool {
        SpotlightTool::Chords => "Chords",
        SpotlightTool::StepSeq => "Step Sequencer",
        SpotlightTool::MidiLearn => "MIDI Learn",
        SpotlightTool::Notation => "Notation",
        SpotlightTool::Mpe => "MPE",
        SpotlightTool::NoteExpr => "Note Expression",
        SpotlightTool::Modifiers => "MIDI Modifiers",
        SpotlightTool::ChordPads => "Chord Pads",
        SpotlightTool::Arpeggiator => "Arpeggiator",
        SpotlightTool::Sampler => "Sampler",
        SpotlightTool::Sends => "Sends",
        SpotlightTool::ControlRoom => "Control Room",
        SpotlightTool::Vca => "VCA",
        SpotlightTool::Snapshots => "Snapshots",
        SpotlightTool::NativeMixerControls => "Channel Controls",
        SpotlightTool::Diagnostics => "Systems",
        SpotlightTool::MoufuHub => "Moufu Hub",
        SpotlightTool::Video => "Video",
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
        let looks_like_shortcut = shortcut.contains('+')
            || shortcut.starts_with('⌘')
            || (shortcut.chars().count() == 1 && shortcut.chars().all(|c| c.is_ascii_uppercase()))
            || matches!(
                shortcut,
                "Del" | "Esc" | "Space" | "Tab" | "Enter" | "Backspace"
            );
        if !shortcut.is_empty() && looks_like_shortcut {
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
        "focus.toggle" => Some("Ctrl+Alt+F"),
        "view.vertical_rail" => Some("Ctrl+Alt+B"),
        "help.shortcuts" => Some("Ctrl+/"),
        "edit.select_all" => Some("Ctrl+A"),
        "edit.duplicate" => Some("Ctrl+D"),
        "edit.delete" => Some("Del"),
        "edit.cut" => Some("Ctrl+X"),
        "edit.copy" => Some("Ctrl+C"),
        "edit.paste" => Some("Ctrl+V"),
        "track.rename_selected" => Some("Ctrl+Alt+R"),
        "track.mute_selected" => Some("M"),
        "track.solo_selected" => Some("S"),
        "track.arm_selected" => Some("A"),
        "track.hide_selected" => Some("H"),
        "track.show_all_hidden" => Some("Shift+H"),
        "workspace.arrange" => Some("Ctrl+Alt+1"),
        "workspace.mixer" => Some("Ctrl+Alt+2"),
        "workspace.midi" => Some("Ctrl+Alt+3"),
        "workspace.audio" => Some("Ctrl+Alt+4"),
        "workspace.plugins" => Some("Ctrl+Alt+5"),
        "workspace.master" => Some("Ctrl+Alt+6"),
        "workspace.project" => Some("Ctrl+Alt+7"),
        "arrange.zoom_in" => Some("+"),
        "arrange.zoom_out" => Some("-"),
        "arrange.fit" => Some("Shift+Z"),
        "arrange.zoom_selection" => Some("Z"),
        "track.duplicate_selected" => Some("Ctrl+Alt+D"),
        "edit.undo_history" => Some("Ctrl+Alt+H"),
        "arrange.add_marker" => Some("Shift+M"),
        "arrange.prev_marker" => Some("Ctrl+Left"),
        "arrange.next_marker" => Some("Ctrl+Right"),
        "arrange.cycle_from_selection" => Some("Shift+L"),
        "arrange.split_at_playhead" => Some("Ctrl+E"),
        "arrange.mute_selected_clip" => Some("Ctrl+Shift+M"),
        "arrange.clip_gain_up" => Some("Alt+Up"),
        "arrange.clip_gain_down" => Some("Alt+Down"),
        "arrange.zoom_cycle" => Some("Ctrl+Alt+Z"),
        _ => None,
    }
}

/// Search keywords for menu actions whose label alone misses the word
/// a user types for them ("bounce" for Export Mixdown, "zen" for Focus
/// Mode, "cheatsheet" for Keyboard Shortcuts). The AmeUI palette
/// matches id, label, category and hint text, so these ride in the hint.
fn spotlight_menu_keywords(action_id: &str) -> Option<&'static str> {
    match action_id {
        "project.new" => Some("create blank"),
        "project.open" => Some("load file"),
        "project.import_midi" => Some("smf"),
        "project.import_musicxml" => Some("score xml"),
        "project.import_reaper" => Some("rpp migrate"),
        "project.save" => Some("write"),
        "project.save_as" => Some("write copy"),
        "project.save_as_template" => Some("starter"),
        "project.archive" => Some("zip backup"),
        "export.render" => Some("bounce mixdown master"),
        "project.undo" => Some("revert"),
        "project.redo" => Some("repeat"),
        "transport.loop_toggle" => Some("cycle repeat"),
        "focus.toggle" => Some("zen distraction free"),
        "view.vertical_rail" => Some("sidebar spaces"),
        "help.shortcuts" => Some("cheatsheet keys"),
        "help.about" => Some("version info"),
        "track.freeze_all" => Some("render track"),
        "arrange.delete_clip" => Some("remove"),
        "edit.select_all" => Some("all"),
        "edit.duplicate" => Some("clone copy"),
        "edit.delete" => Some("remove"),
        "edit.cut" => Some("clipboard"),
        "edit.copy" => Some("clipboard"),
        "edit.paste" => Some("clipboard"),
        "track.mute_selected" => Some("silence"),
        "track.solo_selected" => Some("isolate"),
        "workspace.master" => Some("loudness monitoring"),
        "workspace.project" => Some("session export settings"),
        "track.delete_selected" => Some("remove track"),
        "track.rename_selected" => Some("name rename"),
        "track.duplicate_selected" => Some("clone copy duplicate track"),
        "edit.undo_history" => Some("history undo redo steps"),
        "mix.reset_volume_selected" => Some("reset unity 0db fader"),
        "mix.reset_pan_selected" => Some("center pan"),
        "track.hide_selected" => Some("hide show visibility"),
        "track.arm_selected" => Some("record arm input monitor"),
        "track.phase_selected" => Some("polarity invert phase"),
        "mix.center_selected" => Some("center selected strip scroll"),
        "mix.show_hidden" => Some("hidden tracks visibility"),
        "mix.strip_width_minus" | "mix.strip_width_plus" => Some("strip width narrow wide"),
        "track.strip_copy_selected" => Some("copy strip fx settings"),
        "track.strip_paste_selected" => Some("paste strip fx settings"),
        "track.strip_paste_all_selected" => Some("paste strip fx settings all other tracks"),
        "arrange.zoom_in" | "arrange.zoom_out" => Some("timeline zoom"),
        "arrange.fit" => Some("zoom all overview"),
        "arrange.zoom_selection" => Some("selected clip zoom"),
        "arrange.add_marker" => Some("marker add insert locator"),
        "arrange.prev_marker" | "arrange.next_marker" => Some("marker jump locator key"),
        "arrange.cycle_from_selection" => Some("loop cycle range selection"),
        "arrange.split_at_playhead" => Some("split cut scissors playhead"),
        "arrange.mute_selected_clip" => Some("mute unmute silence clip"),
        "arrange.reverse_selected_clip" => Some("reverse backward flip clip"),
        "arrange.lock_selected_clip" => Some("lock protect frozen clip"),
        "arrange.clip_gain_up" | "arrange.clip_gain_down" => Some("gain volume clip level"),
        "arrange.zoom_cycle" => Some("cycle range locators zoom"),
        "arrange.delete_marker" => Some("delete remove marker playhead"),
        "track.show_all_hidden" => Some("show hidden unhide all tracks"),
        "arrange.auto_scroll_toggle" => Some("follow playhead auto scroll"),
        _ => None,
    }
}

/// Extra search keywords for palette specials (words the label lacks).
fn spotlight_special_keywords(command: SpotlightCommand) -> Option<&'static str> {
    match command {
        SpotlightCommand::TogglePlay => Some("transport start stop"),
        SpotlightCommand::ToggleLoop => Some("cycle repeat"),
        SpotlightCommand::ToggleMetronome => Some("click"),
        SpotlightCommand::Save => Some("write"),
        SpotlightCommand::New => Some("create blank"),
        SpotlightCommand::SnapCycle => Some("grid"),
        SpotlightCommand::Fit => Some("overview"),
        SpotlightCommand::RenderMaster => Some("bounce mixdown export"),
        SpotlightCommand::ExportMidi => Some("smf"),
        SpotlightCommand::LockToggle => Some("automation"),
        SpotlightCommand::Undo => Some("revert"),
        SpotlightCommand::ZoomIn | SpotlightCommand::ZoomOut => Some("timeline"),
    }
}

/// Search keywords for one tool panel, so typing "drum", "harmony" or
/// "remote" reaches the matching tool by what it does, not just its name.
fn spotlight_tool_keywords(tool: SpotlightTool) -> &'static str {
    match tool {
        SpotlightTool::Chords => "harmony progression",
        SpotlightTool::StepSeq => "drum pattern sequencer",
        SpotlightTool::MidiLearn => "cc mapping",
        SpotlightTool::Notation => "score sheet",
        SpotlightTool::Mpe => "expression voices",
        SpotlightTool::NoteExpr => "articulation curves",
        SpotlightTool::Modifiers => "transpose velocity",
        SpotlightTool::ChordPads => "progressions",
        SpotlightTool::Arpeggiator => "arp pattern",
        SpotlightTool::Sampler => "pads",
        SpotlightTool::Sends => "routing sidechain",
        SpotlightTool::ControlRoom => "monitor cue",
        SpotlightTool::Vca => "group fader",
        SpotlightTool::Snapshots => "mix recall",
        SpotlightTool::NativeMixerControls => "channel strip",
        SpotlightTool::Diagnostics => "system logs",
        SpotlightTool::MoufuHub => "remote",
        SpotlightTool::Video => "video sync",
    }
}

fn join_hint_parts(parts: &[Option<&str>]) -> Option<String> {
    let mut kept: Vec<&str> = Vec::new();
    for part in parts.iter().flatten().map(|part| part.trim()) {
        if !part.is_empty() && !kept.iter().any(|seen| seen.eq_ignore_ascii_case(part)) {
            kept.push(part);
        }
    }
    (!kept.is_empty()).then(|| kept.join(" · "))
}

/// Shortcut hints for palette specials whose global keys are wired in
/// `on_shortcut`.
fn spotlight_special_shortcut(command: SpotlightCommand) -> Option<&'static str> {
    match command {
        SpotlightCommand::TogglePlay => Some("Space"),
        SpotlightCommand::ToggleLoop => Some("L"),
        SpotlightCommand::SnapCycle => Some("Shift+S"),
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
        // Context-sensitive panel switch: jumping to a tool from the
        // omnibox opens that panel alone and closes the other tool
        // cards instead of stacking every previously opened panel.
        for state in [
            self.show_chords.clone(),
            self.show_step_seq.clone(),
            self.show_midi.clone(),
            self.show_notation.clone(),
            self.show_mpe.clone(),
            self.show_note_expr.clone(),
            self.show_midi_modifiers.clone(),
            self.show_chord_pads.clone(),
            self.show_arpeggiator.clone(),
            self.show_sampler.clone(),
            self.show_sends.clone(),
            self.show_control_room.clone(),
            self.show_vca.clone(),
            self.show_snapshots.clone(),
            self.show_native_mixer_controls.clone(),
            self.show_diagnostics.clone(),
            self.show_moufu.clone(),
            self.show_video.clone(),
        ] {
            state.set(false);
        }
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
        self.run_spotlight_enter_match(command);
    }

    /// Quick command palette as an Arc-style modal launcher: a
    /// frosted, pointer-lit panel over a dimmed scrim with the query
    /// field pinned on top, a scrollable grouped result list
    /// (RECENT, QUICK ACTIONS, then each menu section) with shortcut
    /// hints and the top Enter target highlighted, and an empty state
    /// when nothing matches.
    /// Every palette entry as an AmeUI command: quick actions, project
    /// tracks/clips/markers, tools, workspaces and the menu table. The
    /// framework palette supplies keyboard Up/Down selection, Enter/Escape,
    /// ranking, categories and hints; ids are stable keys the host resolves
    /// back into the matching action. Recent keys are moved to the front so
    /// an empty-query Enter repeats the last chosen command.
    fn spotlight_command_entries(&self) -> Vec<ame_ui::view::CommandEntry> {
        use ame_ui::view::CommandEntry;
        let mut entries: Vec<CommandEntry> = Vec::new();
        for (index, (label, command)) in SPOTLIGHT_COMMANDS.into_iter().enumerate() {
            let (title, suffix) = split_spotlight_label(label);
            let mut entry =
                CommandEntry::new(format!("special:{index}"), title).with_category("Quick Actions");
            let shortcut = spotlight_special_shortcut(command);
            let keywords = spotlight_special_keywords(command);
            if let Some(hint) = join_hint_parts(&[suffix.as_deref(), shortcut, keywords]) {
                entry = entry.with_hint(hint);
            }
            entries.push(entry);
        }
        let tracks = self.tracks.get();
        for track in &tracks {
            if !track.name.trim().is_empty() {
                entries.push(
                    CommandEntry::new(format!("track:{}", track.id), track.name.clone())
                        .with_hint(format!("TRACK · {}", track.kind.to_uppercase()))
                        .with_category("Tracks"),
                );
            }
        }
        for track in &tracks {
            for clip in &track.clips {
                if !clip.name.trim().is_empty() {
                    entries.push(
                        CommandEntry::new(
                            format!("clip:{}:{}", track.id, clip.id),
                            clip.name.clone(),
                        )
                        .with_hint(format!("CLIP · {} @ {:.2}", track.name, clip.start_beat))
                        .with_category("Clips"),
                    );
                }
            }
        }
        for marker in &self.markers.get() {
            if !marker.label.trim().is_empty() {
                entries.push(
                    CommandEntry::new(format!("marker:{}", marker.id), marker.label.clone())
                        .with_hint(format!("MARKER · BEAT {:.2}", marker.beat))
                        .with_category("Markers"),
                );
            }
        }
        for tool in SPOTLIGHT_TOOLS {
            entries.push(
                CommandEntry::new(
                    format!("tool:{}", tool.label().to_lowercase()),
                    spotlight_tool_title(tool),
                )
                .with_hint(format!(
                    "{} · {}",
                    tool.workspace(),
                    spotlight_tool_keywords(tool)
                ))
                .with_category("Tools"),
            );
        }
        for (screen, label, _glyph, _summary) in SPOTLIGHT_SCREENS {
            entries.push(
                CommandEntry::new(format!("screen:{screen}"), label)
                    .with_hint("WORKSPACE")
                    .with_category("Go To"),
            );
        }
        let snapshot = self.menu_snapshot();
        let mut menu_entries: Vec<SpotlightMenuEntry> = Vec::new();
        for (section, items) in Self::build_menu_table(&snapshot) {
            collect_menu_section_items(&section, &items, &mut menu_entries);
        }
        for entry in menu_entries {
            if SPOTLIGHT_COVERED_MENU_IDS.contains(&entry.action_id.as_str()) {
                continue;
            }
            let (title, suffix) = split_spotlight_label(&entry.label);
            let mut command = CommandEntry::new(format!("menu:{}", entry.action_id), title)
                .with_category(entry.section);
            let shortcut = spotlight_shortcut_for(&entry.action_id);
            let keywords = spotlight_menu_keywords(&entry.action_id);
            if let Some(hint) = join_hint_parts(&[suffix.as_deref(), shortcut, keywords]) {
                command = command.with_hint(hint);
            }
            if entry.disabled {
                command = command.with_disabled(true);
            }
            entries.push(command);
        }
        entries.retain(|entry| {
            !entry.id.trim().is_empty()
                && !entry.label.trim().is_empty()
                && entry
                    .hint
                    .as_ref()
                    .is_none_or(|hint| !hint.trim().is_empty())
        });
        let mut seen = std::collections::HashSet::new();
        entries.retain(|entry| seen.insert(entry.id.clone()));
        let recent = self.spotlight_recent.get();
        entries.sort_by_key(|entry| {
            recent
                .iter()
                .position(|key| key == &entry.id)
                .unwrap_or(usize::MAX)
        });
        entries
    }

    fn run_spotlight_enter_match(&mut self, command: SpotlightEnterMatch) {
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
                <HirariAmeApp as ame_ui::app::App>::on_event(
                    self,
                    &ame_ui::event::AmeEvent::ActionInvoked {
                        target: ame_ui::view::ViewId(0),
                        action_id,
                        value: None,
                    },
                );
            }
            SpotlightEnterMatch::Track(id) => self.go_to_spotlight_track(id),
            SpotlightEnterMatch::Clip(track, clip) => self.go_to_spotlight_clip(track, clip),
            SpotlightEnterMatch::Marker(id) => self.go_to_spotlight_marker(id),
            SpotlightEnterMatch::Screen(screen) => self.go_to_spotlight_screen(&screen),
            SpotlightEnterMatch::Tool(tool) => self.open_spotlight_tool(tool),
        }
    }

    pub(in crate::ameui) fn run_spotlight_selection_key(&mut self, key: &str) {
        push_spotlight_recent(&self.spotlight_recent, key.to_owned());
        let snapshot = self.menu_snapshot();
        let mut menu_entries: Vec<SpotlightMenuEntry> = Vec::new();
        for (section, items) in Self::build_menu_table(&snapshot) {
            collect_menu_section_items(&section, &items, &mut menu_entries);
        }
        let target = if let Some(index) = key.strip_prefix("special:") {
            index
                .parse::<usize>()
                .ok()
                .and_then(|index| SPOTLIGHT_COMMANDS.get(index))
                .map(|(_, command)| SpotlightEnterMatch::Special(*command))
        } else if let Some(id) = key.strip_prefix("track:") {
            id.parse::<u32>().ok().map(SpotlightEnterMatch::Track)
        } else if let Some(rest) = key.strip_prefix("clip:") {
            rest.split_once(':').and_then(|(track, clip)| {
                Some(SpotlightEnterMatch::Clip(
                    track.parse().ok()?,
                    clip.parse().ok()?,
                ))
            })
        } else if let Some(id) = key.strip_prefix("marker:") {
            id.parse::<u32>().ok().map(SpotlightEnterMatch::Marker)
        } else if let Some(label) = key.strip_prefix("tool:") {
            SPOTLIGHT_TOOLS
                .into_iter()
                .find(|tool| tool.label().to_lowercase() == label)
                .map(SpotlightEnterMatch::Tool)
        } else if let Some(screen) = key.strip_prefix("screen:") {
            SPOTLIGHT_SCREENS
                .iter()
                .any(|(code, ..)| *code == screen)
                .then(|| SpotlightEnterMatch::Screen(screen.to_owned()))
        } else if let Some(action_id) = key.strip_prefix("menu:") {
            (menu_entries.iter().any(|entry| {
                entry.action_id == action_id
                    && !entry.disabled
                    && !SPOTLIGHT_COVERED_MENU_IDS.contains(&entry.action_id.as_str())
            }))
            .then(|| SpotlightEnterMatch::MenuAction(action_id.to_owned()))
        } else {
            None
        };
        self.show_spotlight.set(false);
        self.spotlight_query.set(String::new());
        match target {
            Some(target) => self.run_spotlight_enter_match(target),
            None => self
                .transport_feedback
                .set(Some("SPOTLIGHT: NO MATCHING COMMAND".to_owned())),
        }
    }

    /// The palette is AmeUI's keyboard-first CommandPaletteView: Up/Down
    /// moves the highlighted command and Enter chooses it. The source list
    /// carries every command, track, clip, marker, tool, workspace and
    /// menu-table entry, with category and shortcut hints.
    pub(crate) fn spotlight_card_view(&self) -> View {
        let palette_width = self
            .viewport_width
            .get()
            .saturating_sub(120)
            .clamp(520, 900);
        let entries = self.spotlight_command_entries();
        let query_state = self.spotlight_query.clone();
        let query_reset = self.spotlight_query.clone();
        let pending = self.spotlight_pending.clone();
        let show_state = self.show_spotlight.clone();
        let generation = self.spotlight_generation.clone();
        let palette = ame_ui::view::CommandPaletteView::new(entries)
            .placeholder("Search tracks, clips, tools, commands...")
            .autofocus(true)
            .on_query(move |query| query_state.set(query))
            .on_change(move |key| {
                let mut list = pending.get();
                list.push(key);
                pending.set(list);
                show_state.set(false);
                query_reset.set(String::new());
                generation.set(generation.get().wrapping_add(1));
            });
        let generation_key = self.spotlight_generation.get();
        let palette = View::keyed_zstack(vec![(
            ame_ui::view::StableKey::from(format!("spotlight.palette.{generation_key}")),
            View::from(palette).frame(Some(palette_width.saturating_sub(40)), Some(440)),
        )]);
        let header = View::HStack(vec![
            icons::sized_icon("command", 18),
            View::Text("HIRARI COMMAND".to_owned())
                .font_size(15)
                .weight(ame_ui::view::TextWeight::Bold),
            View::Spacer,
            View::Caption("TYPE · ↑↓ · ENTER · ESC".to_owned()),
        ]);
        crate::ameui::view::frosted_frame(
            vec![header, palette],
            "#161322F5",
            "#5C517A",
            16.0,
            16,
            10,
            20,
        )
        .frame(Some(palette_width), None)
        .pointer_lighting(true)
    }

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

    fn enter(harness: &mut ame_ui::testing::UiTestHarness<HirariAmeApp>) -> bool {
        harness
            .press_key("Named(Enter)", ame_ui::event::KeyModifiers::default())
            .unwrap_or(false)
    }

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

    fn palette_app() -> HirariAmeApp {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("MASTER".to_owned());
        app.show_spotlight.set(true);
        app.show_spectrum.set(false);
        app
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
        assert!(matches!(
            spotlight_enter_match("toggle loop", &menu_entries),
            Some(SpotlightEnterMatch::Special(SpotlightCommand::ToggleLoop))
        ));
        assert!(matches!(
            spotlight_enter_match("", &menu_entries),
            Some(SpotlightEnterMatch::Special(SpotlightCommand::TogglePlay))
        ));
        assert!(matches!(
            spotlight_enter_match("about hirari", &menu_entries),
            Some(SpotlightEnterMatch::MenuAction(action_id)) if action_id == "help.about"
        ));
        assert!(spotlight_enter_match("open project", &menu_entries).is_none());
        assert!(spotlight_enter_match("save everything", &menu_entries).is_none());
        assert!(spotlight_enter_match("zzz-no-such-command", &menu_entries).is_none());
    }

    #[test]
    fn palette_arrow_keys_move_the_highlighted_command_and_enter_runs_it() {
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
                width: 1440,
                height: 900,
            },
        )
        .unwrap();
        assert!(harness.type_text("toggle").unwrap());
        // Toggle Play is first; one Down moves to Toggle Loop.
        assert!(harness
            .press_key("Named(ArrowDown)", ame_ui::event::KeyModifiers::default())
            .unwrap());
        assert!(enter(&mut harness));
        assert!(
            core.is_loop_enabled(),
            "Enter must run the highlighted TOGGLE LOOP"
        );
        assert!(
            !harness.app().show_spotlight.get(),
            "Enter closes the palette"
        );
    }

    #[test]
    fn palette_enter_runs_menu_only_match_and_closes() {
        let mut harness = ame_ui::testing::UiTestHarness::new(
            palette_app(),
            ame_ui::app::Viewport {
                width: 1440,
                height: 900,
            },
        )
        .unwrap();
        assert!(harness.type_text("about hirari").unwrap());
        assert!(enter(&mut harness));
        assert!(harness.app().about_open.get());
        assert!(!harness.app().show_spotlight.get());
        assert_eq!(harness.app().transport_feedback.get(), None);
    }

    #[test]
    fn palette_enter_no_match_stays_open() {
        let context = ame_ui::app::StateContext::default();
        let mut harness = ame_ui::testing::UiTestHarness::new(
            palette_app(),
            ame_ui::app::Viewport {
                width: 1440,
                height: 900,
            },
        )
        .unwrap();
        let _ = context;
        assert!(harness.type_text("zzz-no-such-command").unwrap());
        let _ = harness.press_key("Named(Enter)", ame_ui::event::KeyModifiers::default());
        assert!(
            harness.app().show_spotlight.get(),
            "no-match Enter keeps the palette open"
        );
    }

    #[test]
    fn palette_export_midi_launches_once_and_defers_while_save_dialog_open() {
        let context = ame_ui::app::StateContext::default();
        let mut harness = ame_ui::testing::UiTestHarness::new(
            palette_app(),
            ame_ui::app::Viewport {
                width: 1440,
                height: 900,
            },
        )
        .unwrap();
        ame_ui::platform::test_hooks::set_next_save_dialog(std::env::temp_dir().join(format!(
            "hirari-spotlight-midi-{}-{}.mid",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        )));
        assert!(harness.type_text("export midi").unwrap());
        assert!(enter(&mut harness));
        assert_eq!(harness.app().pending_midi.borrow().len(), 1);
        assert!(dialog_slot_pending(&harness.app().pending_midi));

        let _ = context;
        harness.refresh().unwrap();
        harness.app().save_dialog_open.set(true);
        harness.app().show_spotlight.set(true);
        harness.app().transport_feedback.set(None);
        harness.refresh().unwrap();
        assert!(harness.type_text("export midi").unwrap());
        assert!(enter(&mut harness));
        assert_eq!(harness.app().pending_midi.borrow().len(), 1);
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("EXPORT MIDI: ANOTHER FILE DIALOG IS OPEN")
        );
    }

    #[test]
    fn palette_remembers_recent_and_empty_enter_repeats_it() {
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
                width: 1440,
                height: 900,
            },
        )
        .unwrap();
        assert!(harness.type_text("toggle loop").unwrap());
        assert!(enter(&mut harness));
        assert!(core.is_loop_enabled());
        assert!(!harness.app().show_spotlight.get());
        harness.app().show_spotlight.set(true);
        harness.refresh().unwrap();
        assert!(enter(&mut harness));
        assert!(
            !core.is_loop_enabled(),
            "empty Enter must repeat the recent loop toggle"
        );
        assert_eq!(harness.app().loop_enabled.get(), core.is_loop_enabled());
    }

    #[test]
    fn palette_hints_carry_shortcuts_and_search_keywords() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let entries = app.spotlight_command_entries();
        let hint = |id: &str| {
            entries
                .iter()
                .find(|entry| entry.id == id)
                .and_then(|entry| entry.hint.clone())
                .unwrap_or_default()
        };
        assert!(
            hint("menu:help.shortcuts").contains("Ctrl+/"),
            "shortcut cheatsheet command must show Ctrl+/"
        );
        assert!(
            hint("menu:help.shortcuts").contains("cheatsheet"),
            "cheatsheet keyword must ride the hint"
        );
        assert!(
            hint("menu:view.vertical_rail").contains("Ctrl+Alt+B"),
            "vertical rail command must show its shortcut"
        );
        assert!(
            hint("menu:view.vertical_rail").contains("sidebar"),
            "sidebar keyword must ride the hint"
        );
        assert!(
            hint("menu:focus.toggle").contains("Ctrl+Alt+F"),
            "Focus Mode must show its shortcut"
        );
        assert!(
            hint("menu:focus.toggle").contains("zen"),
            "zen keyword must reach Focus Mode"
        );
        assert!(
            hint("special:9").contains("bounce"),
            "bounce keyword must reach Export Mixdown"
        );
        assert!(
            hint("special:9").contains("mixdown"),
            "render special must carry mixdown keywords"
        );
        assert!(
            hint("tool:step seq").contains("drum"),
            "tool hints must describe what the tool does"
        );
        assert!(
            hint("tool:moufu hub").contains("remote"),
            "Moufu Hub hint must keep its remote keyword"
        );
        assert!(entries
            .iter()
            .any(|entry| entry.id == "menu:help.shortcuts"));
        assert!(entries
            .iter()
            .any(|entry| entry.id == "menu:view.vertical_rail"));
        assert!(hint("menu:edit.select_all").contains("Ctrl+A"));
        assert!(hint("menu:edit.duplicate").contains("Ctrl+D"));
        assert!(hint("menu:edit.delete").contains("Del"));
        assert!(hint("menu:track.mute_selected").contains("M"));
        assert!(hint("menu:workspace.master").contains("Ctrl+Alt+6"));
        assert!(hint("menu:workspace.project").contains("Ctrl+Alt+7"));
        assert!(hint("menu:arrange.zoom_selection").contains("Z"));
        assert!(hint("menu:arrange.fit").contains("Shift+Z"));
        assert!(hint("menu:track.delete_selected").contains("remove"));
        assert!(hint("menu:track.rename_selected").contains("Ctrl+Alt+R"));
        assert!(hint("menu:track.hide_selected").contains("hide"));
        assert!(hint("menu:track.hide_selected").contains("H"));
        assert!(hint("menu:track.strip_copy_selected").contains("strip"));
        assert!(hint("menu:track.strip_paste_selected").contains("paste"));
        assert!(hint("menu:track.arm_selected").contains("A"));
        assert!(hint("menu:track.phase_selected").contains("phase"));
        assert!(hint("menu:mix.show_hidden").contains("hidden"));
        assert!(hint("menu:track.duplicate_selected").contains("Ctrl+Alt+D"));
        assert!(hint("menu:edit.undo_history").contains("Ctrl+Alt+H"));
        assert!(hint("menu:mix.reset_volume_selected").contains("unity"));
        assert!(hint("menu:arrange.add_marker").contains("Shift+M"));
        assert!(hint("menu:arrange.prev_marker").contains("Ctrl+Left"));
        assert!(hint("menu:arrange.cycle_from_selection").contains("Shift+L"));
        assert!(hint("menu:arrange.split_at_playhead").contains("Ctrl+E"));
        assert!(hint("menu:arrange.mute_selected_clip").contains("Ctrl+Shift+M"));
        assert!(hint("menu:arrange.clip_gain_up").contains("Alt+Up"));
        assert!(hint("menu:arrange.reverse_selected_clip").contains("reverse"));
        assert!(hint("menu:arrange.lock_selected_clip").contains("lock"));
        assert!(hint("menu:arrange.zoom_cycle").contains("Ctrl+Alt+Z"));
        assert!(hint("special:5").contains("Shift+S"));
        let delete = entries
            .iter()
            .find(|entry| entry.id == "menu:edit.delete")
            .expect("Delete menu entry");
        assert_eq!(
            delete.label, "Delete",
            "shortcut suffix stays out of the label"
        );
        assert!(
            delete
                .hint
                .as_deref()
                .is_some_and(|hint| hint.contains("Del") && hint.contains("remove")),
            "Delete hint must combine shortcut and keyword exactly once: {:?}",
            delete.hint
        );
    }

    #[test]
    fn palette_carries_every_menu_command_as_an_entry() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("MASTER".to_owned());
        let entries = app.spotlight_command_entries();
        for id in [
            "menu:project.import_midi",
            "menu:project.import_musicxml",
            "menu:help.about",
            "menu:project.save_as",
            "special:9",
            "screen:MIXER",
            "tool:smpl",
        ] {
            assert!(
                entries.iter().any(|entry| entry.id == id),
                "palette must carry {id}"
            );
        }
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

        assert!(harness.type_text("drums").unwrap());
        assert!(enter(&mut harness));
        assert_eq!(harness.app().piano_track.get(), track);
        assert_eq!(harness.app().workspace_screen.get(), "ARRANGE");

        harness.refresh().unwrap();
        harness.app().show_spotlight.set(true);
        harness.refresh().unwrap();
        assert!(harness.type_text("chorus").unwrap());
        assert!(enter(&mut harness));
        assert!((harness.app().playhead_beats.get() - 8.0).abs() < 0.001);
        assert_eq!(harness.app().workspace_screen.get(), "ARRANGE");

        harness.refresh().unwrap();
        harness.app().show_spotlight.set(true);
        harness.refresh().unwrap();
        assert!(harness.type_text("sampler").unwrap());
        assert!(enter(&mut harness));
        assert_eq!(harness.app().workspace_screen.get(), "MIDI");
        assert!(harness.app().show_sampler.get());

        harness.refresh().unwrap();
        harness.app().show_spotlight.set(true);
        harness.refresh().unwrap();
        assert!(harness.type_text("mix").unwrap());
        assert!(enter(&mut harness));
        assert_eq!(harness.app().workspace_screen.get(), "MIXER");

        if !clip_name.trim().is_empty() {
            harness.refresh().unwrap();
            harness.app().show_spotlight.set(true);
            harness.refresh().unwrap();
            assert!(harness.type_text(&clip_name).unwrap());
            assert!(enter(&mut harness));
            assert_eq!(harness.app().selected_clip.get(), Some((track, clip_id)));
            assert!((harness.app().playhead_beats.get() - f64::from(clip_start)).abs() < 0.001);
        }
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn omnibox_tool_switch_opens_only_the_chosen_context_panel() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("MIDI".to_owned());
        app.show_chords.set(true);
        app.show_step_seq.set(true);
        app.open_spotlight_tool(SpotlightTool::Sampler);
        assert!(app.show_sampler.get());
        assert!(!app.show_chords.get(), "the previous tool panel must close");
        assert!(
            !app.show_step_seq.get(),
            "the previous tool panel must close"
        );
        assert_eq!(app.workspace_screen.get(), "MIDI");
        assert_eq!(app.status.get(), "SMPL PANEL OPEN");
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
