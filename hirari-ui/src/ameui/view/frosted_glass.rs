use super::*;
use crate::ameui::shell::draw_piano::{lane_y_for_velocity, velocity_bar_x};

fn frosted_glass(radius: f32) -> ame_ui::view::MaterialSpec {
    ame_ui::view::MaterialSpec {
        kind: ame_ui::view::MaterialKind::Iridescent,
        tint: Some([0.34, 0.30, 0.48, 0.12]),
        specular_border: 24.0,
        iridescence: 0.20,
        intensity: 0.82,
        radius,
        light_angle: 305.0,
        roughness: 0.64,
        border_width: 0.8,
        ..Default::default()
    }
}

pub(in crate::ameui) fn frosted_frame(
    children: Vec<View>,
    background: &str,
    border: &str,
    radius: f32,
    padding: u32,
    spacing: u32,
    blur: u32,
) -> View {
    ame_kit::glass_panel(
        children,
        ame_kit::GlassPanelStyle {
            background,
            border,
            hover_colors: ["#211F31", "#5A516F"],
            padding,
            spacing,
            blur,
            material: frosted_glass(radius),
        },
    )
}

/// Suggested file name for the Save-as-Template dialog: the current
/// project's stem (or the untitled session name when the project has
/// no path yet) plus " Template", e.g. `Mesa Bloom Template.hirari`.
/// Mirrors the name Save As seeds its dialog with.
fn suggested_template_file_name(project_path: Option<&str>, untitled_name: &str) -> String {
    let stem = project_path
        .and_then(|path| std::path::Path::new(path).file_stem())
        .and_then(|stem| stem.to_str())
        .map(str::trim)
        .filter(|stem| !stem.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            let untitled = untitled_name.trim();
            if untitled.is_empty() {
                "Untitled".to_owned()
            } else {
                untitled.to_owned()
            }
        });
    format!("{stem} Template.hirari")
}

/// Parses a Cubase-style bar.beat.tick position into absolute quarter-note
/// beats using the project's time signature map. One or two segments are
/// accepted (bar / bar.beat) with missing parts defaulting to beat 1 tick 0.
fn parse_goto_position(input: &str, meter_events: &[f64]) -> Result<(f64, String), &'static str> {
    let input = input.trim();
    if input.is_empty() {
        return Err("Enter a bar.beat.tick position");
    }
    let parts: Vec<&str> = input.split('.').collect();
    if parts.len() > 3 {
        return Err("Use bar.beat.tick");
    }
    let bar: i64 = parts[0].trim().parse().map_err(|_| "Invalid bar number")?;
    if !(1..=2000).contains(&bar) {
        return Err("Bar must be between 1 and 2000");
    }
    let beat_in_bar: u32 = if parts.len() >= 2 {
        parts[1].trim().parse().map_err(|_| "Invalid beat number")?
    } else {
        1
    };
    let tick: u32 = if parts.len() == 3 {
        let value: u32 = parts[2].trim().parse().map_err(|_| "Invalid tick")?;
        if value >= 960 {
            return Err("Tick must be 0–959");
        }
        value
    } else {
        0
    };
    let end_beat = ((bar as f64) * 16.0).max(64.0) as f32;
    let starts = arrangement_measure_starts(meter_events, end_beat);
    let Some(measure) = starts
        .iter()
        .find(|measure| i64::from(measure.number) == bar)
    else {
        return Err("Bar is outside the arrangement range");
    };
    let meters = valid_time_signatures(meter_events);
    let (numerator, denominator) = time_signature_at(&meters, measure.beat);
    if beat_in_bar == 0 || beat_in_bar > u32::from(numerator.max(1)) {
        return Err("Beat is outside this bar");
    }
    let beat_unit = 4.0 / f64::from(denominator.max(1));
    let beat = f64::from(measure.beat)
        + f64::from(beat_in_bar - 1) * beat_unit
        + (f64::from(tick) / 960.0) * beat_unit;
    Ok((beat, format!("{bar}.{beat_in_bar}.{tick:03}")))
}

fn stereo_output_meter(width: u32, left: f32, right: f32) -> View {
    ame_kit::segmented_stereo_meter(
        [width, 25],
        [left, right],
        ame_kit::StereoMeterPalette {
            background: "#171522",
            unlit: "#262539",
            signal: "#6bd9af",
            high: "#e9c66a",
            peak: "#ef8774",
        },
    )
}

/// Keyboard shortcut digit for a workspace panel toggle action, shown in
/// the panel button tooltip and matching Ctrl/Cmd+Alt+Shift+<digit>.
fn panel_shortcut_hint(action: &str) -> Option<&str> {
    match action {
        "sends.toggle" | "chords.toggle" | "spectrum.toggle" | "diagnostics.toggle" => Some("1"),
        "insights.toggle" => Some("3"),
        "control_room.toggle" | "step_seq.toggle" | "moufu.toggle" => Some("2"),
        "vca.toggle" | "midi.toggle" => Some("3"),
        "mixer_snapshots.toggle" | "notation.toggle" => Some("4"),
        "mixer.controls.toggle" | "mpe.panel" => Some("5"),
        "note_expr.panel" => Some("6"),
        "midi_mod.toggle" => Some("7"),
        "chord_pads.toggle" => Some("8"),
        "arpeggiator.panel" => Some("9"),
        "sampler.panel" => Some("0"),
        _ => None,
    }
}

fn panel_toggle(label: &str, glyph: &str, action: &str, active: bool, state: State<bool>) -> View {
    let content = View::AlignedStack {
        axis: ame_ui::view::StackAxis::Horizontal,
        spacing: 6,
        align_items: ame_ui::view::CrossAlignment::Center,
        children: vec![
            icons::sized_icon(glyph, 16),
            View::Text(label.to_owned()).font_size(11),
        ],
    }
    .padding_insets(ame_ui::view::EdgeInsets {
        left: 9,
        right: 9,
        top: 0,
        bottom: 0,
    });
    let tooltip = match panel_shortcut_hint(action) {
        Some(digit) => format!("{label}  Ctrl+Alt+Shift+{digit}"),
        None => label.to_owned(),
    };
    let button = ButtonView::new(label)
        .content(ame_kit::button_glyph(content))
        .tooltip(tooltip)
        .action_id(action)
        .press_scale(0.96)
        .on_press(move |_| state.set(!state.get()));
    if active {
        button.primary().into()
    } else {
        button.secondary().into()
    }
}

/// Elide a plain-string label to at most `max_chars` characters (counted
/// in `char`s, not bytes), appending a single `…` when truncating.
/// Browser rows widget-ellipsize instead (batch 458, after the
/// AmeUI #202 paint-width fix in #203); this char budget remains
/// for plain-string labels (menu history entries, undo toasts)
/// that have no widget bounds to ellipsize against. A budget of
/// 0 yields an empty string; a budget of 1 yields just `…`.
fn elide_browser_label(label: &str, max_chars: usize) -> String {
    if label.chars().count() <= max_chars {
        return label.to_owned();
    }
    if max_chars == 0 {
        return String::new();
    }
    if max_chars == 1 {
        return "…".to_owned();
    }
    let kept: String = label.chars().take(max_chars - 1).collect();
    format!("{}…", kept.trim_end())
}

/// Snapshot of the UI state the menu bar's disabled/checked logic reads.
/// Kept as a plain value so `build_menu_table` stays pure and testable
/// without an engine or a window.
/// Edit-menu label for one history direction: `Undo <top step name>`
/// with the shortcut suffix kept, the name elided to a menu-sensible
/// width, and the bare historical label when the top step is nameless
/// or the stack is empty.
/// Workspace target for the Ctrl/Cmd+Alt+1..7 shortcuts, so every main
/// workspace has a keyboard route that does not steal the plain digit
/// arrange-tool keys or the Ctrl/Cmd+Z/K/S bindings.
fn workspace_shortcut_target(key: &str) -> Option<&'static str> {
    match key {
        "1" => Some("ARRANGE"),
        "2" => Some("MIXER"),
        "3" => Some("MIDI"),
        "4" => Some("AUDIO"),
        "5" => Some("PLUGINS"),
        "6" => Some("MASTER"),
        "7" => Some("PROJECT"),
        _ => None,
    }
}

fn menu_history_label(verb: &str, name: &str, shortcut: &str) -> String {
    let name = name.trim();
    if name.is_empty() {
        format!("{verb}  {shortcut}")
    } else {
        format!("{verb} {}  {shortcut}", elide_browser_label(name, 24))
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct MenuSnapshot {
    pub(crate) undo_depth: u32,
    pub(crate) redo_depth: u32,
    /// Recorded name of the step undo would revert (empty when none).
    pub(crate) undo_name: String,
    /// Recorded name of the step redo would replay (empty when none).
    pub(crate) redo_name: String,
    pub(crate) focus_mode: bool,
    pub(crate) vertical_rail: bool,
    pub(crate) loop_enabled: bool,
    pub(crate) arrange_locked: bool,
    pub(crate) arrange_auto_scroll: bool,
    pub(crate) can_delete_clip: bool,
    pub(crate) has_selected_clip: bool,
    pub(crate) selected_clip_muted: bool,
    pub(crate) selected_clip_reversed: bool,
    pub(crate) selected_clip_locked: bool,
    pub(crate) selected_clip_audio: bool,
    pub(crate) selected_track: u32,
    pub(crate) selected_track_hidden: bool,
    pub(crate) selected_track_color: Option<[u8; 3]>,
    pub(crate) selected_track_armed: bool,
    pub(crate) selected_track_phase_inverted: bool,
    pub(crate) can_move_track_up: bool,
    pub(crate) can_move_track_down: bool,
    pub(crate) auto_mode: bool,
    pub(crate) has_auto_selection: bool,
    pub(crate) has_midi_selection: bool,
    pub(crate) mixer_show_hidden: bool,
    pub(crate) hidden_track_count: u32,
    pub(crate) strip_clipboard_empty: bool,
    pub(crate) selected_track_freezable: bool,
    pub(crate) selected_track_frozen: bool,
    /// At least one freezable track is still live (unfrozen), so a
    /// freeze-all job would have work. Built from the same track mirror
    /// and core predicate as the selected-track freeze state.
    pub(crate) can_freeze_all: bool,
    pub(crate) has_project_path: bool,
    pub(crate) workspace_screen: String,
}

/// A parsed arrange-canvas context-menu action id. The target track/clip
/// ride in the id itself (`ctx.clip.split.{tid}.{clip}.{beat_milli}`),
/// the same encoding precedent as `inspector.freeze.{tid}`, so no extra
/// app state has to remember what was right-clicked.
#[derive(Debug, Clone, PartialEq, Eq)]
enum CtxMenuAction {
    ClipSplit {
        track_id: u32,
        clip_id: i32,
        beat_milli: i64,
    },
    ClipDelete {
        track_id: u32,
        clip_id: i32,
    },
    ClipDuplicate {
        track_id: u32,
        clip_id: i32,
    },
    ClipCopy {
        track_id: u32,
        clip_id: i32,
    },
    ClipCut {
        track_id: u32,
        clip_id: i32,
    },
    ClipMute {
        track_id: u32,
        clip_id: i32,
    },
    ClipReverse {
        track_id: u32,
        clip_id: i32,
    },
    ClipLock {
        track_id: u32,
        clip_id: i32,
    },
    ClipResetGain {
        track_id: u32,
        clip_id: i32,
    },
    ClipResetFades {
        track_id: u32,
        clip_id: i32,
    },
    ClipLoopCycle {
        track_id: u32,
        clip_id: i32,
    },
    ClipFadeInShape {
        track_id: u32,
        clip_id: i32,
    },
    ClipFadeOutShape {
        track_id: u32,
        clip_id: i32,
    },
    ClipPitchUp {
        track_id: u32,
        clip_id: i32,
    },
    ClipPitchDown {
        track_id: u32,
        clip_id: i32,
    },
    ClipPitchReset {
        track_id: u32,
        clip_id: i32,
    },
    ClipTrimReset {
        track_id: u32,
        clip_id: i32,
    },
    TrackDelete(u32),
    TrackDuplicate(u32),
    TrackMute(u32),
    TrackSolo(u32),
    TrackArm(u32),
    TrackRename(u32),
    TrackColor {
        track_id: u32,
        color: u32,
    },
    TrackHide(u32),
    TrackStripCopy(u32),
    TrackStripPaste(u32),
    TrackStripPasteAll(u32),
    TrackMoveUp(u32),
    TrackMoveDown(u32),
    ClipFillCycle {
        track_id: u32,
        clip_id: i32,
    },
    ClipRename {
        track_id: u32,
        clip_id: i32,
    },
    ClipRippleDelete {
        track_id: u32,
        clip_id: i32,
    },
}

fn parse_ctx_menu_action(action_id: &str) -> Option<CtxMenuAction> {
    let parts: Vec<&str> = action_id.split('.').collect();
    match parts.as_slice() {
        ["ctx", "clip", "split", track, clip, beat_milli] => Some(CtxMenuAction::ClipSplit {
            track_id: track.parse().ok()?,
            clip_id: clip.parse().ok()?,
            beat_milli: beat_milli.parse().ok()?,
        }),
        ["ctx", "clip", "delete", track, clip] => Some(CtxMenuAction::ClipDelete {
            track_id: track.parse().ok()?,
            clip_id: clip.parse().ok()?,
        }),
        ["ctx", "clip", "duplicate", track, clip] => Some(CtxMenuAction::ClipDuplicate {
            track_id: track.parse().ok()?,
            clip_id: clip.parse().ok()?,
        }),
        ["ctx", "clip", "copy", track, clip] => Some(CtxMenuAction::ClipCopy {
            track_id: track.parse().ok()?,
            clip_id: clip.parse().ok()?,
        }),
        ["ctx", "clip", "cut", track, clip] => Some(CtxMenuAction::ClipCut {
            track_id: track.parse().ok()?,
            clip_id: clip.parse().ok()?,
        }),
        ["ctx", "clip", "mute", track, clip] => Some(CtxMenuAction::ClipMute {
            track_id: track.parse().ok()?,
            clip_id: clip.parse().ok()?,
        }),
        ["ctx", "clip", "reverse", track, clip] => Some(CtxMenuAction::ClipReverse {
            track_id: track.parse().ok()?,
            clip_id: clip.parse().ok()?,
        }),
        ["ctx", "clip", "lock", track, clip] => Some(CtxMenuAction::ClipLock {
            track_id: track.parse().ok()?,
            clip_id: clip.parse().ok()?,
        }),
        ["ctx", "clip", "gain_reset", track, clip] => Some(CtxMenuAction::ClipResetGain {
            track_id: track.parse().ok()?,
            clip_id: clip.parse().ok()?,
        }),
        ["ctx", "clip", "fades_reset", track, clip] => Some(CtxMenuAction::ClipResetFades {
            track_id: track.parse().ok()?,
            clip_id: clip.parse().ok()?,
        }),
        ["ctx", "clip", "loop_cycle", track, clip] => Some(CtxMenuAction::ClipLoopCycle {
            track_id: track.parse().ok()?,
            clip_id: clip.parse().ok()?,
        }),
        ["ctx", "clip", "fade_in_shape", track, clip] => Some(CtxMenuAction::ClipFadeInShape {
            track_id: track.parse().ok()?,
            clip_id: clip.parse().ok()?,
        }),
        ["ctx", "clip", "fade_out_shape", track, clip] => Some(CtxMenuAction::ClipFadeOutShape {
            track_id: track.parse().ok()?,
            clip_id: clip.parse().ok()?,
        }),
        ["ctx", "clip", "pitch_up", track, clip] => Some(CtxMenuAction::ClipPitchUp {
            track_id: track.parse().ok()?,
            clip_id: clip.parse().ok()?,
        }),
        ["ctx", "clip", "pitch_down", track, clip] => Some(CtxMenuAction::ClipPitchDown {
            track_id: track.parse().ok()?,
            clip_id: clip.parse().ok()?,
        }),
        ["ctx", "clip", "pitch_reset", track, clip] => Some(CtxMenuAction::ClipPitchReset {
            track_id: track.parse().ok()?,
            clip_id: clip.parse().ok()?,
        }),
        ["ctx", "clip", "trim_reset", track, clip] => Some(CtxMenuAction::ClipTrimReset {
            track_id: track.parse().ok()?,
            clip_id: clip.parse().ok()?,
        }),
        ["ctx", "track", "delete", track] => Some(CtxMenuAction::TrackDelete(track.parse().ok()?)),
        ["ctx", "track", "duplicate", track] => {
            Some(CtxMenuAction::TrackDuplicate(track.parse().ok()?))
        }
        ["ctx", "track", "mute", track] => Some(CtxMenuAction::TrackMute(track.parse().ok()?)),
        ["ctx", "track", "solo", track] => Some(CtxMenuAction::TrackSolo(track.parse().ok()?)),
        ["ctx", "track", "arm", track] => Some(CtxMenuAction::TrackArm(track.parse().ok()?)),
        ["ctx", "track", "rename", track] => Some(CtxMenuAction::TrackRename(track.parse().ok()?)),
        ["ctx", "track", "color", track, color] => {
            let color = u32::from_str_radix(color, 16).ok()?;
            // The Core mirror refuses anything above `0x00RRGGBB`.
            if color > 0x00FF_FFFF {
                return None;
            }
            Some(CtxMenuAction::TrackColor {
                track_id: track.parse().ok()?,
                color,
            })
        }
        ["ctx", "track", "hide", track] => Some(CtxMenuAction::TrackHide(track.parse().ok()?)),
        ["ctx", "track", "strip_copy", track] => {
            Some(CtxMenuAction::TrackStripCopy(track.parse().ok()?))
        }
        ["ctx", "track", "strip_paste", track] => {
            Some(CtxMenuAction::TrackStripPaste(track.parse().ok()?))
        }
        ["ctx", "track", "strip_paste_all", track] => {
            Some(CtxMenuAction::TrackStripPasteAll(track.parse().ok()?))
        }
        ["ctx", "track", "move_up", track] => Some(CtxMenuAction::TrackMoveUp(track.parse().ok()?)),
        ["ctx", "track", "move_down", track] => {
            Some(CtxMenuAction::TrackMoveDown(track.parse().ok()?))
        }
        ["ctx", "clip", "fill_cycle", track, clip] => Some(CtxMenuAction::ClipFillCycle {
            track_id: track.parse().ok()?,
            clip_id: clip.parse().ok()?,
        }),
        ["ctx", "clip", "rename", track, clip] => Some(CtxMenuAction::ClipRename {
            track_id: track.parse().ok()?,
            clip_id: clip.parse().ok()?,
        }),
        ["ctx", "clip", "ripple_delete", track, clip] => Some(CtxMenuAction::ClipRippleDelete {
            track_id: track.parse().ok()?,
            clip_id: clip.parse().ok()?,
        }),
        _ => None,
    }
}

/// Whether a bridge diagnostic response (`{"ok":true,...}`) accepted
/// the call. Mirrors the synth card's helper for the diagnostic twins
/// used by the track-visual arms below.
fn diagnostic_ok(response: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(response)
        .ok()
        .and_then(|value| value.get("ok").and_then(serde_json::Value::as_bool))
        .unwrap_or(false)
}

/// Whether a menu id is a toggle whose unchecked state still deserves a
/// (visibly unchecked) native check item.
fn menu_id_is_checkable(action_id: &str) -> bool {
    action_id == "focus.toggle"
        || action_id == "transport.loop_toggle"
        || action_id.starts_with("inspector.freeze.")
        || action_id.starts_with("workspace.")
}

fn native_shortcut_for(action_id: &str) -> Option<&'static str> {
    // Mirrors the existing `on_shortcut` bindings only; no new keys.
    match action_id {
        "project.new" => Some("Primary+N"),
        "project.open" => Some("Primary+O"),
        "project.save" => Some("Primary+S"),
        "project.save_as" => Some("Primary+Shift+S"),
        "project.undo" => Some("Primary+Z"),
        "project.redo" => Some("Primary+Shift+Z"),
        _ => None,
    }
}

fn native_menu_items(items: &[ame_ui::view::ContextMenuItem]) -> Vec<ame_ui::app::NativeMenuItem> {
    items
        .iter()
        .map(|item| {
            if item.separator {
                return ame_ui::app::NativeMenuItem::separator();
            }
            if !item.submenu.is_empty() {
                return ame_ui::app::NativeMenuItem::submenu(
                    item.label.clone(),
                    native_menu_items(&item.submenu),
                );
            }
            let mut native =
                ame_ui::app::NativeMenuItem::new(item.action_id.clone(), item.label.clone())
                    .enabled(!item.disabled);
            if item.checked || menu_id_is_checkable(&item.action_id) {
                native = native.checked(item.checked);
            }
            if let Some(shortcut) = native_shortcut_for(&item.action_id) {
                let fallback = native.clone();
                native = native.shortcut(shortcut).unwrap_or(fallback);
            }
            native
        })
        .collect()
}

/// Pure status/feedback sentences for one successful engine note
/// import (`report_note_import_result`). Controller counts come from
/// the diagnostic's `controllers_written`, `dropped_out_of_range` and
/// `dropped_lane_cap` fields (core `NoteImportReport`:
/// `controllers_written` / `controllers_dropped_out_of_range` /
/// `controllers_dropped_lane_cap`) and are appended ONLY when nonzero,
/// so a zero-controller import (the MusicXML path) keeps the exact
/// historical strings.
fn note_import_status_text(
    label: &str,
    tracks: u64,
    notes: u64,
    tempo_events: u64,
    controllers_written: u64,
    controllers_dropped_out_of_range: u64,
    controllers_dropped_lane_cap: u64,
) -> (String, String) {
    let mut controller_parts: Vec<String> = Vec::new();
    if controllers_written > 0 {
        controller_parts.push(if controllers_written == 1 {
            "1 controller point".to_owned()
        } else {
            format!("{controllers_written} controller points")
        });
    }
    if controllers_dropped_out_of_range > 0 {
        controller_parts.push(format!(
            "{controllers_dropped_out_of_range} dropped out of range"
        ));
    }
    if controllers_dropped_lane_cap > 0 {
        controller_parts.push(format!(
            "{controllers_dropped_lane_cap} dropped over lane caps"
        ));
    }
    let mut status = format!("{label} IMPORTED: {tracks} TRACK(S) · {notes} NOTE(S)");
    for part in &controller_parts {
        status.push_str(" · ");
        status.push_str(part);
    }
    let feedback_core = if tempo_events > 0 {
        format!(
            "Imported {tracks} track(s), {notes} note(s) from {label}; \
             the file's tempo map replaced the project tempo (one Undo restores it)"
        )
    } else {
        format!("Imported {tracks} track(s), {notes} note(s) from {label}")
    };
    let feedback = if controller_parts.is_empty() {
        format!("{feedback_core}.")
    } else {
        format!("{feedback_core}; {}.", controller_parts.join("; "))
    };
    (status, feedback)
}include!("claim_ticker.rs");
include!("build_menu_table.rs");
include!("open_project_dialog.rs");
include!("with_clip_rename_overlay.rs");
include!("describe.rs");
include!("keyboard_replace_notes.rs");
include!("edit_copy_action.rs");
include!("add_marker_range_from_cycle_action.rs");
include!("toggle_workspace_panel_keyboard.rs");
include!("delete_automation_point_at_playhead_action.rs");
include!("move_selected_auto_points_to_playhead_keyboard.rs");
include!("humanize_selected_notes_keyboard.rs");
include!("midi_selection_transform_menu_action.rs");
include!("duplicate_selected_notes_to_playhead_keyboard.rs");
include!("move_selected_clips_to_playhead_action.rs");
include!("trim_selected_clips_to_cycle_action.rs");
include!("quantize_selected_note_keyboard.rs");
include!("split_selected_clip_with_crossfade_action.rs");
include!("select_from_playhead_keyboard.rs");
include!("duplicate_selected_clip_keyboard.rs");
include!("paste_clip_clipboard_keyboard.rs");


/// Deduped status line for a canvas draw error (#105): `Some(message)`
/// only when it differs from the last surfaced error FOR THAT CANVAS,
/// so a repeating texture failure is shown once per distinct error
/// (the `note_poll_mirror_error` discipline). The dedupe store is
/// per canvas id (round-11 B1): a failure/success on one canvas must
/// never disturb another canvas's entry. On a surfacing the message
/// is recorded under `canvas_id`; a repeat of the stored message for
/// the same canvas returns `None`.
fn canvas_draw_error_status(
    last_by_canvas: &mut HashMap<String, String>,
    canvas_id: &str,
    error: &str,
) -> Option<String> {
    let message = format!("Canvas {canvas_id} error: {error}");
    if last_by_canvas
        .get(canvas_id)
        .is_some_and(|last| last == &message)
    {
        return None;
    }
    last_by_canvas.insert(canvas_id.to_owned(), message.clone());
    Some(message)
}

/// Clears only `canvas_id`'s dedupe entry after a successful upload
/// of that canvas, so a later recurrence on the same canvas surfaces
/// again while every other canvas's entry is untouched (B1).
pub(in crate::ameui) fn clear_canvas_draw_error(
    last_by_canvas: &mut HashMap<String, String>,
    canvas_id: &str,
) {
    last_by_canvas.remove(canvas_id);
}include!("notation_workspace_card.rs");
include!("handle_action_invoked.rs");
include!("on_shortcut_ctrl_alt.rs");


impl App for HirariAmeApp {
    fn window_config(&self) -> WindowConfig { self.__app_window_config() }
    fn window_config_for(&self, key: &str) -> WindowConfig { self.__app_window_config_for(key) }
    fn window_view_with_state(&mut self, key: &str, state: &mut ame_ui::app::ViewStateStore) -> View { self.__app_window_view_with_state(key, state) }
    fn exit_requested(&self) -> bool { self.__app_exit_requested() }
    fn on_close_requested(&mut self) -> bool { self.__app_on_close_requested() }
    fn full_bleed_layout(&self) -> bool { self.__app_full_bleed_layout() }
    fn content_max_width(&self) -> Option<f32> { self.__app_content_max_width() }
    fn theme(&self) -> Theme { self.__app_theme() }
    fn tick_interval(&self) -> Option<Duration> { self.__app_tick_interval() }
    fn on_tick(&mut self) { self.__app_on_tick() }
    fn on_canvas_draw_error(&mut self, canvas_id: &str, error: &str) { self.__app_on_canvas_draw_error(canvas_id, error) }
    fn native_menus(&self) -> Vec<ame_ui::app::NativeMenu> { self.__app_native_menus() }
    fn on_native_menu_action(&mut self, id: &str) { self.__app_on_native_menu_action(id) }
    fn on_window_manager_ready(&mut self, _manager: ame_ui::app::WindowManager) { self.__app_on_window_manager_ready(_manager) }
    fn on_scale_factor_changed(&mut self, window_key: Option<&str>, scale_factor: f64) -> bool { self.__app_on_scale_factor_changed(window_key, scale_factor) }
    fn on_event(&mut self, event: &AmeEvent) { self.__app_on_event(event) }
    fn has_global_shortcuts(&self) -> bool { self.__app_has_global_shortcuts() }
    fn on_shortcut(&mut self, key: &str, modifiers: KeyModifiers) -> bool { self.__app_on_shortcut(key, modifiers) }
    fn on_canvas_scroll(&mut self, canvas_id: &str, event: CanvasScrollEvent) -> bool { self.__app_on_canvas_scroll(canvas_id, event) }
    fn on_canvas_gesture(&mut self, canvas_id: &str, event: CanvasGestureEvent) -> bool { self.__app_on_canvas_gesture(canvas_id, event) }
    fn view(&mut self) -> View { self.__app_view() }
    fn canvas_cursor(&self, canvas_id: &str, x: f64, y: f64) -> Option<ame_ui::CursorIcon> { self.__app_canvas_cursor(canvas_id, x, y) }
    fn canvas_accessibility_items(&self, canvas_id: &str) -> Vec<CanvasAccessibilityItem> { self.__app_canvas_accessibility_items(canvas_id) }
    fn canvas_scene_revision(&self, canvas_id: &str) -> Option<u64> { self.__app_canvas_scene_revision(canvas_id) }
    fn canvas_scene_dirty(&self, canvas_id: &str) -> bool { self.__app_canvas_scene_dirty(canvas_id) }
    fn on_canvas_context_menu(
        &mut self,
        canvas_id: &str,
        x: f64,
        y: f64,
    ) -> Vec<ame_ui::view::ContextMenuItem> { self.__app_on_canvas_context_menu(canvas_id, x, y) }
    fn on_canvas_pointer_event(&mut self, canvas_id: &str, event: CanvasPointerEvent) -> bool { self.__app_on_canvas_pointer_event(canvas_id, event) }
    fn canvas_move_coalescing_ms(&self) -> Option<f64> { self.__app_canvas_move_coalescing_ms() }
    fn draw_canvas(
        &mut self,
        canvas_id: &str,
        scene: &mut vello::Scene,
        bounds: CanvasBounds,
        context: &mut CanvasContext<'_>,
        _viewport: Viewport,
        _tree: &ViewTree,
    ) { self.__app_draw_canvas(canvas_id, scene, bounds, context, _viewport, _tree) }
}
include!("window_config.rs");
include!("on_shortcut.rs");
include!("on_canvas_scroll.rs");
include!("on_canvas_context_menu.rs");



#[cfg(test)]
mod browser_label_tests {
    use super::elide_browser_label;

    #[test]
    fn short_label_fits_unchanged() {
        assert_eq!(elide_browser_label("Bass", 10), "Bass");
    }

    #[test]
    fn exact_boundary_fits_unchanged() {
        assert_eq!(elide_browser_label("Sound Design", 12), "Sound Design");
    }

    #[test]
    fn over_boundary_elides_within_budget() {
        assert_eq!(elide_browser_label("Sound Design", 11), "Sound Desi…");
        assert_eq!(elide_browser_label("Sound Design", 10), "Sound Des…");
        // A kept trailing space is trimmed before the ellipsis.
        assert_eq!(elide_browser_label("Sound Design", 7), "Sound…");
    }

    #[test]
    fn tiny_budgets_stay_bounded() {
        assert_eq!(elide_browser_label("Sound Design", 1), "…");
        assert_eq!(elide_browser_label("Sound Design", 0), "");
        assert_eq!(elide_browser_label("", 0), "");
    }

    #[test]
    fn counts_chars_not_bytes() {
        assert_eq!(elide_browser_label("Luminé Core", 7), "Luminé…");
    }
}
