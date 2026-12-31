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
        "project.import_als" => Some("live set ableton"),
        "project.save" => Some("write"),
        "project.save_as" => Some("write copy"),
        "project.save_as_template" => Some("starter"),
        "project.archive" => Some("zip backup"),
        "export.render" => Some("bounce mixdown master"),
        "export.markers" => Some("bounce export ranged markers wav"),
        "arrange.cycle_from_punch" | "arrange.punch_from_cycle" => Some("punch locators cycle range"),
        "arrange.punch_from_selection" => Some("punch locators selection range"),
        "arrange.section_move_left" => Some("move cycle range section left"),
        "arrange.section_copy_to_playhead" => Some("copy cycle range section playhead"),
        "project.undo" => Some("revert"),
        "project.redo" => Some("repeat"),
        "transport.loop_toggle" => Some("cycle repeat"),
        "transport.midi_panic" => Some("all notes off midi panic"),
        "focus.toggle" => Some("zen distraction free"),
        "view.vertical_rail" => Some("sidebar spaces"),
        "help.shortcuts" => Some("cheatsheet keys"),
        "help.about" => Some("version info"),
        "track.freeze_all" => Some("render track"),
        "arrange.delete_clip" => Some("remove"),
        "edit.select_all" => Some("all"),
        "edit.duplicate" => Some("clone copy"),
        "edit.midi_transform.retrograde" => Some("reverse time mirror selection midi"),
        "edit.midi_transform.invert_pitch" => Some("mirror pitch contour midi selection"),
        "edit.midi_transform.length_double" => Some("longer double duration midi"),
        "edit.midi_transform.length_halve" => Some("shorter halve duration midi"),
        "edit.midi_transform.length_fixed" => Some("fixed duration grid length midi"),
        "edit.midi_transform.velocity_up" => Some("louder velocity plus midi"),
        "edit.midi_transform.velocity_down" => Some("softer velocity minus midi"),
        "edit.midi_transform.crescendo" => Some("ramp louder velocity up midi"),
        "edit.midi_transform.diminuendo" => Some("ramp softer velocity down midi"),
        "edit.midi_transform.octave_down" => Some("transpose lower octave midi"),
        "edit.midi_transform.octave_up" => Some("transpose higher octave midi"),
        "edit.midi_transform.delete_doubles" => Some("dedupe duplicate overlap notes midi"),
        "edit.midi_transform.reset_velocity" => Some("velocity 100 default midi"),
        "edit.midi_transform.humanize" => Some("timing velocity variation midi"),
        "edit.midi_transform.quantize_starts" => Some("snap grid start notes midi"),
        "edit.midi_transform.quantize_ends" => Some("snap grid end notes midi"),
        "edit.midi_transform.duplicate" => Some("copy clone notes grid midi"),
        "edit.midi_transform.delete_overlaps" => Some("trim overlap same pitch notes midi"),
        "edit.midi_transform.merge_notes" => Some("glue merge join selected notes midi"),
        "edit.midi_transform.thin_short_notes" => Some("delete short notes thin filter midi"),
        "edit.midi_transform.semitone_down" => Some("transpose down half step semitone midi"),
        "edit.midi_transform.semitone_up" => Some("transpose up half step semitone midi"),
        "edit.midi_transform.velocity_scale_up" => Some("louder scale velocity percent midi"),
        "edit.midi_transform.velocity_scale_down" => Some("softer scale velocity percent midi"),
        "edit.midi_transform.diatonic_down" => Some("transpose down scale note diatonic midi"),
        "edit.midi_transform.diatonic_up" => Some("transpose up scale note diatonic midi"),
        "edit.midi_transform.split_at_playhead" => Some("split cut divide notes playhead midi"),
        "edit.midi_transform.crop_to_cycle" => Some("crop trim cycle locators notes midi"),
        "edit.midi_transform.toggle_mute" => Some("mute unmute silence notes midi"),
        "edit.midi_transform.unmute_all_notes" => Some("unmute all notes track silence midi"),
        "edit.midi_transform.delete_muted_notes" => Some("delete remove muted notes midi"),
        "edit.midi_transform.repeat_to_cycle" => Some("repeat fill cycle locators notes loop midi"),
        "edit.midi_transform.make_monophonic" => Some("mono monophonic overlaps trim legato notes midi"),
        "edit.midi_transform.strum_up" => Some("strum spread chord roll up notes midi"),
        "edit.midi_transform.strum_down" => Some("strum spread chord roll down notes midi"),
        "edit.midi_transform.legato_mono" => Some("legato mono fill next note length midi"),
        "edit.midi_transform.split_at_grid" => Some("split cut grid notes midi"),
        "edit.midi_transform.divide_by_2" => Some("divide ratchet double retrigger notes midi"),
        "edit.midi_transform.divide_by_4" => Some("divide ratchet quadruple retrigger notes midi"),
        "edit.midi_transform.duplicate_next_bar" => Some("duplicate copy next bar notes midi"),
        "edit.midi_transform.quantize_lengths" => Some("quantize snap length duration grid notes midi"),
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
