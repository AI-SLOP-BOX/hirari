//! View composition for the AmeUI shell.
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
    let button = ButtonView::new(label)
        .content(ame_kit::button_glyph(content))
        .tooltip(label)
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
}

impl HirariAmeApp {
    /// Claims the one-shot ticker slot: the first caller wins and
    /// every later claim fails (never reset). The periodic poll now
    /// runs on the framework tick (`App::on_tick`, #104) instead of a
    /// detached thread, so this guard survives only for its unit test.
    #[allow(dead_code)]
    pub(in crate::ameui) fn claim_ticker(&self) -> bool {
        !self
            .ticker_started
            .swap(true, std::sync::atomic::Ordering::AcqRel)
    }

    /// The arrange-dock mixer/EQ split for a total mixer-dock width:
    /// `(eq_width, mixer_channel_width)`. Single source (round-36
    /// P3): this file paints the split from it and draw_mixer's
    /// CENTER SELECTED measures the dock viewport through it —
    /// previously duplicated arithmetic could drift silently.
    pub(in crate::ameui) fn mixer_dock_split(mixer_width: u32) -> (u32, u32) {
        let eq_width = (mixer_width * 255 / 1000).clamp(154, 368);
        (eq_width, mixer_width.saturating_sub(eq_width + 20))
    }

    pub(in crate::ameui) fn arrange_desk_widths(&self) -> (u32, u32, u32) {
        let width = self.viewport_width.get();
        let width = if self.vertical_rail.get() {
            width.saturating_sub(64)
        } else {
            width
        };
        let browser = (width * 143 / 1000).clamp(132, 224);
        let inspector = (width * 16 / 100).clamp(174, 228);
        let center = width.saturating_sub(browser + inspector + 16);
        (browser, center, inspector)
    }

    /// Reads the live state the menu table's disabled/checked items need.
    pub(in crate::ameui) fn menu_snapshot(&self) -> MenuSnapshot {
        let (undo_depth, redo_depth, undo_name, redo_name) = self
            .core
            .as_ref()
            .map(|core| {
                (
                    core.undo_depth(),
                    core.redo_depth(),
                    core.undo_top_name(),
                    core.redo_top_name(),
                )
            })
            .unwrap_or((0, 0, String::new(), String::new()));
        let selected_track = self.piano_track.get();
        let (can_move_track_up, can_move_track_down) = self.tracks.with(|tracks| {
            tracks
                .iter()
                .position(|track| track.id == selected_track)
                .map(|index| (index > 0, index + 1 < tracks.len()))
                .unwrap_or((false, false))
        });
        let selected = self.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|track| track.id == selected_track)
                .cloned()
        });
        let (selected_track_freezable, selected_track_frozen) = match &selected {
            Some(track) => (
                matches!(track.kind.trim(), "Audio" | "Vocal" | "Midi" | "Instrument"),
                self.core
                    .as_ref()
                    .is_some_and(|core| core.is_track_frozen(track.id)),
            ),
            None => (false, false),
        };
        let can_freeze_all = self.core.as_ref().is_some_and(|core| {
            self.tracks.with(|tracks| {
                tracks.iter().any(|track| {
                    track.id != 0
                        && matches!(track.kind.trim(), "Audio" | "Vocal" | "Midi" | "Instrument")
                        && !core.is_track_frozen(track.id)
                })
            })
        });
        MenuSnapshot {
            undo_depth,
            redo_depth,
            undo_name,
            redo_name,
            focus_mode: self.focus_mode.get(),
            vertical_rail: self.vertical_rail.get(),
            loop_enabled: self.loop_enabled.get(),
            arrange_locked: self.arrange_locked.get(),
            arrange_auto_scroll: self.arrange_auto_scroll.get(),
            can_delete_clip: self.can_delete_arrange_clip(),
            has_selected_clip: self.selected_clip.get().is_some(),
            selected_clip_muted: self.selected_clip.get().is_some_and(|(track_id, clip_id)| {
                self.tracks.with(|tracks| {
                    tracks
                        .iter()
                        .find(|track| track.id == track_id)
                        .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
                        .is_some_and(|clip| clip.muted)
                })
            }),
            selected_clip_reversed: self.selected_clip.get().is_some_and(|(track_id, clip_id)| {
                self.tracks.with(|tracks| {
                    tracks
                        .iter()
                        .find(|track| track.id == track_id)
                        .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
                        .is_some_and(|clip| clip.reverse)
                })
            }),
            selected_clip_locked: self.selected_clip.get().is_some_and(|(track_id, clip_id)| {
                self.tracks.with(|tracks| {
                    tracks
                        .iter()
                        .find(|track| track.id == track_id)
                        .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
                        .is_some_and(|clip| clip.locked)
                })
            }),
            selected_clip_audio: self.selected_clip.get().is_some_and(|(track_id, clip_id)| {
                clip_id > 0
                    && self.tracks.with(|tracks| {
                        tracks
                            .iter()
                            .find(|track| track.id == track_id)
                            .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
                            .is_some_and(|clip| !clip.midi)
                    })
            }),
            selected_track,
            selected_track_hidden: selected.as_ref().is_some_and(|track| track.hidden),
            selected_track_color: selected.as_ref().and_then(|track| track.visual_color),
            selected_track_armed: selected.as_ref().is_some_and(|track| track.record_armed),
            selected_track_phase_inverted: selected
                .as_ref()
                .is_some_and(|track| track.phase_inverted),
            can_move_track_up,
            can_move_track_down,
            auto_mode: self.auto_mode.get(),
            has_auto_selection: !effective_auto_points(
                self.auto_point.get(),
                &self.auto_points.get(),
            )
            .is_empty(),
            mixer_show_hidden: self.mixer_show_hidden.get(),
            hidden_track_count: self
                .tracks
                .with(|tracks| tracks.iter().filter(|track| track.hidden).count() as u32),
            strip_clipboard_empty: self.strip_settings_clipboard.get().is_none(),
            selected_track_freezable,
            selected_track_frozen,
            can_freeze_all,
            has_project_path: self
                .project_path
                .borrow()
                .as_deref()
                .is_some_and(|path| !path.trim().is_empty()),
            workspace_screen: self.workspace_screen.get(),
        }
    }

    /// The one menu table behind the in-app menu bar, its `•••` overflow
    /// (as submenus), and the macOS/Windows native menu bar. Pure: every
    /// disabled/checked bit comes from `snapshot`. There is deliberately
    /// no "Modulate" top level — no modulation-matrix action exists in
    /// the UI to hang it on, and a dead label was the bug being fixed.
    pub(in crate::ameui) fn build_menu_table(
        snapshot: &MenuSnapshot,
    ) -> Vec<(String, Vec<ame_ui::view::ContextMenuItem>)> {
        type Item = ame_ui::view::ContextMenuItem;
        let item = |id: &str, label: &str| Item::new(id.to_owned(), label.to_owned());
        let locked = snapshot.arrange_locked;
        let file = vec![
            item("project.new", "New"),
            item("project.open", "Open…"),
            item("project.import_midi", "Import MIDI…"),
            item("project.import_musicxml", "Import MusicXML…"),
            item("project.import_reaper", "Import REAPER Project…"),
            item("project.save", "Save"),
            item("project.save_as", "Save As…"),
            item("project.save_as_template", "Save as Template…"),
            item("project.archive", "Archive Project…").disabled(!snapshot.has_project_path),
            Item::separator(),
            item("export.render", "Export Mixdown…"),
        ];
        let edit = vec![
            item(
                "project.undo",
                &menu_history_label("Undo", &snapshot.undo_name, "Ctrl+Z"),
            )
            .disabled(snapshot.undo_depth == 0),
            item(
                "project.redo",
                &menu_history_label("Redo", &snapshot.redo_name, "Ctrl+Shift+Z"),
            )
            .disabled(snapshot.redo_depth == 0),
            item("edit.undo_history", "Undo History…  Ctrl+Alt+H"),
            Item::separator(),
            item("edit.select_all", "Select All  Ctrl+A"),
            item("edit.duplicate", "Duplicate  Ctrl+D"),
            item("edit.delete", "Delete  Del"),
            item("edit.invert_selection", "Invert Selection  Ctrl+Shift+I"),
            Item::separator(),
            item("edit.cut", "Cut  Ctrl+X"),
            item("edit.copy", "Copy  Ctrl+C"),
            item("edit.paste", "Paste  Ctrl+V"),
        ];
        let freeze_label = if snapshot.selected_track_frozen {
            "Unfreeze selected track"
        } else {
            "Freeze selected track"
        };
        let track = vec![
            item("track.add.audio", "Add Audio Track").disabled(locked),
            item("track.add.midi", "Add MIDI Track").disabled(locked),
            item("track.add.instrument", "Add Instrument Track").disabled(locked),
            item("track.add.bus", "Add Bus Track").disabled(locked),
            item("track.add.aux", "Add Aux Track").disabled(locked),
            Item::separator(),
            item("track.rename_selected", "Rename Selected Track  Ctrl+Alt+R")
                .disabled(locked || snapshot.selected_track == 0),
            item(
                "track.duplicate_selected",
                "Duplicate Selected Track  Ctrl+Alt+D",
            )
            .disabled(locked || snapshot.selected_track == 0),
            item("track.move_up", "Move Selected Track Up  Ctrl+Alt+Shift+Up")
                .disabled(locked || !snapshot.can_move_track_up),
            item(
                "track.move_down",
                "Move Selected Track Down  Ctrl+Alt+Shift+Down",
            )
            .disabled(locked || !snapshot.can_move_track_down),
            item("track.mute_selected", "Mute Selected Track  M")
                .disabled(snapshot.selected_track == 0),
            item("track.solo_selected", "Solo Selected Track  S")
                .disabled(snapshot.selected_track == 0),
            item("track.arm_selected", "Record Arm Selected Track  A")
                .checked(snapshot.selected_track_armed)
                .disabled(snapshot.selected_track == 0),
            item(
                "track.phase_selected",
                "Phase Invert Selected Track  Ctrl+Alt+Shift+P",
            )
            .checked(snapshot.selected_track_phase_inverted)
            .disabled(snapshot.selected_track == 0),
            item(
                "track.hide_selected",
                if snapshot.selected_track_hidden {
                    "Show Selected Track"
                } else {
                    "Hide Selected Track"
                },
            )
            .checked(snapshot.selected_track_hidden)
            .disabled(locked || snapshot.selected_track == 0),
            Item::submenu(
                "Track Color",
                crate::ui_shared::arrange_model::TRACK_COLOR_PALETTE
                    .iter()
                    .map(|(label, color)| {
                        Item::new(
                            format!("ctx.track.color.{}.{color:06x}", snapshot.selected_track),
                            format!("Color: {label}"),
                        )
                        .disabled(locked || snapshot.selected_track == 0)
                        .checked(
                            snapshot.selected_track_color
                                == Some(crate::ui_shared::arrange_model::packed_track_color(
                                    *color,
                                )),
                        )
                    })
                    .collect(),
            ),
            item("track.strip_copy_selected", "Copy Strip Settings")
                .disabled(snapshot.selected_track == 0),
            item("track.strip_paste_selected", "Paste Strip Settings")
                .disabled(locked || snapshot.strip_clipboard_empty || snapshot.selected_track == 0),
            item(
                "track.strip_paste_all_selected",
                "Paste Strip Settings to All Other Tracks",
            )
            .disabled(locked || snapshot.strip_clipboard_empty || snapshot.selected_track == 0),
            item("track.show_all_hidden", "Show All Hidden Tracks")
                .disabled(locked || snapshot.hidden_track_count == 0),
            item("track.delete_selected", "Delete Selected Track")
                .disabled(locked || snapshot.selected_track == 0),
            Item::separator(),
            Item::new(
                format!("inspector.freeze.{}", snapshot.selected_track),
                freeze_label,
            )
            .checked(snapshot.selected_track_frozen)
            .disabled(snapshot.selected_track == 0 || !snapshot.selected_track_freezable),
            item("track.freeze_all", "Freeze all tracks").disabled(!snapshot.can_freeze_all),
        ];
        let arrange = vec![
            item("arrange.delete_clip", "Delete Clip").disabled(!snapshot.can_delete_clip),
            Item::separator(),
            item("arrange.zoom_in", "Zoom In  +"),
            item("arrange.zoom_out", "Zoom Out  -"),
            item("arrange.fit", "Fit Arrangement  Shift+Z"),
            item("arrange.zoom_selection", "Zoom to Selection  Z"),
            item(
                "arrange.cycle_from_selection",
                "Set Cycle from Selection  Shift+L",
            )
            .disabled(!snapshot.has_selected_clip),
            item(
                "arrange.split_at_playhead",
                "Split Clip at Playhead  Ctrl+E",
            )
            .disabled(!snapshot.has_selected_clip || snapshot.arrange_locked),
            item(
                "arrange.split_crossfade",
                "Split Clip at Playhead with Crossfade  Ctrl+Alt+Shift+E",
            )
            .disabled(
                !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio
                    || snapshot.arrange_locked,
            ),
            item(
                "arrange.mute_selected_clip",
                "Mute Selected Clip  Ctrl+Shift+M",
            )
            .checked(snapshot.selected_clip_muted)
            .disabled(!snapshot.has_selected_clip || snapshot.arrange_locked),
            item("arrange.clip_gain_up", "Raise Clip Gain  Alt+Up")
                .disabled(!snapshot.has_selected_clip || snapshot.arrange_locked),
            item("arrange.clip_gain_down", "Lower Clip Gain  Alt+Down")
                .disabled(!snapshot.has_selected_clip || snapshot.arrange_locked),
            item("arrange.reset_clip_gain", "Reset Clip Gain")
                .disabled(!snapshot.has_selected_clip || snapshot.arrange_locked),
            item("arrange.reset_clip_fades", "Reset Clip Fades").disabled(
                !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio
                    || snapshot.arrange_locked,
            ),
            item("arrange.clip_fade_in_up", "Increase Clip Fade In  ]").disabled(
                !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio
                    || snapshot.arrange_locked,
            ),
            item("arrange.clip_fade_in_down", "Decrease Clip Fade In  [").disabled(
                !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio
                    || snapshot.arrange_locked,
            ),
            item(
                "arrange.clip_fade_out_up",
                "Increase Clip Fade Out  Shift+]",
            )
            .disabled(
                !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio
                    || snapshot.arrange_locked,
            ),
            item(
                "arrange.clip_fade_out_down",
                "Decrease Clip Fade Out  Shift+[",
            )
            .disabled(
                !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio
                    || snapshot.arrange_locked,
            ),
            item("arrange.cycle_clip_loop", "Cycle Clip Loop").disabled(
                !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio
                    || snapshot.arrange_locked,
            ),
            item(
                "arrange.cycle_clip_fade_in_shape",
                "Cycle Clip Fade In Shape",
            )
            .disabled(
                !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio
                    || snapshot.arrange_locked,
            ),
            item(
                "arrange.cycle_clip_fade_out_shape",
                "Cycle Clip Fade Out Shape",
            )
            .disabled(
                !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio
                    || snapshot.arrange_locked,
            ),
            item("arrange.clip_pitch_up", "Raise Clip Pitch +1 semitone").disabled(
                !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio
                    || snapshot.arrange_locked,
            ),
            item("arrange.clip_pitch_down", "Lower Clip Pitch -1 semitone").disabled(
                !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio
                    || snapshot.arrange_locked,
            ),
            item("arrange.reset_clip_pitch", "Reset Clip Pitch").disabled(
                !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio
                    || snapshot.arrange_locked,
            ),
            item("arrange.reset_clip_trim", "Reset Clip Trim").disabled(
                !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio
                    || snapshot.arrange_locked,
            ),
            item("arrange.fill_cycle", "Fill Cycle with Clip").disabled(
                !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio
                    || snapshot.arrange_locked,
            ),
            item(
                "arrange.ripple_delete",
                "Ripple Delete Selected Clips  Shift+Delete",
            )
            .disabled(!snapshot.has_selected_clip || snapshot.arrange_locked),
            item(
                "arrange.move_to_playhead",
                "Move Selected Clips to Playhead  Ctrl+Alt+Shift+H",
            )
            .disabled(!snapshot.has_selected_clip || snapshot.arrange_locked),
            item("arrange.cycle_auto_curve", "Cycle Automation Curve  E").disabled(
                !snapshot.auto_mode || !snapshot.has_auto_selection || snapshot.arrange_locked,
            ),
            item(
                "arrange.auto_add_point",
                "Add Automation Point at Playhead  Ctrl+Alt+N",
            )
            .disabled(!snapshot.auto_mode || snapshot.arrange_locked),
            item(
                "arrange.auto_lane_clear",
                "Clear Automation Lane  Ctrl+Alt+Shift+L",
            )
            .disabled(!snapshot.auto_mode || snapshot.arrange_locked),
            item(
                "arrange.auto_mode_cycle",
                "Cycle Automation Record Mode  Ctrl+Alt+Shift+O",
            )
            .disabled(snapshot.arrange_locked),
            item(
                "arrange.audio_normalize",
                "Normalize Selected Clip Peaks  Ctrl+Alt+Shift+N",
            )
            .disabled(
                snapshot.arrange_locked
                    || !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio,
            ),
            item(
                "arrange.audio_normalize_minus1db",
                "Normalize Selected Clip to -1 dBFS",
            )
            .disabled(
                snapshot.arrange_locked
                    || !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio,
            ),
            item("arrange.audio_remove_dc", "Remove Selected Clip DC Offset").disabled(
                snapshot.arrange_locked
                    || !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio,
            ),
            item(
                "arrange.audio_gain_plus_3db",
                "Process Selected Clip Gain +3 dB",
            )
            .disabled(
                snapshot.arrange_locked
                    || !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio,
            ),
            item(
                "arrange.audio_gain_minus_3db",
                "Process Selected Clip Gain -3 dB",
            )
            .disabled(
                snapshot.arrange_locked
                    || !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio,
            ),
            item("arrange.audio_silence", "Silence Selected Clip").disabled(
                snapshot.arrange_locked
                    || !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio,
            ),
            item(
                "arrange.audio_split_silence",
                "Split Selected Clip at Silence  Ctrl+Alt+Shift+S",
            )
            .disabled(
                snapshot.arrange_locked
                    || !snapshot.has_selected_clip
                    || !snapshot.selected_clip_audio,
            ),
            item("arrange.section_move", "Move Cycle Range Right")
                .disabled(snapshot.arrange_locked),
            item("arrange.section_repeat", "Repeat Cycle Range ×2")
                .disabled(snapshot.arrange_locked),
            item(
                "arrange.section_copy",
                "Duplicate Cycle Range Forward  Ctrl+Alt+Shift+D",
            )
            .disabled(snapshot.arrange_locked),
            item("arrange.section_delete", "Delete Cycle Range").disabled(snapshot.arrange_locked),
            item("arrange.section_bake", "Bake Named Sections").disabled(snapshot.arrange_locked),
            item(
                "arrange.section_replace",
                "Bake Named Sections and Remove Sources",
            )
            .disabled(snapshot.arrange_locked),
            item("arrange.auto_scroll_toggle", "Auto-Scroll Playhead")
                .checked(snapshot.arrange_auto_scroll),
            item(
                "arrange.reverse_selected_clip",
                "Reverse Selected Clip  Ctrl+Shift+R",
            )
            .checked(snapshot.selected_clip_reversed)
            .disabled(!snapshot.has_selected_clip || snapshot.arrange_locked),
            item(
                "arrange.lock_selected_clip",
                "Lock Selected Clip  Ctrl+Shift+L",
            )
            .checked(snapshot.selected_clip_locked)
            .disabled(!snapshot.has_selected_clip),
            Item::separator(),
            item("arrange.zoom_cycle", "Zoom to Cycle  Ctrl+Alt+Z"),
            item("arrange.add_marker", "Add Marker at Playhead  Shift+M"),
            item(
                "arrange.add_marker_range",
                "Add Marker Range from Cycle  Ctrl+Alt+Shift+R",
            ),
            item(
                "arrange.cycle_from_marker",
                "Cycle from Ranged Marker  Ctrl+Alt+Shift+M",
            ),
            item(
                "arrange.delete_marker",
                "Delete Marker at Playhead  Ctrl+Alt+Shift+Del",
            ),
            item("arrange.prev_marker", "Previous Marker  Ctrl+Left"),
            item("arrange.next_marker", "Next Marker  Ctrl+Right"),
            Item::separator(),
            item("transport.loop_toggle", "Cycle").checked(snapshot.loop_enabled),
        ];
        let mix = vec![
            item("workspace.mixer", "Show Mixer").checked(snapshot.workspace_screen == "MIXER"),
            Item::separator(),
            item(
                "mix.center_selected",
                "Center Selected Strip  Ctrl+Alt+Shift+C",
            )
            .disabled(snapshot.selected_track == 0),
            item(
                "mix.reset_volume_selected",
                "Reset Selected Volume to 0 dB  Alt+Shift+Up",
            )
            .disabled(snapshot.selected_track == 0),
            item(
                "mix.reset_pan_selected",
                "Center Selected Pan  Alt+Shift+Left",
            )
            .disabled(snapshot.selected_track == 0),
            item("mix.show_hidden", "Show Hidden Tracks").checked(snapshot.mixer_show_hidden),
            item("mix.strip_width_minus", "Narrower Strips"),
            item("mix.strip_width_plus", "Wider Strips"),
        ];
        let workspace_item = |id: &str, label: &str, screen: &str| {
            item(id, label).checked(snapshot.workspace_screen == screen)
        };
        let view = vec![
            item("focus.toggle", "Focus Mode  Ctrl+Alt+F").checked(snapshot.focus_mode),
            item("view.vertical_rail", "Vertical Workspaces  Ctrl+Alt+B")
                .checked(snapshot.vertical_rail),
            item("view.toggle_grid", "Toggle Arrangement Grid  G"),
            Item::separator(),
            workspace_item("workspace.arrange", "Arrange  Ctrl+Alt+1", "ARRANGE"),
            workspace_item("workspace.mixer", "Mix  Ctrl+Alt+2", "MIXER"),
            workspace_item("workspace.midi", "Edit  Ctrl+Alt+3", "MIDI"),
            workspace_item("workspace.audio", "Sound  Ctrl+Alt+4", "AUDIO"),
            workspace_item("workspace.plugins", "Browse  Ctrl+Alt+5", "PLUGINS"),
            workspace_item("workspace.master", "Master  Ctrl+Alt+6", "MASTER"),
            workspace_item("workspace.project", "Session  Ctrl+Alt+7", "PROJECT"),
        ];
        let help = vec![
            item("help.shortcuts", "Keyboard Shortcuts…"),
            item("help.about", "About Hirari"),
        ];
        vec![
            ("File".to_owned(), file),
            ("Edit".to_owned(), edit),
            ("Track".to_owned(), track),
            ("Arrange".to_owned(), arrange),
            ("Mix".to_owned(), mix),
            ("View".to_owned(), view),
            ("Help".to_owned(), help),
        ]
    }

    /// Launches the open-project dialog. The project-bar Open button used
    /// to do this in an `on_press` closure; it now carries only its
    /// `project.open` action id so the button, the File menu, and the
    /// native menu all funnel through the one `on_event` arm (the
    /// framework fires both paths for a button carrying both, which
    /// would double-launch the dialog). A launch behind the open save
    /// dialog reports the conflict on the transport feedback line (the
    /// Save As / export / video cards' dialog-busy reports' style)
    /// instead of dead-clicking quietly.
    pub(in crate::ameui) fn open_project_dialog(&self) {
        if self.save_dialog_open.get() {
            self.set_transport_feedback("OPEN PROJECT: ANOTHER FILE DIALOG IS OPEN".to_owned());
            return;
        }
        let dialog =
            ame_ui::platform::NativeFileDialog::new().add_filter("Hirari project", &["hirari"]);
        let dialog = match self.project_path.borrow().as_deref() {
            Some(path) => dialog.set_directory(
                std::path::Path::new(path)
                    .parent()
                    .map(|parent| parent.to_path_buf())
                    .unwrap_or_default(),
            ),
            None => dialog,
        };
        store_dialog_handle(&self.pending_open, dialog.pick_file_handle());
    }

    /// Folder-pick behind `library.scan` (AUDIO library SCAN button and
    /// the browser footer `+`). Both buttons are
    /// `ButtonPressHandling::LocalOnly` (#131, batch 434): their
    /// guarded `on_press` is the single click path and no longer
    /// also delivers this action. This handler remains for direct
    /// ActionInvoked dispatch (harness `invoke_action`, future menu
    /// entries); the pending-slot guard still absorbs repeats. Like the
    /// other dialog launchers it never opens behind the save dialog
    /// and reports the conflict on the status line.
    pub(in crate::ameui) fn open_library_scan_dialog(&self) {
        if self.save_dialog_open.get() || dialog_slot_pending(&self.pending_library) {
            self.status
                .set("LIBRARY SCAN: ANOTHER FILE DIALOG IS OPEN".to_owned());
            return;
        }
        let dialog = ame_ui::platform::NativeFileDialog::new();
        store_dialog_handle(&self.pending_library, dialog.pick_folder_handle());
    }

    /// Folder-pick behind `project.archive` (File menu / native menu).
    /// Guarded like `open_project_dialog`: never launches while the
    /// save dialog is open or an archive dialog is already pending,
    /// and never without a saved project path to archive from (the
    /// menu item is disabled in that state, but the arm re-checks).
    pub(in crate::ameui) fn open_archive_project_dialog(&self) {
        if self.save_dialog_open.get() || dialog_slot_pending(&self.pending_archive) {
            self.set_transport_feedback("ARCHIVE PROJECT: ANOTHER FILE DIALOG IS OPEN".to_owned());
            return;
        }
        let dialog = ame_ui::platform::NativeFileDialog::new();
        let dialog = match self.project_path.borrow().as_deref() {
            Some(path) if !path.trim().is_empty() => dialog.set_directory(
                std::path::Path::new(path)
                    .parent()
                    .map(|parent| parent.to_path_buf())
                    .unwrap_or_default(),
            ),
            _ => return,
        };
        store_dialog_handle(&self.pending_archive, dialog.pick_folder_handle());
    }

    /// Save-file dialog behind `project.save_as_template` (File menu).
    /// Seeded at the user templates directory with a suggested name
    /// from the current project stem; the poll drain writes an
    /// independent snapshot there without touching the current
    /// project. Guards mirror Save As: never during a project
    /// transition or export, never behind the save dialog, and never
    /// twice while one template dialog is already pending. The
    /// templates directory is created on demand so the picker's
    /// seeded directory exists.
    pub(in crate::ameui) fn open_save_template_dialog(&self) {
        if self.save_dialog_open.get() || dialog_slot_pending(&self.pending_template) {
            self.set_transport_feedback("SAVE AS TEMPLATE: ANOTHER FILE DIALOG IS OPEN".to_owned());
            return;
        }
        if self.project_transition_active() || self.core.is_none() || self.audio_export_busy() {
            return;
        }
        let Some(dir) = crate::ui_shared::template_starter::ensure_user_templates_dir() else {
            self.set_transport_feedback(
                "Could not save template: user templates directory is unavailable".to_owned(),
            );
            return;
        };
        let suggested = suggested_template_file_name(
            self.project_path.borrow().as_deref(),
            self.untitled_project_name.get(),
        );
        let dialog = ame_ui::platform::NativeFileDialog::new()
            .set_file_name(suggested)
            .add_filter("Hirari project", &["hirari"])
            .set_directory(dir);
        store_dialog_handle(&self.pending_template, dialog.save_file_handle());
    }

    /// Pick-file behind `project.import_midi` (File menu / native menu).
    /// Guarded like the archive launch, plus the arrange lock: a locked
    /// arrange refuses with feedback instead of opening a dialog whose
    /// import could only be refused at drain time.
    pub(in crate::ameui) fn open_midi_import_dialog(&self) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        if self.save_dialog_open.get() || dialog_slot_pending(&self.pending_midi_import) {
            self.set_transport_feedback("IMPORT MIDI: ANOTHER FILE DIALOG IS OPEN".to_owned());
            return;
        }
        let dialog =
            ame_ui::platform::NativeFileDialog::new().add_filter("MIDI file", &["mid", "midi"]);
        store_dialog_handle(&self.pending_midi_import, dialog.pick_file_handle());
    }

    /// Pick-file behind `project.import_musicxml`, with the same guards
    /// as [`Self::open_midi_import_dialog`].
    pub(in crate::ameui) fn open_musicxml_import_dialog(&self) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        if self.save_dialog_open.get() || dialog_slot_pending(&self.pending_musicxml_import) {
            self.set_transport_feedback("IMPORT MUSICXML: ANOTHER FILE DIALOG IS OPEN".to_owned());
            return;
        }
        let dialog = ame_ui::platform::NativeFileDialog::new()
            .add_filter("MusicXML", &["musicxml", "mxl", "xml"]);
        store_dialog_handle(&self.pending_musicxml_import, dialog.pick_file_handle());
    }

    /// Pick-file behind `project.import_reaper`: a REAPER `.RPP`
    /// project imported as a migration aid, with the same lock/save/
    /// pending guards as the MIDI/MusicXML pickers. The completion
    /// report overlay opens when the import lands.
    pub(in crate::ameui) fn open_reaper_import_dialog(&self) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        if self.save_dialog_open.get() || dialog_slot_pending(&self.pending_daw_import) {
            self.set_transport_feedback("IMPORT REAPER: ANOTHER FILE DIALOG IS OPEN".to_owned());
            return;
        }
        let dialog =
            ame_ui::platform::NativeFileDialog::new().add_filter("REAPER project", &["rpp"]);
        store_dialog_handle(&self.pending_daw_import, dialog.pick_file_handle());
    }

    /// Reports one engine note-import diagnostic (dialog drain or file
    /// drop) on the status + feedback lines. Success refreshes the
    /// arrange track mirror first so the new tracks paint immediately;
    /// the counts come straight from the core report.
    pub(in crate::ameui) fn report_note_import_result(
        &self,
        core: &HirariCore,
        diagnostic: &str,
        label: &str,
    ) {
        let value: serde_json::Value = serde_json::from_str(diagnostic).unwrap_or_default();
        if value.get("ok").and_then(serde_json::Value::as_bool) == Some(true) {
            let tracks = value
                .get("tracks")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);
            let notes = value
                .get("notes")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);
            let tempo_events = value
                .get("tempo_events")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);
            let controllers_written = value
                .get("controllers_written")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);
            let controllers_dropped_out_of_range = value
                .get("dropped_out_of_range")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);
            let controllers_dropped_lane_cap = value
                .get("dropped_lane_cap")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);
            self.tracks.set(HirariAmeApp::read_arrange_tracks(core));
            let (status, feedback) = note_import_status_text(
                label,
                tracks,
                notes,
                tempo_events,
                controllers_written,
                controllers_dropped_out_of_range,
                controllers_dropped_lane_cap,
            );
            self.status.set(status);
            self.set_transport_feedback(feedback);
        } else {
            let message = value
                .get("message")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("the engine import was rejected");
            self.status.set(format!("{label} IMPORT FAILED"));
            self.set_transport_feedback(format!("{label} import failed: {message}"));
        }
    }

    /// Focus-mode toggle behind `focus.toggle` (project-bar button, View
    /// menu, native menu): persists first and only moves the mirror on
    /// success, exactly as the old button closure did.
    pub(in crate::ameui) fn toggle_focus_mode_action(&self) {
        let next = !self.focus_mode.get();
        let report = self.status.clone();
        if engine_checked(
            crate::ui_shared::preferences::store_focus_mode(next).is_ok(),
            "Store focus mode",
            move |msg| report.set(msg),
        ) {
            self.focus_mode.set(next);
        }
    }

    /// Adds one track of `kind` (0 Audio, 1 MIDI, 2 Instrument, 3 Vocal,
    /// 4 Bus, 5 Aux, 6 Video — the footer cycler's numbering). The menu
    /// ids are per-kind (`track.add.*`) because the footer buttons carry
    /// the cycled-kind ids plus an `on_press`, so reusing those ids from
    /// a menu would either add the wrong kind or double-add.
    pub(in crate::ameui) fn add_track_of_kind(&self, kind: usize) {
        const ADDED: [&str; 7] = [
            "AUDIO TRACK ADDED",
            "MIDI TRACK ADDED",
            "INSTRUMENT TRACK ADDED",
            "VOCAL TRACK ADDED",
            "BUS TRACK ADDED",
            "AUX TRACK ADDED",
            "VIDEO TRACK ADDED",
        ];
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        let Some(core) = &self.core else { return };
        let kind = kind.min(6);
        let track_id = match kind {
            1 => core.add_midi_track(),
            2 => core.add_instrument_track(),
            3 => core.add_vocal_track(),
            4 => core.add_bus_track(),
            5 => core.add_aux_track(),
            6 => core.add_video_track(),
            _ => core.add_audio_track(),
        };
        if track_id == 0 {
            self.status.set("TRACK COULD NOT BE ADDED".to_owned());
            return;
        }
        self.tracks.set(HirariAmeApp::read_arrange_tracks(core));
        self.piano_track.set(track_id);
        self.selected_clip.set(None);
        self.status.set(ADDED[kind].to_owned());
    }

    /// Deletes a track from the arrange header context menu. No
    /// confirmation flow exists for track deletion anywhere in the UI
    /// (clip deletion is likewise immediate), so this mirrors that: the
    /// engine removal is one undoable step and the feedback line says so.
    pub(in crate::ameui) fn delete_track_by_id(&self, track_id: u32) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        let Some(core) = &self.core else { return };
        let name = self
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|track| track.id == track_id)
                    .map(|track| track.name.clone())
            })
            .unwrap_or_default();
        if !core.remove_track(track_id) {
            self.set_transport_feedback(format!("Could not delete track {name}"));
            return;
        }
        self.refresh_arrange_state(core);
        if self.piano_track.get() == track_id {
            self.piano_track.set(
                self.tracks
                    .with(|tracks| tracks.first().map(|track| track.id))
                    .unwrap_or(0),
            );
        }
        if self
            .selected_clip
            .get()
            .is_some_and(|(track, _)| track == track_id)
        {
            self.selected_clip.set(None);
        }
        self.selected_clips.set(
            self.selected_clips
                .get()
                .into_iter()
                .filter(|(track, _)| *track != track_id)
                .collect(),
        );
        self.set_transport_feedback(format!("Deleted track {name}. Ctrl+Z to undo."));
    }

    /// Toggles mute/solo/arm for one track (arrange header context menu),
    /// mirroring the header canvas controls: engine write, then the
    /// arrangement mirror refresh.
    pub(in crate::ameui) fn toggle_ctx_track_flag(&self, flag: &str, track_id: u32) {
        let Some(track) = self
            .tracks
            .with(|tracks| tracks.iter().find(|track| track.id == track_id).cloned())
        else {
            return;
        };
        let Some(core) = &self.core else { return };
        match flag {
            "mute" => core.set_mute(track_id, !track.muted),
            "solo" => core.set_solo(track_id, !track.solo),
            "arm" => {
                let _ = core.set_track_armed(track_id, !track.record_armed);
            }
            _ => return,
        }
        self.refresh_arrange_state(core);
    }

    /// Copies one track's channel-strip settings (insert chain plus
    /// gain/pan/mute/solo) to the strip clipboard, from the arrange
    /// header context menu or a mixer strip button. The capture goes
    /// through the core track-preset machinery; the preset JSON rides
    /// in `strip_settings_clipboard` until a paste consumes it.
    pub(in crate::ameui) fn copy_ctx_track_strip_settings(&self, track_id: u32) {
        let Some(core) = &self.core else {
            self.status.set("STRIP COPY FAILED".to_owned());
            self.set_transport_feedback("Copy strip settings failed: engine not ready".to_owned());
            return;
        };
        crate::ameui::cards::track_presets_card::copy_strip_settings(
            core,
            track_id,
            &self.strip_settings_clipboard,
            &self.status,
            &self.transport_feedback,
        );
    }

    /// Pastes the copied strip settings onto `target_track_ids` as ONE
    /// core undo transaction, with per-track kind-mismatch refusals
    /// named in the feedback line. The paste-all menu arm expands to
    /// every mirrored track except the clipboard's source.
    pub(in crate::ameui) fn paste_ctx_track_strip_settings(&self, target_track_ids: &[u32]) {
        let Some(core) = &self.core else {
            self.status.set("STRIP PASTE FAILED".to_owned());
            self.set_transport_feedback("Paste strip settings failed: engine not ready".to_owned());
            return;
        };
        crate::ameui::cards::track_presets_card::paste_strip_settings(
            core,
            &self.strip_settings_clipboard,
            target_track_ids,
            self.arrange_locked.get(),
            &self.tracks,
            &self.status,
            &self.transport_feedback,
        );
    }

    /// Sets one track's custom color from the arrange header context
    /// menu (fixed palette ids `ctx.track.color.{tid}.{rrggbb}`), via
    /// the checked diagnostic twin; the arrangement mirror refreshes
    /// only on success so a refusal leaves the palette color painted.
    pub(in crate::ameui) fn set_ctx_track_color(&self, track_id: u32, color: u32) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        let Some(core) = &self.core else { return };
        let report = self.transport_feedback.clone();
        if engine_checked(
            diagnostic_ok(&core.set_track_color_diagnostic_json(track_id, color)),
            "Set track color",
            move |msg| report.set(Some(msg)),
        ) {
            self.refresh_arrange_state(core);
            self.status.set(format!("TRACK COLOR #{color:06X}"));
        }
    }

    /// Toggles one track's hidden-in-arrange state from the header
    /// context menu, via the checked diagnostic twin. The track stays
    /// in the full mirror (mixer and lists keep it); only
    /// `visible_arrange_tracks` drops its lane. Selection state is
    /// left untouched: the inspector and piano guards already fall
    /// back cleanly when the selected track leaves the lanes.
    pub(in crate::ameui) fn toggle_ctx_track_hidden(&self, track_id: u32) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        let Some(core) = &self.core else { return };
        let Some(track) = self
            .tracks
            .with(|tracks| tracks.iter().find(|track| track.id == track_id).cloned())
        else {
            return;
        };
        let next = !track.hidden;
        let report = self.transport_feedback.clone();
        if engine_checked(
            diagnostic_ok(&core.set_track_hidden_diagnostic_json(track_id, next)),
            if next { "Hide track" } else { "Show track" },
            move |msg| report.set(Some(msg)),
        ) {
            self.refresh_arrange_state(core);
            self.status
                .set(if next { "TRACK HIDDEN" } else { "TRACK SHOWN" }.to_owned());
        }
    }

    /// About modal, following the `with_project_confirmation` overlay
    /// shape in `shell/close_guard.rs` (centered card over the base,
    /// `dismiss_action_id` routes backdrop dismissal through the same
    /// action as the button). That helper is close-specific (its card
    /// text and save/discard/cancel wiring), so About gets this sibling
    /// here instead of reusing `close_confirm`; the only shared state
    /// choice is the dedicated `about_open` cell in `mod.rs`.
    /// Workspace rail: the seven workspaces as icon buttons in a slim
    /// left column, shown instead of the horizontal tab strip while
    /// `vertical_rail` is on. Each button keeps the workspace.<screen>
    /// action id and tooltip, so the menu, shortcuts and palette paths
    /// stay the same; the active workspace is the primary button.
    pub(in crate::ameui) fn workspace_rail_view(&self, height: u32) -> View {
        let active_screen = self.workspace_screen.get();
        let mut buttons = Vec::new();
        for (screen, label, glyph) in [
            ("ARRANGE", "Arrange", "arrangement"),
            ("MIXER", "Mix", "mixer"),
            ("MIDI", "Edit", "piano"),
            ("AUDIO", "Sound", "waveform"),
            ("PLUGINS", "Browse", "library"),
            ("MASTER", "Master", "meter"),
            ("PROJECT", "Session", "project"),
        ] {
            if screen == "MASTER" {
                buttons.push(ame_ui::view::Divider().frame(Some(28), Some(1)));
            }
            let button = ButtonView::new(label)
                .content(icons::sized_icon(glyph, 18))
                .small()
                .press_scale(0.96)
                .tooltip(label)
                .action_id(format!("workspace.{}", screen.to_ascii_lowercase()));
            let button = if active_screen == screen {
                button.primary()
            } else {
                let page = self.workspace_screen.clone();
                let screen = screen.to_owned();
                button
                    .secondary()
                    .on_press(move |_| page.set(screen.clone()))
            };
            let button: View = button.into();
            buttons.push(button.frame(Some(40), Some(40)));
        }
        let column = View::Stack {
            axis: ame_ui::view::StackAxis::Vertical,
            spacing: 4,
            children: buttons,
        };
        frosted_frame(vec![column], "#211D30F2", "#49415F", 14.0, 6, 4, 12)
            .frame(Some(56), Some(height))
    }

    /// Keyboard shortcut cheatsheet: every app-wide key binding in one
    /// frosted modal, grouped by transport, workspaces, navigation,
    /// editing, MIDI and library. Ctrl/Cmd+/ opens it, Esc or the
    /// Dismiss button closes it, and the overlay backdrop dismisses too.
    /// Track rename modal: a focused text field prefilled with the
    /// current name, Enter or Rename commits through Core, Cancel/Esc/
    /// backdrop dismisses. Shown over the shell while the target id is
    /// non-zero.
    pub(in crate::ameui) fn with_track_rename_overlay(&self, base: View) -> View {
        let target = self.track_rename_target.get();
        if target == 0 {
            return base;
        }
        let current_name = self.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|track| track.id == target)
                .map(|track| track.name.clone())
                .unwrap_or_default()
        });
        let text_initial = self.track_rename_text.get();
        let text_state = self.track_rename_text.clone();
        let submit_core = self.core.clone();
        let submit_target = self.track_rename_target.clone();
        let submit_text = self.track_rename_text.clone();
        let submit_tracks = self.tracks.clone();
        let submit_status = self.status.clone();
        let submit_feedback = self.transport_feedback.clone();
        let field: View = TextFieldView::new(text_initial.clone(), "Track name")
            .change_action_id("track.rename.text")
            .submit_action_id("track.rename.submit")
            .on_change(move |value| text_state.set(value))
            .on_submit(move || {
                let id = submit_target.get();
                if id == 0 {
                    return;
                }
                let name = submit_text.get().trim().to_owned();
                if name.is_empty() {
                    submit_feedback.set(Some("Track name cannot be empty".to_owned()));
                    return;
                }
                let Some(core) = &submit_core else {
                    submit_feedback.set(Some("Rename track FAILED".to_owned()));
                    return;
                };
                if core.set_track_name(id, &name) {
                    submit_tracks.set(HirariAmeApp::read_arrange_tracks(core));
                    submit_target.set(0);
                    submit_status.set(format!("TRACK RENAMED · {name}"));
                } else {
                    submit_feedback.set(Some("Could not rename track".to_owned()));
                }
            })
            .into();
        let can_apply = !text_initial.trim().is_empty() && !self.arrange_locked.get();
        let dialog = frosted_frame(
            vec![
                View::HStack(vec![
                    icons::sized_icon("arrangement", 18),
                    View::Text("Rename Track".to_owned())
                        .font_size(16)
                        .weight(ame_ui::view::TextWeight::Bold),
                    View::Spacer,
                    View::Caption(format!("TRACK {target}")),
                ]),
                View::Caption(format!("Current name: {current_name}")),
                field,
                View::HStack(vec![
                    View::Spacer,
                    ButtonView::new("Cancel")
                        .content(
                            View::Center(vec![View::Text("Cancel".to_owned())])
                                .frame(Some(62), Some(22)),
                        )
                        .action_id("track.rename.cancel")
                        .secondary()
                        .into(),
                    ButtonView::new("Rename")
                        .content(
                            View::Center(vec![View::Text("Rename".to_owned())])
                                .frame(Some(62), Some(22)),
                        )
                        .action_id("track.rename.apply")
                        .primary()
                        .disabled(!can_apply)
                        .into(),
                ]),
            ],
            "#1B1728F5",
            "#5C517A",
            16.0,
            16,
            10,
            12,
        )
        .frame(Some(440), None);
        let dialog = View::Opacity {
            opacity: self.modal_fade.get(),
            animation: Some(ame_ui::view::AnimationSpec::new(
                140,
                ame_ui::view::Easing::EaseOutCubic,
            )),
            child: Box::new(dialog),
        };
        View::Overlay {
            base: Box::new(base),
            foreground: Box::new(View::Center(vec![dialog])),
            dismiss_action_id: Some("track.rename.cancel".to_owned()),
        }
    }

    pub(in crate::ameui) fn with_shortcut_help_overlay(&self, base: View) -> View {
        if !self.show_shortcut_help.get() {
            return base;
        }
        let row = |keys: &str, label: &str| {
            View::HStack(vec![
                View::Caption(keys.to_owned())
                    .font_size(11)
                    .frame(Some(126), None),
                View::Text(label.to_owned()).font_size(12),
            ])
            .frame(None, Some(16))
        };
        let section = |title: &str, rows: Vec<View>| {
            let mut children = vec![View::Caption(title.to_owned()).font_size(10)];
            children.extend(rows);
            View::VStack(children)
        };
        let left = View::VStack(vec![
            section(
                "TRANSPORT",
                vec![
                    row("Space", "Play / Stop"),
                    row("L", "Cycle / Loop"),
                    row("C", "Click / Metronome"),
                    row("Home", "Go to Start"),
                    row("End", "Go to End"),
                    row("Shift+Home / End", "Cycle start / end"),
                    row("M / S", "Mute / Solo selected track"),
                    row("A", "Arm / disarm selected track"),
                    row("T", "Tap tempo"),
                    row("I / O", "Set punch in / out"),
                    row("Shift+I / O", "Set cycle start / end"),
                    row("R", "Record start / stop"),
                    row("P", "Toggle punch recording"),
                ],
            ),
            section(
                "WORKSPACES",
                vec![
                    row("Ctrl+Alt+1…7", "Switch workspace"),
                    row("Ctrl+Alt+B", "Toggle vertical workspaces"),
                    row("Ctrl+Alt+F", "Toggle Focus Mode"),
                    row("Ctrl+Alt+R", "Rename selected track"),
                    row("Ctrl+Alt+D", "Duplicate selected track"),
                    row("Ctrl+Alt+H", "Undo history"),
                ],
            ),
        ])
        .frame(Some(320), None);
        let middle = View::VStack(vec![
            section(
                "NAVIGATION",
                vec![
                    row("Ctrl+K", "Command palette"),
                    row("Ctrl+/", "Keyboard shortcuts"),
                    row("1…9", "Arrange tools"),
                    row("+ / -", "Zoom timeline / piano window"),
                    row("Z / Shift+Z / Ctrl+Alt+Z", "Zoom clip / fit / cycle"),
                    row("Shift+S", "Cycle snap division"),
                    row("← / → · [ / ]", "Nudge playhead / scroll piano"),
                    row("Ctrl+← / →", "Previous / next marker"),
                    row("Shift+M / C+A+S+M/Del", "Marker add / cycle / delete"),
                    row("Shift+L", "Set cycle from selected clip"),
                    row("F / G", "Auto-scroll / toggle grid"),
                    row("Ctrl+E", "Split clip / MIDI note at playhead"),
                    row("Ctrl+Shift+M", "Mute / unmute selected clip"),
                    row("H / Shift+H", "Hide track / show all hidden"),
                    row("Shift+C", "Cycle track color"),
                    row("Esc", "Close / cancel / clear selection"),
                ],
            ),
            section(
                "MIDI EDITOR",
                vec![
                    row("↑ / ↓", "Transpose note (Shift: octave)"),
                    row("Alt+← / →", "Resize selected notes"),
                    row("Q / Shift+Q", "Quantize track / snap ends"),
                    row("Ctrl+↑ / ↓", "Note velocity ±1 / Shift ±10"),
                    row("Ctrl+Shift+← / →", "Nudge selected notes"),
                    row("F / J", "Follow / legato selected notes"),
                    row("Ctrl+Alt+Shift", "Hum / swing / groove / render"),
                ],
            ),
        ])
        .frame(Some(320), None);
        let right = View::VStack(vec![
            section(
                "EDITING",
                vec![
                    row("Ctrl+Z / Ctrl+Shift+Z", "Undo / redo"),
                    row("Ctrl+A / Shift", "Select all / from playhead"),
                    row("Ctrl+Alt+A", "Select track clips / notes"),
                    row("Ctrl+D", "Duplicate selection"),
                    row("Ctrl+C / X / V", "Copy / Cut / Paste"),
                    row("Delete", "Delete selection"),
                    row("Ctrl+S / Ctrl+Shift+S", "Save / save as"),
                ],
            ),
            section(
                "ARRANGE",
                vec![
                    row("↑ / ↓", "Select previous / next track"),
                    row("Ctrl+Alt+←/→/P", "Prev/next clip / at playhead"),
                    row("Alt+← / →", "Nudge selected clip by snap step"),
                    row("Alt+↑ / ↓", "Adjust clip gain ±0.05"),
                    row("Alt+Shift+↑ / ↓", "Scale automation ×1.10/×0.90"),
                    row("Ctrl+Alt+Shift+L", "Clear automation lane"),
                ],
            ),
            section(
                "MIXER",
                vec![
                    row("↑ / ↓", "Select previous / next channel"),
                    row("Alt+↑ / ↓", "Track volume ±0.05"),
                    row("Alt+← / →", "Track pan ±0.05"),
                    row("Alt+Shift+↑↓/←→", "Reset track volume / pan"),
                    row("[ / ] / C+A+S+H", "Strip width / hidden tracks"),
                ],
            ),
            section(
                "MIDI NOTES",
                vec![
                    row("Ctrl+Alt+←/→", "Select previous / next note"),
                    row("Ctrl+Alt+L", "Cycle lane / Shift+clear"),
                    row("Ctrl+Alt+Shift", "P pitch / C cycle / Q strength"),
                ],
            ),
        ])
        .frame(Some(320), None);
        let header = View::HStack(vec![
            icons::sized_icon("command", 18),
            View::Text("Keyboard Shortcuts".to_owned())
                .font_size(16)
                .weight(ame_ui::view::TextWeight::Bold),
            View::Spacer,
            View::Caption("CTRL+/ · ESC".to_owned()),
        ]);
        let columns = View::HStack(vec![left, middle, right]);
        let footer = View::HStack(vec![
            View::Caption(
                "Ctrl is Cmd on macOS · shortcuts fire when no text field owns the keyboard"
                    .to_owned(),
            ),
            View::Spacer,
            ButtonView::new("Dismiss")
                .content(
                    View::Center(vec![View::Text("Dismiss".to_owned())]).frame(Some(62), Some(22)),
                )
                .action_id("shortcuts.dismiss")
                .secondary()
                .into(),
        ]);
        let dialog = frosted_frame(
            vec![header, columns, footer],
            "#1B1728F5",
            "#5C517A",
            16.0,
            6,
            4,
            12,
        )
        .frame(Some(1012), None);
        let dialog = View::Opacity {
            opacity: self.modal_fade.get(),
            animation: Some(ame_ui::view::AnimationSpec::new(
                140,
                ame_ui::view::Easing::EaseOutCubic,
            )),
            child: Box::new(dialog),
        };
        View::Overlay {
            base: Box::new(base),
            foreground: Box::new(View::Center(vec![dialog])),
            dismiss_action_id: Some("shortcuts.dismiss".to_owned()),
        }
    }

    pub(in crate::ameui) fn with_about_overlay(&self, base: View) -> View {
        if !self.about_open.get() {
            return base;
        }
        let project = match self.project_path.borrow().as_deref() {
            Some(path) if !path.is_empty() => path.to_owned(),
            _ => "Untitled session".to_owned(),
        };
        let dialog = View::Card(vec![View::VStack(vec![
            View::Text("Hirari".to_owned()).font_size(16),
            View::Caption(format!("Version {}", env!("CARGO_PKG_VERSION"))),
            View::Caption(project),
            View::HStack(vec![
                View::Spacer,
                ButtonView::new("Dismiss")
                    .content(
                        View::Center(vec![View::Text("Dismiss".to_owned())])
                            .frame(Some(58), Some(20)),
                    )
                    .action_id("about.dismiss")
                    .secondary()
                    .into(),
            ]),
        ])]);
        let dialog = View::Opacity {
            opacity: self.modal_fade.get(),
            animation: Some(ame_ui::view::AnimationSpec::new(
                140,
                ame_ui::view::Easing::EaseOutCubic,
            )),
            child: Box::new(dialog.frame(Some(380), None)),
        };
        View::Overlay {
            base: Box::new(base),
            foreground: Box::new(View::Center(vec![dialog])),
            dismiss_action_id: Some("about.dismiss".to_owned()),
        }
    }

    /// Migration completion report: a centered frosted dialog over the
    /// dimmed shell summarizing what was imported, any missing audio
    /// files, and the two clear next steps (open the arrangement or
    /// dismiss). Dismiss routes through `migration.dismiss`; opening the
    /// arrangement also clears the report.
    pub(in crate::ameui) fn with_migration_overlay(&self, base: View) -> View {
        let report = self.migration_report.get();
        if report.trim().is_empty() {
            return base;
        }
        let value: serde_json::Value = serde_json::from_str(&report).unwrap_or_default();
        let source = value["source"].as_str().unwrap_or("Project").to_owned();
        let file = value["file"].as_str().unwrap_or("").to_owned();
        let tracks = value["tracks"].as_u64().unwrap_or(0);
        let regions = value["regions"].as_u64().unwrap_or(0);
        let markers = value["markers"].as_u64().unwrap_or(0);
        let skipped = value["skipped_items"].as_u64().unwrap_or(0);
        let tempo_imported = value["tempo_imported"].as_bool().unwrap_or(false);
        let missing: Vec<String> = value["missing_files"]
            .as_array()
            .map(|files| {
                files
                    .iter()
                    .filter_map(|file| file.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        let mut rows = vec![
            View::HStack(vec![
                icons::sized_icon("import", 18),
                View::Text(format!("Imported from {source}")).font_size(16),
                View::Spacer,
                View::Caption(file),
            ]),
            View::HStack(vec![
                View::Caption(format!("{tracks} TRACKS")),
                View::Caption("·".to_owned()),
                View::Caption(format!("{regions} REGIONS")),
                View::Caption("·".to_owned()),
                View::Caption(format!("{markers} MARKERS")),
                if tempo_imported {
                    View::Caption("· TEMPO IMPORTED".to_owned())
                } else {
                    View::Spacer
                },
            ]),
        ];
        if skipped > 0 {
            rows.push(View::Caption(format!(
                "SKIPPED ITEMS · {skipped} (MIDI items / unsupported blocks)"
            )));
        }
        if !missing.is_empty() {
            rows.push(View::Caption("MISSING AUDIO FILES".to_owned()));
            for name in missing.iter().take(6) {
                rows.push(View::HStack(vec![
                    icons::sized_icon("waveform", 14),
                    View::Caption(name.clone()),
                ]));
            }
            if missing.len() > 6 {
                rows.push(View::Caption(format!("+{} MORE", missing.len() - 6)));
            }
            rows.push(View::Caption(
                "Keep the audio beside the project, then re-import to relink.".to_owned(),
            ));
        }
        rows.push(View::HStack(vec![
            View::Spacer,
            ButtonView::new("Dismiss")
                .action_id("migration.dismiss")
                .secondary()
                .press_scale(0.96)
                .into(),
            ButtonView::new("Open Arrangement")
                .action_id("migration.open_arrange")
                .press_scale(0.96)
                .into(),
        ]));
        let card =
            frosted_frame(rows, "#161322F5", "#5C517A", 16.0, 20, 10, 20).frame(Some(500), None);
        View::Overlay {
            base: Box::new(base),
            foreground: Box::new(View::Center(vec![card])),
            dismiss_action_id: Some("migration.dismiss".to_owned()),
        }
    }

    fn describe(&mut self) -> View {
        self.drain_spotlight_pending();
        let modal_open = self.about_open.get()
            || self.show_shortcut_help.get()
            || self.show_undo_history_overlay.get()
            || self.track_rename_target.get() != 0;
        if modal_open && !self.modal_open_prev.get() {
            self.modal_fade.set(0.2);
        } else if modal_open && self.modal_fade.get() < 1.0 {
            self.modal_fade.set((self.modal_fade.get() + 0.2).min(1.0));
        } else if !modal_open {
            self.modal_fade.set(1.0);
        }
        self.modal_open_prev.set(modal_open);
        const SCREEN_FADE_STEPS: f32 = 12.0;
        let current_screen = self.workspace_screen.get();
        if self.screen_fade_from.get() != current_screen {
            self.screen_fade_from.set(current_screen);
            self.screen_fade.set(1.0 / SCREEN_FADE_STEPS);
        } else if self.screen_fade.get() < 1.0 {
            self.screen_fade
                .set((self.screen_fade.get() + 1.0 / SCREEN_FADE_STEPS).min(1.0));
        }
        let project_bar = self.project_bar_view();
        if self.show_genesis.get() {
            let viewport_height = self.viewport_height.get().max(480);
            let viewport_width = self.viewport_width.get().max(900);
            // Genesis cards stay readable instead of stretching edge to
            // edge on wide windows: cap at 880 (never wider than the
            // clamped viewport) and center on the cross axis.
            let genesis_card_width = viewport_width.min(880);
            let tile_width = (genesis_card_width.saturating_sub(48 + 4 * 10) / 5).clamp(120, 160);
            let templates: [(&str, &str, &str); 5] = [
                ("ELECTRONIC", "synth", "Beats & synths"),
                ("CINEMATIC SCORE", "piano", "Scores & cues"),
                ("ATMOS MASTERING", "meter", "Atmos mastering"),
                ("VOICE-OVER PRO", "vocal", "Dialogue & VO"),
                ("BLANK", "new", "Empty session"),
            ];
            let mut template_tiles: Vec<View> = Vec::new();
            for (label, glyph, blurb) in templates {
                let content = View::Center(vec![View::VStack(vec![
                    icons::sized_icon(glyph, 22),
                    View::Text(label.to_owned())
                        .font_size(12)
                        .weight(ame_ui::view::TextWeight::Bold),
                    View::Caption(blurb.to_owned()),
                ])])
                .frame(Some(tile_width), Some(78));
                let tile = ButtonView::new(label)
                    .content(content)
                    .action_id(format!("genesis.template.{label}"))
                    .secondary()
                    .press_scale(0.96)
                    .tooltip(format!("Start a new {label} project"));
                template_tiles.push(tile.into());
            }
            // User templates saved under the user templates directory
            // ride the same genesis.template dispatch as the built-ins,
            // carrying their file path as the template string (the
            // loader resolves `.hirari` paths). Labelled by file stem,
            // rendered as the same tiles. An empty or missing directory
            // adds no rows at all.
            let mut user_template_rows: Vec<View> = Vec::new();
            let user_templates = crate::ui_shared::template_starter::list_user_templates();
            if !user_templates.is_empty() {
                let user_tiles: Vec<View> = user_templates
                    .iter()
                    .map(|template| {
                        let content = View::Center(vec![View::VStack(vec![
                            icons::sized_icon("folder", 22),
                            View::Text(template.label.clone())
                                .font_size(12)
                                .weight(ame_ui::view::TextWeight::Bold),
                            View::Caption("Saved template".to_owned()),
                        ])])
                        .frame(Some(tile_width), Some(78));
                        ButtonView::new(template.label.clone())
                            .content(content)
                            .action_id(format!("genesis.template.{}", template.path.display()))
                            .secondary()
                            .press_scale(0.96)
                            .tooltip(format!("Start from {}", template.label))
                            .into()
                    })
                    .collect();
                user_template_rows.push(View::Caption("YOUR TEMPLATES".to_owned()));
                user_template_rows.push(View::wrap(10, 10, user_tiles));
            }
            let mut recent_rows: Vec<View> = Vec::new();
            for project in crate::ui_shared::recent_projects::load_recent_projects() {
                let open_pending = self.pending_open.clone();
                let path = project.path.to_string();
                let file_name = std::path::Path::new(&path)
                    .file_stem()
                    .and_then(|value| value.to_str())
                    .unwrap_or("Project")
                    .to_owned();
                let row = View::AlignedStack {
                    axis: ame_ui::view::StackAxis::Horizontal,
                    spacing: 10,
                    align_items: ame_ui::view::CrossAlignment::Center,
                    children: vec![
                        icons::sized_icon("recent", 16),
                        View::Text(file_name.clone()).font_size(13),
                        View::Spacer,
                        View::Caption(elide_browser_label(&path, 48)),
                    ],
                }
                .frame(Some(genesis_card_width.saturating_sub(96)), Some(32));
                let button = ButtonView::new(file_name)
                    .content(row)
                    .action_id("genesis.recent")
                    .ghost()
                    .press_scale(0.99)
                    .tooltip(path.clone())
                    .on_press(move |_| {
                        push_dialog_outcome(
                            &open_pending,
                            DialogOutcome::Picked(std::path::PathBuf::from(path.clone())),
                        );
                    });
                recent_rows.push(button.into());
            }
            let genesis_spotlight = self.show_spotlight.clone();
            let genesis_query = self.spotlight_query.clone();
            let command_button = ButtonView::new("Search commands")
                .content(
                    View::AlignedStack {
                        axis: ame_ui::view::StackAxis::Horizontal,
                        spacing: 6,
                        align_items: ame_ui::view::CrossAlignment::Center,
                        children: vec![
                            icons::sized_icon("command", 14),
                            View::Text("Search commands".to_owned()).font_size(12),
                            View::Spacer,
                            View::Caption("CTRL+K".to_owned()),
                        ],
                    }
                    .frame(Some(210), Some(28)),
                )
                .action_id("genesis.command_palette")
                .secondary()
                .press_scale(0.97)
                .press_handling(ame_ui::view::ButtonPressHandling::LocalOnly)
                .tooltip("Open the command palette (Ctrl+K)")
                .on_press(move |_| {
                    genesis_spotlight.set(true);
                    genesis_query.set(String::new());
                });
            let mut genesis_rows = vec![
                View::HStack(vec![
                    brand_mark(),
                    View::VStack(vec![
                        View::Text("HIRARI".to_owned())
                            .font_size(24)
                            .weight(ame_ui::view::TextWeight::Bold),
                        View::Caption("AUDIO · MIDI · VIDEO · PRODUCTION".to_owned()),
                    ]),
                    View::Spacer,
                    command_button.into(),
                ]),
                View::Caption("Pick a starting point or open a recent project".to_owned()),
                View::Caption("TEMPLATES".to_owned()),
                View::wrap(10, 10, template_tiles),
            ];
            genesis_rows.extend(user_template_rows);
            genesis_rows.push(View::Caption("RECENT PROJECTS".to_owned()));
            if recent_rows.is_empty() {
                genesis_rows.push(View::Caption(
                    "No recent projects yet — pick a template above to begin.".to_owned(),
                ));
            } else {
                genesis_rows.push(View::VStack(recent_rows));
            }
            genesis_rows.push(View::Caption("MIGRATING FROM ANOTHER DAW?".to_owned()));
            genesis_rows.push(View::HStack(vec![
                ButtonView::new("Import REAPER Project…")
                    .action_id("project.import_reaper")
                    .secondary()
                    .press_scale(0.97)
                    .tooltip("Import a REAPER .RPP project")
                    .into(),
                View::Caption("Drop .RPP / .mid / .musicxml / audio anywhere".to_owned()),
            ]));
            let genesis = frosted_frame(genesis_rows, "#161322F0", "#5C517A", 18.0, 24, 14, 24)
                // Exact frame (not just a cap) so both cards share one
                // width and flush-align instead of intrinsic 604/500px.
                .frame(Some(genesis_card_width), None)
                .pointer_lighting(true)
                .align(ame_ui::view::CrossAlignment::Center);
            let recovery = self
                .recording_recovery_card()
                .frame(Some(genesis_card_width), None)
                .align(ame_ui::view::CrossAlignment::Center);
            // The spacers absorb the leftover height so the cards sit in
            // the middle of the window instead of hugging the project bar.
            return self.with_about_overlay(
                self.with_project_confirmation(
                    self.with_spotlight_overlay(
                        self.with_migration_overlay(
                            View::VStack(vec![
                                project_bar,
                                View::Spacer,
                                genesis,
                                recovery,
                                View::Spacer,
                            ])
                            .frame(None, Some(viewport_height.saturating_sub(28))),
                        ),
                    ),
                ),
            );
        }
        let export_card = self.export_card_view();
        let diagnostics_card = self.diagnostics_card_view();
        let moufu_card = self.moufu_card_view();
        let video_card = self.video_card_view();
        let tempo_card = self.tempo_card_view();
        let openutau_card = self.openutau_card_view();
        let synth_card = self.synth_card_view();
        let sends_card = self.sends_card_view();
        let step_seq_card = self.step_seq_card_view();
        let control_room_card = self.control_room_card_view();
        let chord_lane_card = self.chord_lane_card_view();
        let midi_learn_card = self.midi_learn_card_view();
        let mpe_card = self.mpe_card_view();
        let chord_pads_card = self.chord_pads_card_view();
        let arpeggiator_card = self.arpeggiator_card_view();
        let sampler_card = self.sampler_card_view();
        let midi_modifiers_card = self.midi_modifiers_card_view();
        let note_expression_card = self.note_expression_card_view();
        let audio_edit_card = self.audio_edit_card_view();
        let flex_card = self.flex_card_view();
        let spatial_card = self.spatial_card_view();
        let stacks_card = self.stacks_card_view();
        let comping_card = self.comping_card_view();
        let master_card = self.master_card_view();
        let audio_card = self.audio_settings_view();
        let mut inspector = self.clip_inspector_view();
        let plugin_strip = self.plugin_strip_view();
        let plugin_manager_card = self.plugin_manager_card_view();
        let track_presets_card = self.track_presets_card_view();
        let piano_selector = self.piano_selector_view();
        let arrange_timeline = self.timeline_view();
        let markers_card = self.markers_card_view();
        let history_card = self.history_card_view();
        let pool_card = self.media_pool_card_view();
        let versions_card = self.versions_card_view();

        // Each major DAW area gets its own page so secondary tools do not
        // stretch the arrangement into one endless dashboard.
        let active_screen = self.workspace_screen.get();
        let transport_feedback = self.transport_feedback.get();
        let viewport_height = self.viewport_height.get().max(480);
        let notice_height = 28;
        // Actual top chrome above the page scroller, from the frames
        // the layout itself uses below: project bar 40 + spacer 7 +
        // transport controls 58 + notice strip (always laid out,
        // transparent while hidden) `notice_height`.
        let top_chrome_height = 40 + 7 + 58 + notice_height;
        let arrange_page_height = viewport_height.saturating_sub(top_chrome_height);
        let mixer_dock_height = (arrange_page_height * 29 / 100).clamp(188, 294);
        let upper_height = arrange_page_height.saturating_sub(mixer_dock_height + 8);
        let mixer_card_height = mixer_dock_height.saturating_sub(12);
        let viewport_width = self.viewport_width.get();
        let vertical_rail = self.vertical_rail.get();
        // The vertical rail takes 56px plus the 8px page gap out of the
        // page area; the top transport gets the tab width back instead.
        let content_width = if vertical_rail {
            viewport_width.saturating_sub(64)
        } else {
            viewport_width
        };
        // Keep the labeled workspace tabs only once the transport has enough
        // room for its full set of controls and readouts.
        let compact_header = viewport_width < 1_315;
        let mut tabs = Vec::new();
        for (screen, label, glyph) in [
            ("ARRANGE", "Arrange", "arrangement"),
            ("MIXER", "Mix", "mixer"),
            ("MIDI", "Edit", "piano"),
            ("AUDIO", "Sound", "waveform"),
            ("PLUGINS", "Browse", "library"),
        ] {
            let is_active = active_screen == screen;
            // Keep the narrow workspace bar icon-only. In the wide bar the
            // icon and label share one centered group within each tab.
            let content = if !compact_header {
                View::AlignedStack {
                    axis: ame_ui::view::StackAxis::Horizontal,
                    spacing: 4,
                    align_items: ame_ui::view::CrossAlignment::Center,
                    children: vec![
                        icons::sized_icon(glyph, 16),
                        View::Text(label.to_owned()).font_size(13),
                    ],
                }
            } else {
                icons::sized_icon(glyph, 18)
            };
            let button = ButtonView::new(label)
                .content(ame_kit::button_glyph(content))
                .small()
                .press_scale(0.97)
                .tooltip(label)
                .action_id(format!("workspace.{}", screen.to_ascii_lowercase()));
            let button = if is_active {
                button.primary()
            } else {
                let page = self.workspace_screen.clone();
                let screen = screen.to_owned();
                button
                    .secondary()
                    .on_press(move |_| page.set(screen.clone()))
            };
            let button: View = button.into();
            tabs.push(button.frame(None, Some(38)).grow(1));
        }
        let (screen_title, screen_summary, screen_icon) = match active_screen.as_str() {
            "MIXER" => (
                "MIXER",
                "Balance tracks, routing and monitor levels",
                "mixer",
            ),
            "MIDI" => (
                "MIDI EDITOR",
                "Shape notes, rhythm and performance",
                "piano",
            ),
            "AUDIO" => (
                "AUDIO EDITOR",
                "Inspect waveforms, edit clips and browse sounds",
                "waveform",
            ),
            "PLUGINS" => (
                "INSTRUMENTS & EFFECTS",
                "Build the sound at the source",
                "effects",
            ),
            "MASTER" => (
                "MASTER & MONITORING",
                "Check loudness, peaks and listening paths",
                "meter",
            ),
            "PROJECT" => (
                "SESSION",
                "Manage tempo, media, exports and system state",
                "project",
            ),
            _ => (
                "ARRANGEMENT",
                "Compose and edit the complete timeline",
                "arrangement",
            ),
        };
        let nav_width = if vertical_rail {
            0
        } else if compact_header {
            174
        } else {
            (viewport_width * 26 / 100).clamp(344, 416)
        };
        let output_width = if compact_header {
            124
        } else {
            (viewport_width * 16 / 100).clamp(158, 234)
        };
        // Reserve the transport accessories strip (238px) plus the
        // 16px horizontal padding and four 8px gaps explicitly: the
        // old 112px reserve left the 230px output meter 130px past
        // the right edge at 1440px (the master knob was clipped).
        let transport_width = viewport_width
            .saturating_sub(nav_width + output_width + 238 + 16 + 32)
            .min(680);
        let (transport, transport_accessories) = self.transport_view(transport_width);
        let transport_surface = View::Svg {
            source: include_str!("../../resources/transport/transport_surface.svg").to_owned(),
            width: transport_width,
            height: 56,
            fit: ame_ui::view::ImageFit::Fill,
            primary: None,
            secondary: None,
        }
        .frame(Some(transport_width), Some(56));
        let transport_content = View::Padding {
            insets: ame_ui::view::EdgeInsets {
                top: 3,
                right: 10,
                bottom: 3,
                left: 10,
            },
            child: Box::new(transport),
        };
        let transport_frame = View::ZStack(vec![transport_surface, transport_content])
            .frame(Some(transport_width), Some(56));
        let workspace_frame = frosted_frame(
            vec![View::Stack {
                axis: ame_ui::view::StackAxis::Horizontal,
                spacing: 4,
                children: tabs,
            }],
            "#191624E8",
            "#45405D",
            14.0,
            0,
            0,
            14,
        )
        .frame(Some(nav_width), Some(40));
        let master_page = self.workspace_screen.clone();
        let master_button = ButtonView::new("MASTER")
            .content(View::Svg {
                source: include_str!("../../resources/icons/master_knob.svg").to_owned(),
                width: 42,
                height: 42,
                fit: ame_ui::view::ImageFit::Contain,
                primary: None,
                secondary: None,
            })
            .tooltip("Open master and monitoring")
            .secondary()
            .on_press(move |_| master_page.set("MASTER".to_owned()));
        let output_meter = View::Stack {
            axis: ame_ui::view::StackAxis::Horizontal,
            spacing: 5,
            children: vec![
                stereo_output_meter(
                    output_width.saturating_sub(47),
                    self.true_peak_l.get(),
                    self.true_peak_r.get(),
                ),
                View::from(master_button).frame(Some(42), Some(42)),
            ],
        }
        .frame(Some(output_width), Some(44));
        let mut top_children = Vec::new();
        if !vertical_rail {
            top_children.push(workspace_frame);
        }
        top_children.extend([
            transport_frame,
            transport_accessories,
            View::Spacer,
            output_meter,
        ]);
        let top_controls = View::Stack {
            axis: ame_ui::view::StackAxis::Horizontal,
            spacing: 8,
            children: top_children,
        }
        .padding_insets(ame_ui::view::EdgeInsets {
            top: 0,
            right: 8,
            bottom: 0,
            left: 8,
        })
        .frame(None, Some(58));
        let project_frame =
            frosted_frame(vec![project_bar], "#1B1728E8", "#45405D", 14.0, 2, 8, 18)
                .frame(None, Some(40));
        let mut shell_views = vec![
            project_frame,
            View::Spacer.frame(None, Some(7)),
            top_controls,
        ];
        let notice_visible = transport_feedback.is_some();
        let feedback = self.transport_feedback.clone();
        let dismiss = ButtonView::new("Dismiss")
            .action_id("transport.feedback.dismiss")
            .small()
            .ghost()
            .disabled(
                !notice_visible || self.recording_active.get() || self.recording_processing.get(),
            )
            .on_press(move |_| feedback.set(None));
        let notice = View::HStack(vec![
            icons::sized_icon("waveform", 16),
            View::Caption(transport_feedback.unwrap_or_default()).font_size(12),
            View::Spacer,
            View::from(dismiss)
                .opacity(
                    if self.recording_active.get() || self.recording_processing.get() {
                        0.0
                    } else {
                        1.0
                    },
                )
                .into(),
        ]);
        // Keep the same layout nodes while recording feedback changes;
        // animate the notice strip in/out so status feedback feels alive
        // instead of snapping on and off.
        let notice_card = frosted_frame(vec![notice], "#2B2236F5", "#594866", 8.0, 0, 12, 8)
            .frame(None, Some(notice_height));
        shell_views.push(View::Opacity {
            opacity: if notice_visible { 1.0 } else { 0.0 },
            animation: Some(ame_ui::view::AnimationSpec::new(
                160,
                ame_ui::view::Easing::EaseOutCubic,
            )),
            child: Box::new(notice_card),
        });
        let page_heading = View::Card(vec![View::HStack(vec![
            icon(screen_icon),
            // Title and summary on one baseline row: the stacked layout spent
            // a second row on a summary nobody re-reads and left the card
            // mostly dead space.
            View::Text(screen_title.to_owned())
                .font_size(20)
                .weight(ame_ui::view::TextWeight::Bold),
            View::Caption(screen_summary.to_owned()),
            View::Spacer,
            View::Caption(format!("{} TRACKS", self.tracks.get().len())),
        ])]);
        let mut page_views = vec![page_heading];

        // Add-track footer: a kind cycler plus the add button cover every
        // engine track type (audio/MIDI/instrument/vocal/bus/aux/video)
        // within the narrow header column. kind: 0 Audio, 1 MIDI,
        // 2 Instrument, 3 Vocal, 4 Bus, 5 Aux, 6 Video.
        const ADD_TRACK_KINDS: [(&str, &str); 7] = [
            ("AUDIO", "AUDIO TRACK ADDED"),
            ("MIDI", "MIDI TRACK ADDED"),
            ("INST", "INSTRUMENT TRACK ADDED"),
            ("VOCAL", "VOCAL TRACK ADDED"),
            ("BUS", "BUS TRACK ADDED"),
            ("AUX", "AUX TRACK ADDED"),
            ("VIDEO", "VIDEO TRACK ADDED"),
        ];
        let add_kind_state = self.add_track_kind.clone();
        let add_kind_locked = self.arrange_locked.clone();
        let add_kind_index = (self.add_track_kind.get() as usize).min(6);
        const ADD_TRACK_ICONS: [&str; 7] =
            ["audio", "midi", "piano", "vocal", "link", "send", "video"];
        let add_kind_button =
            ButtonView::new(format!("KIND:{}", ADD_TRACK_KINDS[add_kind_index].0))
                .content(icons::centered_button_icon(
                    ADD_TRACK_ICONS[add_kind_index],
                    28,
                    23,
                ))
                .small()
                .ghost()
                .disabled(add_kind_locked.get())
                .tooltip(format!(
                    "Add-track kind: {} (click to cycle)",
                    ADD_TRACK_KINDS[add_kind_index].0
                ))
                .action_id("arrange.add_track_kind")
                .on_press(move |_| {
                    if add_kind_locked.get() {
                        return;
                    }
                    add_kind_state.set((add_kind_state.get() + 1) % 7);
                });
        let add_track = {
            let core = self.core.clone();
            let tracks = self.tracks.clone();
            let selection = self.piano_track.clone();
            let clip = self.selected_clip.clone();
            let status = self.status.clone();
            let locked = self.arrange_locked.clone();
            let kind_state = self.add_track_kind.clone();
            ButtonView::new("Add track")
                .content(icons::centered_button_icon("add", 28, 23))
                .small()
                .ghost()
                .disabled(locked.get())
                .tooltip("Add a track of the cycled kind")
                .action_id("arrange.add_track")
                .on_press(move |_| {
                    if locked.get() {
                        return;
                    }
                    let Some(core) = &core else { return };
                    let kind = kind_state.get().min(6) as usize;
                    let track_id = match kind {
                        1 => core.add_midi_track(),
                        2 => core.add_instrument_track(),
                        3 => core.add_vocal_track(),
                        4 => core.add_bus_track(),
                        5 => core.add_aux_track(),
                        6 => core.add_video_track(),
                        _ => core.add_audio_track(),
                    };
                    if track_id == 0 {
                        status.set("TRACK COULD NOT BE ADDED".to_owned());
                        return;
                    }
                    tracks.set(HirariAmeApp::read_arrange_tracks(core));
                    selection.set(track_id);
                    clip.set(None);
                    status.set(ADD_TRACK_KINDS[kind].1.to_owned());
                })
        };
        let duplicate_track = {
            let core = self.core.clone();
            let tracks = self.tracks.clone();
            let selection = self.piano_track.clone();
            let clip = self.selected_clip.clone();
            let status = self.status.clone();
            let locked = self.arrange_locked.clone();
            ButtonView::new("Duplicate track")
                .content(icons::centered_button_icon("duplicate", 28, 23))
                .small()
                .ghost()
                .disabled(locked.get())
                .tooltip("Duplicate selected track")
                .action_id("arrange.duplicate_track")
                .on_press(move |_| {
                    if locked.get() {
                        return;
                    }
                    let Some(core) = &core else { return };
                    let source = selection.get();
                    if source == 0 {
                        status.set("NO TRACK SELECTED".to_owned());
                        return;
                    }
                    let new_id = core.duplicate_track(source);
                    if new_id == 0 {
                        status.set("TRACK COULD NOT BE DUPLICATED".to_owned());
                        return;
                    }
                    tracks.set(HirariAmeApp::read_arrange_tracks(core));
                    selection.set(new_id);
                    clip.set(None);
                    status.set("TRACK DUPLICATED".to_owned());
                })
        };
        let measured = self.arrange_header_width.get();
        let add_track_header_width = if measured > 0 {
            measured
        } else {
            let (_, center, _) = self.arrange_desk_widths();
            arrange_canvas_geometry(center.saturating_sub(8) as f32, 0.0, 1.0, 0, 1.0, 0.0)
                .header_width as u32
        };
        let add_track_footer = View::HStack(vec![
            View::Stack {
                axis: ame_ui::view::StackAxis::Horizontal,
                spacing: 3,
                children: vec![
                    View::Spacer,
                    add_kind_button.into(),
                    add_track.into(),
                    duplicate_track.into(),
                    View::Spacer,
                ],
            }
            .frame(Some(add_track_header_width), Some(28)),
            View::Spacer,
        ])
        .frame(None, Some(28));
        let lane_view_height = upper_height.saturating_sub(116).max(100);
        let lane_count = self.tracks.with(|tracks| {
            tracks
                .iter()
                .filter(|track| !matches!(track.kind.trim(), "Bus" | "Aux"))
                .count()
        }) as u32;
        let lane_content_height = (32 + lane_count * 24).clamp(lane_view_height, 32_768);
        self.arrange_canvas_scrolls = lane_content_height > lane_view_height;
        let canvas = View::canvas("arrange").frame(None, Some(lane_content_height));
        let arrange_lanes = if self.arrange_canvas_scrolls {
            View::ScrollView {
                height: lane_view_height,
                follow_bottom: false,
                scroll_to: None,
                children: vec![canvas],
            }
            .scrollbar(ame_ui::view::ScrollbarVisibility::Always)
        } else {
            canvas
        };
        let arrange_workspace = View::Stack {
            axis: ame_ui::view::StackAxis::Vertical,
            spacing: 2,
            children: vec![arrange_timeline, arrange_lanes, add_track_footer],
        };
        let waveform_card = View::Card(vec![View::VStack(vec![
            View::HStack(vec![
                icon("waveform"),
                View::Text("AUDIO WAVEFORM".to_owned()),
            ]),
            View::canvas("waveform").frame(None, Some(100)),
        ])]);
        // Piano window controls (notation precedent in `draw_notation.rs`):
        // manual scroll by 16 beats (breaks FOLLOW), the FOLLOW toggle
        // and the 32/64/128-beat span cycler. The view state lives in
        // draw_piano's thread-local stash (the press closures below
        // cannot borrow the app, so they drive it through those free
        // functions and capture only the status State for feedback; the
        // repaint rides `piano_scene_revision`). The row lives here in
        // the piano card assembly rather than inside the selector card
        // so the selector stays untouched. Default is fit-to-timeline
        // (FOLLOW OFF, the historical view); FOLLOW ON pages the
        // window with the playhead (hysteresis, bar-snapped) exactly
        // like the notation window below.
        let piano_window_header = {
            use crate::ameui::shell::draw_piano::{
                piano_resolved_window_start, piano_view_cycle_zoom, piano_view_scroll_by,
                piano_view_snapshot, piano_view_toggle_follow,
            };
            let piano_view = piano_view_snapshot();
            let scroll_left_status = self.status.clone();
            let scroll_left = ButtonView::new("<")
                .small()
                .ghost()
                .disabled(piano_resolved_window_start() <= 0.0)
                .tooltip("Scroll piano window left 16 beats (breaks FOLLOW)")
                .action_id("piano.scroll_left")
                .on_press(move |_| {
                    let start = piano_view_scroll_by(-16.0);
                    scroll_left_status.set(format!("PIANO WINDOW FROM {start:.0} BEATS"));
                });
            let scroll_right_status = self.status.clone();
            let scroll_right = ButtonView::new(">")
                .small()
                .ghost()
                .tooltip("Scroll piano window right 16 beats (breaks FOLLOW)")
                .action_id("piano.scroll_right")
                .on_press(move |_| {
                    let start = piano_view_scroll_by(16.0);
                    scroll_right_status.set(format!("PIANO WINDOW FROM {start:.0} BEATS"));
                });
            let follow_status = self.status.clone();
            let follow_button = ButtonView::new(if piano_view.follow {
                "FOLLOW ON"
            } else {
                "FOLLOW OFF"
            })
            .small()
            .tooltip("Piano roll window follows the playhead")
            .action_id("piano.follow_toggle")
            .on_press(move |_| {
                let follow = piano_view_toggle_follow();
                follow_status.set(if follow {
                    "PIANO FOLLOW ON".to_owned()
                } else {
                    "PIANO FOLLOW OFF".to_owned()
                });
            });
            let follow_button: View = if piano_view.follow {
                follow_button.primary().into()
            } else {
                follow_button.secondary().into()
            };
            let zoom_status = self.status.clone();
            let zoom_button = ButtonView::new(format!("ZOOM {:.0}", piano_view.window_beats))
                .small()
                .ghost()
                .tooltip("Piano window span (click to cycle 32 / 64 / 128 beats)")
                .action_id("piano.zoom_cycle")
                .on_press(move |_| {
                    let beats = piano_view_cycle_zoom();
                    zoom_status.set(format!("PIANO WINDOW {beats:.0} BEATS"));
                });
            View::HStack(vec![
                View::Text("WINDOW".to_owned()),
                scroll_left.into(),
                scroll_right.into(),
                follow_button,
                zoom_button.into(),
                View::Spacer,
            ])
        };
        let piano_card = View::Card(vec![View::VStack(vec![
            piano_selector,
            piano_window_header,
            View::canvas("piano").frame(
                None,
                Some(if self.compact_layout.get() { 260 } else { 420 }),
            ),
        ])]);
        match active_screen.as_str() {
            "MIXER" => {
                page_views.push(View::HStack(vec![
                    panel_toggle(
                        "SENDS",
                        "send",
                        "sends.toggle",
                        self.show_sends.get(),
                        self.show_sends.clone(),
                    ),
                    panel_toggle(
                        "CONTROL ROOM",
                        "headphones",
                        "control_room.toggle",
                        self.show_control_room.get(),
                        self.show_control_room.clone(),
                    ),
                    panel_toggle(
                        "VCA",
                        "audio",
                        "vca.toggle",
                        self.show_vca.get(),
                        self.show_vca.clone(),
                    ),
                    panel_toggle(
                        "SNAPSHOTS",
                        "save",
                        "mixer_snapshots.toggle",
                        self.show_snapshots.get(),
                        self.show_snapshots.clone(),
                    ),
                    panel_toggle(
                        "CHANNEL CONTROLS",
                        "automation",
                        "mixer.controls.toggle",
                        self.show_native_mixer_controls.get(),
                        self.show_native_mixer_controls.clone(),
                    ),
                ]));
                if self.show_native_mixer_controls.get() {
                    page_views.push(self.mixer_strips_view());
                    page_views.push(master_card);
                } else {
                    // Desk height: the historic `vh - 288` fill,
                    // floored at 240 (not 360, which pushed the
                    // desk bottom below a 600px window), and capped
                    // by the page height minus the above-desk block
                    // (measured heading + toggle row + gaps ≈119px,
                    // reserved here as 158 with the scrollbar and
                    // first below-desk row breathing room, which
                    // also keeps a 600px window's desk at the 300px
                    // full-layout gate).
                    const MIXER_ABOVE_DESK_HEIGHT: u32 = 158;
                    const MIXER_SCROLLBAR_HEIGHT: u32 = 9;
                    let mixer_page_height = viewport_height.saturating_sub(top_chrome_height);
                    let mixer_height = viewport_height.saturating_sub(288).max(240).min(
                        mixer_page_height
                            .saturating_sub(MIXER_ABOVE_DESK_HEIGHT + MIXER_SCROLLBAR_HEIGHT)
                            .max(240),
                    );
                    page_views.push(self.mixer_desk_view(content_width, mixer_height));
                }
                if self.show_sends.get() {
                    page_views.push(sends_card);
                }
                if self.show_vca.get() {
                    page_views.push(self.vca_card_view());
                }
                if self.show_snapshots.get() {
                    page_views.push(self.mixer_snapshots_card_view());
                }
                if self.show_control_room.get() {
                    page_views.push(control_room_card);
                }
            }
            "MIDI" => {
                page_views.push(View::HStack(vec![
                    panel_toggle(
                        "CHORDS",
                        "chord",
                        "chords.toggle",
                        self.show_chords.get(),
                        self.show_chords.clone(),
                    ),
                    panel_toggle(
                        "STEP SEQ",
                        "drum",
                        "step_seq.toggle",
                        self.show_step_seq.get(),
                        self.show_step_seq.clone(),
                    ),
                    panel_toggle(
                        "MIDI LEARN",
                        "midi",
                        "midi.toggle",
                        self.show_midi.get(),
                        self.show_midi.clone(),
                    ),
                    panel_toggle(
                        "NOTATION",
                        "note",
                        "notation.toggle",
                        self.show_notation.get(),
                        self.show_notation.clone(),
                    ),
                    panel_toggle(
                        "MPE",
                        "midi",
                        "mpe.panel",
                        self.show_mpe.get(),
                        self.show_mpe.clone(),
                    ),
                    panel_toggle(
                        "NOTE EXPR",
                        "note",
                        "note_expr.panel",
                        self.show_note_expr.get(),
                        self.show_note_expr.clone(),
                    ),
                    panel_toggle(
                        "MODIFIERS",
                        "midi",
                        "midi_mod.toggle",
                        self.show_midi_modifiers.get(),
                        self.show_midi_modifiers.clone(),
                    ),
                    panel_toggle(
                        "CHORD PADS",
                        "chord",
                        "chord_pads.toggle",
                        self.show_chord_pads.get(),
                        self.show_chord_pads.clone(),
                    ),
                    panel_toggle(
                        "ARPEG",
                        "midi",
                        "arpeggiator.panel",
                        self.show_arpeggiator.get(),
                        self.show_arpeggiator.clone(),
                    ),
                    panel_toggle(
                        "SMPL",
                        "synth",
                        "sampler.panel",
                        self.show_sampler.get(),
                        self.show_sampler.clone(),
                    ),
                ]));
                page_views.push(piano_card);
                if self.show_chords.get() {
                    page_views.push(chord_lane_card);
                }
                if self.show_step_seq.get() {
                    page_views.push(step_seq_card);
                }
                if self.show_midi.get() {
                    page_views.push(midi_learn_card);
                }
                if self.show_mpe.get() {
                    page_views.push(mpe_card);
                }
                if self.show_note_expr.get() {
                    page_views.push(note_expression_card);
                }
                if self.show_midi_modifiers.get() {
                    page_views.push(midi_modifiers_card);
                }
                if self.show_chord_pads.get() {
                    page_views.push(chord_pads_card);
                }
                if self.show_arpeggiator.get() {
                    page_views.push(arpeggiator_card);
                }
                if self.show_sampler.get() {
                    page_views.push(sampler_card);
                }
                if self.show_notation.get() {
                    // Notation window controls (round-16 P2-8): manual
                    // scroll by 16 beats, FOLLOW toggle and the
                    // 32/64/128-beat zoom cycler. The view state lives
                    // in draw_notation's thread-local stash (the press
                    // closures below cannot borrow the app, so they
                    // drive it through those free functions and capture
                    // only the status State for feedback/rebuild; the
                    // repaint itself rides notation_scene_revision).
                    use crate::ameui::shell::draw_notation::{
                        notation_resolved_window_start, notation_view_cycle_zoom,
                        notation_view_scroll_by, notation_view_snapshot,
                        notation_view_toggle_follow,
                    };
                    let notation_view = notation_view_snapshot();
                    let scroll_left_status = self.status.clone();
                    let scroll_left = ButtonView::new("<")
                        .small()
                        .ghost()
                        .disabled(notation_resolved_window_start() <= 0.0)
                        .tooltip("Scroll notation window left 16 beats (breaks FOLLOW)")
                        .action_id("notation.scroll_left")
                        .on_press(move |_| {
                            let start = notation_view_scroll_by(-16.0);
                            scroll_left_status
                                .set(format!("NOTATION WINDOW FROM {start:.0} BEATS"));
                        });
                    let scroll_right_status = self.status.clone();
                    let scroll_right = ButtonView::new(">")
                        .small()
                        .ghost()
                        .tooltip("Scroll notation window right 16 beats (breaks FOLLOW)")
                        .action_id("notation.scroll_right")
                        .on_press(move |_| {
                            let start = notation_view_scroll_by(16.0);
                            scroll_right_status
                                .set(format!("NOTATION WINDOW FROM {start:.0} BEATS"));
                        });
                    let follow_status = self.status.clone();
                    let follow_button = ButtonView::new(if notation_view.follow {
                        "FOLLOW ON"
                    } else {
                        "FOLLOW OFF"
                    })
                    .small()
                    .tooltip("Notation window follows the playhead")
                    .action_id("notation.follow_toggle")
                    .on_press(move |_| {
                        let follow = notation_view_toggle_follow();
                        follow_status.set(if follow {
                            "NOTATION FOLLOW ON".to_owned()
                        } else {
                            "NOTATION FOLLOW OFF".to_owned()
                        });
                    });
                    let follow_button: View = if notation_view.follow {
                        follow_button.primary().into()
                    } else {
                        follow_button.secondary().into()
                    };
                    let zoom_status = self.status.clone();
                    let zoom_button =
                        ButtonView::new(format!("ZOOM {:.0}", notation_view.window_beats))
                            .small()
                            .ghost()
                            .tooltip("Notation window span (click to cycle 32 / 64 / 128 beats)")
                            .action_id("notation.zoom_cycle")
                            .on_press(move |_| {
                                let beats = notation_view_cycle_zoom();
                                zoom_status.set(format!("NOTATION WINDOW {beats:.0} BEATS"));
                            });
                    // Key-signature timeline edit (batch 478):
                    // KEY-/KEY+ move the signature active at the
                    // playhead bar by one fifth (wrap -7..=7),
                    // written as a timeline event at that bar.
                    let key_bar = crate::ameui::shell::draw_notation::bar_start_at_or_before(
                        f64::from(self.playhead_beats.get()),
                        &self.measure_starts.get(),
                    );
                    let key_events_now = self.key_signature_events.get();
                    let key_fallback = self.core.as_ref().map_or_else(
                        hirari_core_bridge::project_contracts::KeySignatureContract::default,
                        |core| core.key_signature(),
                    );
                    let active_key = hirari_core_bridge::project_contracts::key_signature_at(
                        &key_events_now,
                        key_bar,
                        key_fallback,
                    );
                    let key_caption = View::Caption(format!("KEY {}", active_key.tonic_name()));
                    let mut key_buttons: Vec<View> = Vec::new();
                    for (label, down) in [("-", true), ("+", false)] {
                        let key_core = self.core.clone();
                        let key_status = self.status.clone();
                        let active_minor = active_key.mode
                            == hirari_core_bridge::project_contracts::KeySignatureMode::Minor;
                        let active_fifths = active_key.fifths;
                        key_buttons.push(
                            ButtonView::new(label)
                                .small()
                                .secondary()
                                .tooltip("Shift the key signature at the playhead bar by one fifth")
                                .action_id(if down {
                                    "notation.key_down"
                                } else {
                                    "notation.key_up"
                                })
                                .on_press(move |_| {
                                    let Some(core) = &key_core else { return };
                                    let next_fifths = if down {
                                        if active_fifths <= -7 {
                                            7
                                        } else {
                                            active_fifths - 1
                                        }
                                    } else if active_fifths >= 7 {
                                        -7
                                    } else {
                                        active_fifths + 1
                                    };
                                    if core.set_key_signature_event(
                                        key_bar,
                                        next_fifths,
                                        active_minor,
                                    ) {
                                        let name = hirari_core_bridge::project_contracts::KeySignatureContract::from_fifths(
                                            next_fifths,
                                            if active_minor {
                                                hirari_core_bridge::project_contracts::KeySignatureMode::Minor
                                            } else {
                                                hirari_core_bridge::project_contracts::KeySignatureMode::Major
                                            },
                                        )
                                        .map(|sig| sig.tonic_name())
                                        .unwrap_or_default();
                                        key_status.set(format!(
                                            "KEY SIGNATURE {name} AT BAR {key_bar:.0}"
                                        ));
                                    }
                                })
                                .into(),
                        );
                    }
                    // Notation voice assign (batch 455): the same
                    // V1..V4 buttons as the piano-roll toolbar, over
                    // the same note list/track/selection (one undo
                    // entry; other-track selections skipped loudly).
                    let mut notation_voice_views: Vec<View> = Vec::new();
                    // Input-voice selector (batch 459): cycles the
                    // voice stamped on notes added from the score.
                    {
                        let input_voice_state = self.notation_input_voice.clone();
                        let input_voice_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new(format!(
                                "IN V{}",
                                self.notation_input_voice.get().min(3) + 1
                            ))
                            .small()
                            .secondary()
                            .tooltip("Notation input voice for new notes (click to cycle V1-V4)")
                            .action_id("notation.input_voice_cycle")
                            .on_press(move |_| {
                                let next = (input_voice_state.get().min(3) + 1) % 4;
                                input_voice_state.set(next);
                                input_voice_status
                                    .set(format!("NOTATION INPUT VOICE {}", next + 1));
                            })
                            .into(),
                        );
                    }
                    for voice in 0..4u8 {
                        let voice_core = self.core.clone();
                        let voice_notes = self.piano_notes.clone();
                        let voice_selected = self.selected_note.clone();
                        let voice_multi = self.selected_notes.clone();
                        let voice_track = self.piano_track.clone();
                        let voice_locked = self.arrange_locked.clone();
                        let voice_feedback = self.transport_feedback.clone();
                        let voice_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new(format!("V{}", voice + 1))
                                .small()
                                .secondary()
                                .tooltip("Assign the selected note(s) on this track to this notation voice (one undo entry)")
                                .action_id(format!("notation.assign_voice.{}", voice + 1))
                                .on_press(move |_| {
                                    let Some(core) = &voice_core else { return };
                                    crate::ameui::shell::draw_piano::assign_voice_to_selected_notes(
                                        core,
                                        &voice_notes,
                                        &voice_selected,
                                        &voice_multi,
                                        &voice_track,
                                        &voice_locked,
                                        &voice_feedback,
                                        &voice_status,
                                        voice,
                                    );
                                })
                                .into(),
                        );
                    }
                    // Grace toggle (batch 456): same button and
                    // semantics as the piano-roll toolbar's GRACE.
                    {
                        let grace_core = self.core.clone();
                        let grace_notes = self.piano_notes.clone();
                        let grace_selected = self.selected_note.clone();
                        let grace_multi = self.selected_notes.clone();
                        let grace_track = self.piano_track.clone();
                        let grace_locked = self.arrange_locked.clone();
                        let grace_feedback = self.transport_feedback.clone();
                        let grace_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new("GRACE")
                                .small()
                                .secondary()
                                .tooltip("Mark the selected note(s) on this track as grace notes (press again to clear; one undo entry)")
                                .action_id("notation.toggle_grace")
                                .on_press(move |_| {
                                    let Some(core) = &grace_core else { return };
                                    crate::ameui::shell::draw_piano::toggle_grace_on_selected_notes(
                                        core,
                                        &grace_notes,
                                        &grace_selected,
                                        &grace_multi,
                                        &grace_track,
                                        &grace_locked,
                                        &grace_feedback,
                                        &grace_status,
                                    );
                                })
                                .into(),
                        );
                    }
                    // Stem override cycle (batch 479): same button
                    // and semantics as the piano-roll toolbar's.
                    {
                        let stem_core = self.core.clone();
                        let stem_notes = self.piano_notes.clone();
                        let stem_selected = self.selected_note.clone();
                        let stem_multi = self.selected_notes.clone();
                        let stem_track = self.piano_track.clone();
                        let stem_locked = self.arrange_locked.clone();
                        let stem_feedback = self.transport_feedback.clone();
                        let stem_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new("STEM")
                                .small()
                                .secondary()
                                .tooltip("Cycle stem direction override for the selected note(s): auto/up/down (one undo entry)")
                                .action_id("notation.stem_cycle")
                                .on_press(move |_| {
                                    let Some(core) = &stem_core else { return };
                                    crate::ameui::shell::draw_piano::cycle_stem_override_on_selected_notes(
                                        core,
                                        &stem_notes,
                                        &stem_selected,
                                        &stem_multi,
                                        &stem_track,
                                        &stem_locked,
                                        &stem_feedback,
                                        &stem_status,
                                    );
                                })
                                .into(),
                        );
                    }
                    // Fermata toggle (batch 495): same button and
                    // semantics as the piano-roll toolbar's.
                    {
                        let fermata_core = self.core.clone();
                        let fermata_notes = self.piano_notes.clone();
                        let fermata_selected = self.selected_note.clone();
                        let fermata_multi = self.selected_notes.clone();
                        let fermata_track = self.piano_track.clone();
                        let fermata_locked = self.arrange_locked.clone();
                        let fermata_feedback = self.transport_feedback.clone();
                        let fermata_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new("FERMATA")
                                .small()
                                .secondary()
                                .tooltip("Mark the selected note(s) on this track with fermata holds (press again to clear; one undo entry)")
                                .action_id("notation.toggle_fermata")
                                .on_press(move |_| {
                                    let Some(core) = &fermata_core else { return };
                                    crate::ameui::shell::draw_piano::toggle_fermata_on_selected_notes(
                                        core,
                                        &fermata_notes,
                                        &fermata_selected,
                                        &fermata_multi,
                                        &fermata_track,
                                        &fermata_locked,
                                        &fermata_feedback,
                                        &fermata_status,
                                    );
                                })
                                .into(),
                        );
                    }
                    // Volta ending toggles (batch 566): same
                    // buttons and semantics as the piano roll.
                    for (volta_ending, volta_label, volta_action) in [
                        (1u8, "1ST END", "notation.toggle_volta1"),
                        (2u8, "2ND END", "notation.toggle_volta2"),
                    ] {
                        let volta_core = self.core.clone();
                        let volta_notes = self.piano_notes.clone();
                        let volta_selected = self.selected_note.clone();
                        let volta_multi = self.selected_notes.clone();
                        let volta_track = self.piano_track.clone();
                        let volta_locked = self.arrange_locked.clone();
                        let volta_feedback = self.transport_feedback.clone();
                        let volta_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new(volta_label)
                                .small()
                                .secondary()
                                .tooltip("Mark the selected note(s) on this track as the start of this numbered ending (press again to clear; one undo entry)")
                                .action_id(volta_action)
                                .on_press(move |_| {
                                    let Some(core) = &volta_core else { return };
                                    crate::ameui::shell::draw_piano::toggle_volta_on_selected_notes(
                                        core,
                                        &volta_notes,
                                        &volta_selected,
                                        &volta_multi,
                                        &volta_track,
                                        &volta_locked,
                                        &volta_feedback,
                                        &volta_status,
                                        volta_ending,
                                    );
                                })
                                .into(),
                        );
                    }
                    // Authored repeat sections (batch 573): add
                    // the current cycle range as a persisted
                    // authored section, or clear all of them.
                    // Both are single repeat-history entries.
                    {
                        let repeat_core = self.core.clone();
                        let repeat_start = self.cycle_start_beats.clone();
                        let repeat_end = self.cycle_end_beats.clone();
                        let repeat_locked = self.arrange_locked.clone();
                        let repeat_feedback = self.transport_feedback.clone();
                        let repeat_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new("ADD REPEAT")
                                .small()
                                .secondary()
                                .tooltip("Author the current cycle range as a persisted repeat section (one undo entry)")
                                .action_id("notation.add_repeat_section")
                                .on_press(move |_| {
                                    let Some(core) = &repeat_core else { return };
                                    if repeat_locked.get() {
                                        repeat_feedback.set(Some(
                                            "Arrange locked: repeat section refused".to_owned(),
                                        ));
                                        return;
                                    }
                                    let start = f64::from(repeat_start.get());
                                    let end = f64::from(repeat_end.get());
                                    if !(end > start) {
                                        repeat_feedback.set(Some(
                                            "No active cycle range to author as a repeat section"
                                                .to_owned(),
                                        ));
                                        return;
                                    }
                                    let id = core.next_repeat_section_id();
                                    if core.upsert_repeat_section(id, start, end) {
                                        repeat_status.set(format!(
                                            "REPEAT SECTION ADDED {start:.0}-{end:.0}"
                                        ));
                                    } else {
                                        repeat_feedback.set(Some(
                                            "Repeat section refused (overlaps an authored section)"
                                                .to_owned(),
                                        ));
                                    }
                                })
                                .into(),
                        );
                        let clear_core = self.core.clone();
                        let clear_locked = self.arrange_locked.clone();
                        let clear_feedback = self.transport_feedback.clone();
                        let clear_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new("CLR REPEAT")
                                .small()
                                .secondary()
                                .tooltip("Clear every authored repeat section (one undo entry)")
                                .action_id("notation.clear_repeat_sections")
                                .on_press(move |_| {
                                    let Some(core) = &clear_core else { return };
                                    if clear_locked.get() {
                                        clear_feedback.set(Some(
                                            "Arrange locked: repeat clear refused".to_owned(),
                                        ));
                                        return;
                                    }
                                    let count = serde_json::from_str::<Vec<serde_json::Value>>(
                                        &core.repeat_sections_json(),
                                    )
                                    .map(|sections| sections.len())
                                    .unwrap_or(0);
                                    if count == 0 || !core.clear_repeat_sections() {
                                        clear_feedback.set(Some(
                                            "No authored repeat sections to clear".to_owned(),
                                        ));
                                        return;
                                    }
                                    clear_status.set(format!("REPEAT SECTIONS CLEARED ({count})"));
                                })
                                .into(),
                        );
                    }
                    // Slur toggle (batch 496): same button and
                    // semantics as the piano-roll toolbar's.
                    {
                        let slur_core = self.core.clone();
                        let slur_notes = self.piano_notes.clone();
                        let slur_selected = self.selected_note.clone();
                        let slur_multi = self.selected_notes.clone();
                        let slur_track = self.piano_track.clone();
                        let slur_locked = self.arrange_locked.clone();
                        let slur_feedback = self.transport_feedback.clone();
                        let slur_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new("SLUR")
                                .small()
                                .secondary()
                                .tooltip("Toggle a slur over the selected note(s) on this track (one undo entry)")
                                .action_id("notation.toggle_slur")
                                .on_press(move |_| {
                                    let Some(core) = &slur_core else { return };
                                    crate::ameui::shell::draw_piano::toggle_slur_on_selected_notes(
                                        core,
                                        &slur_notes,
                                        &slur_selected,
                                        &slur_multi,
                                        &slur_track,
                                        &slur_locked,
                                        &slur_feedback,
                                        &slur_status,
                                    );
                                })
                                .into(),
                        );
                    }
                    // Hairpin toggles (batch 498): same buttons and
                    // semantics as the piano-roll toolbar's.
                    for (label, action, crescendo) in [
                        ("CRESC", "notation.toggle_cresc", true),
                        ("DECRESC", "notation.toggle_decresc", false),
                    ] {
                        let hairpin_core = self.core.clone();
                        let hairpin_notes = self.piano_notes.clone();
                        let hairpin_selected = self.selected_note.clone();
                        let hairpin_multi = self.selected_notes.clone();
                        let hairpin_track = self.piano_track.clone();
                        let hairpin_locked = self.arrange_locked.clone();
                        let hairpin_feedback = self.transport_feedback.clone();
                        let hairpin_status = self.status.clone();
                        let direction = if crescendo {
                            "crescendo"
                        } else {
                            "decrescendo"
                        };
                        notation_voice_views.push(
                            ButtonView::new(label)
                                .small()
                                .secondary()
                                .tooltip(&format!(
                                    "Toggle a {direction} hairpin over the selected notes on this track (one undo entry)"
                                ))
                                .action_id(action)
                                .on_press(move |_| {
                                    let Some(core) = &hairpin_core else { return };
                                    crate::ameui::shell::draw_piano::toggle_hairpin_on_selected_notes(
                                        core,
                                        &hairpin_notes,
                                        &hairpin_selected,
                                        &hairpin_multi,
                                        &hairpin_track,
                                        &hairpin_locked,
                                        &hairpin_feedback,
                                        &hairpin_status,
                                        crescendo,
                                    );
                                })
                                .into(),
                        );
                    }
                    // Breath-mark toggle (batch 499): same button
                    // and semantics as the piano-roll toolbar's.
                    {
                        let breath_core = self.core.clone();
                        let breath_notes = self.piano_notes.clone();
                        let breath_selected = self.selected_note.clone();
                        let breath_multi = self.selected_notes.clone();
                        let breath_track = self.piano_track.clone();
                        let breath_locked = self.arrange_locked.clone();
                        let breath_feedback = self.transport_feedback.clone();
                        let breath_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new("BREATH")
                                .small()
                                .secondary()
                                .tooltip("Mark the selected note(s) on this track with breath marks (press again to clear; one undo entry)")
                                .action_id("notation.toggle_breath")
                                .on_press(move |_| {
                                    let Some(core) = &breath_core else { return };
                                    crate::ameui::shell::draw_piano::toggle_breath_on_selected_notes(
                                        core,
                                        &breath_notes,
                                        &breath_selected,
                                        &breath_multi,
                                        &breath_track,
                                        &breath_locked,
                                        &breath_feedback,
                                        &breath_status,
                                    );
                                })
                                .into(),
                        );
                    }
                    // Ottava toggles (batch 502): same buttons and
                    // semantics as the piano-roll toolbar's.
                    for (label, action, above) in [
                        ("8VA", "notation.toggle_8va", true),
                        ("8VB", "notation.toggle_8vb", false),
                    ] {
                        let ottava_core = self.core.clone();
                        let ottava_notes = self.piano_notes.clone();
                        let ottava_selected = self.selected_note.clone();
                        let ottava_multi = self.selected_notes.clone();
                        let ottava_track = self.piano_track.clone();
                        let ottava_locked = self.arrange_locked.clone();
                        let ottava_feedback = self.transport_feedback.clone();
                        let ottava_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new(label)
                                .small()
                                .secondary()
                                .tooltip(&format!(
                                    "Toggle an {} ottava display span over the selected notes on this track (one undo entry)",
                                    label.to_lowercase()
                                ))
                                .action_id(action)
                                .on_press(move |_| {
                                    let Some(core) = &ottava_core else { return };
                                    crate::ameui::shell::draw_piano::toggle_ottava_on_selected_notes(
                                        core,
                                        &ottava_notes,
                                        &ottava_selected,
                                        &ottava_multi,
                                        &ottava_track,
                                        &ottava_locked,
                                        &ottava_feedback,
                                        &ottava_status,
                                        above,
                                    );
                                })
                                .into(),
                        );
                    }
                    // Ornament cycler (batch 511): same button and
                    // semantics as the piano-roll toolbar's.
                    {
                        let ornament_core = self.core.clone();
                        let ornament_notes = self.piano_notes.clone();
                        let ornament_selected = self.selected_note.clone();
                        let ornament_multi = self.selected_notes.clone();
                        let ornament_track = self.piano_track.clone();
                        let ornament_locked = self.arrange_locked.clone();
                        let ornament_feedback = self.transport_feedback.clone();
                        let ornament_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new("ORNAMENT")
                                .small()
                                .secondary()
                                .tooltip("Cycle the ornament on the selected note(s) on this track: none, trill, turn, inverted turn, mordent, inverted mordent (one undo entry)")
                                .action_id("notation.cycle_ornament")
                                .on_press(move |_| {
                                    let Some(core) = &ornament_core else { return };
                                    crate::ameui::shell::draw_piano::cycle_ornament_on_selected_notes(
                                        core,
                                        &ornament_notes,
                                        &ornament_selected,
                                        &ornament_multi,
                                        &ornament_track,
                                        &ornament_locked,
                                        &ornament_feedback,
                                        &ornament_status,
                                    );
                                })
                                .into(),
                        );
                    }
                    // Arpeggio toggle (batch 514): same button and
                    // semantics as the piano-roll toolbar's.
                    {
                        let arpeggio_core = self.core.clone();
                        let arpeggio_notes = self.piano_notes.clone();
                        let arpeggio_selected = self.selected_note.clone();
                        let arpeggio_multi = self.selected_notes.clone();
                        let arpeggio_track = self.piano_track.clone();
                        let arpeggio_locked = self.arrange_locked.clone();
                        let arpeggio_feedback = self.transport_feedback.clone();
                        let arpeggio_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new("ARPEGGIO")
                                .small()
                                .secondary()
                                .tooltip("Mark the selected note(s) on this track with an arpeggio line (press again to clear; one undo entry)")
                                .action_id("notation.toggle_arpeggio")
                                .on_press(move |_| {
                                    let Some(core) = &arpeggio_core else { return };
                                    crate::ameui::shell::draw_piano::toggle_arpeggio_on_selected_notes(
                                        core,
                                        &arpeggio_notes,
                                        &arpeggio_selected,
                                        &arpeggio_multi,
                                        &arpeggio_track,
                                        &arpeggio_locked,
                                        &arpeggio_feedback,
                                        &arpeggio_status,
                                    );
                                })
                                .into(),
                        );
                    }
                    // Tremolo cycler (batch 516): same button and
                    // semantics as the piano-roll toolbar's.
                    {
                        let tremolo_core = self.core.clone();
                        let tremolo_notes = self.piano_notes.clone();
                        let tremolo_selected = self.selected_note.clone();
                        let tremolo_multi = self.selected_notes.clone();
                        let tremolo_track = self.piano_track.clone();
                        let tremolo_locked = self.arrange_locked.clone();
                        let tremolo_feedback = self.transport_feedback.clone();
                        let tremolo_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new("TREMOLO")
                                .small()
                                .secondary()
                                .tooltip("Cycle the tremolo slashes on the selected note(s) on this track: none, 1, 2, 3 (one undo entry)")
                                .action_id("notation.cycle_tremolo")
                                .on_press(move |_| {
                                    let Some(core) = &tremolo_core else { return };
                                    crate::ameui::shell::draw_piano::cycle_tremolo_on_selected_notes(
                                        core,
                                        &tremolo_notes,
                                        &tremolo_selected,
                                        &tremolo_multi,
                                        &tremolo_track,
                                        &tremolo_locked,
                                        &tremolo_feedback,
                                        &tremolo_status,
                                    );
                                })
                                .into(),
                        );
                    }
                    // Glissando toggle (batch 517): same button
                    // and semantics as the piano-roll toolbar's.
                    {
                        let gliss_core = self.core.clone();
                        let gliss_notes = self.piano_notes.clone();
                        let gliss_selected = self.selected_note.clone();
                        let gliss_multi = self.selected_notes.clone();
                        let gliss_track = self.piano_track.clone();
                        let gliss_locked = self.arrange_locked.clone();
                        let gliss_feedback = self.transport_feedback.clone();
                        let gliss_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new("GLISS")
                                .small()
                                .secondary()
                                .tooltip("Toggle a glissando from the first to the last selected note on this track (one undo entry)")
                                .action_id("notation.toggle_gliss")
                                .on_press(move |_| {
                                    let Some(core) = &gliss_core else { return };
                                    crate::ameui::shell::draw_piano::toggle_gliss_on_selected_notes(
                                        core,
                                        &gliss_notes,
                                        &gliss_selected,
                                        &gliss_multi,
                                        &gliss_track,
                                        &gliss_locked,
                                        &gliss_feedback,
                                        &gliss_status,
                                    );
                                })
                                .into(),
                        );
                    }
                    // Cue toggle (batch 518): same button and
                    // semantics as the piano-roll toolbar's.
                    {
                        let cue_core = self.core.clone();
                        let cue_notes = self.piano_notes.clone();
                        let cue_selected = self.selected_note.clone();
                        let cue_multi = self.selected_notes.clone();
                        let cue_track = self.piano_track.clone();
                        let cue_locked = self.arrange_locked.clone();
                        let cue_feedback = self.transport_feedback.clone();
                        let cue_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new("CUE")
                                .small()
                                .secondary()
                                .tooltip("Mark the selected note(s) on this track as cue notes (smaller heads; press again to clear; one undo entry)")
                                .action_id("notation.toggle_cue")
                                .on_press(move |_| {
                                    let Some(core) = &cue_core else { return };
                                    crate::ameui::shell::draw_piano::toggle_cue_on_selected_notes(
                                        core,
                                        &cue_notes,
                                        &cue_selected,
                                        &cue_multi,
                                        &cue_track,
                                        &cue_locked,
                                        &cue_feedback,
                                        &cue_status,
                                    );
                                })
                                .into(),
                        );
                    }
                    // Harmonic toggle (batch 519): same button and
                    // semantics as the piano-roll toolbar's.
                    {
                        let harmonic_core = self.core.clone();
                        let harmonic_notes = self.piano_notes.clone();
                        let harmonic_selected = self.selected_note.clone();
                        let harmonic_multi = self.selected_notes.clone();
                        let harmonic_track = self.piano_track.clone();
                        let harmonic_locked = self.arrange_locked.clone();
                        let harmonic_feedback = self.transport_feedback.clone();
                        let harmonic_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new("HARMONIC")
                                .small()
                                .secondary()
                                .tooltip("Mark the selected note(s) on this track as harmonic (diamond heads; press again to clear; one undo entry)")
                                .action_id("notation.toggle_harmonic")
                                .on_press(move |_| {
                                    let Some(core) = &harmonic_core else { return };
                                    crate::ameui::shell::draw_piano::toggle_harmonic_on_selected_notes(
                                        core,
                                        &harmonic_notes,
                                        &harmonic_selected,
                                        &harmonic_multi,
                                        &harmonic_track,
                                        &harmonic_locked,
                                        &harmonic_feedback,
                                        &harmonic_status,
                                    );
                                })
                                .into(),
                        );
                    }
                    // Fingering cycler (batch 522): same button
                    // and semantics as the piano-roll toolbar's.
                    {
                        let fingering_core = self.core.clone();
                        let fingering_notes = self.piano_notes.clone();
                        let fingering_selected = self.selected_note.clone();
                        let fingering_multi = self.selected_notes.clone();
                        let fingering_track = self.piano_track.clone();
                        let fingering_locked = self.arrange_locked.clone();
                        let fingering_feedback = self.transport_feedback.clone();
                        let fingering_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new("FINGERING")
                                .small()
                                .secondary()
                                .tooltip("Cycle the fingering digit on the selected note(s) on this track: none, 1, 2, 3, 4, 5 (one undo entry)")
                                .action_id("notation.cycle_fingering")
                                .on_press(move |_| {
                                    let Some(core) = &fingering_core else { return };
                                    crate::ameui::shell::draw_piano::cycle_fingering_on_selected_notes(
                                        core,
                                        &fingering_notes,
                                        &fingering_selected,
                                        &fingering_multi,
                                        &fingering_track,
                                        &fingering_locked,
                                        &fingering_feedback,
                                        &fingering_status,
                                    );
                                })
                                .into(),
                        );
                    }
                    // Let-ring toggle (batch 526): same button and
                    // semantics as the piano-roll toolbar's.
                    {
                        let let_ring_core = self.core.clone();
                        let let_ring_notes = self.piano_notes.clone();
                        let let_ring_selected = self.selected_note.clone();
                        let let_ring_multi = self.selected_notes.clone();
                        let let_ring_track = self.piano_track.clone();
                        let let_ring_locked = self.arrange_locked.clone();
                        let let_ring_feedback = self.transport_feedback.clone();
                        let let_ring_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new("LET RING")
                                .small()
                                .secondary()
                                .tooltip("Mark the selected note(s) on this track with laissez-vibrer arcs (press again to clear; one undo entry)")
                                .action_id("notation.toggle_let_ring")
                                .on_press(move |_| {
                                    let Some(core) = &let_ring_core else { return };
                                    crate::ameui::shell::draw_piano::toggle_let_ring_on_selected_notes(
                                        core,
                                        &let_ring_notes,
                                        &let_ring_selected,
                                        &let_ring_multi,
                                        &let_ring_track,
                                        &let_ring_locked,
                                        &let_ring_feedback,
                                        &let_ring_status,
                                    );
                                })
                                .into(),
                        );
                    }
                    // Slash-head toggle (batch 531): same button
                    // and semantics as the piano-roll toolbar's.
                    {
                        let slash_core = self.core.clone();
                        let slash_notes = self.piano_notes.clone();
                        let slash_selected = self.selected_note.clone();
                        let slash_multi = self.selected_notes.clone();
                        let slash_track = self.piano_track.clone();
                        let slash_locked = self.arrange_locked.clone();
                        let slash_feedback = self.transport_feedback.clone();
                        let slash_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new("SLASH")
                                .small()
                                .secondary()
                                .tooltip("Mark the selected note(s) on this track with slash heads (press again to clear; one undo entry)")
                                .action_id("notation.toggle_slash_head")
                                .on_press(move |_| {
                                    let Some(core) = &slash_core else { return };
                                    crate::ameui::shell::draw_piano::toggle_slash_head_on_selected_notes(
                                        core,
                                        &slash_notes,
                                        &slash_selected,
                                        &slash_multi,
                                        &slash_track,
                                        &slash_locked,
                                        &slash_feedback,
                                        &slash_status,
                                    );
                                })
                                .into(),
                        );
                    }
                    // String-number cycler (batch 532): same
                    // button and semantics as the piano-roll
                    // toolbar's.
                    {
                        let string_core = self.core.clone();
                        let string_notes = self.piano_notes.clone();
                        let string_selected = self.selected_note.clone();
                        let string_multi = self.selected_notes.clone();
                        let string_track = self.piano_track.clone();
                        let string_locked = self.arrange_locked.clone();
                        let string_feedback = self.transport_feedback.clone();
                        let string_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new("STRING")
                                .small()
                                .secondary()
                                .tooltip("Cycle the string number on the selected note(s) on this track: none, 1, 2, 3, 4, 5, 6 (one undo entry)")
                                .action_id("notation.cycle_string_number")
                                .on_press(move |_| {
                                    let Some(core) = &string_core else { return };
                                    crate::ameui::shell::draw_piano::cycle_string_number_on_selected_notes(
                                        core,
                                        &string_notes,
                                        &string_selected,
                                        &string_multi,
                                        &string_track,
                                        &string_locked,
                                        &string_feedback,
                                        &string_status,
                                    );
                                })
                                .into(),
                        );
                    }
                    // Parenthesized toggle (batch 533): same
                    // button and semantics as the piano-roll
                    // toolbar's.
                    {
                        let paren_core = self.core.clone();
                        let paren_notes = self.piano_notes.clone();
                        let paren_selected = self.selected_note.clone();
                        let paren_multi = self.selected_notes.clone();
                        let paren_track = self.piano_track.clone();
                        let paren_locked = self.arrange_locked.clone();
                        let paren_feedback = self.transport_feedback.clone();
                        let paren_status = self.status.clone();
                        notation_voice_views.push(
                            ButtonView::new("PAREN")
                                .small()
                                .secondary()
                                .tooltip("Mark the selected note(s) on this track as parenthesized (press again to clear; one undo entry)")
                                .action_id("notation.toggle_parenthesized")
                                .on_press(move |_| {
                                    let Some(core) = &paren_core else { return };
                                    crate::ameui::shell::draw_piano::toggle_parenthesized_on_selected_notes(
                                        core,
                                        &paren_notes,
                                        &paren_selected,
                                        &paren_multi,
                                        &paren_track,
                                        &paren_locked,
                                        &paren_feedback,
                                        &paren_status,
                                    );
                                })
                                .into(),
                        );
                    }
                    let score_export_status = self.status.clone();
                    let score_export_slot = self.pending_score_export.clone();
                    let score_export_open = self.score_export_dialog_open.clone();
                    let score_export_project_open = self.save_dialog_open.clone();
                    let score_export_png_pdf = self.score_export_pdf.clone();
                    let score_export_png_all = self.score_export_all_pages.clone();
                    let score_export_png_vec = self.score_export_vector.clone();
                    let score_export_button = ButtonView::new("PNG")
                        .small()
                        .secondary()
                        .tooltip("Export the current notation window as a PNG image")
                        .action_id("notation.export_png")
                        .on_press(move |_| {
                            if score_export_open.get() || score_export_project_open.get() {
                                score_export_status
                                    .set("SCORE EXPORT: ANOTHER FILE DIALOG IS OPEN".to_owned());
                                return;
                            }
                            score_export_open.set(true);
                            score_export_png_pdf.set(false);
                            score_export_png_all.set(false);
                            score_export_png_vec.set(false);
                            let dialog = ame_ui::platform::NativeFileDialog::new()
                                .set_file_name("score.png")
                                .add_filter("PNG image", &["png"]);
                            crate::ameui::store_dialog_handle(
                                &score_export_slot,
                                dialog.save_file_handle(),
                            );
                            score_export_status.set("CHOOSE SCORE PNG DESTINATION".to_owned());
                        });
                    let score_pdf_export_status = self.status.clone();
                    let score_pdf_export_slot = self.pending_score_export.clone();
                    let score_pdf_export_open = self.score_export_dialog_open.clone();
                    let score_pdf_export_project_open = self.save_dialog_open.clone();
                    let score_pdf_export_pdf = self.score_export_pdf.clone();
                    let score_pdf_export_all = self.score_export_all_pages.clone();
                    let score_pdf_export_vec = self.score_export_vector.clone();
                    let score_pdf_export_button =
                        ButtonView::new("PDF")
                            .small()
                            .secondary()
                            .tooltip(
                                "Export the current notation window as a printable PDF (raster image, 3x)",
                            )
                            .action_id("notation.export_pdf")
                            .on_press(move |_| {
                                if score_pdf_export_open.get()
                                    || score_pdf_export_project_open.get()
                                {
                                    score_pdf_export_status.set(
                                        "SCORE EXPORT: ANOTHER FILE DIALOG IS OPEN"
                                            .to_owned(),
                                    );
                                    return;
                                }
                                score_pdf_export_open.set(true);
                                score_pdf_export_pdf.set(true);
                                score_pdf_export_all.set(false);
                                score_pdf_export_vec.set(false);
                                let dialog =
                                    ame_ui::platform::NativeFileDialog::new()
                                        .set_file_name("score.pdf")
                                        .add_filter("PDF document", &["pdf"]);
                                crate::ameui::store_dialog_handle(
                                    &score_pdf_export_slot,
                                    dialog.save_file_handle(),
                                );
                                score_pdf_export_status
                                    .set("CHOOSE SCORE PDF DESTINATION".to_owned());
                            });
                    let score_all_status = self.status.clone();
                    let score_all_slot = self.pending_score_export.clone();
                    let score_all_open = self.score_export_dialog_open.clone();
                    let score_all_project_open = self.save_dialog_open.clone();
                    let score_all_pdf = self.score_export_pdf.clone();
                    let score_all_pages = self.score_export_all_pages.clone();
                    let score_all_vec = self.score_export_vector.clone();
                    let score_all_button =
                        ButtonView::new("PDF ALL")
                            .small()
                            .secondary()
                            .tooltip(
                                "Export the whole score as a multi-page PDF (one window-span page at a time, raster images, 3x)",
                            )
                            .action_id("notation.export_pdf_all")
                            .on_press(move |_| {
                                if score_all_open.get() || score_all_project_open.get() {
                                    score_all_status.set(
                                        "SCORE EXPORT: ANOTHER FILE DIALOG IS OPEN"
                                            .to_owned(),
                                    );
                                    return;
                                }
                                score_all_open.set(true);
                                score_all_pdf.set(true);
                                score_all_pages.set(true);
                                score_all_vec.set(false);
                                let dialog =
                                    ame_ui::platform::NativeFileDialog::new()
                                        .set_file_name("score.pdf")
                                        .add_filter("PDF document", &["pdf"]);
                                crate::ameui::store_dialog_handle(
                                    &score_all_slot,
                                    dialog.save_file_handle(),
                                );
                                score_all_status
                                    .set("CHOOSE SCORE PDF DESTINATION".to_owned());
                            });
                    let score_vec_status = self.status.clone();
                    let score_vec_slot = self.pending_score_export.clone();
                    let score_vec_open = self.score_export_dialog_open.clone();
                    let score_vec_project_open = self.save_dialog_open.clone();
                    let score_vec_pdf = self.score_export_pdf.clone();
                    let score_vec_all = self.score_export_all_pages.clone();
                    let score_vec_vector = self.score_export_vector.clone();
                    let score_vec_button =
                        ButtonView::new("PDF VEC")
                            .small()
                            .secondary()
                            .tooltip(
                                "Export the current notation window as a vector PDF (geometry + traced text outlines)",
                            )
                            .action_id("notation.export_pdf_vector")
                            .on_press(move |_| {
                                if score_vec_open.get() || score_vec_project_open.get() {
                                    score_vec_status.set(
                                        "SCORE EXPORT: ANOTHER FILE DIALOG IS OPEN"
                                            .to_owned(),
                                    );
                                    return;
                                }
                                score_vec_open.set(true);
                                score_vec_pdf.set(true);
                                score_vec_all.set(false);
                                score_vec_vector.set(true);
                                let dialog =
                                    ame_ui::platform::NativeFileDialog::new()
                                        .set_file_name("score-vector.pdf")
                                        .add_filter("PDF document", &["pdf"]);
                                crate::ameui::store_dialog_handle(
                                    &score_vec_slot,
                                    dialog.save_file_handle(),
                                );
                                score_vec_status
                                    .set("CHOOSE SCORE PDF DESTINATION".to_owned());
                            });
                    let score_vecall_status = self.status.clone();
                    let score_vecall_slot = self.pending_score_export.clone();
                    let score_vecall_open = self.score_export_dialog_open.clone();
                    let score_vecall_project_open = self.save_dialog_open.clone();
                    let score_vecall_pdf = self.score_export_pdf.clone();
                    let score_vecall_pages = self.score_export_all_pages.clone();
                    let score_vecall_vector = self.score_export_vector.clone();
                    let score_vecall_button =
                        ButtonView::new("VEC ALL")
                            .small()
                            .secondary()
                            .tooltip(
                                "Export the whole score as a multi-page vector PDF (geometry + traced text outlines)",
                            )
                            .action_id("notation.export_pdf_vector_all")
                            .on_press(move |_| {
                                if score_vecall_open.get() || score_vecall_project_open.get() {
                                    score_vecall_status.set(
                                        "SCORE EXPORT: ANOTHER FILE DIALOG IS OPEN"
                                            .to_owned(),
                                    );
                                    return;
                                }
                                score_vecall_open.set(true);
                                score_vecall_pdf.set(true);
                                score_vecall_pages.set(true);
                                score_vecall_vector.set(true);
                                let dialog =
                                    ame_ui::platform::NativeFileDialog::new()
                                        .set_file_name("score-vector-all.pdf")
                                        .add_filter("PDF document", &["pdf"]);
                                crate::ameui::store_dialog_handle(
                                    &score_vecall_slot,
                                    dialog.save_file_handle(),
                                );
                                score_vecall_status
                                    .set("CHOOSE SCORE PDF DESTINATION".to_owned());
                            });
                    let paper_status = self.status.clone();
                    let paper_button = ButtonView::new(
                        crate::ameui::shell::draw_notation::notation_pdf_paper_label(
                            crate::ameui::shell::draw_notation::notation_view_snapshot()
                                .pdf_paper,
                        ),
                    )
                    .small()
                    .secondary()
                    .tooltip(
                        "Score PDF paper size (click to cycle A4 landscape / A4 portrait / Letter landscape)",
                    )
                    .action_id("notation.pdf_paper_cycle")
                    .on_press(move |_| {
                        let index =
                            crate::ameui::shell::draw_notation::notation_view_cycle_pdf_paper();
                        paper_status.set(format!(
                            "SCORE PDF PAPER: {}",
                            crate::ameui::shell::draw_notation::notation_pdf_paper_label(index)
                        ));
                    });
                    page_views.push(View::Card(vec![View::VStack(vec![
                        View::HStack(vec![
                            icon("note"),
                            View::Text("MIDI NOTATION".to_owned()),
                            View::Caption("EDITABLE".to_owned()),
                            View::Spacer,
                            scroll_left.into(),
                            scroll_right.into(),
                            follow_button,
                            zoom_button.into(),
                            key_caption,
                            View::HStack(key_buttons),
                            View::HStack(notation_voice_views),
                        ]),
                        // Batch 540: exports ride their own row —
                        // the crowded notation header ellipsizes
                        // trailing buttons to unreadable stubs.
                        View::HStack(vec![
                            View::Spacer,
                            View::from(paper_button).frame(Some(84), Some(30)),
                            View::from(score_export_button).frame(Some(84), Some(30)),
                            View::from(score_pdf_export_button).frame(Some(84), Some(30)),
                            View::from(score_all_button).frame(Some(96), Some(30)),
                            View::from(score_vec_button).frame(Some(96), Some(30)),
                            View::from(score_vecall_button).frame(Some(96), Some(30)),
                        ]),
                        View::canvas("notation").frame(None, Some(260)),
                    ])]));
                }
            }
            "AUDIO" => {
                page_views.extend([
                    waveform_card,
                    audio_edit_card,
                    flex_card,
                    spatial_card,
                    comping_card,
                ]);
                page_views.push(self.recording_recovery_card());
                page_views.push(openutau_card);
            }
            "PLUGINS" => {
                if let Some(plugin_strip) = plugin_strip {
                    page_views.push(View::HStack(vec![synth_card.grow(1), plugin_strip.grow(1)]));
                } else {
                    page_views.push(synth_card);
                }
                page_views.push(plugin_manager_card);
                page_views.push(track_presets_card);
            }
            "MASTER" => {
                page_views.push(View::HStack(vec![
                    panel_toggle(
                        "SPECTRUM",
                        "spectrum",
                        "spectrum.toggle",
                        self.show_spectrum.get(),
                        self.show_spectrum.clone(),
                    ),
                    panel_toggle(
                        "CONTROL ROOM",
                        "headphones",
                        "control_room.toggle",
                        self.show_control_room.get(),
                        self.show_control_room.clone(),
                    ),
                    panel_toggle(
                        "VCA",
                        "audio",
                        "vca.toggle",
                        self.show_vca.get(),
                        self.show_vca.clone(),
                    ),
                    panel_toggle(
                        "SNAPSHOTS",
                        "save",
                        "mixer_snapshots.toggle",
                        self.show_snapshots.get(),
                        self.show_snapshots.clone(),
                    ),
                ]));
                page_views.push(master_card);
                if self.show_spectrum.get() {
                    let panel_height = viewport_height.saturating_sub(360).max(280);
                    let chart_height = panel_height.saturating_sub(82).max(180);
                    let chart_width = content_width.saturating_sub(40).max(640);
                    let grid = View::Svg {
                        source: include_str!("../../resources/mixer/spectrum_grid.svg").to_owned(),
                        width: chart_width,
                        height: chart_height,
                        fit: ame_ui::view::ImageFit::Fill,
                        primary: None,
                        secondary: None,
                    };
                    let spectrum = View::Positioned {
                        top: Some(0),
                        right: Some(0),
                        bottom: Some(26),
                        left: Some(0),
                        child: Box::new(View::canvas("spectrum")),
                    };
                    let chart = View::ZStack(vec![grid, spectrum])
                        .frame(Some(chart_width), Some(chart_height));
                    let frequency_labels = [
                        "20 Hz", "50", "100", "200", "500", "1k", "2k", "5k", "10k", "20k Hz",
                    ]
                    .into_iter()
                    .map(|label| {
                        View::Center(vec![View::Text(label.to_owned()).font_size(10)])
                            .frame(Some(chart_width / 10), Some(18))
                    })
                    .collect::<Vec<_>>();
                    let panel = frosted_frame(
                        vec![View::VStack(vec![
                            View::HStack(vec![
                                icon("spectrum"),
                                View::Text("SPECTRUM ANALYZER".to_owned()),
                            ]),
                            chart,
                            View::Stack {
                                axis: ame_ui::view::StackAxis::Horizontal,
                                spacing: 0,
                                children: frequency_labels,
                            },
                        ])],
                        "#171522E8",
                        "#4B4465",
                        16.0,
                        10,
                        8,
                        18,
                    )
                    .frame(None, Some(panel_height));
                    page_views.push(panel);
                }
                if self.show_vca.get() {
                    page_views.push(self.vca_card_view());
                }
                if self.show_snapshots.get() {
                    page_views.push(self.mixer_snapshots_card_view());
                }
                if self.show_control_room.get() {
                    page_views.push(control_room_card);
                }
            }
            "PROJECT" => {
                page_views.push(View::HStack(vec![
                    panel_toggle(
                        "SYSTEMS",
                        "cpu",
                        "diagnostics.toggle",
                        self.show_diagnostics.get(),
                        self.show_diagnostics.clone(),
                    ),
                    panel_toggle(
                        "MOUFU HUB",
                        "plugin",
                        "moufu.toggle",
                        self.show_moufu.get(),
                        self.show_moufu.clone(),
                    ),
                ]));
                page_views.extend([
                    export_card,
                    self.recording_recovery_card(),
                    View::grid(2, 12, vec![tempo_card, markers_card]),
                    View::grid(2, 12, vec![audio_card, video_card]),
                    stacks_card,
                ]);
                page_views.push(self.backup_recovery_card_view());
                if self.show_diagnostics.get() {
                    page_views.push(diagnostics_card);
                }
                if self.show_moufu.get() {
                    page_views.push(moufu_card);
                }
                if self.show_video.get() {
                    page_views.push(View::canvas("video").frame(None, Some(220)));
                }
                // Trailing on the page, after every pre-existing PROJECT
                // sibling: appending here keeps the retained-layout
                // slot paths of the cards above untouched.
                page_views.push(history_card);
                page_views.push(pool_card);
                page_views.push(versions_card);
            }
            _ => {
                // ARRANGE is composed into the full editing desk below,
                // alongside the browser, inspector and mixer dock.
            }
        }
        let tracks = self.tracks.get();
        // Plugin parameter strip for the selected plugin of the selected
        // track (normalized 0..1 sliders, as in the plugin UI).
        if let Some(core) = &self.core {
            let params_track = tracks
                .iter()
                .find(|track| active_screen == "PLUGINS" && track.id == self.piano_track.get());
            if let Some(track) = params_track {
                let params_track_id = track.id;
                let plugin_count = track.plugin_types.len() as u32;
                if plugin_count > 0 {
                    let plugin_index = self.selected_plugin.get().min(plugin_count - 1);
                    let mut parameters =
                        core.get_plugin_parameter_controls(params_track_id, plugin_index);
                    if !parameters.is_empty() {
                        for parameter in &mut parameters {
                            if parameter.name.trim().is_empty() {
                                parameter.name = format!("Parameter {}", parameter.id);
                            }
                        }
                        let query = self.plugin_parameter_query.get();
                        let needle = query.trim().to_lowercase();
                        if !needle.is_empty() {
                            parameters.retain(|parameter| {
                                parameter.name.to_lowercase().contains(&needle)
                            });
                        }
                        let count = parameters.len();
                        const PARAMETERS_PER_PAGE: usize = 20;
                        let last_page = count.saturating_sub(1) / PARAMETERS_PER_PAGE;
                        let page = self
                            .plugin_parameter_page
                            .get()
                            .filter(|&(track, insert, _)| {
                                track == params_track_id && insert == plugin_index
                            })
                            .map_or(0, |(_, _, page)| page.min(last_page));
                        let first = page * PARAMETERS_PER_PAGE;
                        let end = (first + PARAMETERS_PER_PAGE).min(count);
                        let param_locked = self.arrange_locked.get();
                        let param_title = format!(
                            "PARAMETERS · {}",
                            plugin_name(
                                track.plugin_types[plugin_index as usize],
                                plugin_index as usize
                            )
                        );
                        let mut param_rows: Vec<View> = Vec::new();
                        let param_feedback = self.transport_feedback.clone();
                        for parameter in &parameters[first..end] {
                            let parameter_id = parameter.id;
                            let label = parameter.name.clone();
                            if parameter.read_only {
                                param_rows.push(View::Caption(format!("{label} · Read only")));
                                continue;
                            }
                            let value = core
                                .get_plugin_parameter(params_track_id, plugin_index, parameter_id)
                                .clamp(0.0, 1.0);
                            let is_eq = track.plugin_types[plugin_index as usize]
                                == hirari_core_bridge::internal_plugin_catalog::PARAMETRIC_EQ_PLUGIN_TYPE;
                            let is_eq_toggle = is_eq && matches!(parameter_id, 0 | 18);
                            let label = if is_eq {
                                let raw =
                                    hirari_core_bridge::parametric_eq::from_normalized_parameter(
                                        parameter_id as usize,
                                        value,
                                    )
                                    .unwrap_or_default();
                                match parameter_id {
                                    1 | 3 | 7 | 11 | 15 | 19 => {
                                        format!("{label} · {raw:.0} Hz")
                                    }
                                    4 | 8 | 12 | 16 => format!("{label} · {raw:+.1} dB"),
                                    5 | 9 | 13 | 17 => format!("{label} · Q {raw:.2}"),
                                    _ => label,
                                }
                            } else {
                                label
                            };
                            let param_core = self.core.clone();
                            let param_feedback = param_feedback.clone();
                            let action_id = format!("plugin.param.{plugin_index}.{parameter_id}");
                            if is_eq_toggle {
                                let checkbox = CheckboxView::new(label, value >= 0.5)
                                    .action_id(action_id)
                                    .disabled(param_locked)
                                    .on_toggle(move |enabled| {
                                        if !param_locked {
                                            if let Some(core) = &param_core {
                                                let report = param_feedback.clone();
                                                engine_checked(
                                                    core.set_plugin_parameter(
                                                        params_track_id,
                                                        plugin_index,
                                                        parameter_id,
                                                        if enabled { 1.0 } else { 0.0 },
                                                    ),
                                                    "Plugin parameter",
                                                    move |msg| report.set(Some(msg)),
                                                );
                                            }
                                        }
                                    });
                                param_rows.push(checkbox.into());
                            } else if is_eq
                                && hirari_core_bridge::parametric_eq::is_band_type_parameter(
                                    parameter_id as usize,
                                )
                            {
                                let selected_type = (value * 3.0).round() as u32;
                                let selector = SelectView::new(
                                    selected_type.to_string(),
                                    [
                                        SelectOption::new("0", "Peak"),
                                        SelectOption::new("1", "Low Shelf"),
                                        SelectOption::new("2", "High Shelf"),
                                        SelectOption::new("3", "Notch"),
                                    ],
                                )
                                .action_id(action_id)
                                .disabled(param_locked)
                                .on_change(move |selected| {
                                    if param_locked {
                                        return;
                                    }
                                    let Ok(selected) = selected.parse::<u32>() else {
                                        return;
                                    };
                                    if selected <= 3 {
                                        if let Some(core) = &param_core {
                                            let report = param_feedback.clone();
                                            engine_checked(
                                                core.set_plugin_parameter(
                                                    params_track_id,
                                                    plugin_index,
                                                    parameter_id,
                                                    selected as f32 / 3.0,
                                                ),
                                                "Plugin parameter",
                                                move |msg| report.set(Some(msg)),
                                            );
                                        }
                                    }
                                });
                                param_rows.push(View::HStack(vec![
                                    View::Caption(label),
                                    selector.into(),
                                ]));
                            } else {
                                let slider = SliderView::new(value, 0.0, 1.0)
                                    .action_id(action_id)
                                    .disabled(param_locked)
                                    .on_change(move |new_value| {
                                        if param_locked {
                                            return;
                                        }
                                        if let Some(core) = &param_core {
                                            let report = param_feedback.clone();
                                            engine_checked(
                                                core.set_plugin_parameter(
                                                    params_track_id,
                                                    plugin_index,
                                                    parameter_id,
                                                    new_value.clamp(0.0, 1.0),
                                                ),
                                                "Plugin parameter",
                                                move |msg| {
                                                    if report.get().as_deref() != Some(msg.as_str())
                                                    {
                                                        report.set(Some(msg));
                                                    }
                                                },
                                            );
                                        }
                                    });
                                param_rows
                                    .push(View::HStack(vec![View::Caption(label), slider.into()]));
                            }
                        }
                        // Preset save/load for this plugin
                        // on_save_preset/on_load_preset via native dialogs).
                        let preset_pending = self.pending_preset.clone();
                        let preset_busy = pending_preset_pending(&preset_pending);
                        let preset_track = params_track_id;
                        let preset_plugin = plugin_index;
                        let mut preset_buttons = Vec::new();
                        for (label, is_save) in [("SAVE PRESET", true), ("LOAD PRESET", false)] {
                            let pending = preset_pending.clone();
                            let preset_button = ButtonView::new(label)
                                .action_id(format!(
                                    "plugin.preset.{}",
                                    if is_save { "save" } else { "load" }
                                ))
                                .secondary()
                                .disabled(preset_busy)
                                .on_press(move |_| {
                                    if pending_preset_pending(&pending) {
                                        return;
                                    }
                                    let dialog = ame_ui::platform::NativeFileDialog::new()
                                        .add_filter("Hirari Plugin Preset", &["aupreset"]);
                                    let handle = if is_save {
                                        dialog.save_file_handle()
                                    } else {
                                        dialog.pick_file_handle()
                                    };
                                    pending.borrow_mut().push_back((
                                        is_save,
                                        preset_track,
                                        preset_plugin,
                                        handle,
                                    ));
                                });
                            preset_buttons.push(preset_button.into());
                        }
                        let mut panel = vec![View::HStack(vec![
                            icon("tuning"),
                            View::Text(param_title),
                            View::Spacer,
                            View::HStack(preset_buttons),
                        ])];
                        let search_query = self.plugin_parameter_query.clone();
                        let search_page = self.plugin_parameter_page.clone();
                        let search = TextFieldView::new(query, "Find a parameter")
                            .change_action_id("plugin.params.search")
                            .on_change(move |value| {
                                search_query.set(value);
                                search_page.set(None);
                            });
                        panel.push(search.into());
                        if last_page > 0 {
                            let previous_page = self.plugin_parameter_page.clone();
                            let next_page = self.plugin_parameter_page.clone();
                            let previous = ButtonView::new("Previous")
                                .action_id("plugin.params.previous")
                                .secondary()
                                .disabled(page == 0)
                                .on_press(move |_| {
                                    previous_page.set(Some((
                                        params_track_id,
                                        plugin_index,
                                        page.saturating_sub(1),
                                    )));
                                });
                            let next = ButtonView::new("Next")
                                .action_id("plugin.params.next")
                                .secondary()
                                .disabled(page == last_page)
                                .on_press(move |_| {
                                    next_page.set(Some((
                                        params_track_id,
                                        plugin_index,
                                        (page + 1).min(last_page),
                                    )));
                                });
                            panel.push(View::HStack(vec![
                                View::Caption(format!("{}–{end} / {count}", first + 1)),
                                View::Spacer,
                                previous.into(),
                                next.into(),
                            ]));
                        }
                        if param_rows.is_empty() {
                            panel.push(View::Caption("No matching parameters".to_owned()));
                        } else {
                            panel.push(View::grid(2, 10, param_rows));
                        }
                        page_views.push(View::Card(vec![View::VStack(panel)]));
                    }
                }
            }
        }
        // Audio library: folder scan, search
        // filter, per-asset preview and import to the piano track.
        let library_assets = self.library_assets.get();
        let library_filter = self.library_query.get().to_lowercase();
        let scan_pending = self.pending_library.clone();
        let scan_busy = dialog_slot_pending(&scan_pending);
        let scan_save_dialog_open = self.save_dialog_open.clone();
        let scan_status = self.status.clone();
        // IMPORT queues the asset onto the piano track, so it is only
        // enabled while a track is selected — the same `piano_track`
        // state the import handler reads (its zero-track early return
        // is unreachable behind this disabled state).
        let import_target_selected = self.piano_track.get() != 0;
        let scan_button = ButtonView::new("SCAN")
            .action_id("library.scan")
            .secondary()
            // #131: the guarded on_press below is the only click
            // path; ActionInvoked delivery would re-enter the same
            // launch centrally (previously absorbed by the pending
            // guard). invoke_action/harness dispatch is unaffected.
            .press_handling(ame_ui::view::ButtonPressHandling::LocalOnly)
            .disabled(scan_busy)
            .on_press(move |_| {
                if scan_save_dialog_open.get() || dialog_slot_pending(&scan_pending) {
                    scan_status.set("LIBRARY SCAN: ANOTHER FILE DIALOG IS OPEN".to_owned());
                    return;
                }
                let dialog = ame_ui::platform::NativeFileDialog::new();
                store_dialog_handle(&scan_pending, dialog.pick_folder_handle());
            });
        let search_state = self.library_query.clone();
        let library_search = TextFieldView::new(library_filter.clone(), "Search sounds")
            .change_action_id("library.search")
            .submit_action_id("library.search")
            .on_change(move |value| {
                search_state.set(value);
            });
        let mut library_rows: Vec<(ame_ui::view::StableKey, View)> = Vec::new();
        let mut visible_library_assets = 0usize;
        for asset in library_assets.iter().filter(|asset| {
            library_filter.is_empty() || asset.name.to_lowercase().contains(&library_filter)
        }) {
            visible_library_assets += 1;
            let play_core = self.core.clone();
            let play_path = asset.path.clone();
            let play_status = self.status.clone();
            let play_name = asset.name.clone();
            let play_button = ButtonView::new("PLAY")
                .action_id(format!("library.preview.{}", asset.id))
                .secondary()
                .tooltip("Preview this sound")
                .on_press(move |_| {
                    if let Some(core) = &play_core {
                        // Async decode: the file is decoded off the UI
                        // thread and poll_engine triggers the one-shot
                        // preview when the decode completes.
                        let generation = core.preview_audio_file_async(&play_path);
                        play_status.set(format!("PREVIEWING {play_name} · GEN {generation}"));
                    }
                });
            let import_core = self.core.clone();
            let import_path = asset.path.clone();
            let import_track = self.piano_track.clone();
            let import_playhead = self.playhead_beats.clone();
            let import_status = self.status.clone();
            let import_ticket_slot = self.library_ticket.clone();
            let import_button = ButtonView::new("IMPORT")
                .action_id(format!("library.import.{}", asset.id))
                .secondary()
                .tooltip("Import into the selected track at the playhead")
                .disabled(!import_target_selected)
                .on_press(move |_| {
                    if let Some(core) = &import_core {
                        let track_id = import_track.get();
                        if track_id == 0 {
                            return;
                        }
                        let ticket = core.queue_region_import_at_beat(
                            track_id,
                            &import_path,
                            import_playhead.get(),
                        );
                        if ticket == 0 {
                            import_status.set("IMPORT FAILED".to_owned());
                        } else {
                            *import_ticket_slot
                                .lock()
                                .unwrap_or_else(|poison| poison.into_inner()) =
                                Some((ticket, import_path.clone(), track_id));
                            import_status.set("IMPORTING: Audio".to_owned());
                        }
                    }
                });
            library_rows.push((
                ame_ui::view::StableKey::from(asset.id),
                View::HStack(vec![
                    icon("library"),
                    View::Text(asset.name.clone()),
                    View::Caption(format!(
                        "{} Hz · {} bytes",
                        asset.sample_rate as u32, asset.size_bytes
                    )),
                    play_button.into(),
                    import_button.into(),
                ]),
            ));
        }
        let library_clear: Option<View> = if library_filter.trim().is_empty() {
            None
        } else {
            let clear_state = self.library_query.clone();
            let clear_status = self.status.clone();
            Some(
                ButtonView::new("CLEAR")
                    .action_id("library.clear")
                    .secondary()
                    .on_press(move |_| {
                        clear_state.set(String::new());
                        clear_status.set("LIBRARY SEARCH CLEARED".to_owned());
                    })
                    .into(),
            )
        };
        let mut library_header = vec![
            icon("library"),
            View::Text("AUDIO LIBRARY".to_owned()),
            scan_button.into(),
            library_search.into(),
        ];
        if let Some(clear) = library_clear {
            library_header.push(clear);
        }
        let mut library_children = vec![View::HStack(library_header)];
        if visible_library_assets == 0 {
            library_children.push(View::Caption(if library_filter.trim().is_empty() {
                "No sounds yet — SCAN a folder to fill the library".to_owned()
            } else {
                format!(
                    "No sounds match \"{}\" — CLEAR to reset",
                    self.library_query.get().trim()
                )
            }));
        }
        // Variable-height virtual list: large sound folders stay
        // scrollable without laying out every row up front.
        library_children.push(
            View::virtual_list_variable_height(140, 32, 4, library_rows)
                .scrollbar(ame_ui::view::ScrollbarVisibility::Always),
        );
        let library_card = View::Card(library_children);
        if active_screen == "AUDIO" {
            page_views.push(library_card);
        }
        if active_screen == "ARRANGE" {
            let route_button = |label: &'static str, screen: &'static str, glyph: &'static str| {
                let page = self.workspace_screen.clone();
                let button = ButtonView::new(label)
                    .content(View::HStack(vec![
                        icons::sized_icon(glyph, 16),
                        View::Text(label.to_owned()),
                    ]))
                    .small()
                    .on_press(move |_| page.set(screen.to_owned()))
                    .ghost();
                let button: View = if label == "Library" {
                    View::CardStyled {
                        children: vec![button.ghost().into()],
                        padding: Some(1),
                        spacing: Some(0),
                        hover_color: Some("#3B354E".to_owned()),
                        hover_border_color: Some("#514768".to_owned()),
                        hover_duration_ms: Some(180),
                        hover_easing: Some(ame_ui::view::Easing::EaseOutCubic),
                        hover_elevation: Some(2.0),
                        hover_strength: Some(0.12),
                        hover_scale: None,
                        background_color: Some("#302B40".to_owned()),
                        border_color: Some("#48405D".to_owned()),
                        radius: Some(7.0),
                        border: Some(true),
                        corner_smoothing: Some(0.4),
                        shadows: None,
                    }
                    .into()
                } else {
                    button.into()
                };
                button.frame(None, Some(30))
            };
            let browser_search_state = self.library_query.clone();
            let browser_search = TextFieldView::new(
                self.library_query.get(),
                // Short placeholder: the browser column is ~120 px
                // wide at the minimum window size, and the previous
                // "Search Sounds & Devices…" truncated mid-word.
                "\u{00a0}\u{00a0}\u{00a0}\u{00a0}\u{00a0}\u{00a0}\u{00a0}\u{00a0}Search…",
            )
            .change_action_id("browser.search")
            .submit_action_id("browser.search")
            .on_change(move |value| browser_search_state.set(value));
            let search_input: View = browser_search.into();
            let mut search_layers = vec![search_input];
            if self.library_query.get().is_empty() {
                search_layers.push(View::Positioned {
                    top: Some(7),
                    right: None,
                    bottom: None,
                    left: Some(8),
                    child: Box::new(icons::sized_icon("search", 15)),
                });
            } else {
                let clear_query = self.library_query.clone();
                let clear_status = self.status.clone();
                let clear: View = ButtonView::new("Clear search")
                    .content(
                        View::Center(vec![View::Text("×".to_owned()).font_size(16)])
                            .frame(Some(24), Some(24)),
                    )
                    .action_id("browser.search.clear")
                    .small()
                    .ghost()
                    .tooltip("Clear search")
                    .on_press(move |_| {
                        clear_query.set(String::new());
                        clear_status.set("LIBRARY SEARCH CLEARED".to_owned());
                    })
                    .into();
                search_layers.push(View::Positioned {
                    top: Some(4),
                    right: Some(4),
                    bottom: None,
                    left: None,
                    child: Box::new(clear),
                });
            }
            let browser_search_row = View::ZStack(search_layers).frame(None, Some(36));
            // Favorites/Recent are removed, not faked: the catalog the
            // AUDIO library reads (`preview_audio_catalog_json` ->
            // `parse_preview_catalog`) carries only
            // id/name/path/size/sample_rate/frames/loaded/content_hash
            // per asset — no favorite flag and no added/mtime timestamp
            // (the `tags`/`set_favorite` search in core's separate
            // `LibraryOrchestrator` never reaches this JSON, and its
            // scan leaves `tags` empty). Both rows previously routed
            // to the same unfiltered AUDIO page as Library, so keeping
            // the distinction would lie. Library and Projects stay:
            // they route to two genuinely different pages.
            let browser_nav = [("Library", "library"), ("Projects", "project")]
                .into_iter()
                .filter(|(label, _)| {
                    library_filter.is_empty()
                        || label.to_ascii_lowercase().contains(&library_filter)
                })
                .map(|(label, glyph)| {
                    route_button(
                        label,
                        if label == "Projects" {
                            "PROJECT"
                        } else {
                            "AUDIO"
                        },
                        glyph,
                    )
                })
                .collect::<Vec<_>>();
            // Widths are resolved before the rows below so each label can be
            // elided to the space the (clamped) browser column actually has.
            // Focus mode is a real distraction-free desk: no browser, no
            // inspector and no bottom dock, so the timeline gets the whole
            // window instead of just hiding the command palette.
            let focus = self.focus_mode.get();
            let (browser_width, center_width, inspector_width) = if focus {
                (0, content_width, 0)
            } else {
                self.arrange_desk_widths()
            };
            // Category/device rows are search shortcuts, not a separate
            // catalog tier: per asset the preview catalog carries only
            // id/name/path/size/sample_rate/frames/loaded/content_hash
            // — no category, device-kind, pack, favorite or timestamp
            // field — and the library filter is name-contains-query
            // over `LibraryAsset::name` (see the AUDIO library rows).
            // A row click therefore sets `library_query` to the full
            // row term, exactly what typing that term in the browser
            // search field does (search box included), rather than
            // pretending a typed category/device filter exists.
            let browser_row_query = self.library_query.clone();
            let browser_row = |label: &str, glyph: &str, indent: bool| {
                let indent_width = if indent { 11 } else { 0 };
                // Room left for the 12pt label inside the frosted panel:
                // 6px panel padding on both sides, the 16px icon, and the
                // HStack's default 10px gaps around it. The label is
                // widget-ellipsized to this pixel budget inside its
                // fixed 21px frame (batch 458: the batch-437 trial was
                // reverted on AmeUI #202 — ellipsis paint truncated far
                // below the layout width — which upstream fixed in
                // #203, picked up by the batch-457 pin bump).
                let overhead = 12 + indent_width + 16 + 20;
                let label_width = browser_width.saturating_sub(overhead).max(1);
                let query_state = browser_row_query.clone();
                let term = label.to_owned();
                let button: View = ButtonView::new(term.clone())
                    .content(View::HStack(vec![
                        View::Spacer.frame(Some(indent_width), None),
                        icons::sized_icon(glyph, 16),
                        View::Text(term.clone())
                            .font_size(12)
                            .max_lines(1)
                            .text_overflow(ame_ui::view::TextOverflow::Ellipsis)
                            .frame(Some(label_width), None),
                    ]))
                    .action_id(format!("browser.query.{term}"))
                    .small()
                    .ghost()
                    .on_press(move |_| query_state.set(term.clone()))
                    .into();
                button.frame(None, Some(28))
            };
            let browser_group = |label: &str, glyph: &str| {
                View::HStack(vec![
                    icons::sized_icon(glyph, 15),
                    View::Text(label.to_owned()).font_size(10),
                    View::Spacer,
                    View::Text("⌄".to_owned()).font_size(12),
                ])
                .frame(None, Some(23))
            };
            let mut browser_any_match = !browser_nav.is_empty();
            let mut browser_items = vec![
                browser_search_row,
                View::Stack {
                    axis: ame_ui::view::StackAxis::Vertical,
                    spacing: 1,
                    children: browser_nav,
                },
                // The reference library leaves a deliberate breathing band
                // before its sound categories instead of packing every row
                // into the search and navigation stack.
                View::Spacer.frame(None, Some(16)),
                ame_ui::view::Divider(),
                browser_group("Sounds", "audio"),
            ];
            for label in [
                "Drums",
                "Bass",
                "Keys",
                "Synths",
                "Guitars",
                "Vocals",
                "Orchestral",
                "FX",
                "Sound Design",
            ] {
                if library_filter.is_empty() || label.to_ascii_lowercase().contains(&library_filter)
                {
                    browser_any_match = true;
                    browser_items.push(browser_row(label, "folder", true));
                }
            }
            browser_items.push(ame_ui::view::Divider());
            browser_items.push(browser_group("Devices", "synth"));
            for (label, glyph) in [
                ("Instruments", "synth"),
                ("Audio FX", "effects"),
                ("MIDI FX", "midi"),
                ("Modulators", "settings"),
                ("Utilities", "settings"),
            ] {
                if library_filter.is_empty() || label.to_ascii_lowercase().contains(&library_filter)
                {
                    browser_any_match = true;
                    browser_items.push(browser_row(label, glyph, false));
                }
            }
            if !browser_any_match && !library_filter.trim().is_empty() {
                browser_items.push(View::Caption(format!(
                    "No categories match \"{}\"",
                    self.library_query.get().trim()
                )));
            }
            browser_items.push(ame_ui::view::Divider());
            browser_items.push(browser_group("Packs", "library"));
            // Pack rows stay de-styled non-interactive labels (plain
            // HStack, no button chrome): assets carry no pack field
            // and these proper names are bundled-art titles, not text
            // any scanned asset name carries, so a pack-name query
            // would always read as an empty pack. Unlike the generic
            // category/device terms above they are not search terms.
            browser_items.push(View::Spacer.frame(None, Some(8)));
            for (name, art) in [
                (
                    "Luminé Core",
                    include_str!("../../resources/packs/lumine_core.svg"),
                ),
                (
                    "Velvet Keys",
                    include_str!("../../resources/packs/velvet_keys.svg"),
                ),
                (
                    "Midnight Beats",
                    include_str!("../../resources/packs/midnight_beats.svg"),
                ),
                (
                    "Organic Textures",
                    include_str!("../../resources/packs/organic_textures.svg"),
                ),
            ] {
                if !library_filter.is_empty()
                    && !name.to_ascii_lowercase().contains(&library_filter)
                {
                    continue;
                }
                browser_items.push(
                    View::HStack(vec![
                        View::Svg {
                            source: art.to_owned(),
                            width: 44,
                            height: 30,
                            fit: ame_ui::view::ImageFit::Contain,
                            primary: None,
                            secondary: None,
                        },
                        View::Text(name.to_owned()).font_size(12),
                    ])
                    .frame(None, Some(44)),
                );
            }
            // Footer `+` mirrors the AUDIO library SCAN button exactly:
            // same folder-pick dialog, same `pending_library` slot,
            // same pending-slot guard (`disabled` plus the in-closure
            // early return) so a second launch cannot stack behind a
            // pending dialog. The old `•••` glyph is removed rather
            // than wired to a context menu: a Rescan item would need a
            // stored library root (the UI keeps none — a scan replaces
            // the catalog, so there is nothing honest to rescan), and
            // a Scan-only menu would merely duplicate `+` here.
            let footer_pending = self.pending_library.clone();
            let footer_busy = dialog_slot_pending(&footer_pending);
            let footer_save_dialog_open = self.save_dialog_open.clone();
            let footer_status = self.status.clone();
            let add_folder_button = ButtonView::new("+")
                .action_id("library.scan")
                .tooltip("Scan folder")
                .small()
                .ghost()
                // #131: LocalOnly, same as the SCAN button above —
                // the guarded on_press is the single click path.
                .press_handling(ame_ui::view::ButtonPressHandling::LocalOnly)
                .disabled(footer_busy)
                .on_press(move |_| {
                    if footer_save_dialog_open.get() || dialog_slot_pending(&footer_pending) {
                        footer_status.set("LIBRARY SCAN: ANOTHER FILE DIALOG IS OPEN".to_owned());
                        return;
                    }
                    let dialog = ame_ui::platform::NativeFileDialog::new();
                    store_dialog_handle(&footer_pending, dialog.pick_folder_handle());
                });
            let browser_footer = View::HStack(vec![add_folder_button.into()]).frame(None, Some(28));
            let browser_content = View::Stack {
                axis: ame_ui::view::StackAxis::Vertical,
                spacing: 3,
                children: browser_items,
            };
            let browser_scroll = View::ScrollView {
                height: arrange_page_height.saturating_sub(44),
                follow_bottom: false,
                scroll_to: None,
                children: vec![browser_content],
            }
            .scrollbar(ame_ui::view::ScrollbarVisibility::Always);
            let browser_layout = View::Stack {
                axis: ame_ui::view::StackAxis::Vertical,
                spacing: 4,
                children: vec![browser_scroll, browser_footer],
            };
            let browser = if focus {
                View::Spacer
            } else {
                frosted_frame(vec![browser_layout], "#1B1828E6", "#49435F", 16.0, 6, 4, 22)
                    .frame(Some(browser_width), Some(arrange_page_height))
                    .into()
            };
            let inspector_panel = if focus {
                View::Spacer
            } else {
                let panel = inspector
                    .take()
                    .unwrap_or_else(|| self.arrange_track_inspector_view(upper_height));
                frosted_frame(vec![panel], "#151522E8", "#45405D", 16.0, 7, 4, 18)
                    .frame(Some(inspector_width), Some(upper_height))
                    .into()
            };
            let center_height = if focus {
                arrange_page_height
            } else {
                upper_height
            };
            let center = frosted_frame(
                vec![View::Stack {
                    axis: ame_ui::view::StackAxis::Vertical,
                    spacing: 0,
                    children: vec![self.arrange_toolbar_view(center_width), arrange_workspace],
                }],
                "#171522EE",
                "#49435F",
                12.0,
                4,
                0,
                12,
            )
            .frame(Some(center_width), Some(center_height));
            let upper_desk = if focus {
                View::Stack {
                    axis: ame_ui::view::StackAxis::Vertical,
                    spacing: 0,
                    children: vec![center],
                }
                .frame(None, Some(center_height))
            } else {
                View::Stack {
                    axis: ame_ui::view::StackAxis::Horizontal,
                    spacing: 8,
                    children: vec![center, inspector_panel],
                }
                .frame(None, Some(upper_height))
            };
            let mixer_width = if focus {
                center_width
            } else {
                center_width + inspector_width + 8
            };
            let (eq_width, mixer_channel_width) = Self::mixer_dock_split(mixer_width);
            let mixer_body = View::Stack {
                axis: ame_ui::view::StackAxis::Horizontal,
                spacing: 8,
                children: vec![
                    self.eq_dock_view(eq_width, mixer_card_height)
                        .frame(Some(eq_width), Some(mixer_card_height)),
                    self.mixer_dock_view(mixer_channel_width, mixer_card_height),
                ],
            };
            let mixer_dock =
                frosted_frame(vec![mixer_body], "#211D30EE", "#49415F", 12.0, 6, 0, 12)
                    .frame(Some(mixer_width), Some(mixer_dock_height));
            let right_desk = View::Stack {
                axis: ame_ui::view::StackAxis::Vertical,
                spacing: if focus { 0 } else { 8 },
                children: if focus {
                    vec![upper_desk]
                } else {
                    vec![upper_desk, mixer_dock]
                },
            }
            .frame(Some(mixer_width), Some(arrange_page_height));
            page_views = if focus {
                vec![right_desk]
            } else {
                vec![View::Stack {
                    axis: ame_ui::view::StackAxis::Horizontal,
                    spacing: 8,
                    children: vec![browser, right_desk],
                }]
            };
        }
        // The page scroller starts below the actual top chrome, so
        // its height is the viewport minus that chrome (not a flat
        // 100/110): the page bottom lands on the window bottom
        // instead of ~23px past it at 600px.
        let page_height = if active_screen == "ARRANGE" {
            arrange_page_height
        } else {
            viewport_height.saturating_sub(top_chrome_height).max(240)
        };
        let page = View::ScrollView {
            height: page_height,
            follow_bottom: false,
            scroll_to: None,
            children: vec![View::VStack(page_views)],
        }
        .scrollbar(ame_ui::view::ScrollbarVisibility::Always);
        // Keep the fixed shell shared; each workspace page owns its scroll state.
        let page_key = if active_screen == "MIXER" && self.show_native_mixer_controls.get() {
            "hirari.workspace.MIXER.controls".to_owned()
        } else {
            format!("hirari.workspace.{active_screen}")
        };
        let page = View::Opacity {
            opacity: self.screen_fade.get(),
            animation: Some(ame_ui::view::AnimationSpec::new(
                160,
                ame_ui::view::Easing::EaseOutCubic,
            )),
            child: Box::new(page),
        };
        let page_panel = View::keyed_zstack(vec![(ame_ui::view::StableKey::from(page_key), page)]);
        if vertical_rail {
            shell_views.push(
                View::Stack {
                    axis: ame_ui::view::StackAxis::Horizontal,
                    spacing: 8,
                    children: vec![
                        self.workspace_rail_view(page_height),
                        page_panel.frame(Some(content_width), Some(page_height)),
                    ],
                }
                .frame(Some(viewport_width), Some(page_height)),
            );
        } else {
            shell_views.push(page_panel);
        }
        let shell = View::Stack {
            axis: ame_ui::view::StackAxis::Vertical,
            spacing: 0,
            children: shell_views,
        };
        let shell = self.with_migration_overlay(shell);
        let shell = self.with_spotlight_overlay(shell);
        let shell = self.with_project_confirmation(shell);
        let shell = self.with_about_overlay(shell);
        let shell = self.with_shortcut_help_overlay(shell);
        let shell = self.with_undo_history_overlay(shell);
        self.with_track_rename_overlay(shell)
    }
}

impl HirariAmeApp {
    /// Full note-list replace for keyboard edits, replicating the
    /// underlying core calls of the shared `replace_notes` committer
    /// (`replace_midi_note_contracts` over `notes_to_contracts` in one
    /// undo transaction, then republish from the engine) rather than
    /// calling that helper: its signature is mid-edit elsewhere, and
    /// the keyboard path must not break when it lands differently.
    /// Returns false when the replace is refused (after a checked
    /// abort) or the undo commit fails; feedback mirrors the committer.
    fn keyboard_replace_notes(&self, notes: Vec<PianoNote>) -> bool {
        let Some(core) = self.core.clone() else {
            self.set_transport_feedback("MIDI edit FAILED".to_owned());
            return false;
        };
        let before = self.transport_feedback.get();
        core.begin_undo_transaction("Edit MIDI Notes");
        let applied =
            core.replace_midi_note_contracts(super::notes_to_contracts(&core, &notes), true);
        let ok = if applied {
            end_undo_checked(&core, "MIDI edit", |msg| self.set_transport_feedback(msg))
        } else {
            abort_undo_checked(&core, "MIDI edit", |msg| {
                let current = self.transport_feedback.get();
                self.transport_feedback.set(Some(match current {
                    Some(existing) => format!("{existing} · UNDO ABORT FAILED"),
                    None => msg,
                }));
            });
            false
        };
        republish_notes_from_engine(&core, &self.piano_notes);
        // Round 10 R7: keyboard edits redraw in lockstep with the
        // piano pointer site (`on_piano_pointer`): bump the dirty
        // generation and the piano scene revision together, so the
        // next frame repaints without waiting for the poll snapshot.
        self.dirty_piano.set((
            self.piano_track.get(),
            self.dirty_piano.get().1.wrapping_add(1),
        ));
        self.piano_scene_revision
            .set(self.piano_scene_revision.get().wrapping_add(1));
        if !ok && self.transport_feedback.get() == before {
            self.set_transport_feedback("MIDI edit FAILED".to_owned());
        }
        ok
    }

    /// The effective piano selection: Shift extras plus the primary
    /// note, deduped (mirrors the piano DELETE button).
    fn keyboard_effective_selected_notes(&self) -> Vec<usize> {
        let mut indexes = self.selected_notes.get();
        if let Some(primary) = self.selected_note.get() {
            if !indexes.contains(&primary) {
                indexes.push(primary);
            }
        }
        indexes.sort_unstable();
        indexes.dedup();
        indexes
    }

    /// Delete/Backspace in the piano roll: removes the effective
    /// note selection as one undo entry, like the DELETE button.
    fn delete_selected_notes_keyboard(&self) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        if self.core.is_none() {
            self.set_transport_feedback("MIDI edit FAILED".to_owned());
            return;
        }
        let indexes = self.keyboard_effective_selected_notes();
        if indexes.is_empty() {
            self.set_transport_feedback("No note selected".to_owned());
            return;
        }
        let mut notes = self.piano_notes.get();
        let mut removed = 0;
        for index in indexes.iter().rev() {
            if *index < notes.len() {
                notes.remove(*index);
                removed += 1;
            }
        }
        if removed == 0 {
            self.set_transport_feedback("No note selected".to_owned());
            return;
        }
        if self.keyboard_replace_notes(notes) {
            self.selected_note.set(None);
            self.selected_notes.set(Vec::new());
            self.status.set(format!("{removed} NOTES DELETED"));
        }
    }

    /// Up/Down in the piano roll: transposes the primary selected
    /// note by `delta` semitones, mirroring the TR-/TR+ buttons
    /// (same track guard and pitch clamp).
    fn transpose_selected_note_keyboard(&self, delta: i32) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        if self.core.is_none() {
            self.set_transport_feedback("MIDI edit FAILED".to_owned());
            return;
        }
        let track_id = self.piano_track.get();
        if track_id == 0 {
            self.set_transport_feedback("No note selected".to_owned());
            return;
        }
        let existing = self.piano_notes.get();
        let valid: Vec<usize> = self
            .keyboard_effective_selected_notes()
            .into_iter()
            .filter(|index| *index < existing.len())
            .collect();
        let on_track: Vec<usize> = valid
            .iter()
            .copied()
            .filter(|index| existing[*index].track_id == track_id)
            .collect();
        let skipped = valid.len() - on_track.len();
        if on_track.is_empty() {
            let message = if skipped > 0 {
                format!(
                    "No selected note on this track; {skipped} selected on other tracks skipped"
                )
            } else {
                "No note selected".to_owned()
            };
            self.set_transport_feedback(message);
            return;
        }
        let mut notes = existing.clone();
        let mut changed = 0usize;
        let mut expected: Vec<(usize, PianoNote)> = Vec::with_capacity(valid.len());
        for index in &valid {
            let mut want = existing[*index].clone();
            if on_track.contains(index) {
                let next = (i32::from(want.pitch) + delta).clamp(1, 127) as u8;
                if next != want.pitch {
                    notes[*index].pitch = next;
                    want.pitch = next;
                    changed += 1;
                }
            }
            expected.push((*index, want));
        }
        if changed == 0 {
            let mut message = if delta > 0 {
                "NOTE AT TOP OF RANGE".to_owned()
            } else {
                "NOTE AT BOTTOM OF RANGE".to_owned()
            };
            if skipped > 0 {
                message.push_str(&format!(" · {skipped} SELECTED ON OTHER TRACKS SKIPPED"));
            }
            self.status.set(message);
            return;
        }
        let primary_before = self.selected_note.get();
        let extras_before = self.selected_notes.get();
        if self.keyboard_replace_notes(notes) {
            let republished = self.piano_notes.get();
            let mut claimed = vec![false; republished.len()];
            let mut mapping: Vec<(usize, Option<usize>)> = Vec::new();
            for (old_index, want) in &expected {
                let hit = republished.iter().enumerate().find(|(index, note)| {
                    !claimed[*index]
                        && note.track_id == want.track_id
                        && note.pitch == want.pitch
                        && note.velocity == want.velocity
                        && note.articulation == want.articulation
                        && (note.start_beat - want.start_beat).abs() < 0.01
                        && (note.length_beats - want.length_beats).abs() < 0.01
                });
                let new_index = if let Some((index, _)) = hit {
                    claimed[index] = true;
                    Some(index)
                } else {
                    None
                };
                mapping.push((*old_index, new_index));
            }
            let relocate = |old: usize| {
                mapping
                    .iter()
                    .find(|(index, _)| *index == old)
                    .and_then(|(_, new)| *new)
            };
            self.selected_note
                .set(primary_before.and_then(relocate).or(primary_before));
            let mut extras: Vec<usize> = extras_before
                .iter()
                .filter_map(|old| relocate(*old))
                .collect();
            extras.sort_unstable();
            extras.dedup();
            self.selected_notes.set(extras);
            let mut message = if changed == 1 {
                format!("NOTE TRANSPOSED {delta:+}")
            } else {
                format!("{changed} NOTES TRANSPOSED {delta:+}")
            };
            if skipped > 0 {
                message.push_str(&format!(" · {skipped} SELECTED ON OTHER TRACKS SKIPPED"));
            }
            self.status.set(message);
        }
    }

    /// Alt+Left/Right in the piano roll: shortens/lengthens every
    /// selected note on the piano track (primary plus Shift extras,
    /// like DELETE/SPLIT) by one snap step (`direction` is the sign),
    /// clamped at the note-contract floor `notes_to_contracts`
    /// applies (`length_beats.max(0.015625)`; the
    /// `PIANO_SPLIT_MIN_BEATS` constant). This is the keyboard
    /// sibling of the right-edge resize drag, whose commit clamps at
    /// one snap step instead of the floor. Selected notes on other
    /// tracks are skipped and reported, never edited silently. Each
    /// press is one undo entry, like a transpose press:
    /// `keyboard_replace_notes` opens a transaction per call. A
    /// shorten press whose every selected note already sits at the
    /// floor refuses without a replace, so it mints no empty undo
    /// entry.
    fn resize_selected_notes_keyboard(&self, direction: f32) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        if self.core.is_none() {
            self.set_transport_feedback("MIDI edit FAILED".to_owned());
            return;
        }
        let track_id = self.piano_track.get();
        let existing = self.piano_notes.get();
        let valid: Vec<usize> = self
            .keyboard_effective_selected_notes()
            .into_iter()
            .filter(|index| *index < existing.len())
            .collect();
        let on_track: Vec<usize> = valid
            .iter()
            .copied()
            .filter(|index| track_id != 0 && existing[*index].track_id == track_id)
            .collect();
        let skipped = valid.len() - on_track.len();
        if on_track.is_empty() {
            let message = if skipped > 0 {
                format!(
                    "No selected note on this track; \
                     {skipped} selected on other tracks skipped"
                )
            } else {
                "No note selected".to_owned()
            };
            self.set_transport_feedback(message);
            return;
        }
        let step = self.clipboard_snap_step();
        let floor = crate::ameui::shell::draw_piano::PIANO_SPLIT_MIN_BEATS;
        let mut notes = existing.clone();
        let mut changed = 0usize;
        let mut at_minimum = 0usize;
        // Expected post-edit values for every valid selected note, in
        // selection order (skipped notes unchanged), so the selection
        // can be relocated by value after the republish — the
        // paste/duplicate precedent — instead of trusting pre-edit
        // indexes into the re-sorted list.
        let mut expected: Vec<PianoNote> = Vec::with_capacity(valid.len());
        for index in &valid {
            let mut expected_note = existing[*index].clone();
            if on_track.contains(index) {
                let old_length = expected_note.length_beats;
                let new_length = (old_length + direction * step).max(floor);
                if direction < 0.0 && new_length <= floor {
                    at_minimum += 1;
                }
                if new_length != old_length {
                    changed += 1;
                    notes[*index].length_beats = new_length;
                    expected_note.length_beats = new_length;
                }
            }
            expected.push(expected_note);
        }
        if changed == 0 {
            let message = if skipped > 0 {
                format!(
                    "Note length at minimum; \
                     {skipped} selected on other tracks skipped"
                )
            } else {
                "Note length at minimum".to_owned()
            };
            self.set_transport_feedback(message);
            return;
        }
        let primary_before = self.selected_note.get();
        if self.keyboard_replace_notes(notes) {
            let republished = self.piano_notes.get();
            let mut claimed = vec![false; republished.len()];
            let mut found: Vec<Option<usize>> = Vec::with_capacity(expected.len());
            for expected_note in &expected {
                let hit = republished.iter().enumerate().find(|(index, note)| {
                    !claimed[*index]
                        && note.track_id == expected_note.track_id
                        && note.pitch == expected_note.pitch
                        && note.velocity == expected_note.velocity
                        && note.articulation == expected_note.articulation
                        && (note.start_beat - expected_note.start_beat).abs() < 0.01
                        && (note.length_beats - expected_note.length_beats).abs() < 0.01
                });
                if let Some((index, _)) = hit {
                    claimed[index] = true;
                    found.push(Some(index));
                } else {
                    found.push(None);
                }
            }
            let located: Vec<usize> = found.iter().flatten().copied().collect();
            if !located.is_empty() {
                let new_primary = primary_before
                    .and_then(|primary| valid.iter().position(|index| *index == primary))
                    .and_then(|position| found[position])
                    .or_else(|| located.first().copied());
                self.selected_note.set(new_primary);
                let mut extras = located;
                extras.sort_unstable();
                extras.dedup();
                self.selected_notes.set(extras);
            }
            let mut status = if direction < 0.0 && changed == 1 && at_minimum == 1 {
                format!("NOTE LENGTH AT MINIMUM {floor} BEATS")
            } else {
                let verb = if direction > 0.0 {
                    "LENGTHENED"
                } else {
                    "SHORTENED"
                };
                let noun = if changed == 1 { "NOTE" } else { "NOTES" };
                format!("{changed} {noun} {verb} BY {step} BEATS")
            };
            if at_minimum > 0 && !(direction < 0.0 && changed == 1 && at_minimum == 1) {
                status.push_str(&format!("; {at_minimum} AT MINIMUM LENGTH"));
            }
            if skipped > 0 {
                status.push_str(&format!("; {skipped} SELECTED ON OTHER TRACKS SKIPPED"));
            }
            self.status.set(status);
        }
    }

    /// Delete in automation mode: removes the selected automation
    /// points (primary plus Shift-marquee extras, via
    /// `effective_auto_points`) from the active lane in one undo
    /// transaction (mirrors the toolbar DEL PT button over the direct
    /// core automation calls). The selection is cleared after the
    /// transaction attempt, on failure too — exactly the toolbar's
    /// clear-on-attempt semantics; the early refusals above that
    /// attempt (locked, no engine, empty/out-of-range selection)
    /// leave it intact, also as on the toolbar.
    fn delete_selected_auto_point_keyboard(&self) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        let Some(core) = self.core.clone() else {
            self.set_transport_feedback("Automation edit FAILED".to_owned());
            return;
        };
        let effective = effective_auto_points(self.auto_point.get(), &self.auto_points.get());
        if effective.is_empty() {
            self.set_transport_feedback("No automation point selected".to_owned());
            return;
        }
        let tracks = self.tracks.get();
        let track_id = self.auto_track.get();
        let lane = self.auto_lane.get();
        let Some(track) = tracks.iter().find(|track| track.id == track_id) else {
            self.set_transport_feedback("No automation point selected".to_owned());
            return;
        };
        let mut plugin_lane: Option<(u32, u32)> = None;
        let points: Vec<crate::ui_shared::arrange_model::AutomationPoint> = match lane {
            0 => track.volume_automation.clone(),
            1 => track.pan_automation.clone(),
            lane_index => {
                let Some(plugin_lane_data) = track.plugin_automation.get((lane_index - 2) as usize)
                else {
                    self.set_transport_feedback("No automation point selected".to_owned());
                    return;
                };
                plugin_lane = Some((plugin_lane_data.plugin_index, plugin_lane_data.parameter_id));
                plugin_lane_data.points.clone()
            }
        };
        let before_len = points.len();
        let points: Vec<crate::ui_shared::arrange_model::AutomationPoint> = points
            .into_iter()
            .enumerate()
            .filter(|(point_index, _)| !effective.contains(point_index))
            .map(|(_, point)| point)
            .collect();
        if points.len() == before_len {
            self.set_transport_feedback("No automation point selected".to_owned());
            return;
        }
        // Round-13 F1 third path: pack through the shared curve-preserving
        // packer (identical to the toolbar DEL PT call), never flat 0.0.
        let native = crate::ui_shared::arrange_model::pack_automation_points(&points, |beat| {
            core.beats_to_samples(beat) as f64
        });
        core.begin_undo_transaction("Edit Automation");
        let accepted = if let Some((plugin_index, parameter_id)) = plugin_lane {
            core.set_plugin_automation(track_id, plugin_index, parameter_id, native)
        } else {
            core.set_automation_data(track_id, lane, native)
        };
        if engine_checked(accepted, "Automation edit", |msg| {
            self.set_transport_feedback(msg)
        }) {
            let _ended = end_undo_checked(&core, "Automation edit", |msg| {
                self.set_transport_feedback(msg)
            });
            self.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
            self.status.set("AUTOMATION POINT DELETED".to_owned());
        } else {
            abort_undo_checked(&core, "Automation edit", |msg| {
                let current = self.transport_feedback.get();
                self.transport_feedback.set(Some(match current {
                    Some(existing) => format!("{existing} · UNDO ABORT FAILED"),
                    None => msg,
                }));
            });
        }
        // Cleared after the transaction attempt, success or failure
        // alike (toolbar DEL PT parity); the extras go with the
        // primary so no stale index survives the shift.
        self.auto_point.set(None);
        self.auto_points.set(Vec::new());
    }

    /// Ctrl+D in the arrangement: duplicates the primary selected
    /// clip right after itself (the canvas duplicate tool's core
    /// paths: `duplicate_midi_clip` for MIDI groups,
    /// `duplicate_region` for audio regions).
    /// Edit-menu Select All: the same selection as Ctrl/Cmd+A, shared
    /// by the menu and palette dispatch. Returns false off ARRANGE/MIDI.
    /// Ctrl/Cmd+Shift+I / Edit menu: inverts the effective selection in
    /// the active workspace (clips in ARRANGE, automation points in AUTO,
    /// notes in MIDI), selecting the remaining items and clearing when
    /// everything was already selected.
    fn invert_selection_action(&self) -> bool {
        if self.workspace_screen.get() == "MIDI" {
            let count = self.piano_notes.get().len();
            let effective: Vec<usize> = self
                .keyboard_effective_selected_notes()
                .into_iter()
                .filter(|index| *index < count)
                .collect();
            let inverted: Vec<usize> = (0..count)
                .filter(|index| !effective.contains(index))
                .collect();
            let selected_count = inverted.len();
            if let Some(primary) = inverted.first().copied() {
                self.selected_note.set(Some(primary));
                self.selected_notes
                    .set(inverted.into_iter().skip(1).collect());
            } else {
                self.selected_note.set(None);
                self.selected_notes.set(Vec::new());
            }
            self.status
                .set(format!("{selected_count} NOTES SELECTION INVERTED"));
            return true;
        }
        if self.workspace_screen.get() == "ARRANGE" {
            if self.auto_mode.get() {
                let track_id = self.auto_track.get();
                let lane = self.auto_lane.get();
                let points_len = self
                    .tracks
                    .get()
                    .iter()
                    .find(|track| track.id == track_id)
                    .map(|track| match lane {
                        0 => track.volume_automation.len(),
                        1 => track.pan_automation.len(),
                        lane_index => track
                            .plugin_automation
                            .get((lane_index - 2) as usize)
                            .map(|lane_data| lane_data.points.len())
                            .unwrap_or(0),
                    })
                    .unwrap_or(0);
                if points_len == 0 {
                    self.auto_point.set(None);
                    self.auto_points.set(Vec::new());
                    self.status.set("NO AUTOMATION POINTS".to_owned());
                    return true;
                }
                let effective =
                    effective_auto_points(self.auto_point.get(), &self.auto_points.get());
                let inverted: Vec<usize> = (0..points_len)
                    .filter(|index| !effective.contains(index))
                    .collect();
                let selected_count = inverted.len();
                if let Some(primary) = inverted.first().copied() {
                    self.auto_point.set(Some(primary));
                    self.auto_points.set(inverted.into_iter().skip(1).collect());
                } else {
                    self.auto_point.set(None);
                    self.auto_points.set(Vec::new());
                }
                self.status.set(format!(
                    "{selected_count} AUTOMATION POINTS SELECTION INVERTED"
                ));
                return true;
            }
            let all: Vec<(u32, i32)> = self
                .tracks
                .get()
                .iter()
                .flat_map(|track| track.clips.iter().map(|clip| (track.id, clip.id)))
                .collect();
            let effective = self.effective_selected_clips();
            let inverted: Vec<(u32, i32)> = all
                .into_iter()
                .filter(|pair| !effective.contains(pair))
                .collect();
            let selected_count = inverted.len();
            if let Some(primary) = inverted.first().copied() {
                self.selected_clip.set(Some(primary));
                self.selected_clips
                    .set(inverted.into_iter().skip(1).collect());
            } else {
                self.selected_clip.set(None);
                self.selected_clips.set(Vec::new());
            }
            self.status
                .set(format!("{selected_count} CLIPS SELECTION INVERTED"));
            return true;
        }
        false
    }

    fn edit_select_all_action(&self) -> bool {
        if self.workspace_screen.get() == "MIDI" {
            let count = self.piano_notes.get().len();
            self.selected_notes.set((0..count).collect());
            self.status.set(format!("{count} NOTES SELECTED"));
            return true;
        }
        if self.workspace_screen.get() == "ARRANGE" {
            if self.auto_mode.get() {
                return self.select_all_auto_points_keyboard();
            }
            let tracks = self.tracks.get();
            let all: Vec<(u32, i32)> = tracks
                .iter()
                .flat_map(|track| track.clips.iter().map(|clip| (track.id, clip.id)))
                .collect();
            let count = all.len();
            self.selected_clips.set(all);
            self.status.set(format!("{count} CLIPS SELECTED"));
            return true;
        }
        false
    }

    /// Edit-menu Duplicate: Ctrl/Cmd+D's target (selected notes in the
    /// piano roll, the selected clip in ARRANGE outside AUTO).
    fn edit_duplicate_action(&self) -> bool {
        if self.workspace_screen.get() == "MIDI" {
            self.duplicate_selected_notes_keyboard();
            return true;
        }
        if self.workspace_screen.get() == "ARRANGE" && !self.auto_mode.get() {
            self.duplicate_selected_clip_keyboard();
            return true;
        }
        false
    }

    /// Edit-menu Delete: notes in MIDI, the selected automation point
    /// in AUTO, or the effective clip selection under the edit lock.
    fn edit_delete_action(&self) -> bool {
        if self.workspace_screen.get() == "MIDI" {
            self.delete_selected_notes_keyboard();
            return true;
        }
        if self.workspace_screen.get() == "ARRANGE" {
            if self.auto_mode.get() {
                self.delete_selected_auto_point_keyboard();
                return true;
            }
            if self.can_delete_arrange_clip() {
                self.delete_arrange_clip();
            } else {
                self.set_transport_feedback("No clip selected".to_owned());
            }
            return true;
        }
        false
    }

    fn edit_copy_action(&self) -> bool {
        if self.workspace_screen.get() == "MIDI" {
            self.copy_selected_notes_keyboard();
            return true;
        }
        if self.workspace_screen.get() == "ARRANGE" {
            if self.auto_mode.get() {
                return self.copy_selected_auto_points_keyboard();
            }
            self.copy_selected_clip_keyboard();
            return true;
        }
        false
    }

    fn edit_cut_action(&self) -> bool {
        if self.workspace_screen.get() == "MIDI" {
            self.cut_selected_notes_keyboard();
            return true;
        }
        if self.workspace_screen.get() == "ARRANGE" {
            if self.auto_mode.get() {
                return self.cut_selected_auto_points_keyboard();
            }
            self.cut_selected_clip_keyboard();
            return true;
        }
        false
    }

    fn edit_paste_action(&self) -> bool {
        if self.workspace_screen.get() == "MIDI" {
            self.paste_notes_clipboard_keyboard();
            return true;
        }
        if self.workspace_screen.get() == "ARRANGE" {
            if self.auto_mode.get() {
                return self.paste_auto_points_keyboard();
            }
            self.paste_clip_clipboard_keyboard();
            return true;
        }
        false
    }

    /// Upgrade 883: shared selected-track mute/solo toggle behind the M/S
    /// keys and the Track menu's Mute/Solo Selected Track items.
    fn toggle_selected_track_flag(&self, solo: bool) {
        let selected = self.piano_track.get();
        if selected == 0 {
            self.status.set("No track selected".to_owned());
            return;
        }
        let Some(track) = self
            .tracks
            .get()
            .into_iter()
            .find(|track| track.id == selected)
        else {
            self.status.set("No track selected".to_owned());
            return;
        };
        let Some(core) = &self.core else {
            return;
        };
        let next = if solo { !track.solo } else { !track.muted };
        if solo {
            core.set_solo(selected, next);
        } else {
            core.set_mute(selected, next);
        }
        self.tracks.set(HirariAmeApp::read_arrange_tracks(core));
        self.status.set(format!(
            "{} {}",
            if solo { "SOLO" } else { "MUTE" },
            if next { "ON" } else { "OFF" }
        ));
    }

    /// Track-menu / context-menu Paste Strip Settings to All Other
    /// Tracks: every mirrored track except the clipboard source, with
    /// the helper naming the empty-clipboard / no-other-tracks cases.
    fn paste_strip_settings_to_all_other_tracks(&self) {
        let source = self
            .strip_settings_clipboard
            .get()
            .map(|snapshot| snapshot.source_track_id);
        let targets: Vec<u32> = self.tracks.with(|tracks| {
            tracks
                .iter()
                .map(|track| track.id)
                .filter(|id| Some(*id) != source)
                .collect()
        });
        self.paste_ctx_track_strip_settings(&targets);
    }

    /// Shift+S / palette CYCLE SNAP: advances the snap division through
    /// 1/1, 1/2, 1/4, 1/8, 1/16 and wraps back to 1/1, reporting the
    /// new division on the status line.
    fn cycle_snap_division_action(&self) {
        const DIVISIONS: [u32; 5] = [1, 2, 4, 8, 16];
        let current = self.arrange_snap_division.get() as u32;
        let next = DIVISIONS
            .iter()
            .find(|division| **division > current)
            .copied()
            .unwrap_or(DIVISIONS[0]);
        self.arrange_snap_division.set(next as f32);
        self.dirty_layout
            .set(self.dirty_layout.get().wrapping_add(1));
        self.status.set(format!("SNAP 1/{next}"));
    }

    /// Zoom to Cycle (Ctrl+Alt+Z / Arrange menu): fits the cycle range
    /// with 50% context and centers it, mirroring zoom-to-selection.
    fn zoom_arrange_to_cycle_action(&self) -> bool {
        let start = f64::from(self.cycle_start_beats.get());
        let end = f64::from(self.cycle_end_beats.get());
        if !(start.is_finite() && end.is_finite()) || end <= start + 1.0e-4 {
            self.set_transport_feedback("No cycle range".to_owned());
            return false;
        }
        let timeline_end = f64::from(self.timeline_end_beats.get().max(1.0));
        let length = end - start;
        let visible = (length * 1.5).max(1.0).min(timeline_end);
        let zoom = (timeline_end / visible)
            .clamp(f64::from(ARRANGE_ZOOM_MIN), f64::from(ARRANGE_ZOOM_MAX))
            as f32;
        let visible = timeline_end / f64::from(zoom);
        let max_scroll = (timeline_end - visible).max(0.0);
        let centered = start + length * 0.5 - visible * 0.5;
        self.arrange_zoom.set(zoom);
        self.arrange_scroll_beats
            .set(centered.clamp(0.0, max_scroll) as f32);
        self.status
            .set(format!("ZOOM TO CYCLE · {length:.2} BEATS"));
        true
    }

    /// Toggles arrangement grid visibility and reports the state (G /
    /// View menu).
    fn toggle_arrange_grid_action(&self) -> bool {
        let next = !self.arrange_grid_visible.get();
        self.arrange_grid_visible.set(next);
        self.dirty_layout
            .set(self.dirty_layout.get().wrapping_add(1));
        self.status
            .set(if next { "GRID ON" } else { "GRID OFF" }.to_owned());
        next
    }

    /// Toggles playhead auto-scroll and reports the state (F in ARRANGE /
    /// View menu).
    fn toggle_arrange_auto_scroll_action(&self) -> bool {
        let next = !self.arrange_auto_scroll.get();
        self.arrange_auto_scroll.set(next);
        self.status.set(
            if next {
                "AUTO-SCROLL ON"
            } else {
                "AUTO-SCROLL OFF"
            }
            .to_owned(),
        );
        next
    }

    /// Ctrl/Cmd+Alt+Shift+R / Arrange menu: creates a ranged marker over
    /// the current cycle range (start..end) with the next free id, using
    /// the Core ranged-marker setter and republishing the marker mirror.
    fn add_marker_range_from_cycle_action(&self) -> bool {
        let start = f64::from(self.cycle_start_beats.get());
        let end = f64::from(self.cycle_end_beats.get());
        if !(start.is_finite() && end.is_finite()) || end <= start + 1.0e-4 {
            self.set_transport_feedback("Set a cycle range first".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Add marker range FAILED".to_owned());
            return false;
        };
        let next_id = self
            .markers
            .get()
            .iter()
            .map(|marker| marker.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        let name = format!("Marker {next_id}");
        if core.upsert_marker_with_end_beat(next_id, &name, start, "#646496", Some(end)) {
            self.markers.set(parse_markers(&core.markers_json()));
            self.status
                .set(format!("MARKER RANGE ADDED · {name} @ {start:.2}–{end:.2}"));
            true
        } else {
            self.set_transport_feedback("Add marker range FAILED".to_owned());
            false
        }
    }

    /// Ctrl/Cmd+Alt+Shift+O / Arrange menu: cycles the automation record
    /// mode through READ / WRITE / TOUCH / LATCH / AUTO-PUNCH through
    /// Core, reporting the accepted mode or AUTO MODE REJECTED.
    fn cycle_auto_record_mode_keyboard(&self) -> bool {
        const AUTO_MODES: [&str; 5] = ["READ", "WRITE", "TOUCH", "LATCH", "AUTO-PUNCH"];
        let next = (self.auto_record_mode.get() + 1) % 5;
        let Some(core) = &self.core else {
            self.status.set("AUTO MODE REJECTED".to_owned());
            return false;
        };
        if core.set_automation_record_mode(next) {
            self.auto_record_mode.set(next);
            self.status
                .set(format!("AUTO {}", AUTO_MODES[next as usize]));
            true
        } else {
            self.status.set("AUTO MODE REJECTED".to_owned());
            false
        }
    }

    /// Ctrl/Cmd+Alt+Shift+M / Arrange menu: engages the transport cycle
    /// over the ranged marker sitting at the playhead (within 0.05 beat),
    /// refreshing the local cycle mirror so the brace follows the marker.
    fn set_cycle_from_marker_at_playhead_action(&self) -> bool {
        let playhead = f64::from(self.playhead_beats.get());
        let target = self.markers.get().into_iter().min_by(|a, b| {
            (f64::from(a.beat) - playhead)
                .abs()
                .partial_cmp(&(f64::from(b.beat) - playhead).abs())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let Some(marker) = target else {
            self.set_transport_feedback("No marker at playhead".to_owned());
            return false;
        };
        if (marker.beat - playhead).abs() > 0.05 {
            self.set_transport_feedback("No marker at playhead".to_owned());
            return false;
        }
        let Some(end_beat) = marker.end_beat else {
            self.set_transport_feedback("Marker has no range".to_owned());
            return false;
        };
        let Some(core) = &self.core else {
            self.set_transport_feedback("Set cycle FAILED".to_owned());
            return false;
        };
        if !core.set_cycle_from_marker(marker.id) {
            self.set_transport_feedback("Set cycle FAILED".to_owned());
            return false;
        }
        self.cycle_start_beats.set(marker.beat as f32);
        self.cycle_end_beats.set(end_beat as f32);
        self.loop_enabled.set(true);
        self.status
            .set(format!("CYCLE FROM MARKER · {}", marker.label.trim()));
        true
    }

    /// Deletes the marker sitting at the playhead (within 0.05 beat),
    /// refreshing the marker mirror and reporting the removed label.
    fn delete_marker_at_playhead_action(&self) -> bool {
        let playhead = f64::from(self.playhead_beats.get());
        let target = self.markers.get().into_iter().min_by(|a, b| {
            (f64::from(a.beat) - playhead)
                .abs()
                .partial_cmp(&(f64::from(b.beat) - playhead).abs())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let Some(marker) = target else {
            self.set_transport_feedback("No marker at playhead".to_owned());
            return false;
        };
        if (f64::from(marker.beat) - playhead).abs() > 0.05 {
            self.set_transport_feedback("No marker at playhead".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Delete marker FAILED".to_owned());
            return false;
        };
        if !core.delete_marker(marker.id) {
            self.set_transport_feedback("Delete marker FAILED".to_owned());
            return false;
        }
        self.markers.set(parse_markers(&core.markers_json()));
        self.status
            .set(format!("MARKER DELETED · {}", marker.label.trim()));
        true
    }

    /// Adds a marker at the current playhead with the next free id and
    /// a default name/color (Shift+M / Arrange menu), then republishes
    /// the marker mirror and reports the new marker.
    fn add_marker_at_playhead_action(&self) -> bool {
        let Some(core) = &self.core else {
            self.set_transport_feedback("Add marker FAILED".to_owned());
            return false;
        };
        let next_id = self
            .markers
            .get()
            .iter()
            .map(|marker| marker.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        let beat = self.playhead_beats.get();
        let name = format!("Marker {next_id}");
        if core.upsert_marker(next_id, &name, f64::from(beat), "#646496") {
            self.markers.set(parse_markers(&core.markers_json()));
            self.status
                .set(format!("MARKER ADDED · {name} @ {beat:.2}"));
            true
        } else {
            self.set_transport_feedback("Add marker FAILED".to_owned());
            false
        }
    }

    /// Marker navigation (Ctrl/Cmd+Left/Right, Arrange menu): moves the
    /// playhead to the previous/next marker strictly before/after the
    /// current beat, sorted by beat. Reports when no marker lies that
    /// way instead of moving silently.
    fn jump_to_adjacent_marker_action(&self, direction: i32) -> bool {
        let markers = self.markers.get();
        let Some(core) = &self.core else { return false };
        let current = f64::from(self.playhead_beats.get());
        let mut sorted: Vec<_> = markers.iter().collect();
        sorted.sort_by(|a, b| {
            a.beat
                .partial_cmp(&b.beat)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.id.cmp(&b.id))
        });
        let target = if direction > 0 {
            sorted
                .iter()
                .find(|marker| f64::from(marker.beat) > current + 1.0e-4)
        } else {
            sorted
                .iter()
                .rev()
                .find(|marker| f64::from(marker.beat) < current - 1.0e-4)
        };
        match target {
            Some(marker) => {
                let beat = f64::from(marker.beat);
                core.set_playhead(core.beats_to_samples(beat));
                self.playhead_beats.set(marker.beat);
                self.status.set(format!("MARKER {}", marker.label.trim()));
                true
            }
            None => {
                self.status.set(
                    if direction > 0 {
                        "NO NEXT MARKER"
                    } else {
                        "NO PREVIOUS MARKER"
                    }
                    .to_owned(),
                );
                false
            }
        }
    }

    /// Sets the cycle range to the selected clip's span and enables the
    /// loop (Shift+L / Arrange menu), using the Core cycle range setter
    /// so the transport loop brace follows the clip exactly.
    /// Bounding beat span of the effective clip selection, or None when
    /// nothing is selected.
    fn selected_clip_bounds(&self) -> Option<(f32, f32)> {
        let effective = self.effective_selected_clips();
        if effective.is_empty() {
            return None;
        }
        self.tracks.with(|tracks| {
            let mut bounds: Option<(f32, f32)> = None;
            for (track_id, clip_id) in &effective {
                let Some(clip) = tracks
                    .iter()
                    .find(|track| track.id == *track_id)
                    .and_then(|track| track.clips.iter().find(|clip| clip.id == *clip_id))
                else {
                    continue;
                };
                let start = clip.start_beat;
                let end = clip.start_beat + clip.length_beats;
                bounds = Some(match bounds {
                    Some((lo, hi)) => (lo.min(start), hi.max(end)),
                    None => (start, end),
                });
            }
            bounds
        })
    }

    /// Ctrl/Cmd+Alt+Shift+A in ARRANGE: cycles the active automation
    /// lane through VOL, PAN and every persisted plugin-parameter lane.
    fn cycle_auto_lane_keyboard(&self) {
        let count = self
            .tracks
            .get()
            .iter()
            .map(|track| 2 + track.plugin_automation.len())
            .max()
            .unwrap_or(2) as u32;
        let next = (self.auto_lane.get() + 1) % count.max(2);
        self.auto_lane.set(next);
        let name = match next {
            0 => "VOL".to_owned(),
            1 => "PAN".to_owned(),
            lane => format!("PL{}", lane - 2),
        };
        self.status.set(format!("AUTOMATION LANE {name}"));
        self.dirty_layout
            .set(self.dirty_layout.get().wrapping_add(1));
    }

    /// Ctrl/Cmd+Alt+N in ARRANGE automation mode / Arrange menu:
    /// inserts a point at the playhead with the lane interpolated value,
    /// selects it, and commits one undo entry.
    fn add_automation_point_at_playhead_action(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let Some(core) = &self.core else { return false };
        let track_id = self.auto_track.get();
        let lane = self.auto_lane.get();
        if track_id == 0 {
            self.set_transport_feedback("No automation lane selected".to_owned());
            return false;
        }
        let beat = f64::from(self.playhead_beats.get().max(0.0));
        let tracks = self.tracks.get();
        let Some(track) = tracks.iter().find(|track| track.id == track_id) else {
            self.set_transport_feedback("No automation lane selected".to_owned());
            return false;
        };
        let mut plugin_lane: Option<(u32, u32)> = None;
        let mut points: Vec<crate::ui_shared::arrange_model::AutomationPoint> = match lane {
            0 => track.volume_automation.clone(),
            1 => track.pan_automation.clone(),
            lane_index => {
                let Some(lane_data) = track.plugin_automation.get((lane_index - 2) as usize) else {
                    self.set_transport_feedback("No automation lane selected".to_owned());
                    return false;
                };
                plugin_lane = Some((lane_data.plugin_index, lane_data.parameter_id));
                lane_data.points.clone()
            }
        };
        if let Some(existing) = points
            .iter()
            .position(|point| (f64::from(point.beat) - beat).abs() < 1.0e-3)
        {
            self.auto_point.set(Some(existing));
            self.auto_points.set(Vec::new());
            self.status.set("AUTOMATION POINT ALREADY HERE".to_owned());
            return true;
        }
        let (lower, upper) = match lane {
            0 => (0.0_f32, 2.0_f32),
            1 => (-1.0_f32, 1.0_f32),
            _ => (0.0_f32, 1.0_f32),
        };
        let value = if points.is_empty() {
            match lane {
                0 => 1.0,
                1 => 0.0,
                _ => 0.0,
            }
        } else {
            points.sort_by(|a, b| a.beat.total_cmp(&b.beat));
            let beat_f = beat as f32;
            if let Some(left) = points.iter().rev().find(|point| point.beat <= beat_f) {
                match points
                    .iter()
                    .find(|point| point.beat > left.beat)
                    .filter(|right| right.beat >= beat_f)
                {
                    Some(right) => {
                        let span = right.beat - left.beat;
                        let amount = if span > 1.0e-6 {
                            ((beat_f - left.beat) / span).clamp(0.0, 1.0)
                        } else {
                            0.0
                        };
                        crate::ui_shared::arrange_model::automation_segment_value(
                            left.value,
                            right.value,
                            amount,
                            left.curve,
                        )
                    }
                    None => left.value,
                }
            } else {
                points[0].value
            }
        }
        .clamp(lower, upper);
        let insert_index = points
            .iter()
            .position(|point| f64::from(point.beat) > beat)
            .unwrap_or(points.len());
        points.insert(
            insert_index,
            crate::ui_shared::arrange_model::AutomationPoint {
                beat: beat as f32,
                value,
                curve: hirari_core_bridge::project_contracts::Curve::default(),
            },
        );
        let native = crate::ui_shared::arrange_model::pack_automation_points(&points, |beat| {
            core.beats_to_samples(beat) as f64
        });
        core.begin_undo_transaction("Add Automation Point");
        let accepted = if let Some((plugin_index, parameter_id)) = plugin_lane {
            core.set_plugin_automation(track_id, plugin_index, parameter_id, native)
        } else {
            core.set_automation_data(track_id, lane, native)
        };
        if engine_checked(accepted, "Automation edit", |msg| {
            self.set_transport_feedback(msg)
        }) {
            let ended = end_undo_checked(core, "Add automation point", |msg| {
                self.set_transport_feedback(msg)
            });
            self.refresh_arrange_state(core);
            if ended {
                self.auto_point.set(Some(insert_index));
                self.auto_points.set(Vec::new());
                self.status
                    .set(format!("AUTOMATION POINT {value:.2} @ {beat:.2} BEATS"));
            }
            true
        } else {
            abort_undo_checked(core, "Add automation point", |msg| {
                self.set_transport_feedback(msg)
            });
            self.refresh_arrange_state(core);
            false
        }
    }

    /// Alt+Left/Right in ARRANGE automation mode with selected points:
    /// shifts every selected point beat by one snap step (clamped at 0),
    /// refusing when the target beat collides with an unselected point,
    /// inside one undo transaction.
    fn nudge_selected_auto_beats_keyboard(&self, direction: f32) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let effective = effective_auto_points(self.auto_point.get(), &self.auto_points.get());
        if effective.is_empty() {
            self.set_transport_feedback("No automation point selected".to_owned());
            return false;
        }
        let Some(core) = &self.core else { return false };
        let track_id = self.auto_track.get();
        let lane = self.auto_lane.get();
        let tracks = self.tracks.get();
        let Some(track) = tracks.iter().find(|track| track.id == track_id) else {
            self.set_transport_feedback("No automation lane selected".to_owned());
            return false;
        };
        let mut plugin_lane: Option<(u32, u32)> = None;
        let mut points: Vec<crate::ui_shared::arrange_model::AutomationPoint> = match lane {
            0 => track.volume_automation.clone(),
            1 => track.pan_automation.clone(),
            lane_index => {
                let Some(lane_data) = track.plugin_automation.get((lane_index - 2) as usize) else {
                    self.set_transport_feedback("No automation lane selected".to_owned());
                    return false;
                };
                plugin_lane = Some((lane_data.plugin_index, lane_data.parameter_id));
                lane_data.points.clone()
            }
        };
        if effective.iter().any(|index| *index >= points.len()) {
            self.set_transport_feedback("No automation point selected".to_owned());
            return false;
        }
        let step = f32::from(self.clipboard_snap_step()) * direction;
        let mut targets: Vec<(usize, f32)> = Vec::new();
        for index in &effective {
            let target = (points[*index].beat + step).max(0.0);
            if (target - points[*index].beat).abs() < 1.0e-5 {
                continue;
            }
            let collision = points.iter().enumerate().any(|(other_index, other)| {
                !effective.contains(&other_index) && (other.beat - target).abs() < 0.01
            });
            if collision {
                self.status.set("AUTOMATION BEAT OCCUPIED".to_owned());
                return true;
            }
            targets.push((*index, target));
        }
        if targets.is_empty() {
            self.status.set(
                if direction < 0.0 {
                    "AUTOMATION AT START"
                } else {
                    "AUTOMATION NUDGE"
                }
                .to_owned(),
            );
            return true;
        }
        let expected: Vec<(f32, f32)> = targets
            .iter()
            .map(|(index, target)| (*target, points[*index].value))
            .collect();
        for (index, target) in &targets {
            points[*index].beat = *target;
        }
        let native = crate::ui_shared::arrange_model::pack_automation_points(&points, |beat| {
            core.beats_to_samples(beat) as f64
        });
        core.begin_undo_transaction("Nudge Automation Points");
        let accepted = if let Some((plugin_index, parameter_id)) = plugin_lane {
            core.set_plugin_automation(track_id, plugin_index, parameter_id, native)
        } else {
            core.set_automation_data(track_id, lane, native)
        };
        if engine_checked(accepted, "Automation edit", |msg| {
            self.set_transport_feedback(msg)
        }) {
            let ended = end_undo_checked(core, "Automation nudge", |msg| {
                self.set_transport_feedback(msg)
            });
            self.refresh_arrange_state(core);
            if ended {
                let refreshed = self.tracks.get();
                let lane_points: Vec<crate::ui_shared::arrange_model::AutomationPoint> = refreshed
                    .iter()
                    .find(|track| track.id == track_id)
                    .map(|track| match lane {
                        0 => track.volume_automation.clone(),
                        1 => track.pan_automation.clone(),
                        lane_index => track
                            .plugin_automation
                            .get((lane_index - 2) as usize)
                            .map(|lane_data| lane_data.points.clone())
                            .unwrap_or_default(),
                    })
                    .unwrap_or_default();
                let mut located: Vec<usize> = Vec::new();
                for (beat, value) in &expected {
                    if let Some(index) = lane_points.iter().position(|point| {
                        (point.beat - beat).abs() < 0.02 && (point.value - value).abs() < 1.0e-4
                    }) {
                        if !located.contains(&index) {
                            located.push(index);
                        }
                    }
                }
                if let Some(primary) = located.first().copied() {
                    self.auto_point.set(Some(primary));
                    self.auto_points
                        .set(located.iter().skip(1).copied().collect());
                }
                let moved = targets.len();
                self.status.set(if moved == 1 {
                    format!("AUTOMATION BEAT {:.2}", targets[0].1)
                } else {
                    format!("{moved} POINTS MOVED {step:+.2} BEATS")
                });
            }
            true
        } else {
            abort_undo_checked(core, "Automation nudge", |msg| {
                self.set_transport_feedback(msg)
            });
            self.refresh_arrange_state(core);
            false
        }
    }

    /// Alt+Up/Down in ARRANGE automation mode with selected points:
    /// trims every selected point value by delta inside the active
    /// lane clamp, in one undo transaction.
    fn adjust_selected_auto_values_keyboard(&self, delta: f32) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let effective = effective_auto_points(self.auto_point.get(), &self.auto_points.get());
        if effective.is_empty() {
            self.set_transport_feedback("No automation point selected".to_owned());
            return false;
        }
        let Some(core) = &self.core else { return false };
        let track_id = self.auto_track.get();
        let lane = self.auto_lane.get();
        let tracks = self.tracks.get();
        let Some(track) = tracks.iter().find(|track| track.id == track_id) else {
            self.set_transport_feedback("No automation lane selected".to_owned());
            return false;
        };
        let mut plugin_lane: Option<(u32, u32)> = None;
        let mut points: Vec<crate::ui_shared::arrange_model::AutomationPoint> = match lane {
            0 => track.volume_automation.clone(),
            1 => track.pan_automation.clone(),
            lane_index => {
                let Some(lane_data) = track.plugin_automation.get((lane_index - 2) as usize) else {
                    self.set_transport_feedback("No automation lane selected".to_owned());
                    return false;
                };
                plugin_lane = Some((lane_data.plugin_index, lane_data.parameter_id));
                lane_data.points.clone()
            }
        };
        if effective.iter().any(|index| *index >= points.len()) {
            self.set_transport_feedback("No automation point selected".to_owned());
            return false;
        }
        let (lower, upper) = match lane {
            0 => (0.0_f32, 2.0_f32),
            1 => (-1.0_f32, 1.0_f32),
            _ => (0.0_f32, 1.0_f32),
        };
        let mut last_value = 0.0_f32;
        let mut changed = 0usize;
        for index in &effective {
            if let Some(point) = points.get_mut(*index) {
                let next = (point.value + delta).clamp(lower, upper);
                if (next - point.value).abs() > 1.0e-5 {
                    point.value = next;
                    changed += 1;
                }
                last_value = next;
            }
        }
        if changed == 0 {
            self.status.set(
                if delta > 0.0 {
                    "AUTOMATION VALUE AT MAXIMUM"
                } else {
                    "AUTOMATION VALUE AT MINIMUM"
                }
                .to_owned(),
            );
            return true;
        }
        let native = crate::ui_shared::arrange_model::pack_automation_points(&points, |beat| {
            core.beats_to_samples(beat) as f64
        });
        core.begin_undo_transaction("Adjust Automation Values");
        let accepted = if let Some((plugin_index, parameter_id)) = plugin_lane {
            core.set_plugin_automation(track_id, plugin_index, parameter_id, native)
        } else {
            core.set_automation_data(track_id, lane, native)
        };
        if engine_checked(accepted, "Automation edit", |msg| {
            self.set_transport_feedback(msg)
        }) {
            let ended = end_undo_checked(core, "Automation value", |msg| {
                self.set_transport_feedback(msg)
            });
            self.refresh_arrange_state(core);
            if ended {
                self.status.set(if changed == 1 {
                    format!("AUTOMATION VALUE {last_value:.2}")
                } else {
                    format!("{changed} POINTS VALUE ADJUSTED")
                });
            }
            true
        } else {
            abort_undo_checked(core, "Automation value", |msg| {
                self.set_transport_feedback(msg)
            });
            self.refresh_arrange_state(core);
            false
        }
    }

    /// Alt+Shift+Up/Down in ARRANGE automation mode: scales the effective
    /// selected automation values by 1.10 or 0.90 through the shared
    /// transform helper (one undo transaction, lane-clamped) and mirrors
    /// the result message on the status line.
    fn scale_selected_auto_values_keyboard(&self, scale: f32) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        if effective_auto_points(self.auto_point.get(), &self.auto_points.get()).is_empty() {
            self.set_transport_feedback("No automation point selected".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Automation edit FAILED".to_owned());
            return false;
        };
        let committed = HirariAmeApp::transform_selected_auto_points(
            core,
            &self.tracks,
            &self.auto_point,
            &self.auto_points,
            &self.auto_track,
            &self.auto_lane,
            &self.arrange_locked,
            &self.transport_feedback,
            scale,
            0.0,
        );
        if committed {
            if let Some(message) = self.transport_feedback.get() {
                self.status.set(message);
            }
            true
        } else {
            false
        }
    }

    /// Copies the effective automation point selection from the active
    /// lane onto the internal automation clipboard, preserving relative
    /// beats, values and curve shapes. Returns false when nothing is
    /// selected.
    fn copy_selected_auto_points_keyboard(&self) -> bool {
        let effective = effective_auto_points(self.auto_point.get(), &self.auto_points.get());
        if effective.is_empty() {
            self.set_transport_feedback("No automation point selected".to_owned());
            return false;
        }
        let track_id = self.auto_track.get();
        let lane = self.auto_lane.get();
        let tracks = self.tracks.get();
        let Some(track) = tracks.iter().find(|track| track.id == track_id) else {
            self.set_transport_feedback("No automation lane selected".to_owned());
            return false;
        };
        let points: &[crate::ui_shared::arrange_model::AutomationPoint] = match lane {
            0 => &track.volume_automation,
            1 => &track.pan_automation,
            lane_index => {
                let Some(lane_data) = track.plugin_automation.get((lane_index - 2) as usize) else {
                    self.set_transport_feedback("No automation lane selected".to_owned());
                    return false;
                };
                &lane_data.points
            }
        };
        if effective.iter().any(|index| *index >= points.len()) {
            self.set_transport_feedback("No automation point selected".to_owned());
            return false;
        }
        let mut selected: Vec<_> = effective
            .iter()
            .filter_map(|index| points.get(*index))
            .collect();
        selected.sort_by(|a, b| a.beat.total_cmp(&b.beat));
        let base_beat = selected.first().map_or(0.0, |point| point.beat);
        let clipboard: Vec<AutoClipboardPoint> = selected
            .iter()
            .take(512)
            .map(|point| AutoClipboardPoint {
                offset_beats: (point.beat - base_beat).max(0.0),
                value: point.value,
                curve: point.curve,
            })
            .collect();
        let count = clipboard.len();
        self.auto_clipboard.set(clipboard);
        self.status.set(format!("{count} AUTOMATION POINTS COPIED"));
        true
    }

    /// Pastes the automation clipboard at the playhead on the active
    /// lane inside one undo transaction, clamping values to the lane
    /// range and merging points that land on an existing beat.
    fn paste_auto_points_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let clipboard = self.auto_clipboard.get();
        if clipboard.is_empty() {
            self.set_transport_feedback("No automation points copied".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Automation edit FAILED".to_owned());
            return false;
        };
        let track_id = self.auto_track.get();
        let lane = self.auto_lane.get();
        let tracks = self.tracks.get();
        let Some(track) = tracks.iter().find(|track| track.id == track_id) else {
            self.set_transport_feedback("No automation lane selected".to_owned());
            return false;
        };
        let mut plugin_lane: Option<(u32, u32)> = None;
        let mut points: Vec<crate::ui_shared::arrange_model::AutomationPoint> = match lane {
            0 => track.volume_automation.clone(),
            1 => track.pan_automation.clone(),
            lane_index => {
                let Some(lane_data) = track.plugin_automation.get((lane_index - 2) as usize) else {
                    self.set_transport_feedback("No automation lane selected".to_owned());
                    return false;
                };
                plugin_lane = Some((lane_data.plugin_index, lane_data.parameter_id));
                lane_data.points.clone()
            }
        };
        let base = f64::from(self.playhead_beats.get().max(0.0));
        let (lower, upper) = match lane {
            0 => (0.0_f32, 2.0_f32),
            1 => (-1.0_f32, 1.0_f32),
            _ => (0.0_f32, 1.0_f32),
        };
        let mut pasted_beats: Vec<f32> = Vec::new();
        for entry in clipboard.iter().take(512) {
            let beat = (base + f64::from(entry.offset_beats)) as f32;
            let value = entry.value.clamp(lower, upper);
            if let Some(existing) = points
                .iter_mut()
                .find(|point| (point.beat - beat).abs() < 1.0e-3)
            {
                existing.value = value;
                existing.curve = entry.curve;
            } else {
                points.push(crate::ui_shared::arrange_model::AutomationPoint {
                    beat,
                    value,
                    curve: entry.curve,
                });
            }
            pasted_beats.push(beat);
        }
        let count = pasted_beats.len();
        points.sort_by(|a, b| a.beat.total_cmp(&b.beat));
        let native = crate::ui_shared::arrange_model::pack_automation_points(&points, |beat| {
            core.beats_to_samples(beat) as f64
        });
        core.begin_undo_transaction("Paste Automation");
        let accepted = if let Some((plugin_index, parameter_id)) = plugin_lane {
            core.set_plugin_automation(track_id, plugin_index, parameter_id, native)
        } else {
            core.set_automation_data(track_id, lane, native)
        };
        if engine_checked(accepted, "Automation edit", |msg| {
            self.set_transport_feedback(msg)
        }) {
            let ended = end_undo_checked(core, "Paste automation", |msg| {
                self.set_transport_feedback(msg)
            });
            self.refresh_arrange_state(core);
            if ended {
                let refreshed = self.tracks.get();
                let lane_points: Vec<crate::ui_shared::arrange_model::AutomationPoint> = refreshed
                    .iter()
                    .find(|track| track.id == track_id)
                    .map(|track| match lane {
                        0 => track.volume_automation.clone(),
                        1 => track.pan_automation.clone(),
                        lane_index => track
                            .plugin_automation
                            .get((lane_index - 2) as usize)
                            .map(|lane_data| lane_data.points.clone())
                            .unwrap_or_default(),
                    })
                    .unwrap_or_default();
                let mut located: Vec<usize> = Vec::new();
                for beat in &pasted_beats {
                    if let Some(index) = lane_points
                        .iter()
                        .position(|point| (point.beat - beat).abs() < 0.02)
                    {
                        if !located.contains(&index) {
                            located.push(index);
                        }
                    }
                }
                if let Some(primary) = located.first().copied() {
                    self.auto_point.set(Some(primary));
                    self.auto_points
                        .set(located.iter().skip(1).copied().collect());
                }
                self.status
                    .set(format!("{count} AUTOMATION POINTS PASTED @ {base:.2}"));
            }
            true
        } else {
            abort_undo_checked(core, "Paste automation", |msg| {
                self.set_transport_feedback(msg)
            });
            self.refresh_arrange_state(core);
            false
        }
    }

    /// Copies then deletes the effective automation selection (the
    /// delete path commits the single undo transaction).
    fn cut_selected_auto_points_keyboard(&self) -> bool {
        if !self.copy_selected_auto_points_keyboard() {
            return false;
        }
        let count = self.auto_clipboard.get().len();
        self.delete_selected_auto_point_keyboard();
        if self.auto_point.get().is_none() && self.auto_points.get().is_empty() {
            self.status.set(format!("{count} AUTOMATION POINTS CUT"));
            true
        } else {
            false
        }
    }

    /// Selects every automation point on the active lane (Ctrl/Cmd+A in
    /// automation mode).
    fn select_all_auto_points_keyboard(&self) -> bool {
        let track_id = self.auto_track.get();
        let lane = self.auto_lane.get();
        let tracks = self.tracks.get();
        let Some(track) = tracks.iter().find(|track| track.id == track_id) else {
            self.status.set("NO AUTOMATION LANE SELECTED".to_owned());
            return false;
        };
        let points_len = match lane {
            0 => track.volume_automation.len(),
            1 => track.pan_automation.len(),
            lane_index => match track.plugin_automation.get((lane_index - 2) as usize) {
                Some(lane_data) => lane_data.points.len(),
                None => {
                    self.status.set("NO AUTOMATION LANE SELECTED".to_owned());
                    return false;
                }
            },
        };
        if points_len == 0 {
            self.auto_point.set(None);
            self.auto_points.set(Vec::new());
            self.status.set("NO AUTOMATION POINTS".to_owned());
            return true;
        }
        self.auto_point.set(Some(0));
        self.auto_points.set((1..points_len).collect());
        self.status
            .set(format!("{points_len} AUTOMATION POINTS SELECTED"));
        true
    }

    /// Ctrl/Cmd+Alt+Shift+L in ARRANGE automation mode / Arrange menu:
    /// clears every point on the active automation lane in one undo
    /// transaction (shares the toolbar lane clear).
    fn clear_auto_lane_keyboard(&self) -> bool {
        let Some(core) = &self.core else {
            self.set_transport_feedback("Automation edit FAILED".to_owned());
            return false;
        };
        let cleared = HirariAmeApp::clear_active_auto_lane(
            core,
            &self.tracks,
            &self.auto_point,
            &self.auto_points,
            &self.auto_track,
            &self.auto_lane,
            &self.arrange_locked,
            &self.transport_feedback,
        );
        if cleared {
            self.status.set("AUTOMATION LANE CLEARED".to_owned());
            true
        } else {
            false
        }
    }

    /// E in ARRANGE automation mode / Arrange menu: cycles the curve
    /// shape of every selected automation point on the active lane
    /// (Shortcut -> Linear -> Step -> Bezier -> Shortcut) inside one
    /// undo transaction.
    fn cycle_selected_auto_curve_action(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let effective = effective_auto_points(self.auto_point.get(), &self.auto_points.get());
        if effective.is_empty() {
            self.set_transport_feedback("No automation point selected".to_owned());
            return false;
        }
        let Some(core) = &self.core else { return false };
        use hirari_core_bridge::project_contracts::Curve;
        let track_id = self.auto_track.get();
        let lane = self.auto_lane.get();
        let tracks = self.tracks.get();
        let Some(track) = tracks.iter().find(|track| track.id == track_id) else {
            self.set_transport_feedback("No automation lane selected".to_owned());
            return false;
        };
        let mut plugin_lane: Option<(u32, u32)> = None;
        let mut points: Vec<crate::ui_shared::arrange_model::AutomationPoint> = match lane {
            0 => track.volume_automation.clone(),
            1 => track.pan_automation.clone(),
            lane_index => {
                let Some(lane_data) = track.plugin_automation.get((lane_index - 2) as usize) else {
                    self.set_transport_feedback("No automation lane selected".to_owned());
                    return false;
                };
                plugin_lane = Some((lane_data.plugin_index, lane_data.parameter_id));
                lane_data.points.clone()
            }
        };
        if effective.iter().any(|index| *index >= points.len()) {
            self.set_transport_feedback("No automation point selected".to_owned());
            return false;
        }
        let mut next_curve = None;
        for index in &effective {
            if let Some(point) = points.get_mut(*index) {
                let cycled = match point.curve {
                    Curve::Shortcut(weight) => {
                        let next = if weight <= -0.25 {
                            0.0
                        } else if weight < 0.25 {
                            0.5
                        } else {
                            -0.5
                        };
                        Curve::Shortcut(next)
                    }
                    Curve::Shaped(_) => Curve::Shortcut(0.0),
                };
                point.curve = cycled;
                next_curve = Some(cycled);
            }
        }
        let Some(next_curve) = next_curve else {
            self.set_transport_feedback("No automation point selected".to_owned());
            return false;
        };
        let native = crate::ui_shared::arrange_model::pack_automation_points(&points, |beat| {
            core.beats_to_samples(beat) as f64
        });
        core.begin_undo_transaction("Cycle Automation Curve");
        let accepted = if let Some((plugin_index, parameter_id)) = plugin_lane {
            core.set_plugin_automation(track_id, plugin_index, parameter_id, native)
        } else {
            core.set_automation_data(track_id, lane, native)
        };
        if engine_checked(accepted, "Automation edit", |msg| {
            self.set_transport_feedback(msg)
        }) {
            let ended = end_undo_checked(core, "Automation curve", |msg| {
                self.set_transport_feedback(msg)
            });
            self.refresh_arrange_state(core);
            if ended {
                let name = crate::ui_shared::arrange_model::curve_shape_name(next_curve);
                self.status.set(if effective.len() == 1 {
                    format!("AUTOMATION CURVE {name}")
                } else {
                    format!("{} POINTS CURVE {name}", effective.len())
                });
            }
            true
        } else {
            abort_undo_checked(core, "Automation curve", |msg| {
                self.set_transport_feedback(msg)
            });
            self.refresh_arrange_state(core);
            false
        }
    }

    fn set_cycle_from_selection_action(&self) -> bool {
        let Some((start, end)) = self.selected_clip_bounds() else {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        };
        if !(start.is_finite() && end.is_finite()) || end <= start {
            self.set_transport_feedback("Set loop range FAILED".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Set loop range FAILED".to_owned());
            return false;
        };
        if !core.set_cycle_range(
            core.beats_to_samples(f64::from(start)),
            core.beats_to_samples(f64::from(end)),
            true,
        ) {
            self.set_transport_feedback("Set loop range FAILED".to_owned());
            return false;
        }
        self.loop_enabled.set(true);
        self.cycle_start_beats.set(start);
        self.cycle_end_beats.set(end);
        self.status.set(format!("CYCLE RANGE {start:.2}–{end:.2}"));
        true
    }

    /// Q in the MIDI editor: quantize the current track at the cycled
    /// strength with the same Core call and engine republish as the Q
    /// toolbar button, then bump the piano dirty/revision pair so the
    /// roll repaints.
    fn quantize_piano_track_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let track = self.piano_track.get();
        if track == 0 {
            self.status.set("No track selected".to_owned());
            return false;
        }
        let Some(core) = &self.core else { return false };
        const QUANTIZE_STRENGTHS: [f32; 4] = [1.0, 0.75, 0.5, 0.25];
        let step = 4.0 / self.arrange_snap_division.get().max(1.0);
        let strength = QUANTIZE_STRENGTHS[(self.quantize_strength.get() as usize).min(3)];
        if core.quantize_track_midi(track, step, strength) {
            republish_notes_from_engine(core, &self.piano_notes);
            self.dirty_piano
                .set((track, self.dirty_piano.get().1.wrapping_add(1)));
            self.piano_scene_revision
                .set(self.piano_scene_revision.get().wrapping_add(1));
            self.status
                .set(format!("QUANTIZED · {}%", (strength * 100.0) as u32));
            true
        } else {
            self.set_transport_feedback("Quantize FAILED".to_owned());
            false
        }
    }

    /// Ctrl/Cmd+Alt+Shift+H in the MIDI editor: deterministic seeded
    /// timing/velocity humanize on the current track through the same
    /// Core call as the HUMANIZE button, then republish the roll.
    fn humanize_piano_track_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let track = self.piano_track.get();
        if track == 0 {
            self.status.set("No track selected".to_owned());
            return false;
        }
        let Some(core) = &self.core else { return false };
        if core.humanize_track_midi(track, 0.05, 20, 0x9E3779B97F4A7C15) {
            republish_notes_from_engine(core, &self.piano_notes);
            self.dirty_piano
                .set((track, self.dirty_piano.get().1.wrapping_add(1)));
            self.piano_scene_revision
                .set(self.piano_scene_revision.get().wrapping_add(1));
            self.status.set("HUMANIZED · 5% / 20 VEL".to_owned());
            true
        } else {
            self.set_transport_feedback("Humanize FAILED".to_owned());
            false
        }
    }

    /// Ctrl/Cmd+Alt+Shift+W in the MIDI editor: 50% swing on the current
    /// track at the current snap subdivision, same Core call as the
    /// SWING button, then republish the roll.
    fn swing_piano_track_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let track = self.piano_track.get();
        if track == 0 {
            self.status.set("No track selected".to_owned());
            return false;
        }
        let Some(core) = &self.core else { return false };
        let division = self.arrange_snap_division.get().max(1.0);
        let step = 4.0 / division;
        if core.swing_track_midi(track, step, 0.5) {
            republish_notes_from_engine(core, &self.piano_notes);
            self.dirty_piano
                .set((track, self.dirty_piano.get().1.wrapping_add(1)));
            self.piano_scene_revision
                .set(self.piano_scene_revision.get().wrapping_add(1));
            self.status
                .set(format!("SWUNG · 50% @ 1/{}", division as u32));
            true
        } else {
            self.set_transport_feedback("Swing FAILED".to_owned());
            false
        }
    }

    /// Ctrl/Cmd+Alt+Shift+G in the MIDI editor: applies the selected
    /// groove template to the effective selected notes range (or the
    /// whole track when nothing is selected) at the cycled quantize
    /// strength, mirroring the piano toolbar APPLY button.
    fn apply_groove_piano_track_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Apply groove FAILED".to_owned());
            return false;
        };
        let track_id = self.piano_track.get();
        if track_id == 0 {
            self.set_transport_feedback("No track selected".to_owned());
            return false;
        }
        let groove_id = self.groove_selected.get();
        if groove_id == 0 {
            self.set_transport_feedback("No groove selected".to_owned());
            return false;
        }
        const STRENGTHS: [f32; 4] = [1.0, 0.75, 0.5, 0.25];
        let strength = STRENGTHS[(self.quantize_strength.get() as usize).min(3)];
        let notes = self.piano_notes.get();
        let mut range: Option<(f32, f32)> = None;
        for index in self.keyboard_effective_selected_notes() {
            if let Some(note) = notes.get(index).filter(|note| note.track_id == track_id) {
                let start = note.start_beat;
                let end = note.start_beat + note.length_beats.max(0.0);
                range = Some(match range {
                    Some((lo, hi)) => (lo.min(start), hi.max(end)),
                    None => (start, end),
                });
            }
        }
        let applied = match range {
            Some((start, end)) if end > start => core.apply_groove_to_midi_range(
                track_id,
                core.beats_to_samples(f64::from(start.max(0.0))),
                core.beats_to_samples(f64::from(end.max(0.0))),
                groove_id,
                strength,
            ),
            _ => core.apply_groove_to_track_midi(track_id, groove_id, strength),
        };
        if engine_checked(applied, "Apply groove", |msg| {
            self.set_transport_feedback(msg)
        }) {
            republish_notes_from_engine(core, &self.piano_notes);
            self.dirty_piano
                .set((track_id, self.dirty_piano.get().1.wrapping_add(1)));
            self.piano_scene_revision
                .set(self.piano_scene_revision.get().wrapping_add(1));
            let name = self
                .groove_templates
                .get()
                .iter()
                .find(|groove| groove.id == groove_id)
                .map(|groove| groove.name.clone())
                .unwrap_or_else(|| groove_id.to_string());
            self.status.set(format!("GROOVE APPLIED: {name}"));
            true
        } else {
            false
        }
    }

    /// Ctrl/Cmd+Alt+Shift+T in the MIDI editor: extracts a groove template
    /// from the effective selected notes range (or the whole track) at
    /// the current snap grid, selects the new template and refreshes the
    /// groove mirror, mirroring the piano toolbar EXTRACT button.
    fn extract_groove_piano_track_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Extract groove FAILED".to_owned());
            return false;
        };
        let track_id = self.piano_track.get();
        if track_id == 0 {
            self.set_transport_feedback("No track selected".to_owned());
            return false;
        }
        let notes = self.piano_notes.get();
        let mut range: Option<(f32, f32)> = None;
        for index in self.keyboard_effective_selected_notes() {
            if let Some(note) = notes.get(index).filter(|note| note.track_id == track_id) {
                let start = note.start_beat;
                let end = note.start_beat + note.length_beats.max(0.0);
                range = Some(match range {
                    Some((lo, hi)) => (lo.min(start), hi.max(end)),
                    None => (start, end),
                });
            }
        }
        let (start_sample, end_sample) = match range {
            Some((start, end)) if end > start => (
                core.beats_to_samples(f64::from(start.max(0.0))),
                core.beats_to_samples(f64::from(end.max(0.0))),
            ),
            _ => (0, u64::MAX / 4),
        };
        let grid = 4.0 / self.arrange_snap_division.get().max(1.0);
        match core.extract_groove_from_midi(track_id, grid, start_sample, end_sample) {
            Some(id) => {
                self.groove_selected.set(id);
                let parsed =
                    crate::ui_shared::arrange_model::try_parse_grooves(&core.grooves_json());
                let name = parsed
                    .as_ref()
                    .and_then(|templates| {
                        templates
                            .iter()
                            .find(|groove| groove.id == id)
                            .map(|groove| groove.name.clone())
                    })
                    .unwrap_or_else(|| id.to_string());
                if let Some(templates) = parsed {
                    self.groove_templates.set(templates);
                }
                self.status.set(format!("GROOVE EXTRACTED: {name}"));
                true
            }
            None => {
                engine_checked(false, "Extract groove", |msg| {
                    self.set_transport_feedback(msg)
                });
                false
            }
        }
    }

    /// Ctrl/Cmd+Alt+Shift+K in the MIDI editor: converts the current
    /// track clip controller lanes (pitch bend and enabled CC lanes) into
    /// per-note expression curves through the Core Cubase-default setup,
    /// then republishes the roll and reports the converted summary.
    fn convert_controllers_to_note_expression_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("NOTE EXPRESSION CONVERT FAILED".to_owned());
            return false;
        };
        let track_id = self.piano_track.get();
        if track_id == 0 {
            self.set_transport_feedback("No track selected".to_owned());
            return false;
        }
        let summary: Option<serde_json::Value> = serde_json::from_str(
            &core.convert_midi_controllers_to_note_expression_json(track_id, ""),
        )
        .ok();
        let Some(summary) = summary.filter(|summary| summary["ok"] == serde_json::json!(true))
        else {
            self.set_transport_feedback("NOTE EXPRESSION CONVERT FAILED".to_owned());
            return false;
        };
        let converted = summary["converted_points"].as_u64().unwrap_or(0);
        let remaining = summary["remaining_events"].as_u64().unwrap_or(0);
        let updated = summary["updated_notes"].as_u64().unwrap_or(0);
        republish_notes_from_engine(core, &self.piano_notes);
        self.dirty_piano
            .set((track_id, self.dirty_piano.get().1.wrapping_add(1)));
        self.piano_scene_revision
            .set(self.piano_scene_revision.get().wrapping_add(1));
        self.status.set(format!(
            "NOTE EXPRESSION: {converted} POINTS ON {updated} NOTES ({remaining} LEFT)"
        ));
        true
    }

    /// Ctrl/Cmd+Alt+Shift+J in the MIDI editor: deterministic seeded
    /// timing and velocity humanize scoped to the effective selected
    /// notes only (one keyboard_replace_notes undo entry), leaving
    /// unselected notes untouched and reporting N NOTES HUMANIZED.
    fn humanize_selected_notes_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        if self.core.is_none() {
            self.set_transport_feedback("MIDI edit FAILED".to_owned());
            return false;
        }
        let track_id = self.piano_track.get();
        if track_id == 0 {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        }
        let existing = self.piano_notes.get();
        let valid: Vec<usize> = self
            .keyboard_effective_selected_notes()
            .into_iter()
            .filter(|index| *index < existing.len() && existing[*index].track_id == track_id)
            .collect();
        if valid.is_empty() {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        }
        const TIMING_STEPS: [f32; 7] = [-1.0, 0.0, 1.0, 0.0, -1.0, 1.0, 0.0];
        const VELOCITY_STEPS: [i32; 7] = [-3, 2, -1, 3, -2, 1, 0];
        let mut notes = existing.clone();
        let mut changed = 0usize;
        for (ordinal, index) in valid.iter().enumerate() {
            let note = &mut notes[*index];
            let start = (note.start_beat + TIMING_STEPS[ordinal % 7] * 0.01).max(0.0);
            let velocity =
                (i32::from(note.velocity) + VELOCITY_STEPS[ordinal % 7]).clamp(1, 127) as u8;
            if (start - note.start_beat).abs() > 1.0e-6 || velocity != note.velocity {
                note.start_beat = start;
                note.velocity = velocity;
                changed += 1;
            }
        }
        if changed == 0 {
            self.status.set("NO VELOCITY CHANGE".to_owned());
            return true;
        }
        if self.keyboard_replace_notes(notes) {
            self.status.set(format!("{changed} NOTES HUMANIZED"));
            true
        } else {
            false
        }
    }

    /// Ctrl/Cmd+Alt+Shift+Y in the MIDI editor: copies the primary
    /// selected note expression curves onto every other selected note on
    /// the same track (Core copy_midi_note_expression, one undo step),
    /// then republishes the roll and reports the copied note count.
    fn copy_note_expression_to_selected_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("NOTE EXPRESSION COPY FAILED".to_owned());
            return false;
        };
        let track_id = self.piano_track.get();
        let existing = self.piano_notes.get();
        let Some(index) = self.selected_note.get() else {
            self.set_transport_feedback("NOTE EXPRESSION NEEDS A SELECTED NOTE".to_owned());
            return false;
        };
        let Some(source) = existing
            .get(index)
            .cloned()
            .filter(|note| note.track_id == track_id)
        else {
            self.set_transport_feedback("NOTE EXPRESSION NEEDS A SELECTED NOTE".to_owned());
            return false;
        };
        let targets: Vec<(u64, u8)> = self
            .keyboard_effective_selected_notes()
            .into_iter()
            .filter(|selected| *selected != index)
            .filter_map(|selected| existing.get(selected).cloned())
            .filter(|note| note.track_id == track_id)
            .map(|note| {
                (
                    core.beats_to_samples(f64::from(note.start_beat.max(0.0))),
                    note.pitch,
                )
            })
            .collect();
        if targets.is_empty() {
            self.set_transport_feedback("NOTE EXPRESSION NEEDS ANOTHER SELECTED NOTE".to_owned());
            return false;
        }
        let start = core.beats_to_samples(f64::from(source.start_beat.max(0.0)));
        let copied =
            core.copy_midi_note_expression(source.track_id, start, source.pitch, targets, None);
        if copied > 0 {
            republish_notes_from_engine(core, &self.piano_notes);
            self.dirty_piano
                .set((track_id, self.dirty_piano.get().1.wrapping_add(1)));
            self.piano_scene_revision
                .set(self.piano_scene_revision.get().wrapping_add(1));
            self.status
                .set(format!("NOTE EXPRESSION COPIED TO {copied} NOTES"));
            true
        } else {
            self.set_transport_feedback("NOTE EXPRESSION COPY FAILED".to_owned());
            false
        }
    }

    /// Ctrl/Cmd+Alt+Shift+O in the MIDI editor: trims same-pitch
    /// overlaps between selected on-track notes so an earlier note ends
    /// at the next note start, inside one keyboard_replace_notes undo
    /// entry, leaving unselected notes untouched.
    fn delete_selected_note_overlaps_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        if self.core.is_none() {
            self.set_transport_feedback("MIDI edit FAILED".to_owned());
            return false;
        }
        let track_id = self.piano_track.get();
        if track_id == 0 {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        }
        let existing = self.piano_notes.get();
        let valid: Vec<usize> = self
            .keyboard_effective_selected_notes()
            .into_iter()
            .filter(|index| *index < existing.len() && existing[*index].track_id == track_id)
            .collect();
        if valid.is_empty() {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        }
        let mut notes = existing.clone();
        let mut groups: std::collections::BTreeMap<u8, Vec<usize>> =
            std::collections::BTreeMap::new();
        for index in &valid {
            groups.entry(notes[*index].pitch).or_default().push(*index);
        }
        let mut trimmed = 0usize;
        for indexes in groups.values_mut() {
            indexes.sort_by(|a, b| {
                notes[*a]
                    .start_beat
                    .total_cmp(&notes[*b].start_beat)
                    .then_with(|| a.cmp(b))
            });
            for pair in indexes.windows(2) {
                let (earlier, later) = (pair[0], pair[1]);
                let earlier_start = notes[earlier].start_beat;
                let next_start = notes[later].start_beat;
                if earlier_start >= next_start - 1.0e-4 {
                    continue;
                }
                let max_length = (next_start - earlier_start).max(0.015625);
                if notes[earlier].length_beats > max_length + 1.0e-4 {
                    notes[earlier].length_beats = max_length;
                    trimmed += 1;
                }
            }
        }
        if trimmed == 0 {
            self.status.set("NO NOTE OVERLAPS".to_owned());
            return true;
        }
        if self.keyboard_replace_notes(notes) {
            self.status.set(format!("{trimmed} NOTE OVERLAPS REMOVED"));
            true
        } else {
            false
        }
    }

    /// Ctrl/Cmd+Alt+Shift+V in the MIDI editor: ramps the selected
    /// on-track note velocities linearly from 40 to 120 in start-beat
    /// order through one keyboard_replace_notes undo entry.
    fn ramp_selected_note_velocity_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        if self.core.is_none() {
            self.set_transport_feedback("MIDI edit FAILED".to_owned());
            return false;
        }
        let track_id = self.piano_track.get();
        if track_id == 0 {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        }
        let existing = self.piano_notes.get();
        let valid: Vec<usize> = self
            .keyboard_effective_selected_notes()
            .into_iter()
            .filter(|index| *index < existing.len() && existing[*index].track_id == track_id)
            .collect();
        if valid.is_empty() {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        }
        let mut order = valid;
        order.sort_by(|a, b| {
            existing[*a]
                .start_beat
                .total_cmp(&existing[*b].start_beat)
                .then_with(|| existing[*a].pitch.cmp(&existing[*b].pitch))
                .then_with(|| a.cmp(b))
        });
        let count = order.len();
        let mut notes = existing.clone();
        let mut changed = 0usize;
        for (position, index) in order.into_iter().enumerate() {
            let target = if count <= 1 {
                80.0_f32
            } else {
                40.0 + 80.0 * (position as f32) / ((count - 1) as f32)
            };
            let next = target.round().clamp(1.0, 127.0) as u8;
            if notes[index].velocity != next {
                notes[index].velocity = next;
                changed += 1;
            }
        }
        if changed == 0 {
            self.status.set("VELOCITY ALREADY RAMPED".to_owned());
            return true;
        }
        if self.keyboard_replace_notes(notes) {
            self.status.set(if count == 1 {
                "NOTE VELOCITY 80".to_owned()
            } else {
                format!("{count} NOTES VELOCITY RAMPED 40→120")
            });
            true
        } else {
            false
        }
    }

    /// Ctrl/Cmd+Alt+Shift+F in the MIDI editor: sets every selected
    /// on-track note length to the current snap step through one
    /// keyboard_replace_notes undo entry.
    fn set_selected_note_fixed_length_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        if self.core.is_none() {
            self.set_transport_feedback("MIDI edit FAILED".to_owned());
            return false;
        }
        let track_id = self.piano_track.get();
        if track_id == 0 {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        }
        let existing = self.piano_notes.get();
        let valid: Vec<usize> = self
            .keyboard_effective_selected_notes()
            .into_iter()
            .filter(|index| *index < existing.len() && existing[*index].track_id == track_id)
            .collect();
        if valid.is_empty() {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        }
        let length = self.clipboard_snap_step().max(0.015625);
        let mut notes = existing.clone();
        let mut changed = 0usize;
        for index in valid {
            if (notes[index].length_beats - length).abs() > 1.0e-4 {
                notes[index].length_beats = length;
                changed += 1;
            }
        }
        if changed == 0 {
            self.status.set("NOTE LENGTHS ALREADY SET".to_owned());
            return true;
        }
        if self.keyboard_replace_notes(notes) {
            self.status.set(if changed == 1 {
                format!("NOTE LENGTH {length:.2} BEATS")
            } else {
                format!("{changed} NOTES LENGTH SET TO {length:.2} BEATS")
            });
            true
        } else {
            false
        }
    }

    /// Ctrl/Cmd+Alt+Shift+] / [ in the MIDI editor: doubles or halves
    /// the length of every selected on-track note through one
    /// keyboard_replace_notes undo entry, clamped to 0.015625..64 beats.
    fn scale_selected_note_lengths_keyboard(&self, factor: f32) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        if self.core.is_none() {
            self.set_transport_feedback("MIDI edit FAILED".to_owned());
            return false;
        }
        let track_id = self.piano_track.get();
        if track_id == 0 {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        }
        let existing = self.piano_notes.get();
        let valid: Vec<usize> = self
            .keyboard_effective_selected_notes()
            .into_iter()
            .filter(|index| *index < existing.len() && existing[*index].track_id == track_id)
            .collect();
        if valid.is_empty() {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        }
        let mut notes = existing.clone();
        let mut changed = 0usize;
        let mut last_length = 0.0_f32;
        for index in valid {
            let next = (notes[index].length_beats * factor).clamp(0.015625, 64.0);
            if (next - notes[index].length_beats).abs() > 1.0e-4 {
                notes[index].length_beats = next;
                changed += 1;
                last_length = next;
            }
        }
        if changed == 0 {
            self.status.set("NOTE LENGTHS UNCHANGED".to_owned());
            return true;
        }
        if self.keyboard_replace_notes(notes) {
            self.status.set(if changed == 1 {
                format!("NOTE LENGTH {last_length:.2} BEATS")
            } else if factor > 1.0 {
                format!("{changed} NOTES LENGTHS DOUBLED")
            } else {
                format!("{changed} NOTES LENGTHS HALVED")
            });
            true
        } else {
            false
        }
    }

    /// Ctrl/Cmd+Alt+Shift+X in the MIDI editor: clears every expression
    /// curve on the effective note selection inside one undo
    /// transaction, then republishes the roll.
    fn clear_selected_note_expression_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Note expression clear FAILED".to_owned());
            return false;
        };
        let track_id = self.piano_track.get();
        let existing = self.piano_notes.get();
        let selected = self.keyboard_effective_selected_notes();
        if selected.is_empty() || track_id == 0 {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        }
        let targets: Vec<PianoNote> = selected
            .into_iter()
            .filter_map(|index| existing.get(index).cloned())
            .filter(|note| note.track_id == track_id && !note.note_expression.is_empty())
            .collect();
        if targets.is_empty() {
            self.status
                .set("NO NOTE EXPRESSION ON SELECTION".to_owned());
            return false;
        }
        core.begin_undo_transaction("Edit MIDI Notes");
        let mut cleared = 0usize;
        for note in &targets {
            let start = core.beats_to_samples(f64::from(note.start_beat.max(0.0)));
            if core.clear_midi_note_expression(track_id, start, note.pitch) {
                cleared += 1;
            }
        }
        if cleared == 0 {
            let _ = core.abort_undo_transaction();
            self.set_transport_feedback("Note expression clear FAILED".to_owned());
            return false;
        }
        let ended = end_undo_checked(core, "Note expression clear", |msg| {
            self.set_transport_feedback(msg)
        });
        republish_notes_from_engine(core, &self.piano_notes);
        self.dirty_piano
            .set((track_id, self.dirty_piano.get().1.wrapping_add(1)));
        self.piano_scene_revision
            .set(self.piano_scene_revision.get().wrapping_add(1));
        self.status
            .set(format!("{cleared} NOTES NOTE EXPRESSION CLEARED"));
        ended
    }

    /// Ctrl/Cmd+Alt+Shift+R in the MIDI editor: writes the current
    /// track note-expression curves into its clip controller lanes
    /// (same Core call as the Note Expression card RENDER TO LANES
    /// button). Controller lanes are not undoable, so the status line
    /// reports exactly how many lanes and points were written.
    fn render_note_expression_to_lanes_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Note expression render FAILED".to_owned());
            return false;
        };
        let track_id = self.piano_track.get();
        let summary: Option<serde_json::Value> = serde_json::from_str(
            &core.render_midi_note_expression_to_controller_lanes_json(track_id),
        )
        .ok();
        let Some(summary) = summary.filter(|summary| summary["ok"] == serde_json::json!(true))
        else {
            self.set_transport_feedback("Note expression render FAILED".to_owned());
            return false;
        };
        let points = summary["converted_points"].as_u64().unwrap_or(0);
        let lanes = summary["lanes_written"].as_u64().unwrap_or(0);
        let unmapped = summary["unmapped_curves"].as_u64().unwrap_or(0);
        self.dirty_piano
            .set((track_id, self.dirty_piano.get().1.wrapping_add(1)));
        self.piano_scene_revision
            .set(self.piano_scene_revision.get().wrapping_add(1));
        self.status.set(if unmapped > 0 {
            format!("NOTE EXPR RENDERED · {points} PTS / {lanes} LANES / {unmapped} UNMAPPED")
        } else {
            format!("NOTE EXPR RENDERED · {points} PTS / {lanes} LANES")
        });
        true
    }

    /// Duplicates one track through Core (one Duplicate Track undo
    /// entry), refreshes the mirror and selects the copy with its clip
    /// selection cleared. Shared by the Track menu, context menu and
    /// Ctrl/Cmd+Alt+D.
    fn duplicate_track_by_id(&self, track_id: u32) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        let Some(core) = &self.core else { return };
        let new_id = core.duplicate_track(track_id);
        if new_id == 0 {
            self.set_transport_feedback("Could not duplicate track".to_owned());
            return;
        }
        self.refresh_arrange_state(core);
        self.piano_track.set(new_id);
        self.selected_clip.set(None);
        self.selected_clips.set(Vec::new());
        let name = self.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|track| track.id == new_id)
                .map(|track| track.name.clone())
                .unwrap_or_default()
        });
        self.status.set(if name.trim().is_empty() {
            "TRACK DUPLICATED".to_owned()
        } else {
            format!("TRACK DUPLICATED · {}", name.trim())
        });
    }

    /// Mix menu reset: selected track volume to unity (0 dB).
    fn reset_selected_mixer_volume(&self) {
        let selected = self.piano_track.get();
        if selected == 0 {
            self.status.set("No track selected".to_owned());
            return;
        }
        let Some(core) = &self.core else { return };
        if core.set_volume(selected, 1.0) {
            self.refresh_arrange_state(core);
            self.status.set("TRACK VOLUME 1.00".to_owned());
        } else {
            self.set_transport_feedback("Could not set track volume".to_owned());
        }
    }

    /// Mix menu reset: selected track pan centered.
    fn reset_selected_mixer_pan(&self) {
        let selected = self.piano_track.get();
        if selected == 0 {
            self.status.set("No track selected".to_owned());
            return;
        }
        let Some(core) = &self.core else { return };
        if core.set_pan(selected, 0.0) {
            self.refresh_arrange_state(core);
            self.status.set("TRACK PAN +0.00".to_owned());
        } else {
            self.set_transport_feedback("Could not set track pan".to_owned());
        }
    }

    /// Undo History command: opens the PROJECT workspace where the
    /// live UNDO HISTORY card paints, keeping the current selection and
    /// reporting on the status line.
    fn open_undo_history_action(&self) {
        self.show_undo_history_overlay.set(true);
        self.show_spotlight.set(false);
        self.status.set("UNDO HISTORY".to_owned());
    }

    /// Show All Hidden Tracks (Track menu): clears the hidden flag on
    /// every hidden track via the Core diagnostic setter and republishes
    /// the arrangement mirror. Reports when there is nothing hidden.
    fn show_all_hidden_tracks_action(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let Some(core) = &self.core else { return false };
        let hidden: Vec<u32> = self.tracks.with(|tracks| {
            tracks
                .iter()
                .filter(|track| track.hidden)
                .map(|track| track.id)
                .collect()
        });
        if hidden.is_empty() {
            self.status.set("NO HIDDEN TRACKS".to_owned());
            return true;
        }
        let mut ok = true;
        for track_id in &hidden {
            ok &= diagnostic_ok(&core.set_track_hidden_diagnostic_json(*track_id, false));
        }
        self.refresh_arrange_state(core);
        if ok {
            self.status.set(format!("{} TRACKS SHOWN", hidden.len()));
        } else {
            self.set_transport_feedback("Could not show every hidden track".to_owned());
        }
        ok
    }

    /// Toggles one clip's reverse flag through Core set_region_reverse
    /// (audio regions only), refreshes the mirror and reports.
    fn toggle_ctx_clip_reverse(&self, track_id: u32, clip_id: i32) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        let Some((reverse, midi, locked)) = self.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|track| track.id == track_id)
                .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
                .map(|clip| (clip.reverse, clip.midi, clip.locked))
        }) else {
            self.set_transport_feedback("No clip selected".to_owned());
            return;
        };
        if midi || clip_id <= 0 {
            self.set_transport_feedback("Reverse clip supports audio clips".to_owned());
            return;
        }
        if locked {
            self.set_transport_feedback("Selected clip is locked".to_owned());
            return;
        }
        let Some(core) = &self.core else { return };
        let next = !reverse;
        if core.set_region_reverse(track_id, clip_id as u32, next) {
            self.refresh_arrange_state(core);
            self.status.set(
                if next {
                    "CLIP REVERSED"
                } else {
                    "CLIP UNREVERSED"
                }
                .to_owned(),
            );
        } else {
            self.set_transport_feedback("Could not reverse clip".to_owned());
        }
    }

    /// Toggles one clip's lock flag through Core set_region_locked,
    /// refreshes the mirror and reports LOCKED/UNLOCKED.
    fn toggle_ctx_clip_lock(&self, track_id: u32, clip_id: i32) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        let Some(locked) = self.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|track| track.id == track_id)
                .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
                .map(|clip| clip.locked)
        }) else {
            self.set_transport_feedback("No clip selected".to_owned());
            return;
        };
        let Some(core) = &self.core else { return };
        let next = !locked;
        if core.set_region_locked(track_id, clip_id as u32, next) {
            self.refresh_arrange_state(core);
            self.status
                .set(if next { "CLIP LOCKED" } else { "CLIP UNLOCKED" }.to_owned());
        } else {
            self.set_transport_feedback("Could not change clip lock".to_owned());
        }
    }

    /// Ctrl/Cmd+Shift+R in ARRANGE: toggles reverse on every selected
    /// audio clip (Midi/locked clips are skipped; all-reversed becomes
    /// unreverse).
    fn toggle_selected_clips_reverse_action(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let effective = self.effective_selected_clips();
        if effective.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        if effective.len() == 1 {
            let (track_id, clip_id) = effective[0];
            self.toggle_ctx_clip_reverse(track_id, clip_id);
            return true;
        }
        let states: Vec<(u32, i32, bool)> = self.tracks.with(|tracks| {
            effective
                .iter()
                .filter_map(|(track_id, clip_id)| {
                    tracks
                        .iter()
                        .find(|track| track.id == *track_id)
                        .and_then(|track| track.clips.iter().find(|clip| clip.id == *clip_id))
                        .filter(|clip| !clip.midi && clip.id > 0 && !clip.locked)
                        .map(|clip| (*track_id, *clip_id, clip.reverse))
                })
                .collect()
        });
        if states.is_empty() {
            self.set_transport_feedback("Reverse clip supports audio clips".to_owned());
            return false;
        }
        let target = !states.iter().all(|state| state.2);
        let Some(core) = &self.core else { return false };
        let mut changed = 0usize;
        for (track_id, clip_id, _) in &states {
            if core.set_region_reverse(*track_id, *clip_id as u32, target) {
                changed += 1;
            }
        }
        if changed == 0 {
            self.set_transport_feedback("Could not reverse clips".to_owned());
            return false;
        }
        self.refresh_arrange_state(core);
        self.status.set(if target {
            format!("{changed} CLIPS REVERSED")
        } else {
            format!("{changed} CLIPS UNREVERSED")
        });
        true
    }

    /// Ctrl/Cmd+Shift+L in ARRANGE: locks or unlocks every selected clip
    /// (all-locked becomes unlock).
    fn toggle_selected_clips_lock_action(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let effective = self.effective_selected_clips();
        if effective.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        if effective.len() == 1 {
            let (track_id, clip_id) = effective[0];
            self.toggle_ctx_clip_lock(track_id, clip_id);
            return true;
        }
        let states: Vec<(u32, i32, bool)> = self.tracks.with(|tracks| {
            effective
                .iter()
                .filter_map(|(track_id, clip_id)| {
                    tracks
                        .iter()
                        .find(|track| track.id == *track_id)
                        .and_then(|track| track.clips.iter().find(|clip| clip.id == *clip_id))
                        .map(|clip| (*track_id, *clip_id, clip.locked))
                })
                .collect()
        });
        if states.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        let target = !states.iter().all(|state| state.2);
        let Some(core) = &self.core else { return false };
        let mut changed = 0usize;
        for (track_id, clip_id, _) in &states {
            if core.set_region_locked(*track_id, *clip_id as u32, target) {
                changed += 1;
            }
        }
        if changed == 0 {
            self.set_transport_feedback("Could not change clip lock".to_owned());
            return false;
        }
        self.refresh_arrange_state(core);
        self.status.set(if target {
            format!("{changed} CLIPS LOCKED")
        } else {
            format!("{changed} CLIPS UNLOCKED")
        });
        true
    }

    fn toggle_selected_clip_reverse_action(&self) -> bool {
        let Some((track_id, clip_id)) = self.selected_clip.get() else {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        };
        self.toggle_ctx_clip_reverse(track_id, clip_id);
        true
    }

    fn toggle_selected_clip_lock_action(&self) -> bool {
        let Some((track_id, clip_id)) = self.selected_clip.get() else {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        };
        self.toggle_ctx_clip_lock(track_id, clip_id);
        true
    }

    /// Shift+I / Shift+O: set the cycle start or end locator at the
    /// playhead (opening a four-beat default span when the other
    /// locator would invert the range).
    fn set_cycle_locator_keyboard(&self, start: bool) {
        let playhead = f64::from(self.playhead_beats.get());
        if !playhead.is_finite() || playhead < 0.0 {
            return;
        }
        let current_start = f64::from(self.cycle_start_beats.get());
        let current_end = f64::from(self.cycle_end_beats.get());
        let (new_start, new_end) = if start {
            if current_end > playhead + 1.0e-4 {
                (playhead, current_end)
            } else {
                (playhead, playhead + 4.0)
            }
        } else if current_start < playhead - 1.0e-4 {
            (current_start, playhead)
        } else {
            ((playhead - 4.0).max(0.0), playhead)
        };
        let Some(core) = &self.core else { return };
        if core.set_cycle_range(
            core.beats_to_samples(new_start),
            core.beats_to_samples(new_end),
            true,
        ) {
            self.loop_enabled.set(true);
            self.cycle_start_beats.set(new_start as f32);
            self.cycle_end_beats.set(new_end as f32);
            self.status
                .set(format!("CYCLE RANGE {new_start:.2}–{new_end:.2}"));
        } else {
            self.set_transport_feedback("Set loop range FAILED".to_owned());
        }
    }

    /// I / O keys: set the punch-in or punch-out locator at the
    /// playhead (the transport Set In / Set Out buttons' keyboard path).
    fn set_punch_point_keyboard(&self, punch_in: bool) {
        use crate::ameui::cards::transport::punch_point_label;
        if self.recording_active.get() {
            return;
        }
        let Some(core) = &self.core else { return };
        let playhead = core.get_playhead();
        if punch_in {
            let out = core.punch_end_sample().filter(|end| *end > playhead);
            let cleared = out.is_none() && core.punch_end_sample().is_some();
            if core.set_punch_points(Some(playhead), out, core.is_punch_enabled()) {
                let mut message = format!(
                    "Punch in {playhead} · out {}",
                    punch_point_label(core.punch_end_sample())
                );
                if cleared {
                    message.push_str(" · punch out cleared");
                }
                self.set_transport_feedback(message);
            } else {
                self.set_transport_feedback(
                    "Punch in not set: move the playhead before punch-out, or disable punch first"
                        .to_owned(),
                );
            }
        } else {
            let start = core.punch_start_sample().filter(|start| *start < playhead);
            let cleared = start.is_none() && core.punch_start_sample().is_some();
            if core.set_punch_points(start, Some(playhead), core.is_punch_enabled()) {
                let mut message = format!(
                    "Punch out {playhead} · in {}",
                    punch_point_label(core.punch_start_sample())
                );
                if cleared {
                    message.push_str(" · punch in cleared");
                }
                self.set_transport_feedback(message);
            } else {
                self.set_transport_feedback(
                    "Punch out not set: move the playhead after punch-in, or disable punch first"
                        .to_owned(),
                );
            }
        }
    }

    /// P key: toggles punch recording on the current punch locators.
    fn toggle_punch_keyboard(&self) {
        use crate::ameui::cards::transport::punch_point_label;
        if self.recording_active.get() {
            return;
        }
        let Some(core) = &self.core else { return };
        let target = !core.is_punch_enabled();
        if core.set_punch_points(core.punch_start_sample(), core.punch_end_sample(), target) {
            self.set_transport_feedback(format!(
                "Punch {} · in {} · out {}",
                if target { "on" } else { "off" },
                punch_point_label(core.punch_start_sample()),
                punch_point_label(core.punch_end_sample())
            ));
        } else {
            self.set_transport_feedback(
                "Punch could not be enabled: set punch in and out first".to_owned(),
            );
        }
    }

    /// Arrange menu / context clip reset: returns clip gain to unity
    /// (0 dB) as one undo transaction.
    fn reset_selected_clip_gain_action(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let effective = self.effective_selected_clips();
        if effective.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        let tracks = self.tracks.get();
        let mut plans: Vec<(u32, u32)> = Vec::new();
        let mut skipped = 0usize;
        let mut already = 0usize;
        for (track_id, clip_id) in &effective {
            let Some(clip) = tracks
                .iter()
                .find(|track| track.id == *track_id)
                .and_then(|track| track.clips.iter().find(|clip| clip.id == *clip_id))
            else {
                continue;
            };
            if clip.locked {
                skipped += 1;
                continue;
            }
            if (clip.gain - 1.0).abs() < 1.0e-5 {
                already += 1;
                continue;
            }
            plans.push((*track_id, clip.id as u32));
        }
        if plans.is_empty() {
            if already > 0 {
                self.status.set(if already == 1 {
                    "CLIP GAIN UNITY".to_owned()
                } else {
                    format!("{already} CLIPS GAIN UNITY")
                });
            } else if skipped > 0 {
                self.set_transport_feedback("Selected clips are locked".to_owned());
            } else {
                self.set_transport_feedback("No clip selected".to_owned());
            }
            return true;
        }
        let Some(core) = &self.core else { return false };
        core.begin_undo_transaction("Reset Clip Gain");
        for (track_id, clip_id) in &plans {
            if !core.set_region_gain(*track_id, *clip_id, 1.0) {
                let _ = core.abort_undo_transaction();
                self.refresh_arrange_state(core);
                self.set_transport_feedback("CLIP GAIN RESET REJECTED".to_owned());
                return false;
            }
        }
        let _ = core.end_undo_transaction();
        self.refresh_arrange_state(core);
        let mut message = if plans.len() == 1 && effective.len() == 1 {
            "CLIP GAIN RESET".to_owned()
        } else {
            format!("{} CLIPS GAIN RESET", plans.len())
        };
        if skipped > 0 {
            message.push_str(&format!(" · {skipped} SKIPPED"));
        }
        self.status.set(message);
        true
    }

    /// Arrange menu / context clip reset: clears both fade handles
    /// (audio clips only) as one undo transaction.
    /// Ctrl/Cmd+Alt+Shift+H / Arrange menu: moves every selected
    /// unlocked clip as one group so the earliest selected start lands on
    /// the snapped playhead (relative offsets preserved), inside one Move
    /// Clips to Playhead undo transaction.
    fn move_selected_clips_to_playhead_action(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let Some(core) = self.core.clone() else {
            self.set_transport_feedback("Move to playhead FAILED".to_owned());
            return false;
        };
        let effective = self.effective_selected_clips();
        if effective.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        let tracks = self.tracks.get();
        let min_start = effective
            .iter()
            .filter_map(|(track_id, clip_id)| {
                tracks
                    .iter()
                    .find(|track| track.id == *track_id)
                    .and_then(|track| track.clips.iter().find(|clip| clip.id == *clip_id))
            })
            .map(|clip| f64::from(clip.start_beat))
            .fold(f64::INFINITY, f64::min);
        if !min_start.is_finite() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        let origin = self.clipboard_snapped_playhead();
        let delta = origin - min_start;
        let multi = effective.len() > 1;
        let mut plans: Vec<(u32, i32, bool, Option<(u64, u64)>, f64, f64)> = Vec::new();
        let mut locked = 0usize;
        let mut already = 0usize;
        for (track_id, clip_id) in &effective {
            let Some(clip) = tracks
                .iter()
                .find(|track| track.id == *track_id)
                .and_then(|track| track.clips.iter().find(|clip| clip.id == *clip_id))
            else {
                continue;
            };
            if clip.locked {
                locked += 1;
                continue;
            }
            let current = f64::from(clip.start_beat);
            let target = (current + delta).max(0.0);
            let actual_delta = target - current;
            if actual_delta.abs() < 1.0e-6 {
                already += 1;
                continue;
            }
            plans.push((
                *track_id,
                *clip_id,
                clip.midi,
                clip.midi_onsets,
                target,
                actual_delta,
            ));
        }
        if plans.is_empty() {
            if already > 0 {
                self.status.set(if multi {
                    format!("{already} CLIPS ALREADY AT PLAYHEAD")
                } else {
                    "CLIP ALREADY AT PLAYHEAD".to_owned()
                });
            } else if locked > 0 {
                self.set_transport_feedback("Selected clips are locked".to_owned());
            } else {
                self.set_transport_feedback("No clip selected".to_owned());
            }
            return true;
        }
        core.begin_undo_transaction("Move Clips to Playhead");
        let mut moved = 0usize;
        for (track_id, clip_id, midi, onsets, target, actual_delta) in &plans {
            let ok = if *midi {
                if let Some((first, after)) = onsets {
                    core.reposition_midi_notes(*track_id, *first..*after, *actual_delta, false)
                        .is_some()
                } else {
                    false
                }
            } else {
                core.move_region(*track_id, *clip_id as u32, *target)
            };
            if !ok {
                abort_undo_checked(&core, "Move clips to playhead", |msg| {
                    self.set_transport_feedback(msg)
                });
                self.refresh_arrange_state(&core);
                self.set_transport_feedback("Move to playhead FAILED".to_owned());
                return false;
            }
            moved += 1;
        }
        let ended = end_undo_checked(&core, "Move clips to playhead", |msg| {
            self.set_transport_feedback(msg)
        });
        self.refresh_arrange_state(&core);
        if ended {
            self.status.set(if plans.len() == 1 {
                format!("CLIP MOVED TO PLAYHEAD @ {origin:.2} BEATS")
            } else {
                format!("{moved} CLIPS MOVED TO PLAYHEAD @ {origin:.2} BEATS")
            });
        }
        ended
    }

    /// ARRANGE [ / ] (fade in) and Shift+[ / Shift+] (fade out): adjusts
    /// the chosen fade edge of every selected unlocked audio clip by
    /// +/-0.05 as a fraction of clip length (clamped 0..1) inside one
    /// Adjust Clip Fades undo transaction, reporting the single clip
    /// percentage or the multi-clip adjusted count.
    fn adjust_selected_clip_fades_action(&self, fade_in: bool, delta: f32) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let effective = self.effective_selected_clips();
        if effective.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        let tracks = self.tracks.get();
        let mut plans: Vec<(u32, u32, f32, f32, u32)> = Vec::new();
        let mut skipped = 0usize;
        let mut at_limit = 0usize;
        for (track_id, clip_id) in &effective {
            let Some(clip) = tracks
                .iter()
                .find(|track| track.id == *track_id)
                .and_then(|track| track.clips.iter().find(|clip| clip.id == *clip_id))
            else {
                continue;
            };
            if clip.midi || clip.id <= 0 || clip.locked {
                skipped += 1;
                continue;
            }
            let current = if fade_in { clip.fade_in } else { clip.fade_out };
            let next = (current + delta).clamp(0.0, 1.0);
            if (next - current).abs() < 1.0e-5 {
                let at_edge = if delta > 0.0 {
                    next >= 1.0 - 1.0e-5
                } else {
                    next <= 1.0e-5
                };
                if at_edge {
                    at_limit += 1;
                }
                continue;
            }
            let (new_in, new_out) = if fade_in {
                (next, clip.fade_out)
            } else {
                (clip.fade_in, next)
            };
            plans.push((
                *track_id,
                clip.id as u32,
                new_in,
                new_out,
                (next * 100.0).round() as u32,
            ));
        }
        let edge = if fade_in { "IN" } else { "OUT" };
        if plans.is_empty() {
            if at_limit > 0 {
                let limit = if delta > 0.0 { "MAXIMUM" } else { "MINIMUM" };
                self.status.set(if at_limit == 1 && effective.len() == 1 {
                    format!("CLIP FADE {edge} AT {limit}")
                } else {
                    format!("{at_limit} CLIPS FADE {edge} AT {limit}")
                });
            } else if skipped > 0 {
                self.set_transport_feedback("Clip fades support audio clips".to_owned());
            } else {
                self.set_transport_feedback("No clip selected".to_owned());
            }
            return true;
        }
        let Some(core) = &self.core else { return false };
        core.begin_undo_transaction("Adjust Clip Fades");
        for (track_id, clip_id, new_in, new_out, _) in &plans {
            if !core.set_region_fades(*track_id, *clip_id, *new_in, *new_out) {
                abort_undo_checked(core, "Adjust clip fades", |msg| {
                    self.set_transport_feedback(msg)
                });
                self.refresh_arrange_state(core);
                self.set_transport_feedback("CLIP FADE CHANGE REJECTED".to_owned());
                return false;
            }
        }
        let ended = end_undo_checked(core, "Adjust clip fades", |msg| {
            self.set_transport_feedback(msg)
        });
        self.refresh_arrange_state(core);
        if ended {
            let mut message = if plans.len() == 1 && effective.len() == 1 {
                format!("CLIP FADE {edge} {}%", plans[0].4)
            } else {
                format!("{} CLIPS FADE {edge} ADJUSTED", plans.len())
            };
            if skipped > 0 {
                message.push_str(&format!(" · {skipped} SKIPPED"));
            }
            self.status.set(message);
            true
        } else {
            false
        }
    }

    fn reset_selected_clip_fades_action(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let effective = self.effective_selected_clips();
        if effective.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        let tracks = self.tracks.get();
        let mut plans: Vec<(u32, u32)> = Vec::new();
        let mut skipped = 0usize;
        let mut already = 0usize;
        for (track_id, clip_id) in &effective {
            let Some(clip) = tracks
                .iter()
                .find(|track| track.id == *track_id)
                .and_then(|track| track.clips.iter().find(|clip| clip.id == *clip_id))
            else {
                continue;
            };
            if clip.midi || clip.id <= 0 || clip.locked {
                skipped += 1;
                continue;
            }
            if clip.fade_in.abs() < 1.0e-5 && clip.fade_out.abs() < 1.0e-5 {
                already += 1;
                continue;
            }
            plans.push((*track_id, clip.id as u32));
        }
        if plans.is_empty() {
            if already > 0 {
                self.status.set(if already == 1 {
                    "CLIP FADES ALREADY CLEAR".to_owned()
                } else {
                    format!("{already} CLIPS FADES ALREADY CLEAR")
                });
            } else if skipped > 0 {
                self.set_transport_feedback("Clip fades support audio clips".to_owned());
            } else {
                self.set_transport_feedback("No clip selected".to_owned());
            }
            return true;
        }
        let Some(core) = &self.core else { return false };
        core.begin_undo_transaction("Reset Clip Fades");
        for (track_id, clip_id) in &plans {
            if !core.set_region_fades(*track_id, *clip_id, 0.0, 0.0) {
                let _ = core.abort_undo_transaction();
                self.refresh_arrange_state(core);
                self.set_transport_feedback("CLIP FADES RESET REJECTED".to_owned());
                return false;
            }
        }
        let _ = core.end_undo_transaction();
        self.refresh_arrange_state(core);
        let mut message = if plans.len() == 1 && effective.len() == 1 {
            "CLIP FADES RESET".to_owned()
        } else {
            format!("{} CLIPS FADES RESET", plans.len())
        };
        if skipped > 0 {
            message.push_str(&format!(" · {skipped} SKIPPED"));
        }
        self.status.set(message);
        true
    }

    /// Arrange menu / context clip loop: cycles 1 -> 2 -> 4 -> 1 for
    /// audio clips as one undo transaction.
    fn cycle_selected_clip_loop_action(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let effective = self.effective_selected_clips();
        if effective.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        let tracks = self.tracks.get();
        let mut plans: Vec<(u32, u32, u32)> = Vec::new();
        let mut skipped = 0usize;
        for (track_id, clip_id) in &effective {
            let Some(clip) = tracks
                .iter()
                .find(|track| track.id == *track_id)
                .and_then(|track| track.clips.iter().find(|clip| clip.id == *clip_id))
            else {
                continue;
            };
            if clip.midi || clip.id <= 0 || clip.locked {
                skipped += 1;
                continue;
            }
            let next = match clip.loop_count {
                0 | 1 => 2,
                2 => 4,
                _ => 1,
            };
            plans.push((*track_id, clip.id as u32, next));
        }
        if plans.is_empty() {
            self.set_transport_feedback(
                if skipped > 0 {
                    "Selected clips are locked or not audio"
                } else {
                    "No clip selected"
                }
                .to_owned(),
            );
            return false;
        }
        let Some(core) = &self.core else { return false };
        core.begin_undo_transaction("Cycle Clip Loop");
        for (track_id, clip_id, next) in &plans {
            if !core.set_region_loop_count(*track_id, *clip_id, *next) {
                abort_undo_checked(core, "Cycle clip loop", |msg| {
                    self.set_transport_feedback(msg)
                });
                self.refresh_arrange_state(core);
                self.set_transport_feedback("CLIP LOOP CHANGE REJECTED".to_owned());
                return false;
            }
        }
        let ended = end_undo_checked(core, "Cycle clip loop", |msg| {
            self.set_transport_feedback(msg)
        });
        self.refresh_arrange_state(core);
        if ended {
            let mut message = if plans.len() == 1 {
                format!("CLIP LOOP {}×", plans[0].2)
            } else {
                format!("{} CLIPS LOOP CYCLED", plans.len())
            };
            if skipped > 0 {
                message.push_str(&format!(" · {skipped} SKIPPED"));
            }
            self.status.set(message);
            true
        } else {
            false
        }
    }

    fn adjust_selected_clip_gain_action(&self, delta: f32) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let effective = self.effective_selected_clips();
        if effective.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        let mut targets: Vec<(u32, i32, f32)> = Vec::new();
        let mut locked_count = 0usize;
        let mut at_limit: Vec<f32> = Vec::new();
        self.tracks.with(|tracks| {
            for (track_id, clip_id) in &effective {
                let Some(clip) = tracks
                    .iter()
                    .find(|track| track.id == *track_id)
                    .and_then(|track| track.clips.iter().find(|clip| clip.id == *clip_id))
                else {
                    continue;
                };
                if clip.locked {
                    locked_count += 1;
                    continue;
                }
                let target = (clip.gain + delta).clamp(0.0, 2.0);
                if (target - clip.gain).abs() < 1.0e-5 {
                    at_limit.push(target);
                } else {
                    targets.push((*track_id, *clip_id, target));
                }
            }
        });
        if targets.is_empty() {
            if !at_limit.is_empty() {
                self.status.set(if at_limit.len() == 1 {
                    if delta > 0.0 {
                        "CLIP GAIN AT MAXIMUM"
                    } else {
                        "CLIP GAIN AT MINIMUM"
                    }
                    .to_owned()
                } else if delta > 0.0 {
                    format!("{} CLIPS GAIN AT MAXIMUM", at_limit.len())
                } else {
                    format!("{} CLIPS GAIN AT MINIMUM", at_limit.len())
                });
            } else if locked_count > 0 {
                self.set_transport_feedback("Selected clips are locked".to_owned());
            } else {
                self.set_transport_feedback("No clip selected".to_owned());
            }
            return true;
        }
        let Some(core) = &self.core else { return false };
        core.begin_undo_transaction("Adjust Clip Gain");
        let mut applied = 0usize;
        let mut last_db = "±0.0".to_owned();
        for (track_id, clip_id, target) in &targets {
            if !core.set_region_gain(*track_id, *clip_id as u32, *target) {
                let _ = core.abort_undo_transaction();
                self.set_transport_feedback("CLIP GAIN CHANGE REJECTED".to_owned());
                return false;
            }
            applied += 1;
            last_db = if *target <= 0.001 {
                "−∞".to_owned()
            } else {
                format!("{:+.1}", 20.0 * target.log10())
            };
        }
        let _ = core.end_undo_transaction();
        self.refresh_arrange_state(core);
        if applied == 1 && effective.len() == 1 {
            self.status.set(format!("CLIP GAIN {last_db} dB"));
        } else {
            self.status.set(format!("{applied} CLIPS GAIN ADJUSTED"));
        }
        true
    }

    /// Arrange menu / context clip pitch: shifts the selected audio
    /// clip's pitch by `delta` semitones as one undo transaction, or
    /// resets it to 0 when `delta` is None.
    fn adjust_selected_clip_pitch_action(&self, delta: Option<f32>) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let effective = self.effective_selected_clips();
        if effective.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        let tracks = self.tracks.get();
        let mut plans: Vec<(u32, u32, f32)> = Vec::new();
        let mut skipped = 0usize;
        let mut unchanged = 0usize;
        for (track_id, clip_id) in &effective {
            let Some(clip) = tracks
                .iter()
                .find(|track| track.id == *track_id)
                .and_then(|track| track.clips.iter().find(|clip| clip.id == *clip_id))
            else {
                continue;
            };
            if clip.midi || clip.id <= 0 || clip.locked {
                skipped += 1;
                continue;
            }
            let target = match delta {
                Some(delta) => clip.pitch_semitones + delta,
                None => 0.0,
            };
            if (target - clip.pitch_semitones).abs() < 1.0e-4 {
                unchanged += 1;
                continue;
            }
            plans.push((*track_id, clip.id as u32, target));
        }
        if plans.is_empty() {
            if unchanged > 0 {
                let pitch = match delta {
                    Some(delta) => tracks
                        .iter()
                        .find(|track| track.id == effective[0].0)
                        .and_then(|track| track.clips.iter().find(|clip| clip.id == effective[0].1))
                        .map(|clip| clip.pitch_semitones + delta)
                        .unwrap_or(0.0),
                    None => 0.0,
                };
                self.status.set(if unchanged == 1 {
                    format!("CLIP PITCH {pitch:+.1} st")
                } else {
                    format!("{unchanged} CLIPS PITCH {pitch:+.1} st")
                });
            } else if skipped > 0 {
                self.set_transport_feedback("Clip pitch supports audio clips".to_owned());
            } else {
                self.set_transport_feedback("No clip selected".to_owned());
            }
            return true;
        }
        let Some(core) = &self.core else { return false };
        core.begin_undo_transaction("Adjust Clip Pitch");
        for (track_id, clip_id, target) in &plans {
            if !core.set_region_pitch_semitones(*track_id, *clip_id, *target) {
                let _ = core.abort_undo_transaction();
                self.refresh_arrange_state(core);
                self.set_transport_feedback("CLIP PITCH CHANGE REJECTED".to_owned());
                return false;
            }
        }
        let _ = core.end_undo_transaction();
        self.refresh_arrange_state(core);
        let mut message = if plans.len() == 1 && effective.len() == 1 {
            format!("CLIP PITCH {:+.1} st", plans[0].2)
        } else {
            format!("{} CLIPS PITCH ADJUSTED", plans.len())
        };
        if skipped > 0 {
            message.push_str(&format!(" · {skipped} SKIPPED"));
        }
        self.status.set(message);
        true
    }

    /// Arrange menu / context clip trim: resets the trim window to the
    /// full source (0..1) for an audio clip as one undo transaction.
    fn reset_selected_clip_trim_action(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let effective = self.effective_selected_clips();
        if effective.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        let tracks = self.tracks.get();
        let mut plans: Vec<(u32, u32)> = Vec::new();
        let mut skipped = 0usize;
        let mut full = 0usize;
        for (track_id, clip_id) in &effective {
            let Some(clip) = tracks
                .iter()
                .find(|track| track.id == *track_id)
                .and_then(|track| track.clips.iter().find(|clip| clip.id == *clip_id))
            else {
                continue;
            };
            if clip.midi || clip.id <= 0 || clip.locked {
                skipped += 1;
                continue;
            }
            if clip.trim_start.abs() < 1.0e-5 && (clip.trim_end - 1.0).abs() < 1.0e-5 {
                full += 1;
                continue;
            }
            plans.push((*track_id, clip.id as u32));
        }
        if plans.is_empty() {
            if full > 0 {
                self.status.set(if full == 1 {
                    "CLIP TRIM FULL".to_owned()
                } else {
                    format!("{full} CLIPS TRIM FULL")
                });
            } else if skipped > 0 {
                self.set_transport_feedback("Clip trim supports audio clips".to_owned());
            } else {
                self.set_transport_feedback("No clip selected".to_owned());
            }
            return true;
        }
        let Some(core) = &self.core else { return false };
        core.begin_undo_transaction("Reset Clip Trim");
        for (track_id, clip_id) in &plans {
            if !core.set_region_trim(*track_id, *clip_id, 0.0, 1.0) {
                let _ = core.abort_undo_transaction();
                self.refresh_arrange_state(core);
                self.set_transport_feedback("CLIP TRIM RESET REJECTED".to_owned());
                return false;
            }
        }
        let _ = core.end_undo_transaction();
        self.refresh_arrange_state(core);
        let mut message = if plans.len() == 1 && effective.len() == 1 {
            "CLIP TRIM RESET".to_owned()
        } else {
            format!("{} CLIPS TRIM RESET", plans.len())
        };
        if skipped > 0 {
            message.push_str(&format!(" · {skipped} SKIPPED"));
        }
        self.status.set(message);
        true
    }

    /// Arrange menu / context clip fade shape: advances one fade edge
    /// through Linear -> S-Curve -> Exponential -> Equal Power as one
    /// undo transaction (audio clips only), leaving the other edge
    /// untouched.
    fn cycle_selected_clip_fade_shape_action(&self, fade_in: bool) -> bool {
        use crate::ameui::cards::clip_inspector::{fade_shape_name, next_fade_shape};
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let effective = self.effective_selected_clips();
        if effective.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        let tracks = self.tracks.get();
        let mut plans: Vec<(u32, u32, u8, u8, u8)> = Vec::new();
        for (track_id, clip_id) in &effective {
            let Some(clip) = tracks
                .iter()
                .find(|track| track.id == *track_id)
                .and_then(|track| track.clips.iter().find(|clip| clip.id == *clip_id))
            else {
                continue;
            };
            if clip.midi || clip.id <= 0 || clip.locked {
                continue;
            }
            let current = if fade_in {
                clip.fade_in_shape
            } else {
                clip.fade_out_shape
            };
            let next = next_fade_shape(current);
            let (new_in, new_out) = if fade_in {
                (next, clip.fade_out_shape)
            } else {
                (clip.fade_in_shape, next)
            };
            plans.push((*track_id, clip.id as u32, new_in, new_out, next));
        }
        if plans.is_empty() {
            self.set_transport_feedback("Clip fades support audio clips".to_owned());
            return false;
        }
        let Some(core) = &self.core else { return false };
        core.begin_undo_transaction("Cycle Clip Fade Shape");
        for (track_id, clip_id, new_in, new_out, _) in &plans {
            if !core.set_region_fade_shapes(*track_id, *clip_id, *new_in, *new_out) {
                abort_undo_checked(core, "Cycle fade shape", |msg| {
                    self.set_transport_feedback(msg)
                });
                self.refresh_arrange_state(core);
                self.set_transport_feedback("CLIP FADE SHAPE CHANGE REJECTED".to_owned());
                return false;
            }
        }
        let ended = end_undo_checked(core, "Cycle fade shape", |msg| {
            self.set_transport_feedback(msg)
        });
        self.refresh_arrange_state(core);
        if ended {
            let edge = if fade_in { "IN" } else { "OUT" };
            self.status.set(if plans.len() == 1 {
                format!("FADE {edge} SHAPE {}", fade_shape_name(plans[0].4))
            } else {
                format!("{} CLIPS FADE {edge} SHAPE CYCLED", plans.len())
            });
            true
        } else {
            false
        }
    }

    /// Ctrl+Shift+Left/Right in the MIDI editor: nudges every selected
    /// note on the current track by one snap step (clamped at beat 0),
    /// one undo entry; the selection is relocated to the republished
    /// note indexes after the replace.
    /// J in the piano roll: the LEGATO tool's keyboard path — extends
    /// each selected note to the next same-pitch note on the track in
    /// one engine undo entry, then republishes the note mirror.
    fn legato_selected_notes_keyboard(&self) {
        if self.arrange_locked.get() {
            let _ = engine_checked(false, "Legato", |msg| self.set_transport_feedback(msg));
            return;
        }
        let Some(core) = self.core.clone() else {
            return;
        };
        let track_id = self.piano_track.get();
        if track_id == 0 {
            return;
        }
        let indexes = self.keyboard_effective_selected_notes();
        if indexes.is_empty() {
            self.set_transport_feedback("No note selected".to_owned());
            return;
        }
        if engine_checked(
            core.legato_selected_notes(track_id, &indexes),
            "Legato",
            |msg| self.set_transport_feedback(msg),
        ) {
            republish_notes_from_engine(&core, &self.piano_notes);
            self.status.set("LEGATO APPLIED".to_owned());
            self.dirty_piano
                .set((track_id, self.dirty_piano.get().1.wrapping_add(1)));
            self.piano_scene_revision
                .set(self.piano_scene_revision.get().wrapping_add(1));
        }
    }

    /// Ctrl/Cmd+E in the piano roll: splits the selected notes at the
    /// playhead (the SPLIT toolbar button's keyboard path), keeping
    /// unaffected selections relocated by value across the republish.
    fn split_selected_notes_keyboard(&self) {
        if self.arrange_locked.get() {
            let _ = engine_checked(false, "Split note", |msg| self.set_transport_feedback(msg));
            return;
        }
        let Some(core) = self.core.clone() else {
            return;
        };
        let track_id = self.piano_track.get();
        if track_id == 0 {
            return;
        }
        let indexes = self.keyboard_effective_selected_notes();
        if indexes.is_empty() {
            self.set_transport_feedback("No note selected".to_owned());
            return;
        }
        let split_beat = self.playhead_beats.get() as f32;
        let notes = self.piano_notes.get();
        let skipped_note = crate::ameui::shell::draw_piano::selected_other_track_indexes(
            &notes, track_id, &indexes,
        )
        .len();
        let Some(outcome) = crate::ameui::shell::draw_piano::split_notes_at_beat_detailed(
            &notes, track_id, &indexes, split_beat,
        ) else {
            let has_current_selected = indexes.iter().any(|index| {
                notes
                    .get(*index)
                    .is_some_and(|note| note.track_id == track_id)
            });
            let message = if skipped_note == 0 {
                "Playhead not inside selected note".to_owned()
            } else if has_current_selected {
                format!(
                    "Playhead not inside selected note; \
                     {skipped_note} selected on other tracks skipped"
                )
            } else {
                format!(
                    "No selected note on this track; \
                     {skipped_note} selected on other tracks skipped"
                )
            };
            self.set_transport_feedback(message);
            return;
        };
        let split_count = outcome.split_indexes.len();
        let primary_before = self.selected_note.get();
        let retained_indexes: Vec<usize> = indexes
            .iter()
            .copied()
            .filter(|index| *index < notes.len() && !outcome.split_indexes.contains(index))
            .collect();
        let retained_expected: Vec<PianoNote> = retained_indexes
            .iter()
            .map(|index| notes[*index].clone())
            .collect();
        let feedback_before = self.transport_feedback.get();
        let applied = replace_notes(
            &core,
            &self.piano_notes,
            outcome.notes,
            Some(&self.transport_feedback),
        );
        let undo_commit_failed = !applied
            && self.transport_feedback.get() != feedback_before
            && self
                .transport_feedback
                .get()
                .is_some_and(|msg| msg.contains("applied but undo commit FAILED"));
        if !applied && !undo_commit_failed {
            if self.transport_feedback.get() == feedback_before {
                let message = if skipped_note == 0 {
                    "Split note FAILED".to_owned()
                } else {
                    format!(
                        "Split note FAILED; \
                         {skipped_note} selected on other tracks skipped"
                    )
                };
                self.set_transport_feedback(message);
            }
            return;
        }
        let republished = self.piano_notes.get();
        let located =
            crate::ameui::shell::draw_piano::locate_notes_by_value_excluding_split_produced(
                &republished,
                &retained_expected,
                &outcome.split_produced_notes,
            );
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
        self.selected_note.set(new_primary);
        self.selected_notes.set(retained_new);
        self.dirty_piano
            .set((track_id, self.dirty_piano.get().1.wrapping_add(1)));
        self.piano_scene_revision
            .set(self.piano_scene_revision.get().wrapping_add(1));
        if applied {
            if skipped_note == 0 {
                self.status.set(format!(
                    "NOTE SPLIT AT {split_beat:.2} BEATS: {split_count} NOTES"
                ));
            } else {
                self.status.set(format!(
                    "NOTE SPLIT AT {split_beat:.2} BEATS: {split_count} NOTES; \
                     {skipped_note} SELECTED ON OTHER TRACKS SKIPPED"
                ));
            }
        }
    }

    /// Ctrl/Cmd+Shift+Q in the MIDI editor: snaps every selected note
    /// end on the current track to the current snap grid (start beats
    /// unchanged), one undo entry; selection is relocated by value
    /// across the republish.
    fn quantize_selected_note_ends_keyboard(&self) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        if self.core.is_none() {
            self.set_transport_feedback("MIDI edit FAILED".to_owned());
            return;
        }
        let track_id = self.piano_track.get();
        if track_id == 0 {
            self.set_transport_feedback("No note selected".to_owned());
            return;
        }
        let existing = self.piano_notes.get();
        let valid: Vec<usize> = self
            .keyboard_effective_selected_notes()
            .into_iter()
            .filter(|index| *index < existing.len() && existing[*index].track_id == track_id)
            .collect();
        if valid.is_empty() {
            self.set_transport_feedback("No note selected".to_owned());
            return;
        }
        let step = self.clipboard_snap_step();
        let floor = crate::ameui::shell::draw_piano::PIANO_SPLIT_MIN_BEATS;
        let mut notes = existing.clone();
        let mut changed = 0usize;
        for index in &valid {
            let start = notes[*index].start_beat;
            let end = start + notes[*index].length_beats;
            let snapped_end =
                crate::ui_shared::arrange_model::snap_beats(end, step).max(start + floor);
            let new_length = (snapped_end - start).max(floor);
            if (new_length - notes[*index].length_beats).abs() > 0.0001 {
                notes[*index].length_beats = new_length;
                changed += 1;
            }
        }
        if changed == 0 {
            self.status.set("NOTE ENDS ALREADY QUANTIZED".to_owned());
            return;
        }
        let expected: Vec<(usize, PianoNote)> = valid
            .iter()
            .map(|index| (*index, notes[*index].clone()))
            .collect();
        let primary_before = self.selected_note.get();
        let extras_before = self.selected_notes.get();
        if self.keyboard_replace_notes(notes) {
            let republished = self.piano_notes.get();
            let mut claimed = vec![false; republished.len()];
            let mut mapping: Vec<(usize, Option<usize>)> = Vec::new();
            for (old_index, want) in &expected {
                let hit = republished.iter().enumerate().find(|(index, note)| {
                    !claimed[*index]
                        && note.track_id == want.track_id
                        && note.pitch == want.pitch
                        && note.velocity == want.velocity
                        && note.articulation == want.articulation
                        && (note.start_beat - want.start_beat).abs() < 0.01
                        && (note.length_beats - want.length_beats).abs() < 0.01
                });
                let new_index = if let Some((index, _)) = hit {
                    claimed[index] = true;
                    Some(index)
                } else {
                    None
                };
                mapping.push((*old_index, new_index));
            }
            let relocate = |old: usize| {
                mapping
                    .iter()
                    .find(|(index, _)| *index == old)
                    .and_then(|(_, new)| *new)
            };
            self.selected_note
                .set(primary_before.and_then(relocate).or(primary_before));
            let mut extras: Vec<usize> = extras_before
                .iter()
                .filter_map(|old| relocate(*old))
                .collect();
            extras.sort_unstable();
            extras.dedup();
            self.selected_notes.set(extras);
            self.status.set(if changed == 1 {
                "NOTE END QUANTIZED".to_owned()
            } else {
                format!("{changed} NOTE ENDS QUANTIZED")
            });
        }
    }

    fn nudge_selected_notes_keyboard(&self, direction: f32) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        if self.core.is_none() {
            self.set_transport_feedback("MIDI edit FAILED".to_owned());
            return;
        }
        let track_id = self.piano_track.get();
        if track_id == 0 {
            self.set_transport_feedback("No note selected".to_owned());
            return;
        }
        let existing = self.piano_notes.get();
        let valid: Vec<usize> = self
            .keyboard_effective_selected_notes()
            .into_iter()
            .filter(|index| *index < existing.len() && existing[*index].track_id == track_id)
            .collect();
        if valid.is_empty() {
            self.set_transport_feedback("No note selected".to_owned());
            return;
        }
        let step = self.clipboard_snap_step() * direction;
        let mut notes = existing.clone();
        let mut changed = 0usize;
        for index in &valid {
            let before = notes[*index].start_beat;
            let after = (before + step).max(0.0);
            if (after - before).abs() > 0.0001 {
                notes[*index].start_beat = after;
                changed += 1;
            }
        }
        if changed == 0 {
            self.status.set(
                if direction < 0.0 {
                    "NOTE AT START"
                } else {
                    "NOTE NUDGE"
                }
                .to_owned(),
            );
            return;
        }
        let expected: Vec<(usize, PianoNote)> = valid
            .iter()
            .map(|index| (*index, notes[*index].clone()))
            .collect();
        let primary_before = self.selected_note.get();
        let extras_before = self.selected_notes.get();
        if self.keyboard_replace_notes(notes) {
            let republished = self.piano_notes.get();
            let mut claimed = vec![false; republished.len()];
            let mut mapping: Vec<(usize, Option<usize>)> = Vec::new();
            for (old_index, want) in &expected {
                let hit = republished.iter().enumerate().find(|(index, note)| {
                    !claimed[*index]
                        && note.track_id == want.track_id
                        && note.pitch == want.pitch
                        && note.velocity == want.velocity
                        && note.articulation == want.articulation
                        && (note.start_beat - want.start_beat).abs() < 0.01
                        && (note.length_beats - want.length_beats).abs() < 0.01
                });
                let new_index = if let Some((index, _)) = hit {
                    claimed[index] = true;
                    Some(index)
                } else {
                    None
                };
                mapping.push((*old_index, new_index));
            }
            let relocate = |old: usize| {
                mapping
                    .iter()
                    .find(|(index, _)| *index == old)
                    .and_then(|(_, new)| *new)
            };
            self.selected_note
                .set(primary_before.and_then(relocate).or(primary_before));
            let mut extras: Vec<usize> = extras_before
                .iter()
                .filter_map(|old| relocate(*old))
                .collect();
            extras.sort_unstable();
            extras.dedup();
            self.selected_notes.set(extras);
            self.status.set(if changed == 1 {
                format!("NOTE NUDGED {:+.2} BEATS", step)
            } else {
                format!("{changed} NOTES NUDGED {:+.2} BEATS", step)
            });
        }
    }

    /// Shift+Q in the MIDI editor: snaps the primary selected note's
    /// start to the current snap grid, one undo entry.
    fn quantize_selected_note_keyboard(&self) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        if self.core.is_none() {
            self.set_transport_feedback("MIDI edit FAILED".to_owned());
            return;
        }
        let track_id = self.piano_track.get();
        if track_id == 0 {
            self.set_transport_feedback("No note selected".to_owned());
            return;
        }
        let existing = self.piano_notes.get();
        let valid: Vec<usize> = self
            .keyboard_effective_selected_notes()
            .into_iter()
            .filter(|index| *index < existing.len() && existing[*index].track_id == track_id)
            .collect();
        if valid.is_empty() {
            self.set_transport_feedback("No note selected".to_owned());
            return;
        }
        let step = self.clipboard_snap_step();
        let mut notes = existing.clone();
        let mut changed = 0usize;
        for index in &valid {
            let before = notes[*index].start_beat;
            let after = crate::ui_shared::arrange_model::snap_beats(before, step).max(0.0);
            if (after - before).abs() > 0.0001 {
                notes[*index].start_beat = after;
                changed += 1;
            }
        }
        if changed == 0 {
            self.status.set("NOTE ALREADY QUANTIZED".to_owned());
            return;
        }
        let expected: Vec<(usize, PianoNote)> = valid
            .iter()
            .map(|index| (*index, notes[*index].clone()))
            .collect();
        let primary_before = self.selected_note.get();
        let extras_before = self.selected_notes.get();
        if self.keyboard_replace_notes(notes) {
            let republished = self.piano_notes.get();
            let mut claimed = vec![false; republished.len()];
            let mut mapping: Vec<(usize, Option<usize>)> = Vec::new();
            for (old_index, want) in &expected {
                let hit = republished.iter().enumerate().find(|(index, note)| {
                    !claimed[*index]
                        && note.track_id == want.track_id
                        && note.pitch == want.pitch
                        && note.velocity == want.velocity
                        && note.articulation == want.articulation
                        && (note.start_beat - want.start_beat).abs() < 0.01
                        && (note.length_beats - want.length_beats).abs() < 0.01
                });
                let new_index = if let Some((index, _)) = hit {
                    claimed[index] = true;
                    Some(index)
                } else {
                    None
                };
                mapping.push((*old_index, new_index));
            }
            let relocate = |old: usize| {
                mapping
                    .iter()
                    .find(|(index, _)| *index == old)
                    .and_then(|(_, new)| *new)
            };
            self.selected_note
                .set(primary_before.and_then(relocate).or(primary_before));
            let mut extras: Vec<usize> = extras_before
                .iter()
                .filter_map(|old| relocate(*old))
                .collect();
            extras.sort_unstable();
            extras.dedup();
            self.selected_notes.set(extras);
            self.status.set(if changed == 1 {
                "NOTE QUANTIZED".to_owned()
            } else {
                format!("{changed} NOTES QUANTIZED")
            });
        }
    }

    /// Shift+C cycles the selected track through the track color
    /// palette (skipping to the next entry from its current custom
    /// color, or starting at the first color when none is set).
    fn cycle_selected_track_color_action(&self) -> bool {
        let selected = self.piano_track.get();
        if selected == 0 {
            self.status.set("No track selected".to_owned());
            return false;
        }
        let Some(track) = self
            .tracks
            .get()
            .into_iter()
            .find(|track| track.id == selected)
        else {
            self.status.set("No track selected".to_owned());
            return false;
        };
        let palette = crate::ui_shared::arrange_model::TRACK_COLOR_PALETTE;
        let next_index = track
            .visual_color
            .and_then(|rgb| {
                palette.iter().position(|(_, color)| {
                    crate::ui_shared::arrange_model::packed_track_color(*color) == rgb
                })
            })
            .map(|index| index + 1)
            .unwrap_or(0)
            % palette.len();
        let (_, color) = palette[next_index];
        self.set_ctx_track_color(selected, color);
        true
    }

    /// Toggles one clip's mute flag through Core set_region_muted,
    /// refreshes the arrangement mirror and reports MUTED/UNMUTED.
    fn toggle_ctx_clip_mute(&self, track_id: u32, clip_id: i32) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        let Some(clip) = self.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|track| track.id == track_id)
                .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
                .map(|clip| clip.muted)
        }) else {
            self.set_transport_feedback("No clip selected".to_owned());
            return;
        };
        let Some(core) = &self.core else { return };
        let next = !clip;
        if core.set_region_muted(track_id, clip_id as u32, next) {
            self.refresh_arrange_state(core);
            self.status
                .set(if next { "CLIP MUTED" } else { "CLIP UNMUTED" }.to_owned());
        } else {
            self.set_transport_feedback("Could not mute clip".to_owned());
        }
    }

    /// Mute toggle for the primary selected clip (Ctrl+Shift+M /
    /// Arrange menu), sharing toggle_ctx_clip_mute.
    fn toggle_selected_clip_mute_action(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let effective = self.effective_selected_clips();
        if effective.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        if effective.len() == 1 {
            let (track_id, clip_id) = effective[0];
            self.toggle_ctx_clip_mute(track_id, clip_id);
            return true;
        }
        let states: Vec<(u32, i32, bool, bool)> = self.tracks.with(|tracks| {
            effective
                .iter()
                .filter_map(|(track_id, clip_id)| {
                    tracks
                        .iter()
                        .find(|track| track.id == *track_id)
                        .and_then(|track| track.clips.iter().find(|clip| clip.id == *clip_id))
                        .map(|clip| (*track_id, *clip_id, clip.muted, clip.locked))
                })
                .collect()
        });
        if states.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        let target = !states.iter().all(|state| state.2);
        let Some(core) = &self.core else { return false };
        let mut changed = 0usize;
        for (track_id, clip_id, _, locked) in &states {
            if *locked {
                continue;
            }
            if core.set_region_muted(*track_id, *clip_id as u32, target) {
                changed += 1;
            }
        }
        if changed == 0 {
            self.set_transport_feedback(
                if target {
                    "Could not mute selected clips"
                } else {
                    "Could not unmute selected clips"
                }
                .to_owned(),
            );
            return false;
        }
        self.refresh_arrange_state(core);
        self.status.set(if target {
            format!("{changed} CLIPS MUTED")
        } else {
            format!("{changed} CLIPS UNMUTED")
        });
        true
    }

    /// Ctrl+Up/Down in the MIDI editor: raises/lowers the primary
    /// selected note velocity by 1 (1..=127), one undo entry through
    /// keyboard_replace_notes, with a status readout.
    fn adjust_selected_note_velocity_keyboard(&self, delta: i32) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        if self.core.is_none() {
            self.set_transport_feedback("MIDI edit FAILED".to_owned());
            return;
        }
        let track_id = self.piano_track.get();
        if track_id == 0 {
            self.set_transport_feedback("No note selected".to_owned());
            return;
        }
        let existing = self.piano_notes.get();
        let valid: Vec<usize> = self
            .keyboard_effective_selected_notes()
            .into_iter()
            .filter(|index| *index < existing.len() && existing[*index].track_id == track_id)
            .collect();
        if valid.is_empty() {
            self.set_transport_feedback("No note selected".to_owned());
            return;
        }
        let mut notes = existing.clone();
        let mut changed = 0usize;
        let mut last_next = 0i32;
        for index in valid {
            let before = i32::from(notes[index].velocity);
            let next = (before + delta).clamp(1, 127);
            if next != before {
                notes[index].velocity = next as u8;
                changed += 1;
                last_next = next;
            }
        }
        if changed == 0 {
            self.status.set(
                if delta > 0 {
                    "VELOCITY AT MAXIMUM"
                } else {
                    "VELOCITY AT MINIMUM"
                }
                .to_owned(),
            );
            return;
        }
        if self.keyboard_replace_notes(notes) {
            self.status.set(if changed == 1 {
                format!("NOTE VELOCITY {last_next}")
            } else {
                format!("{changed} NOTES VELOCITY {delta:+}")
            });
        }
    }

    /// Ctrl/Cmd+Alt+Shift+Up/Down in the MIDI editor: scales every
    /// selected on-track note velocity by 1.10 or 0.90 (rounded and
    /// clamped to 1..=127) through one keyboard_replace_notes undo entry,
    /// reporting NOTE VELOCITY for a single note or the scaled count.
    fn scale_selected_note_velocity_keyboard(&self, factor: f32) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        if self.core.is_none() {
            self.set_transport_feedback("MIDI edit FAILED".to_owned());
            return false;
        }
        let track_id = self.piano_track.get();
        if track_id == 0 {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        }
        let existing = self.piano_notes.get();
        let valid: Vec<usize> = self
            .keyboard_effective_selected_notes()
            .into_iter()
            .filter(|index| *index < existing.len() && existing[*index].track_id == track_id)
            .collect();
        if valid.is_empty() {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        }
        let mut notes = existing.clone();
        let mut changed = 0usize;
        let mut last_next = 0i32;
        for index in valid {
            let before = i32::from(notes[index].velocity);
            let next = ((before as f32) * factor).round() as i32;
            let next = next.clamp(1, 127);
            if next != before {
                notes[index].velocity = next as u8;
                changed += 1;
                last_next = next;
            }
        }
        if changed == 0 {
            self.status.set(
                if factor > 1.0 {
                    "VELOCITY AT MAXIMUM"
                } else {
                    "VELOCITY AT MINIMUM"
                }
                .to_owned(),
            );
            return true;
        }
        if self.keyboard_replace_notes(notes) {
            self.status.set(if changed == 1 {
                format!("NOTE VELOCITY {last_next}")
            } else {
                format!("{changed} NOTES VELOCITY SCALED ×{factor:.2}")
            });
            true
        } else {
            false
        }
    }

    /// Runs one audio-clip process operation on the primary selected
    /// unlocked audio clip through the same Core calls as the AUDIO EDIT
    /// card buttons (normalize, remove DC, silence, fixed gain, split at
    /// silence), refreshing the arrange mirror and reporting the result.
    fn selected_audio_clip_process_action(&self, action: &str) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let Some((track_id, clip_id)) = self.selected_clip.get() else {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        };
        if clip_id <= 0 {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Clip process FAILED".to_owned());
            return false;
        };
        let eligible = self.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|track| track.id == track_id)
                .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
                .is_some_and(|clip| !clip.midi && !clip.locked)
        });
        if !eligible {
            self.set_transport_feedback("Select an unlocked audio clip".to_owned());
            return false;
        }
        if action == "split_silence" {
            let rate = self.sample_rate.get().round() as usize;
            let min_length = (rate / 20).max(1);
            let applied =
                core.split_region_at_silence_auto(track_id, clip_id as u32, 0.02, min_length);
            self.tracks.set(HirariAmeApp::read_arrange_tracks(core));
            if applied > 0 {
                self.status
                    .set(format!("CLIP SPLIT AT SILENCE · {applied} CUTS"));
                return true;
            }
            self.set_transport_feedback("No silence found in clip".to_owned());
            return false;
        }
        let (ok, failure, success) = match action {
            "normalize" => (
                core.normalize_region_peak(track_id, clip_id as u32),
                "Normalize peak",
                "CLIP NORMALIZED",
            ),
            "normalize_minus1" => (
                core.normalize_region_peak_to(track_id, clip_id as u32, -1.0),
                "Normalize to -1 dBFS",
                "CLIP NORMALIZED TO -1 dBFS",
            ),
            "remove_dc" => (
                core.remove_region_dc(track_id, clip_id as u32),
                "Remove DC",
                "CLIP DC REMOVED",
            ),
            "silence" => (
                core.silence_region(track_id, clip_id as u32),
                "Silence clip",
                "CLIP SILENCED",
            ),
            "gain_up" => (
                core.apply_region_gain_db(track_id, clip_id as u32, 3.0),
                "Gain +3 dB",
                "CLIP GAIN +3 dB",
            ),
            "gain_down" => (
                core.apply_region_gain_db(track_id, clip_id as u32, -3.0),
                "Gain -3 dB",
                "CLIP GAIN -3 dB",
            ),
            _ => return false,
        };
        let applied = engine_checked(ok, failure, |msg| self.set_transport_feedback(msg));
        self.tracks.set(HirariAmeApp::read_arrange_tracks(core));
        if applied {
            self.status.set(success.to_owned());
        }
        applied
    }

    /// Runs one arranger section command over the current cycle range,
    /// mirroring the ARRANGE toolbar SECTION select (move right, repeat
    /// x2, delete, bake, bake and remove sources) through the same Core
    /// section primitives and reporting the outcome.
    fn arranger_section_action(&self, command: &str) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Section edit FAILED".to_owned());
            return false;
        };
        let start = f64::from(self.cycle_start_beats.get());
        let end = f64::from(self.cycle_end_beats.get());
        let message = if command == "bake" || command == "replace" {
            let written = if command == "replace" {
                core.arranger_flatten_in_place()
            } else {
                core.arranger_flatten()
            };
            if written == 0 {
                self.set_transport_feedback("Could not bake the named sections".to_owned());
                return false;
            }
            format!("BAKED {written} SECTIONS")
        } else if !(start.is_finite() && end.is_finite()) || end <= start {
            self.set_transport_feedback("Set a cycle range before editing a section".to_owned());
            return false;
        } else {
            match command {
                "move" => {
                    if !core.arranger_section_move(start, end, end - start) {
                        self.set_transport_feedback(
                            "Could not edit this section; check crossing or locked regions"
                                .to_owned(),
                        );
                        return false;
                    }
                    let new_end = end + (end - start);
                    if core.set_cycle_range(
                        core.beats_to_samples(end),
                        core.beats_to_samples(new_end),
                        self.loop_enabled.get(),
                    ) {
                        self.cycle_start_beats.set(end as f32);
                        self.cycle_end_beats.set(new_end as f32);
                    }
                    "SECTION MOVED RIGHT".to_owned()
                }
                "repeat" => {
                    if core.arranger_section_repeat(start, end, 2) == 0 {
                        self.set_transport_feedback(
                            "Could not edit this section; check crossing or locked regions"
                                .to_owned(),
                        );
                        return false;
                    }
                    "SECTION REPEATED".to_owned()
                }
                "copy" => {
                    if core.arranger_section_copy(start, end, end) == 0 {
                        self.set_transport_feedback(
                            "Could not edit this section; check crossing or locked regions"
                                .to_owned(),
                        );
                        return false;
                    }
                    "SECTION DUPLICATED".to_owned()
                }
                "delete" => {
                    if !core.arranger_section_delete(start, end) {
                        self.set_transport_feedback(
                            "Could not edit this section; check crossing or locked regions"
                                .to_owned(),
                        );
                        return false;
                    }
                    "SECTION DELETED".to_owned()
                }
                _ => return false,
            }
        };
        self.refresh_arrange_state(core);
        self.status.set(message);
        true
    }

    /// Splits the selected audio clip at the playhead beat (Ctrl+E /
    /// Arrange menu) when the playhead lies strictly inside the clip,
    /// using the same Core split_region call as the context menu.
    /// Arrange menu / context clip fill: repeats the primary selected
    /// audio clip forward by its own length until the cycle end,
    /// inside one undo transaction (max 256 copies).
    fn fill_cycle_with_selected_clip_action(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let Some((track_id, clip_id)) = self.selected_clip.get() else {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        };
        let Some((midi, start_beat, length_beats, locked)) = self.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|track| track.id == track_id)
                .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
                .map(|clip| (clip.midi, clip.start_beat, clip.length_beats, clip.locked))
        }) else {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        };
        if midi || clip_id <= 0 {
            self.set_transport_feedback("Fill cycle supports audio clips".to_owned());
            return false;
        }
        if locked {
            self.set_transport_feedback("Selected clip is locked".to_owned());
            return false;
        }
        let cycle_start = self.cycle_start_beats.get();
        let cycle_end = self.cycle_end_beats.get();
        if cycle_end <= cycle_start + 1.0e-4 {
            self.set_transport_feedback("Set the cycle range first".to_owned());
            return false;
        }
        let length = f64::from(length_beats);
        if !length.is_finite() || length <= 1.0e-4 {
            self.set_transport_feedback("Clip has no length to repeat".to_owned());
            return false;
        }
        let mut cursor = f64::from(start_beat) + length;
        let mut positions = Vec::new();
        while cursor < f64::from(cycle_end) - 1.0e-4 && positions.len() < 256 {
            positions.push(cursor as f32);
            cursor += length;
        }
        if positions.is_empty() {
            self.set_transport_feedback("Clip starts after cycle end".to_owned());
            return false;
        }
        let Some(core) = &self.core else { return false };
        core.begin_undo_transaction("Fill Cycle with Clip");
        let mut made = 0usize;
        for position in positions {
            if core.duplicate_region(track_id, clip_id as u32, f64::from(position)) == 0 {
                let _ = core.abort_undo_transaction();
                self.refresh_arrange_state(core);
                self.set_transport_feedback("FILL CYCLE FAILED".to_owned());
                return false;
            }
            made += 1;
        }
        let ended = end_undo_checked(core, "Fill cycle", |msg| self.set_transport_feedback(msg));
        self.refresh_arrange_state(core);
        if ended {
            self.status.set(format!("FILLED CYCLE WITH {made} COPIES"));
            true
        } else {
            false
        }
    }

    /// Shift+Delete in ARRANGE / Arrange menu / context: removes every
    /// selected unlocked audio clip and pulls later clips on the same
    /// track left by the removed durations, inside one undo transaction.
    fn ripple_delete_selected_clips_action(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let effective = self.effective_selected_clips();
        if effective.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        let tracks_snapshot = self.tracks.get();
        let mut plans: Vec<(u32, Vec<u32>, Vec<(u32, f64)>)> = Vec::new();
        let mut removed_total = 0usize;
        let mut skipped_locked = 0usize;
        let mut skipped_midi = 0usize;
        for track in &tracks_snapshot {
            let mut removed_ranges: Vec<(f32, f32)> = Vec::new();
            let mut removed_ids: Vec<u32> = Vec::new();
            for (track_id, clip_id) in &effective {
                if *track_id != track.id {
                    continue;
                }
                let Some(clip) = track.clips.iter().find(|clip| clip.id == *clip_id) else {
                    continue;
                };
                if clip.locked {
                    skipped_locked += 1;
                    continue;
                }
                if clip.midi || clip.id <= 0 {
                    skipped_midi += 1;
                    continue;
                }
                removed_ranges.push((clip.start_beat, clip.length_beats.max(0.0)));
                removed_ids.push(clip.id as u32);
            }
            if removed_ids.is_empty() {
                continue;
            }
            let mut moves: Vec<(u32, f64)> = Vec::new();
            for clip in &track.clips {
                if removed_ids.contains(&(clip.id as u32)) {
                    continue;
                }
                if clip.locked || clip.midi || clip.id <= 0 {
                    continue;
                }
                let shift: f32 = removed_ranges
                    .iter()
                    .filter(|(start, _)| *start < clip.start_beat - 1.0e-4)
                    .map(|(_, length)| *length)
                    .sum();
                if shift > 1.0e-4 {
                    let new_start = (clip.start_beat - shift).max(0.0);
                    if (new_start - clip.start_beat).abs() > 1.0e-4 {
                        moves.push((clip.id as u32, f64::from(new_start)));
                    }
                }
            }
            moves.sort_by(|a, b| a.1.total_cmp(&b.1));
            removed_total += removed_ids.len();
            plans.push((track.id, removed_ids, moves));
        }
        if removed_total == 0 {
            self.set_transport_feedback(
                if skipped_locked > 0 {
                    "Ripple delete skipped locked clips"
                } else if skipped_midi > 0 {
                    "Ripple delete supports audio clips"
                } else {
                    "No clip selected"
                }
                .to_owned(),
            );
            return false;
        }
        let Some(core) = &self.core else { return false };
        core.begin_undo_transaction("Ripple Delete Clips");
        for (track_id, removed_ids, moves) in &plans {
            for clip_id in removed_ids {
                if !core.remove_region(*track_id, *clip_id) {
                    abort_undo_checked(core, "Ripple delete", |msg| {
                        self.set_transport_feedback(msg)
                    });
                    self.refresh_arrange_state(core);
                    return false;
                }
            }
            for (clip_id, new_start) in moves {
                if !core.move_region(*track_id, *clip_id, *new_start) {
                    abort_undo_checked(core, "Ripple delete", |msg| {
                        self.set_transport_feedback(msg)
                    });
                    self.refresh_arrange_state(core);
                    return false;
                }
            }
        }
        let ended = end_undo_checked(core, "Ripple delete", |msg| {
            self.set_transport_feedback(msg)
        });
        self.refresh_arrange_state(core);
        if ended {
            self.selected_clip.set(None);
            self.selected_clips.set(Vec::new());
            self.selected_midi_onsets.set(None);
            self.status.set(if removed_total == 1 {
                "CLIP RIPPLE DELETED".to_owned()
            } else {
                format!("{removed_total} CLIPS RIPPLE DELETED")
            });
            true
        } else {
            false
        }
    }

    /// Ctrl/Cmd+Alt+Shift+E / Arrange menu: splits every selected audio
    /// clip that straddles the playhead at that beat with an automatic 5
    /// percent symmetric crossfade on the new boundary, all inside one
    /// Split Clips with Crossfade undo transaction.
    fn split_selected_clip_with_crossfade_action(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let effective = self.effective_selected_clips();
        if effective.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        let beat = f64::from(self.playhead_beats.get());
        let mut targets: Vec<(u32, i32)> = Vec::new();
        let mut skipped = 0usize;
        self.tracks.with(|tracks| {
            for (track_id, clip_id) in &effective {
                let Some(clip) = tracks
                    .iter()
                    .find(|track| track.id == *track_id)
                    .and_then(|track| track.clips.iter().find(|clip| clip.id == *clip_id))
                else {
                    skipped += 1;
                    continue;
                };
                if clip.midi || clip.id <= 0 || clip.locked {
                    skipped += 1;
                    continue;
                }
                let start = f64::from(clip.start_beat);
                let end = f64::from(clip.start_beat + clip.length_beats);
                if beat > start + 1.0e-4 && beat < end - 1.0e-4 {
                    targets.push((*track_id, *clip_id));
                } else {
                    skipped += 1;
                }
            }
        });
        if targets.is_empty() {
            self.set_transport_feedback(if skipped == effective.len() {
                "Playhead must be inside the selected audio clip".to_owned()
            } else {
                "No splittable audio clip at playhead".to_owned()
            });
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Split with crossfade FAILED".to_owned());
            return false;
        };
        core.begin_undo_transaction("Split Clips with Crossfade");
        let mut failed = false;
        for (track_id, clip_id) in &targets {
            if !core.split_region_with_auto_crossfade(*track_id, *clip_id as u32, beat, 0.05) {
                failed = true;
                break;
            }
        }
        if failed {
            abort_undo_checked(core, "Split with crossfade", |msg| {
                self.set_transport_feedback(msg)
            });
            self.refresh_arrange_state(core);
            return false;
        }
        let ended = end_undo_checked(core, "Split with crossfade", |msg| {
            self.set_transport_feedback(msg)
        });
        self.refresh_arrange_state(core);
        if ended {
            self.status.set(if targets.len() == 1 {
                format!("CLIP SPLIT AT {beat:.2} BEATS WITH CROSSFADE")
            } else {
                format!(
                    "{} CLIPS SPLIT AT {beat:.2} BEATS WITH CROSSFADE",
                    targets.len()
                )
            });
        }
        ended
    }

    /// Splits the selected audio clip(s) at the playhead beat (Ctrl+E /
    /// Arrange menu). One clip keeps the single-clip status; multiple
    /// selected clips split inside one undo transaction.
    fn split_selected_clip_at_playhead_action(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let effective = self.effective_selected_clips();
        if effective.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        let beat = f64::from(self.playhead_beats.get());
        let mut targets: Vec<(u32, i32)> = Vec::new();
        let mut skipped = 0usize;
        self.tracks.with(|tracks| {
            for (track_id, clip_id) in &effective {
                let Some(clip) = tracks
                    .iter()
                    .find(|track| track.id == *track_id)
                    .and_then(|track| track.clips.iter().find(|clip| clip.id == *clip_id))
                else {
                    continue;
                };
                if clip.midi || clip.id <= 0 || clip.locked {
                    skipped += 1;
                    continue;
                }
                let start = f64::from(clip.start_beat);
                let end = f64::from(clip.start_beat + clip.length_beats);
                if beat > start + 1.0e-4 && beat < end - 1.0e-4 {
                    targets.push((*track_id, *clip_id));
                } else {
                    skipped += 1;
                }
            }
        });
        if targets.is_empty() {
            self.set_transport_feedback("Playhead must be inside the selected clip".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("CLIP SPLIT FAILED".to_owned());
            return false;
        };
        if targets.len() == 1 && effective.len() == 1 {
            let (track_id, clip_id) = targets[0];
            if !core.split_region(track_id, clip_id as u32, beat) {
                self.set_transport_feedback("CLIP SPLIT FAILED".to_owned());
                return false;
            }
            self.refresh_arrange_state(core);
            self.status.set(format!("CLIP SPLIT AT {beat:.2} BEATS"));
            return true;
        }
        core.begin_undo_transaction("Split Selected Clips");
        for (track_id, clip_id) in &targets {
            if !core.split_region(*track_id, *clip_id as u32, beat) {
                abort_undo_checked(core, "Split clips", |msg| self.set_transport_feedback(msg));
                self.refresh_arrange_state(core);
                return false;
            }
        }
        let ended = end_undo_checked(core, "Split clips", |msg| self.set_transport_feedback(msg));
        self.refresh_arrange_state(core);
        if ended {
            let mut message = format!("{} CLIPS SPLIT AT {beat:.2} BEATS", targets.len());
            if skipped > 0 {
                message.push_str(&format!(" · {skipped} SKIPPED"));
            }
            self.status.set(message);
            true
        } else {
            false
        }
    }

    /// Record-arm toggle for the selected track (A key / Track menu),
    /// using the same Core setter as the context menu and mirroring
    /// the applied state in the status line.
    /// Ctrl/Cmd+Alt+Shift+Up/Down (Track menu Move Selected Track):
    /// reorders the selected track in the engine table with one undo
    /// entry that restores the previous order.
    fn move_selected_track_action(&self, direction: i32) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let selected = self.piano_track.get();
        if selected == 0 {
            self.status.set("No track selected".to_owned());
            return false;
        }
        let tracks = self.tracks.get();
        let Some(index) = tracks.iter().position(|track| track.id == selected) else {
            self.set_transport_feedback("Track not found".to_owned());
            return false;
        };
        let target = index as i32 + direction.signum();
        if target < 0 {
            self.status.set("TRACK AT TOP".to_owned());
            return true;
        }
        if target >= tracks.len() as i32 {
            self.status.set("TRACK AT BOTTOM".to_owned());
            return true;
        }
        let Some(core) = &self.core else { return false };
        if core.move_track(selected, target as usize) {
            self.refresh_arrange_state(core);
            self.status.set(
                if direction < 0 {
                    "TRACK MOVED UP"
                } else {
                    "TRACK MOVED DOWN"
                }
                .to_owned(),
            );
            true
        } else {
            self.set_transport_feedback("Could not move track".to_owned());
            false
        }
    }

    fn toggle_selected_track_arm(&self) {
        let selected = self.piano_track.get();
        if selected == 0 {
            self.status.set("No track selected".to_owned());
            return;
        }
        let Some(track) = self
            .tracks
            .get()
            .into_iter()
            .find(|track| track.id == selected)
        else {
            self.status.set("No track selected".to_owned());
            return;
        };
        let Some(core) = &self.core else { return };
        let next = !track.record_armed;
        if core.set_track_armed(selected, next) {
            self.refresh_arrange_state(core);
            self.status.set(
                if next {
                    "TRACK ARMED"
                } else {
                    "TRACK DISARMED"
                }
                .to_owned(),
            );
        } else {
            self.set_transport_feedback("Could not arm track".to_owned());
        }
    }

    /// Phase-invert toggle for the selected track (Track menu),
    /// mirroring the Core polarity flag and reporting ON/OFF.
    fn toggle_selected_track_phase(&self) {
        let selected = self.piano_track.get();
        if selected == 0 {
            self.status.set("No track selected".to_owned());
            return;
        }
        let Some(track) = self
            .tracks
            .get()
            .into_iter()
            .find(|track| track.id == selected)
        else {
            self.status.set("No track selected".to_owned());
            return;
        };
        let Some(core) = &self.core else { return };
        let next = !track.phase_inverted;
        if core.set_phase_invert(selected, next) {
            self.refresh_arrange_state(core);
            self.status.set(
                if next {
                    "TRACK PHASE INVERTED ON"
                } else {
                    "TRACK PHASE INVERTED OFF"
                }
                .to_owned(),
            );
        } else {
            self.set_transport_feedback("Could not set track phase".to_owned());
        }
    }

    /// Arrow-key track selection in ARRANGE/MIXER: Up/Down moves the
    /// selected track to the previous/next row without wrapping and
    /// clears any clip selection so the next edit targets what the
    /// inspector shows. On the Mixer page the selected strip is also
    /// centered in the horizontal strip viewport so keyboard navigation
    /// follows the highlighted channel.
    /// Ctrl/Cmd+Alt+Left/Right in ARRANGE: moves the clip selection to
    /// the previous/next visible clip in time order (start beat, then
    /// track/clip id), switching the selected track with it so every
    /// clip keyboard shortcut acts on the newly selected clip.
    fn select_adjacent_clip_keyboard(&self, direction: i32) {
        let tracks = visible_arrange_tracks(self.tracks.get());
        let mut entries: Vec<(f32, u32, i32)> = tracks
            .iter()
            .flat_map(|track| {
                track
                    .clips
                    .iter()
                    .map(move |clip| (clip.start_beat, track.id, clip.id))
            })
            .collect();
        entries.sort_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.2.cmp(&b.2))
        });
        if entries.is_empty() {
            self.status.set("NO CLIPS".to_owned());
            return;
        }
        let current = self.selected_clip.get().and_then(|(track_id, clip_id)| {
            entries
                .iter()
                .position(|entry| entry.1 == track_id && entry.2 == clip_id)
        });
        let next_index = match current {
            Some(index) => (index as i32 + direction).clamp(0, entries.len() as i32 - 1) as usize,
            None if direction > 0 => 0,
            None => entries.len() - 1,
        };
        let (start_beat, track_id, clip_id) = entries[next_index];
        let (name, onsets) = self
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|track| track.id == track_id)
                    .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
                    .map(|clip| (clip.name.clone(), clip.midi_onsets))
            })
            .unwrap_or_default();
        self.selected_clips.set(Vec::new());
        self.selected_clip.set(Some((track_id, clip_id)));
        self.selected_midi_onsets.set(onsets);
        self.piano_track.set(track_id);
        let label = if name.trim().is_empty() {
            format!("CLIP {clip_id}")
        } else {
            elide_browser_label(&name, 24)
        };
        self.status
            .set(format!("CLIP SELECTED: {label} @ {start_beat:.2} BEATS"));
    }

    /// Ctrl/Cmd+Alt+Shift+Left/Right in MIDI: keeps the current
    /// selection and adds the adjacent note as the new primary (sorted
    /// onset/pitch order), so ranges can be built from the keyboard.
    fn extend_adjacent_note_selection_keyboard(&self, direction: i32) {
        let track_id = self.piano_track.get();
        if track_id == 0 {
            self.status.set("NO NOTES".to_owned());
            return;
        }
        let notes = self.piano_notes.get();
        let mut entries: Vec<(f32, u8, usize)> = notes
            .iter()
            .enumerate()
            .filter(|(_, note)| note.track_id == track_id)
            .map(|(index, note)| (note.start_beat, note.pitch, index))
            .collect();
        entries.sort_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.2.cmp(&b.2))
        });
        if entries.is_empty() {
            self.status.set("NO NOTES".to_owned());
            return;
        }
        let Some(current_pos) = self
            .selected_note
            .get()
            .and_then(|selected| entries.iter().position(|entry| entry.2 == selected))
        else {
            self.select_adjacent_note_keyboard(direction);
            return;
        };
        let next_index =
            (current_pos as i32 + direction).clamp(0, entries.len() as i32 - 1) as usize;
        if next_index == current_pos {
            self.status.set("END OF NOTES".to_owned());
            return;
        }
        let old_index = entries[current_pos].2;
        let new_index = entries[next_index].2;
        let mut extras = self.selected_notes.get();
        if !extras.contains(&old_index) {
            extras.push(old_index);
        }
        extras.retain(|index| *index != new_index);
        extras.sort_unstable();
        extras.dedup();
        self.selected_note.set(Some(new_index));
        self.selected_notes.set(extras);
        let (start_beat, pitch, _) = entries[next_index];
        let count = self.selected_notes.get().len() + 1;
        self.status.set(format!(
            "NOTE SELECTED: PITCH {pitch} @ {start_beat:.2} BEATS · {count} SELECTED"
        ));
    }

    /// Ctrl/Cmd+Alt+Shift+Left/Right in ARRANGE: keeps the current
    /// clip selection and adds the adjacent clip as the new primary.
    fn extend_adjacent_clip_selection_keyboard(&self, direction: i32) {
        let tracks = visible_arrange_tracks(self.tracks.get());
        let mut entries: Vec<(f32, u32, i32)> = tracks
            .iter()
            .flat_map(|track| {
                track
                    .clips
                    .iter()
                    .map(move |clip| (clip.start_beat, track.id, clip.id))
            })
            .collect();
        entries.sort_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.2.cmp(&b.2))
        });
        if entries.is_empty() {
            self.status.set("NO CLIPS".to_owned());
            return;
        }
        let Some(current_pos) = self.selected_clip.get().and_then(|(track_id, clip_id)| {
            entries
                .iter()
                .position(|entry| entry.1 == track_id && entry.2 == clip_id)
        }) else {
            self.select_adjacent_clip_keyboard(direction);
            return;
        };
        let next_index =
            (current_pos as i32 + direction).clamp(0, entries.len() as i32 - 1) as usize;
        if next_index == current_pos {
            self.status.set("END OF CLIPS".to_owned());
            return;
        }
        let (_, old_track, old_clip) = entries[current_pos];
        let (start_beat, track_id, clip_id) = entries[next_index];
        let mut extras = self.selected_clips.get();
        if !extras.contains(&(old_track, old_clip)) {
            extras.push((old_track, old_clip));
        }
        extras.retain(|pair| *pair != (track_id, clip_id));
        extras.sort_unstable();
        extras.dedup();
        self.selected_clips.set(extras);
        self.selected_clip.set(Some((track_id, clip_id)));
        let (name, onsets) = self
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|track| track.id == track_id)
                    .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
                    .map(|clip| (clip.name.clone(), clip.midi_onsets))
            })
            .unwrap_or_default();
        self.selected_midi_onsets.set(onsets);
        self.piano_track.set(track_id);
        let label = if name.trim().is_empty() {
            format!("CLIP {clip_id}")
        } else {
            elide_browser_label(&name, 24)
        };
        let count = self.selected_clips.get().len() + 1;
        self.status.set(format!(
            "CLIP SELECTED: {label} @ {start_beat:.2} BEATS · {count} SELECTED"
        ));
    }

    /// Alt+Shift+Up/Down or Alt+Shift+Left/Right in MIXER: resets the
    /// selected track's volume to 1.00 or pan to center.
    fn reset_selected_mixer_track_keyboard(&self, volume: bool) {
        let selected = self.piano_track.get();
        if selected == 0 {
            self.status.set("No track selected".to_owned());
            return;
        }
        let Some(core) = &self.core else { return };
        if volume {
            if core.set_volume(selected, 1.0) {
                self.tracks.set(HirariAmeApp::read_arrange_tracks(core));
                self.status.set("TRACK VOLUME 1.00".to_owned());
            } else {
                self.set_transport_feedback("Could not reset track volume".to_owned());
            }
        } else if core.set_pan(selected, 0.0) {
            self.tracks.set(HirariAmeApp::read_arrange_tracks(core));
            self.status.set("TRACK PAN +0.00".to_owned());
        } else {
            self.set_transport_feedback("Could not center track pan".to_owned());
        }
    }

    /// Ctrl/Cmd+Alt+P in ARRANGE: selects the clip under the playhead
    /// (nearest selected track first, then any visible track).
    fn select_clip_at_playhead_keyboard(&self) {
        let beat = self.playhead_beats.get();
        let tracks = visible_arrange_tracks(self.tracks.get());
        let selected_track = self.piano_track.get();
        let find = |track: &crate::ui_shared::arrange_model::ArrangeTrack| {
            track
                .clips
                .iter()
                .find(|clip| {
                    f64::from(clip.start_beat) <= beat
                        && beat < f64::from(clip.start_beat + clip.length_beats)
                })
                .map(|clip| (track.id, clip.clone()))
        };
        let hit = tracks
            .iter()
            .find(|track| track.id == selected_track)
            .and_then(find)
            .or_else(|| tracks.iter().find_map(find));
        let Some((track_id, clip)) = hit else {
            self.status.set("NO CLIP AT PLAYHEAD".to_owned());
            return;
        };
        self.selected_clips.set(Vec::new());
        self.selected_clip.set(Some((track_id, clip.id)));
        self.selected_midi_onsets.set(clip.midi_onsets);
        self.piano_track.set(track_id);
        let label = if clip.name.trim().is_empty() {
            format!("CLIP {}", clip.id)
        } else {
            elide_browser_label(&clip.name, 24)
        };
        self.status.set(format!(
            "CLIP SELECTED: {label} @ {:.2} BEATS",
            clip.start_beat
        ));
    }

    /// Ctrl/Cmd+Alt+Shift+L in MIDI: clears the selected controller
    /// lane (velocity resets notes to default velocity in one undo;
    /// CC/pitch-bend lanes clear through the core replace; note
    /// expression reports that its curves live on notes).
    fn clear_controller_lane_keyboard(&self) {
        use crate::ameui::shell::draw_piano::{
            clear_velocity_lane, piano_controller_lane, piano_controller_lane_region,
            PianoControllerLane,
        };
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        let Some(core) = &self.core else { return };
        let lane = piano_controller_lane();
        if lane == PianoControllerLane::Velocity {
            clear_velocity_lane(
                core,
                &self.piano_notes,
                &self.selected_note,
                &self.selected_notes,
                &self.piano_track,
                &self.arrange_locked,
                &self.transport_feedback,
                &self.status,
            );
            return;
        }
        let Some(kind) = lane.kind() else {
            self.status
                .set("NOTE EXPRESSION CLEAR: USE NOTE CURVES".to_owned());
            return;
        };
        let track_id = self.piano_track.get();
        if track_id == 0 {
            return;
        }
        let notes = self.piano_notes.get();
        let region_id = piano_controller_lane_region(&notes, track_id);
        let label = lane.commit_label();
        let status = self.status.clone();
        if engine_checked(
            core.set_clip_controller_events(track_id, region_id, kind, Vec::new()),
            label,
            move |msg| status.set(msg),
        ) {
            self.status
                .set(format!("{label} CLEARED (not undoable): 0 POINTS"));
        }
    }

    /// Ctrl/Cmd+Alt+Shift+P in MIDI: selects every note sharing the
    /// primary note's pitch on the current track.
    fn select_same_pitch_keyboard(&self) {
        let track_id = self.piano_track.get();
        let Some(primary) = self.selected_note.get() else {
            self.set_transport_feedback("No note selected".to_owned());
            return;
        };
        let notes = self.piano_notes.get();
        let Some(pitch) = notes.get(primary).map(|note| note.pitch) else {
            self.set_transport_feedback("No note selected".to_owned());
            return;
        };
        let selected: Vec<usize> = notes
            .iter()
            .enumerate()
            .filter(|(_, note)| note.track_id == track_id && note.pitch == pitch)
            .map(|(index, _)| index)
            .collect();
        let count = selected.len();
        if count == 0 {
            self.status.set("NO NOTES".to_owned());
            return;
        }
        self.selected_note.set(Some(primary));
        self.selected_notes.set(selected);
        self.status
            .set(format!("{count} NOTES OF PITCH {pitch} SELECTED"));
    }

    /// Ctrl/Cmd+Alt+Shift+C: selects every note (MIDI, current track)
    /// or clip (ARRANGE, visible tracks) intersecting the cycle range.
    fn select_in_cycle_keyboard(&self) {
        let start = f64::from(self.cycle_start_beats.get());
        let end = f64::from(self.cycle_end_beats.get());
        if end <= start + 1.0e-6 {
            self.status.set("NO CYCLE RANGE".to_owned());
            return;
        }
        if self.workspace_screen.get() == "MIDI" {
            let track_id = self.piano_track.get();
            if track_id == 0 {
                self.status.set("NO NOTES IN CYCLE".to_owned());
                return;
            }
            let notes = self.piano_notes.get();
            let selected: Vec<usize> = notes
                .iter()
                .enumerate()
                .filter(|(_, note)| {
                    note.track_id == track_id
                        && f64::from(note.start_beat) < end
                        && start < f64::from(note.start_beat + note.length_beats)
                })
                .map(|(index, _)| index)
                .collect();
            let count = selected.len();
            if count == 0 {
                self.status.set("NO NOTES IN CYCLE".to_owned());
                return;
            }
            self.selected_note.set(selected.first().copied());
            self.selected_notes.set(selected);
            self.status.set(format!("{count} NOTES IN CYCLE"));
            return;
        }
        let tracks = visible_arrange_tracks(self.tracks.get());
        let selected: Vec<(u32, i32)> = tracks
            .iter()
            .flat_map(|track| {
                track
                    .clips
                    .iter()
                    .filter(move |clip| {
                        f64::from(clip.start_beat) < end
                            && start < f64::from(clip.start_beat + clip.length_beats)
                    })
                    .map(move |clip| (track.id, clip.id))
            })
            .collect();
        let count = selected.len();
        if count == 0 {
            self.status.set("NO CLIPS IN CYCLE".to_owned());
            return;
        }
        let primary = selected.first().copied();
        let onsets = primary.and_then(|(track_id, clip_id)| {
            self.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|track| track.id == track_id)
                    .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
                    .and_then(|clip| clip.midi_onsets)
            })
        });
        self.selected_clip.set(primary);
        self.selected_midi_onsets.set(onsets);
        if let Some((track_id, _)) = primary {
            self.piano_track.set(track_id);
        }
        self.selected_clips.set(selected);
        self.status.set(format!("{count} CLIPS IN CYCLE"));
    }

    /// Ctrl/Cmd+Shift+A: selects every note/clip starting at or after
    /// the playhead (current MIDI track / visible arrangement tracks).
    fn select_from_playhead_keyboard(&self) {
        let playhead = self.playhead_beats.get();
        if self.workspace_screen.get() == "MIDI" {
            let track_id = self.piano_track.get();
            if track_id == 0 {
                self.status.set("NO NOTES FROM PLAYHEAD".to_owned());
                return;
            }
            let notes = self.piano_notes.get();
            let selected: Vec<usize> = notes
                .iter()
                .enumerate()
                .filter(|(_, note)| {
                    note.track_id == track_id && f64::from(note.start_beat) >= playhead - 1.0e-4
                })
                .map(|(index, _)| index)
                .collect();
            let count = selected.len();
            if count == 0 {
                self.status.set("NO NOTES FROM PLAYHEAD".to_owned());
                return;
            }
            self.selected_note.set(selected.first().copied());
            self.selected_notes.set(selected);
            self.status
                .set(format!("{count} NOTES SELECTED FROM PLAYHEAD"));
            return;
        }
        let tracks = visible_arrange_tracks(self.tracks.get());
        let selected: Vec<(u32, i32)> = tracks
            .iter()
            .flat_map(|track| {
                track
                    .clips
                    .iter()
                    .filter(move |clip| f64::from(clip.start_beat) >= playhead - 1.0e-4)
                    .map(move |clip| (track.id, clip.id))
            })
            .collect();
        let count = selected.len();
        if count == 0 {
            self.status.set("NO CLIPS FROM PLAYHEAD".to_owned());
            return;
        }
        let primary = selected.first().copied();
        let onsets = primary.and_then(|(track_id, clip_id)| {
            self.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|track| track.id == track_id)
                    .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
                    .and_then(|clip| clip.midi_onsets)
            })
        });
        self.selected_clip.set(primary);
        self.selected_midi_onsets.set(onsets);
        if let Some((track_id, _)) = primary {
            self.piano_track.set(track_id);
        }
        self.selected_clips.set(selected);
        self.status
            .set(format!("{count} CLIPS SELECTED FROM PLAYHEAD"));
    }

    /// Ctrl/Cmd+Alt+A: selects every note on the current MIDI track or
    /// every clip on the selected arrangement track.
    fn select_track_content_keyboard(&self) {
        let track_id = self.piano_track.get();
        if self.workspace_screen.get() == "MIDI" {
            if track_id == 0 {
                self.status.set("NO NOTES".to_owned());
                return;
            }
            let selected: Vec<usize> = self
                .piano_notes
                .get()
                .iter()
                .enumerate()
                .filter(|(_, note)| note.track_id == track_id)
                .map(|(index, _)| index)
                .collect();
            let count = selected.len();
            if count == 0 {
                self.status.set("NO NOTES".to_owned());
                return;
            }
            self.selected_note.set(selected.first().copied());
            self.selected_notes.set(selected);
            self.status.set(format!("{count} NOTES SELECTED"));
            return;
        }
        if track_id == 0 {
            self.status.set("NO CLIPS".to_owned());
            return;
        }
        let selected: Vec<(u32, i32)> = self.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|track| track.id == track_id)
                .map(|track| track.clips.iter().map(|clip| (track.id, clip.id)).collect())
                .unwrap_or_default()
        });
        let count = selected.len();
        if count == 0 {
            self.status.set("NO CLIPS".to_owned());
            return;
        }
        let primary = selected.first().copied();
        let onsets = primary.and_then(|(track_id, clip_id)| {
            self.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|track| track.id == track_id)
                    .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
                    .and_then(|clip| clip.midi_onsets)
            })
        });
        self.selected_clip.set(primary);
        self.selected_midi_onsets.set(onsets);
        self.selected_clips.set(selected);
        self.status.set(format!("{count} CLIPS SELECTED"));
    }

    /// Ctrl/Cmd+Alt+Left/Right in MIDI: moves the note selection to the
    /// previous/next note on the current track in onset order (pitch
    /// breaks ties), making it the single primary selection.
    fn select_adjacent_note_keyboard(&self, direction: i32) {
        let track_id = self.piano_track.get();
        if track_id == 0 {
            self.status.set("NO NOTES".to_owned());
            return;
        }
        let notes = self.piano_notes.get();
        let mut entries: Vec<(f32, u8, usize)> = notes
            .iter()
            .enumerate()
            .filter(|(_, note)| note.track_id == track_id)
            .map(|(index, note)| (note.start_beat, note.pitch, index))
            .collect();
        entries.sort_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.2.cmp(&b.2))
        });
        if entries.is_empty() {
            self.status.set("NO NOTES".to_owned());
            return;
        }
        let current = self
            .selected_note
            .get()
            .and_then(|selected| entries.iter().position(|entry| entry.2 == selected));
        let next_index = match current {
            Some(index) => (index as i32 + direction).clamp(0, entries.len() as i32 - 1) as usize,
            None if direction > 0 => 0,
            None => entries.len() - 1,
        };
        let (start_beat, pitch, index) = entries[next_index];
        self.selected_note.set(Some(index));
        self.selected_notes.set(Vec::new());
        self.status.set(format!(
            "NOTE SELECTED: PITCH {pitch} @ {start_beat:.2} BEATS"
        ));
    }

    /// Ctrl/Cmd+Alt+L in MIDI: cycles the controller lane selector
    /// (Velocity -> Pitch Bend -> Mod CC1 -> Expression CC11 -> Note
    /// Expression), bumping the scene revision so the strip repaints.
    fn cycle_controller_lane_keyboard(&self) {
        use crate::ameui::shell::draw_piano::{piano_controller_lane, set_piano_controller_lane};
        let chosen = set_piano_controller_lane(piano_controller_lane().next());
        self.status
            .set(format!("CONTROLLER LANE {}", chosen.label()));
        self.dirty_piano.set((
            self.piano_track.get(),
            self.dirty_piano.get().1.wrapping_add(1),
        ));
        self.piano_scene_revision
            .set(self.piano_scene_revision.get().wrapping_add(1));
    }

    fn select_adjacent_track_keyboard(&mut self, direction: i32) -> bool {
        let tracks = self.tracks.get();
        if tracks.is_empty() {
            self.status.set("No tracks".to_owned());
            return true;
        }
        let current = self.piano_track.get();
        let index = tracks.iter().position(|track| track.id == current);
        let direction = direction.signum();
        let next = match (index, direction) {
            (Some(index), 1) => (index + 1).min(tracks.len() - 1),
            (Some(index), -1) => index.saturating_sub(1),
            (None, 1) => 0,
            (None, -1) => tracks.len() - 1,
            _ => 0,
        };
        if index == Some(next) {
            self.status.set(
                if direction < 0 {
                    "FIRST TRACK"
                } else {
                    "LAST TRACK"
                }
                .to_owned(),
            );
            return true;
        }
        let track = &tracks[next];
        let track_id = track.id;
        let track_name = track.name.trim().to_owned();
        self.piano_track.set(track_id);
        self.selected_clip.set(None);
        self.selected_clips.set(Vec::new());
        if self.workspace_screen.get() == "MIXER" {
            self.on_mixer_header_action(
                crate::ameui::shell::draw_mixer::MixerHeaderAction::CenterSelected,
            );
        }
        self.status.set(format!("TRACK {track_name} SELECTED"));
        true
    }

    /// Alt+Left/Right in ARRANGE: nudge the selected clip by one snap
    /// step, clamped at beat 0. Audio regions move through core
    /// `move_region` (one undo entry); unassigned MIDI groups shift
    /// through `reposition_midi_notes` with the same one-step delta.
    fn nudge_selected_clip_keyboard(&self, direction: f32) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        let Some(core) = self.core.clone() else {
            self.set_transport_feedback("Clip nudge FAILED".to_owned());
            return;
        };
        let effective = self.effective_selected_clips();
        if effective.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return;
        }
        let tracks = self.tracks.get();
        let step = f64::from(self.clipboard_snap_step());
        let signed_step = f64::from(direction) * step;
        let multi = effective.len() > 1;
        let mut plans: Vec<(u32, i32, bool, Option<(u64, u64)>, f64, f64)> = Vec::new();
        let mut locked = 0usize;
        let mut at_start = 0usize;
        for (track_id, clip_id) in &effective {
            let Some(clip) = tracks
                .iter()
                .find(|track| track.id == *track_id)
                .and_then(|track| track.clips.iter().find(|clip| clip.id == *clip_id))
            else {
                continue;
            };
            if clip.locked {
                locked += 1;
                continue;
            }
            let current = f64::from(clip.start_beat);
            let target = (current + signed_step).max(0.0);
            let delta = target - current;
            if delta.abs() < 1.0e-6 {
                at_start += 1;
                continue;
            }
            plans.push((
                *track_id,
                *clip_id,
                clip.midi,
                clip.midi_onsets,
                target,
                delta,
            ));
        }
        if plans.is_empty() {
            if at_start > 0 {
                self.status.set(
                    if direction < 0.0 {
                        "CLIP AT START"
                    } else {
                        "CLIP NUDGE"
                    }
                    .to_owned(),
                );
            } else if locked > 0 {
                self.set_transport_feedback("Selected clips are locked".to_owned());
            } else {
                self.set_transport_feedback("No clip selected".to_owned());
            }
            return;
        }
        if multi {
            core.begin_undo_transaction("Nudge Clips");
        }
        let mut moved = 0usize;
        for (track_id, clip_id, midi, onsets, target, delta) in &plans {
            let ok = if *midi {
                if let Some((first, after)) = onsets {
                    core.reposition_midi_notes(*track_id, *first..*after, *delta, false)
                        .is_some()
                } else {
                    false
                }
            } else {
                core.move_region(*track_id, *clip_id as u32, *target)
            };
            if !ok {
                if multi {
                    abort_undo_checked(&core, "Nudge clips", |msg| {
                        self.set_transport_feedback(msg)
                    });
                }
                self.refresh_arrange_state(&core);
                self.set_transport_feedback("CLIP NUDGE FAILED".to_owned());
                return;
            }
            moved += 1;
        }
        if multi {
            let ended =
                end_undo_checked(&core, "Nudge clips", |msg| self.set_transport_feedback(msg));
            self.refresh_arrange_state(&core);
            if ended {
                self.status
                    .set(format!("{moved} CLIPS MOVED {signed_step:+.2} BEATS"));
            }
        } else {
            self.refresh_arrange_state(&core);
            let target = plans[0].4;
            self.status.set(format!("CLIP MOVED TO {target:.2} BEATS"));
        }
    }

    /// Opens the track rename overlay for `track_id`, selecting the
    /// track first (clearing the clip selection so the inspector and
    /// overlay agree on the target) and seeding the draft with the
    /// current name. Refuses while the arrangement is locked.
    pub(in crate::ameui) fn open_track_rename_dialog(&self, track_id: u32) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        let name = self.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|track| track.id == track_id)
                .map(|track| track.name.clone())
        });
        let Some(name) = name else {
            self.status.set("TRACK NOT FOUND".to_owned());
            return;
        };
        self.selected_clip.set(None);
        self.piano_track.set(track_id);
        self.track_rename_target.set(track_id);
        self.track_rename_text.set(name);
        self.status.set("RENAME TRACK".to_owned());
    }

    /// Applies the rename overlay draft as one Core rename, refreshes
    /// the mirror and closes the overlay. Refuses empty names and
    /// reports failures on the feedback line.
    fn apply_track_rename(&self) {
        let target = self.track_rename_target.get();
        if target == 0 {
            return;
        }
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        let name = self.track_rename_text.get().trim().to_owned();
        if name.is_empty() {
            self.set_transport_feedback("Track name cannot be empty".to_owned());
            return;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Rename track FAILED".to_owned());
            return;
        };
        if !core.set_track_name(target, &name) {
            self.set_transport_feedback("Could not rename track".to_owned());
            return;
        }
        self.refresh_arrange_state(core);
        self.track_rename_target.set(0);
        self.status.set(format!("TRACK RENAMED · {name}"));
    }

    /// Alt+Up/Down and Alt+Left/Right on the Mixer page: nudge the
    /// selected track's volume (0..=2) or pan (-1..=1) by 0.05 through
    /// Core, refresh the mirror and report the applied value. Clamps
    /// at the limits and reports instead of failing silently.
    fn adjust_selected_mixer_track(&self, pan_delta: f32, volume_delta: f32) {
        let selected = self.piano_track.get();
        if selected == 0 {
            self.status.set("No track selected".to_owned());
            return;
        }
        let Some(track) = self
            .tracks
            .get()
            .into_iter()
            .find(|track| track.id == selected)
        else {
            self.status.set("No track selected".to_owned());
            return;
        };
        let Some(core) = &self.core else {
            return;
        };
        if volume_delta != 0.0 {
            let target = (track.volume + volume_delta).clamp(0.0, 2.0);
            if (target - track.volume).abs() < 1.0e-5 {
                self.status.set(
                    if volume_delta > 0.0 {
                        "VOLUME AT MAXIMUM"
                    } else {
                        "VOLUME AT MINIMUM"
                    }
                    .to_owned(),
                );
                return;
            }
            if core.set_volume(selected, target) {
                self.tracks.set(HirariAmeApp::read_arrange_tracks(core));
                let applied = core.track_volume(selected).unwrap_or(target);
                self.status.set(format!("TRACK VOLUME {applied:.2}"));
            } else {
                self.set_transport_feedback("Could not set track volume".to_owned());
            }
            return;
        }
        if pan_delta != 0.0 {
            let target = (track.pan + pan_delta).clamp(-1.0, 1.0);
            if (target - track.pan).abs() < 1.0e-5 {
                self.status.set(
                    if pan_delta > 0.0 {
                        "PAN AT RIGHT"
                    } else {
                        "PAN AT LEFT"
                    }
                    .to_owned(),
                );
                return;
            }
            if core.set_pan(selected, target) {
                self.tracks.set(HirariAmeApp::read_arrange_tracks(core));
                self.status.set(format!("TRACK PAN {target:+.2}"));
            } else {
                self.set_transport_feedback("Could not set track pan".to_owned());
            }
        }
    }

    /// Fit the arrangement: reset the zoom to 1.0 and scroll to the start.
    fn fit_arrange_zoom_action(&self) {
        self.arrange_zoom.set(1.0);
        self.arrange_scroll_beats.set(0.0);
        self.status.set("FIT ARRANGEMENT".to_owned());
    }

    /// Zoom the arrangement to the selected clip with 50% context around
    /// it, centered horizontally inside the scroll clamp. Reports on the
    /// feedback line when no clip is selected.
    fn zoom_arrange_to_selection_action(&self) -> bool {
        let count = self.effective_selected_clips().len();
        let Some((start, length)) = self
            .selected_clip_bounds()
            .map(|(start, end)| (start, (end - start).max(0.25)))
        else {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        };
        let timeline_end = f64::from(self.timeline_end_beats.get().max(1.0));
        let start = f64::from(start).max(0.0);
        let length = f64::from(length).max(0.25);
        let visible = (length * 1.5).max(1.0).min(timeline_end);
        let zoom = (timeline_end / visible)
            .clamp(f64::from(ARRANGE_ZOOM_MIN), f64::from(ARRANGE_ZOOM_MAX))
            as f32;
        let visible = timeline_end / f64::from(zoom);
        let max_scroll = (timeline_end - visible).max(0.0);
        let centered = start + length * 0.5 - visible * 0.5;
        self.arrange_zoom.set(zoom);
        self.arrange_scroll_beats
            .set(centered.clamp(0.0, max_scroll) as f32);
        if count > 1 {
            self.status
                .set(format!("ZOOM TO {count} CLIPS · {length:.2} BEATS"));
        } else {
            self.status.set(format!("ZOOM TO CLIP · {length:.2} BEATS"));
        }
        true
    }

    fn duplicate_selected_clip_keyboard(&self) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        let Some(core) = self.core.clone() else {
            self.set_transport_feedback("Duplicate clip FAILED".to_owned());
            return;
        };
        let effective = self.effective_selected_clips();
        if effective.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return;
        }
        if effective.len() > 1 {
            let tracks = self.tracks.get();
            let step = 4.0 / f64::from(self.arrange_snap_division.get().max(1.0));
            let mut plans: Vec<(u32, u32, f64)> = Vec::new();
            let mut skipped_locked = 0usize;
            let mut skipped_midi = 0usize;
            for (track_id, clip_id) in &effective {
                let Some(clip) = tracks
                    .iter()
                    .find(|track| track.id == *track_id)
                    .and_then(|track| track.clips.iter().find(|clip| clip.id == *clip_id))
                else {
                    continue;
                };
                if clip.locked {
                    skipped_locked += 1;
                    continue;
                }
                if clip.midi || clip.id <= 0 {
                    skipped_midi += 1;
                    continue;
                }
                let end = f64::from(clip.start_beat + clip.length_beats);
                let target = (end / step).ceil() * step;
                plans.push((*track_id, clip.id as u32, target));
            }
            if plans.is_empty() {
                self.set_transport_feedback(
                    if skipped_locked > 0 {
                        "Selected clips are locked"
                    } else {
                        "Duplicate selection supports audio clips"
                    }
                    .to_owned(),
                );
                return;
            }
            core.begin_undo_transaction("Duplicate Clips");
            let mut created: Vec<(u32, i32)> = Vec::new();
            for (track_id, clip_id, target) in &plans {
                let new_id = core.duplicate_region(*track_id, *clip_id, *target);
                if new_id == 0 {
                    abort_undo_checked(&core, "Duplicate clips", |msg| {
                        self.set_transport_feedback(msg)
                    });
                    self.refresh_arrange_state(&core);
                    self.set_transport_feedback("CLIP DUPLICATE FAILED".to_owned());
                    return;
                }
                created.push((*track_id, new_id as i32));
            }
            let ended = end_undo_checked(&core, "Duplicate clips", |msg| {
                self.set_transport_feedback(msg)
            });
            self.refresh_arrange_state(&core);
            if ended {
                self.selected_clip.set(created.first().copied());
                self.selected_clips
                    .set(created.iter().skip(1).copied().collect());
                self.selected_midi_onsets.set(None);
                let mut message = format!("{} CLIPS DUPLICATED", created.len());
                if skipped_locked + skipped_midi > 0 {
                    message.push_str(&format!(" · {} SKIPPED", skipped_locked + skipped_midi));
                }
                self.status.set(message);
            }
            return;
        }
        let (track_id, clip_id) = effective[0];
        let tracks = self.tracks.get();
        let Some(clip) = tracks
            .iter()
            .find(|track| track.id == track_id)
            .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
            .cloned()
        else {
            self.set_transport_feedback("Could not duplicate the selected clip".to_owned());
            return;
        };
        if clip.locked {
            self.set_transport_feedback("Selected clip is locked".to_owned());
            return;
        }
        if clip.midi {
            if clip.midi_onsets.is_none() {
                self.set_transport_feedback("Could not duplicate the selected clip".to_owned());
                return;
            }
            self.duplicate_midi_clip(&core, &tracks, track_id, clip_id);
            return;
        }
        let step = 4.0 / f64::from(self.arrange_snap_division.get().max(1.0));
        let end = f64::from(clip.start_beat + clip.length_beats);
        let target = (end / step).ceil() * step;
        let new_id = core.duplicate_region(track_id, clip_id as u32, target);
        if engine_checked(new_id != 0, "Duplicate clip", |msg| {
            self.set_transport_feedback(msg)
        }) {
            self.selected_clip.set(Some((track_id, new_id as i32)));
            self.status.set("CLIP DUPLICATED".to_owned());
            self.refresh_arrange_state(&core);
        }
    }

    /// Snap step in beats for the current snap division (4 beats per
    /// bar; the duplicate helpers derive their targets the same way).
    fn clipboard_snap_step(&self) -> f32 {
        4.0 / self.arrange_snap_division.get().max(1.0)
    }

    /// Playhead snapped to the current snap division, for clipboard
    /// pastes (notes and clips alike).
    fn clipboard_snapped_playhead(&self) -> f64 {
        f64::from(snap_beats(
            self.playhead_beats.get().max(0.0) as f32,
            self.clipboard_snap_step(),
        ))
    }

    /// Ctrl+C in the piano roll: copies the effective note selection
    /// (extras plus primary, like DELETE) with beats relative to the
    /// selection's earliest start. Read-only, so the edit lock does not
    /// gate it.
    fn copy_selected_notes_keyboard(&self) -> bool {
        let notes = self.piano_notes.get();
        let indexes: Vec<usize> = self
            .keyboard_effective_selected_notes()
            .into_iter()
            .filter(|index| *index < notes.len())
            .collect();
        if indexes.is_empty() {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        }
        let min_start = indexes
            .iter()
            .map(|index| notes[*index].start_beat)
            .fold(f32::INFINITY, f32::min);
        let count = indexes.len();
        let copied = indexes
            .iter()
            .map(|index| {
                let mut note = notes[*index].clone();
                note.start_beat = (note.start_beat - min_start).max(0.0);
                note
            })
            .collect();
        self.piano_notes_clipboard.set(copied);
        self.status.set(format!("{count} NOTES COPIED"));
        true
    }

    /// Ctrl+X in the piano roll: copy, then delete the selection
    /// through `keyboard_replace_notes` as one undo entry. The lock
    /// blocks the cut as a whole (no clipboard overwrite).
    fn cut_selected_notes_keyboard(&self) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        if self.core.is_none() {
            self.set_transport_feedback("MIDI edit FAILED".to_owned());
            return;
        }
        if !self.copy_selected_notes_keyboard() {
            return;
        }
        let mut notes = self.piano_notes.get();
        let mut removed = 0;
        for index in self.keyboard_effective_selected_notes().iter().rev() {
            if *index < notes.len() {
                notes.remove(*index);
                removed += 1;
            }
        }
        if removed == 0 {
            self.set_transport_feedback("No note selected".to_owned());
            return;
        }
        if self.keyboard_replace_notes(notes) {
            self.selected_note.set(None);
            self.selected_notes.set(Vec::new());
            self.status.set(format!("{removed} NOTES CUT"));
        }
    }

    /// Ctrl+V in the piano roll: pastes the clipboard notes at the
    /// snapped playhead through `keyboard_replace_notes`, then selects
    /// the pasted notes (primary = first pasted index).
    fn paste_notes_clipboard_keyboard(&self) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        let clipboard = self.piano_notes_clipboard.get();
        if clipboard.is_empty() {
            self.set_transport_feedback("Clipboard empty".to_owned());
            return;
        }
        if self.core.is_none() {
            self.set_transport_feedback("MIDI edit FAILED".to_owned());
            return;
        }
        let origin = self.clipboard_snapped_playhead() as f32;
        let pasted: Vec<PianoNote> = clipboard
            .iter()
            .map(|note| {
                let mut pasted = note.clone();
                pasted.start_beat = origin + note.start_beat;
                pasted
            })
            .collect();
        let count = pasted.len();
        let mut notes = self.piano_notes.get();
        notes.extend(pasted.iter().cloned());
        if self.keyboard_replace_notes(notes) {
            // The replace republishes sorted by track/start/pitch, so
            // locate each pasted note by value (claiming matches).
            let republished = self.piano_notes.get();
            let mut claimed = vec![false; republished.len()];
            let mut found: Vec<usize> = Vec::new();
            for expected in &pasted {
                let hit = republished.iter().enumerate().find(|(index, note)| {
                    !claimed[*index]
                        && note.track_id == expected.track_id
                        && note.pitch == expected.pitch
                        && note.velocity == expected.velocity
                        && note.articulation == expected.articulation
                        && (note.start_beat - expected.start_beat).abs() < 0.01
                        && (note.length_beats - expected.length_beats).abs() < 0.01
                });
                if let Some((index, _)) = hit {
                    claimed[index] = true;
                    found.push(index);
                }
            }
            found.sort_unstable();
            if !found.is_empty() {
                self.selected_note.set(found.first().copied());
                self.selected_notes.set(found);
            }
            self.status.set(format!("{count} NOTES PASTED"));
        }
    }

    /// Ctrl+D in the piano roll: duplicates the effective selection
    /// right after itself as one undo entry. The selection is
    /// snapshotted exactly as copy does (beats relative to the
    /// earliest selected start), then reinserted at the snapped
    /// selection end — the same span logic as
    /// `duplicate_selected_clip_keyboard` (the clip end snapped up
    /// to the current division) — and the copies become the
    /// selection, located by value like a paste.
    fn duplicate_selected_notes_keyboard(&self) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        if self.core.is_none() {
            self.set_transport_feedback("MIDI edit FAILED".to_owned());
            return;
        }
        let notes = self.piano_notes.get();
        let indexes: Vec<usize> = self
            .keyboard_effective_selected_notes()
            .into_iter()
            .filter(|index| *index < notes.len())
            .collect();
        if indexes.is_empty() {
            self.set_transport_feedback("No note selected".to_owned());
            return;
        }
        let min_start = indexes
            .iter()
            .map(|index| notes[*index].start_beat)
            .fold(f32::INFINITY, f32::min);
        let max_end = indexes
            .iter()
            .map(|index| notes[*index].start_beat + notes[*index].length_beats)
            .fold(f32::NEG_INFINITY, f32::max);
        let step = self.clipboard_snap_step();
        let target = (f64::from(max_end) / f64::from(step)).ceil() * f64::from(step);
        let copies: Vec<PianoNote> = indexes
            .iter()
            .map(|index| {
                let mut copy = notes[*index].clone();
                copy.start_beat = target as f32 + (copy.start_beat - min_start).max(0.0);
                copy
            })
            .collect();
        let count = copies.len();
        let mut all = notes;
        all.extend(copies.iter().cloned());
        if self.keyboard_replace_notes(all) {
            // The replace republishes sorted by track/start/pitch, so
            // locate each copy by value (claiming matches), as paste
            // does for its pasted notes.
            let republished = self.piano_notes.get();
            let mut claimed = vec![false; republished.len()];
            let mut found: Vec<usize> = Vec::new();
            for expected in &copies {
                let hit = republished.iter().enumerate().find(|(index, note)| {
                    !claimed[*index]
                        && note.track_id == expected.track_id
                        && note.pitch == expected.pitch
                        && note.velocity == expected.velocity
                        && note.articulation == expected.articulation
                        && (note.start_beat - expected.start_beat).abs() < 0.01
                        && (note.length_beats - expected.length_beats).abs() < 0.01
                });
                if let Some((index, _)) = hit {
                    claimed[index] = true;
                    found.push(index);
                }
            }
            found.sort_unstable();
            if !found.is_empty() {
                self.selected_note.set(found.first().copied());
                self.selected_notes.set(found);
            }
            self.status.set(format!("{count} NOTES DUPLICATED"));
        }
    }

    /// Ctrl+C in the arrangement: snapshots the primary selected clip
    /// for a later paste. Read-only, so neither the edit lock nor a
    /// per-clip lock gates the copy itself.
    fn copy_selected_clip_keyboard(&self) -> bool {
        let effective = self.effective_selected_clips();
        if effective.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        let tracks = self.tracks.get();
        let mut group: Vec<ArrangeClipClipboardEntry> = Vec::new();
        for (track_id, clip_id) in &effective {
            let Some(clip) = tracks
                .iter()
                .find(|track| track.id == *track_id)
                .and_then(|track| track.clips.iter().find(|clip| clip.id == *clip_id))
            else {
                continue;
            };
            group.push(ArrangeClipClipboardEntry {
                track_id: *track_id,
                clip_id: *clip_id,
                is_midi: clip.midi,
                midi_onsets: clip.midi_onsets,
                start_beat: clip.start_beat,
                len_beats: clip.length_beats,
            });
        }
        if group.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        let primary_index = self
            .selected_clip
            .get()
            .and_then(|(track_id, clip_id)| {
                group
                    .iter()
                    .position(|entry| entry.track_id == track_id && entry.clip_id == clip_id)
            })
            .unwrap_or(0);
        let primary = &group[primary_index];
        let count = group.len();
        self.arrange_clip_clipboard.set(Some(ArrangeClipClipboard {
            track_id: primary.track_id,
            clip_id: primary.clip_id,
            is_midi: primary.is_midi,
            midi_onsets: primary.midi_onsets,
            start_beat: primary.start_beat,
            len_beats: primary.len_beats,
            group,
        }));
        self.status.set(if count == 1 {
            "CLIP COPIED".to_owned()
        } else {
            format!("{count} CLIPS COPIED")
        });
        true
    }

    /// Ctrl+X in the arrangement: copy, then delete through
    /// `delete_arrange_clip`. The copy is read-only (no undo entry),
    /// so the cut composes to exactly the delete's undo entry — the
    /// same granularity as separate Ctrl+C then Delete, whose batch
    /// path wraps its own transaction. When the copy fails (nothing
    /// selected) the delete never runs; when the delete refuses
    /// (edit lock / locked clip) the clipboard snapshot stays, just
    /// as a successful Ctrl+C would leave it.
    fn cut_selected_clip_keyboard(&self) {
        if !self.copy_selected_clip_keyboard() {
            return;
        }
        self.delete_arrange_clip();
    }

    /// Multi-clip paste: recreates every copied clip at the snapped
    /// playhead offset by its relative position from the selection
    /// earliest start, inside one undo transaction (audio via
    /// duplicate_region, MIDI groups via reposition_midi_notes copy),
    /// then selects the pasted copies.
    fn paste_clip_group_keyboard(&self, snapshot: &ArrangeClipClipboard) {
        let Some(core) = self.core.clone() else {
            self.set_transport_feedback("Paste clip FAILED".to_owned());
            return;
        };
        let origin = self.clipboard_snapped_playhead();
        let min_start = snapshot
            .group
            .iter()
            .map(|entry| f64::from(entry.start_beat))
            .fold(f64::INFINITY, f64::min);
        let tracks = self.tracks.get();
        enum PastePlan {
            Audio {
                track_id: u32,
                clip_id: u32,
                target: f64,
            },
            Midi {
                track_id: u32,
                onsets: (u64, u64),
                target: f64,
            },
        }
        let mut plans: Vec<PastePlan> = Vec::new();
        let mut skipped = 0usize;
        for entry in &snapshot.group {
            let clip = tracks
                .iter()
                .find(|track| track.id == entry.track_id)
                .and_then(|track| {
                    if entry.is_midi {
                        match entry.midi_onsets {
                            Some(onsets) => track
                                .clips
                                .iter()
                                .find(|clip| clip.midi_onsets == Some(onsets)),
                            None => track.clips.iter().find(|clip| clip.id == entry.clip_id),
                        }
                    } else {
                        track
                            .clips
                            .iter()
                            .find(|clip| clip.id == entry.clip_id && !clip.midi)
                    }
                });
            let Some(clip) = clip else {
                skipped += 1;
                continue;
            };
            if clip.locked {
                skipped += 1;
                continue;
            }
            let target = origin + (f64::from(entry.start_beat) - min_start);
            if entry.is_midi {
                let Some(onsets) = entry.midi_onsets.or(clip.midi_onsets) else {
                    skipped += 1;
                    continue;
                };
                plans.push(PastePlan::Midi {
                    track_id: entry.track_id,
                    onsets,
                    target,
                });
            } else if clip.id > 0 {
                plans.push(PastePlan::Audio {
                    track_id: entry.track_id,
                    clip_id: clip.id as u32,
                    target,
                });
            } else {
                skipped += 1;
            }
        }
        if plans.is_empty() {
            let _ = engine_checked(false, "Paste clip", |msg| self.set_transport_feedback(msg));
            return;
        }
        core.begin_undo_transaction("Paste Clips");
        let mut created: Vec<(u32, i32)> = Vec::new();
        let mut midi_starts: Vec<(u32, u64)> = Vec::new();
        for plan in plans {
            match plan {
                PastePlan::Audio {
                    track_id,
                    clip_id,
                    target,
                } => {
                    let new_id = core.duplicate_region(track_id, clip_id, target);
                    if new_id == 0 {
                        abort_undo_checked(&core, "Paste clips", |msg| {
                            self.set_transport_feedback(msg)
                        });
                        self.refresh_arrange_state(&core);
                        let _ = engine_checked(false, "Paste clip", |msg| {
                            self.set_transport_feedback(msg)
                        });
                        return;
                    }
                    created.push((track_id, new_id as i32));
                }
                PastePlan::Midi {
                    track_id,
                    onsets,
                    target,
                } => {
                    let delta = target - core.samples_to_beats(onsets.0);
                    let Some(start) =
                        core.reposition_midi_notes(track_id, onsets.0..onsets.1, delta, true)
                    else {
                        abort_undo_checked(&core, "Paste clips", |msg| {
                            self.set_transport_feedback(msg)
                        });
                        self.refresh_arrange_state(&core);
                        let _ = engine_checked(false, "Paste clip", |msg| {
                            self.set_transport_feedback(msg)
                        });
                        return;
                    };
                    midi_starts.push((track_id, start));
                }
            }
        }
        let ended = end_undo_checked(&core, "Paste clips", |msg| self.set_transport_feedback(msg));
        self.refresh_arrange_state(&core);
        if !ended {
            return;
        }
        let refreshed = self.tracks.get();
        for (track_id, start) in midi_starts {
            if let Some(clip) = refreshed
                .iter()
                .find(|track| track.id == track_id)
                .and_then(|track| {
                    track.clips.iter().find(|clip| {
                        clip.midi_onsets
                            .is_some_and(|(first, after)| (first..after).contains(&start))
                    })
                })
            {
                created.push((track_id, clip.id));
            }
        }
        let Some(first) = created.first().copied() else {
            self.set_transport_feedback("No clip pasted".to_owned());
            return;
        };
        let onsets = refreshed
            .iter()
            .find(|track| track.id == first.0)
            .and_then(|track| track.clips.iter().find(|clip| clip.id == first.1))
            .and_then(|clip| clip.midi_onsets);
        self.selected_clip.set(Some(first));
        self.selected_clips
            .set(created.iter().skip(1).copied().collect());
        self.selected_midi_onsets.set(onsets);
        self.piano_track.set(first.0);
        let count = created.len();
        let mut message = format!("{count} CLIPS PASTED");
        if skipped > 0 {
            message.push_str(&format!(" · {skipped} SKIPPED"));
        }
        self.status.set(message);
    }

    /// Ctrl+V in the arrangement: duplicates the copied clip at the
    /// snapped playhead and selects the result. The public core APIs
    /// place copies directly at an explicit target — `duplicate_region`
    /// for audio, and `reposition_midi_notes(..., copy = true)` (the
    /// call behind `duplicate_midi_clip`, with the playhead instead of
    /// the adjacent target) for MIDI groups — so there is no
    /// duplicate-then-move chain (`move_region_to_sample` is
    /// crate-private to the bridge) and no compensating undo: a
    /// refusal leaves the arrangement untouched and reports FAILED.
    fn paste_clip_clipboard_keyboard(&self) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        let Some(snapshot) = self.arrange_clip_clipboard.get() else {
            self.set_transport_feedback("Clipboard empty".to_owned());
            return;
        };
        if snapshot.group.len() > 1 {
            self.paste_clip_group_keyboard(&snapshot);
            return;
        }
        let Some(core) = self.core.clone() else {
            self.set_transport_feedback("Paste clip FAILED".to_owned());
            return;
        };
        let tracks = self.tracks.get();
        let clip = tracks
            .iter()
            .find(|track| track.id == snapshot.track_id)
            .and_then(|track| {
                if snapshot.is_midi {
                    match snapshot.midi_onsets {
                        Some(onsets) => track
                            .clips
                            .iter()
                            .find(|clip| clip.midi_onsets == Some(onsets)),
                        None => track.clips.iter().find(|clip| clip.id == snapshot.clip_id),
                    }
                } else {
                    track
                        .clips
                        .iter()
                        .find(|clip| clip.id == snapshot.clip_id && !clip.midi)
                }
            })
            .cloned();
        let Some(clip) = clip else {
            let _ = engine_checked(false, "Paste clip", |msg| self.set_transport_feedback(msg));
            return;
        };
        if clip.locked {
            self.set_transport_feedback("Selected clip is locked".to_owned());
            return;
        }
        let target = self.clipboard_snapped_playhead();
        if snapshot.is_midi {
            let Some(onsets) = snapshot.midi_onsets.or(clip.midi_onsets) else {
                let _ = engine_checked(false, "Paste clip", |msg| self.set_transport_feedback(msg));
                return;
            };
            let delta = target - core.samples_to_beats(onsets.0);
            let copied =
                core.reposition_midi_notes(snapshot.track_id, onsets.0..onsets.1, delta, true);
            let Some(start) = copied else {
                let _ = engine_checked(false, "Paste clip", |msg| self.set_transport_feedback(msg));
                return;
            };
            self.refresh_arrange_state(&core);
            let selected = self.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|track| track.id == snapshot.track_id)
                    .and_then(|track| {
                        track
                            .clips
                            .iter()
                            .find(|clip| {
                                clip.midi_onsets
                                    .is_some_and(|(first, after)| (first..after).contains(&start))
                            })
                            .map(|clip| (clip.id, clip.midi_onsets))
                    })
            });
            self.selected_midi_onsets
                .set(selected.and_then(|(_, onsets)| onsets));
            self.selected_clip
                .set(selected.map(|(id, _)| (snapshot.track_id, id)));
            self.selected_clips.set(Vec::new());
            self.piano_track.set(snapshot.track_id);
            self.status.set("CLIP PASTED".to_owned());
            return;
        }
        if clip.id <= 0 {
            let _ = engine_checked(false, "Paste clip", |msg| self.set_transport_feedback(msg));
            return;
        }
        let new_id = core.duplicate_region(snapshot.track_id, clip.id as u32, target);
        if engine_checked(new_id != 0, "Paste clip", |msg| {
            self.set_transport_feedback(msg)
        }) {
            self.refresh_arrange_state(&core);
            self.selected_clip
                .set(Some((snapshot.track_id, new_id as i32)));
            self.selected_clips.set(Vec::new());
            self.status.set("CLIP PASTED".to_owned());
        }
    }

    /// Escape outside the load/freeze overlays: cancels a live canvas
    /// drag. Only preview-only gestures are cleared here (they commit
    /// to the engine on release, so dropping the state cancels them);
    /// the tempo drag mirrors its pointer-Cancelled phase, which
    /// likewise only drops the tracking state. Live-engine drags
    /// (mixer/EQ/warp) have no app-level cancel API and are left
    /// alone. Returns true when a drag was cancelled.
    fn cancel_active_canvas_drag_keyboard(&mut self) -> bool {
        let mut cancelled = false;
        if self.tempo_drag.take().is_some() {
            cancelled = true;
        }
        if self.move_clip.is_some() {
            cancelled = true;
            self.move_clip = None;
            self.move_copy = false;
            self.move_midi_onsets = None;
            self.move_destination = None;
            self.move_audio_across_tracks = false;
            self.move_delta_beats = 0.0;
            self.dirty_layout
                .set(self.dirty_layout.get().wrapping_add(1));
        }
        if self.trim_clip.is_some() {
            cancelled = true;
            self.trim_clip = None;
            self.trim_delta_beats = 0.0;
        }
        if self.slip_clip.is_some() {
            cancelled = true;
            self.slip_clip = None;
            self.slip_delta_beats = 0.0;
        }
        if self.clip_fade_drag.is_some()
            || self.clip_gain_drag.is_some()
            || self.clip_fade_preview.is_some()
            || self.clip_gain_preview.is_some()
        {
            cancelled = true;
            self.clear_clip_level_preview();
        }
        if self.auto_edit.take().is_some() {
            cancelled = true;
        }
        if self.arranger_lane_drag.take().is_some() {
            cancelled = true;
        }
        if self.marker_chip_drag().is_some() {
            cancelled = true;
            self.clear_marker_chip_drag();
        }
        if self.arrange_marquee.take().is_some() {
            cancelled = true;
        }
        if self.piano_marquee.take().is_some() {
            cancelled = true;
        }
        if self.notation_marquee.take().is_some() {
            cancelled = true;
        }
        if self.piano_edit.take().is_some() {
            cancelled = true;
        }
        if self.piano_velocity_drag.take().is_some() {
            cancelled = true;
            if let Some(core) = self.core.clone() {
                republish_notes_from_engine(&core, &self.piano_notes);
            }
        }
        if self.seeking || self.panning {
            cancelled = true;
            self.seeking = false;
            self.panning = false;
        }
        cancelled
    }
}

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
}

impl App for HirariAmeApp {
    fn window_config(&self) -> WindowConfig {
        WindowConfig {
            title: "Hirari (AmeUI)".to_owned(),
            width: 1600.0,
            height: 1000.0,
            min_width: 900.0,
            min_height: 600.0,
            titlebar_hidden: cfg!(target_os = "linux"),
            ..WindowConfig::default()
        }
    }

    fn exit_requested(&self) -> bool {
        self.exit_requested.get()
    }

    /// The native window close routes through the same guard as the shell
    /// Close button: dirty projects veto the close and raise the confirm
    /// overlay instead of discarding work.
    fn on_close_requested(&mut self) -> bool {
        self.request_close();
        self.exit_requested.get()
    }

    fn full_bleed_layout(&self) -> bool {
        true
    }

    fn content_max_width(&self) -> Option<f32> {
        None
    }

    fn theme(&self) -> Theme {
        // Professional neutral dark palette (graphite surfaces, steel-blue
        // accent, tight radii) in the commercial-DAW register; replaces
        // the earlier violet sampled reference.
        let mut theme = Theme::dark().with_accent(Color::from_rgb8(77, 141, 217));
        theme.background = Color::from_rgb8(24, 25, 27);
        theme.surface = Color::from_rgb8(33, 34, 38);
        theme.surface_border = Color::from_rgb8(52, 54, 60);
        theme.text = Color::from_rgb8(232, 233, 235);
        theme.secondary_text = Color::from_rgb8(158, 161, 168);
        theme.placeholder_text = Color::from_rgb8(105, 108, 115);
        // Match the compact reference labels and keep browser search text
        // from crowding its leading SVG icon.
        theme.body_font_size = 12.0;
        theme.secondary_button = Color::from_rgb8(44, 45, 50);
        theme.secondary_button_hover = Color::from_rgb8(56, 58, 64);
        theme.secondary_button_pressed = Color::from_rgb8(70, 72, 80);
        theme.secondary_button_text = Color::from_rgb8(230, 231, 234);
        theme.input_background = Color::from_rgb8(20, 21, 24);
        theme.input_border = Color::from_rgb8(52, 54, 60);
        theme.panel_radius = 8.0;
        theme.control_radius = 6.0;
        theme.input_radius = 6.0;
        theme.panel_padding_x = 20.0;
        theme.panel_padding_y = 15.0;
        theme
    }

    fn tick_interval(&self) -> Option<Duration> {
        Some(Duration::from_millis(33))
    }

    fn on_tick(&mut self) {
        self.poll_engine();
    }

    /// Canvas texture/draw failures (#105) surface in the status line
    /// once per distinct error per canvas; repeats of the same error
    /// on the same canvas are deduped (`canvas_draw_error_status`)
    /// until a successful upload of that canvas clears its entry.
    fn on_canvas_draw_error(&mut self, canvas_id: &str, error: &str) {
        if let Some(message) =
            canvas_draw_error_status(&mut self.canvas_draw_errors, canvas_id, error)
        {
            self.status.set(message);
        }
    }

    fn native_menus(&self) -> Vec<ame_ui::app::NativeMenu> {
        // Linux (batch 436): AmeUI #151 (PR #201) wraps the root view
        // in an in-window menu bar built from this table. Hirari
        // already ships its in-app menu bar in the view tree, so
        // returning the table here would paint a second bar above it
        // on Linux windows — return empty and let the in-app bar be
        // the only Linux menu (the pre-#151 Linux behavior).
        // macOS/Windows keep the real native table.
        if cfg!(target_os = "linux") {
            return Vec::new();
        }
        // AmeUI #120 degrades unsupported native menus at the call
        // site (Linux winit reports NativeMenu unsupported without
        // aborting startup), so the real table is returned on every
        // platform and unsupported backends simply show no menu.
        let snapshot = self.menu_snapshot();
        HirariAmeApp::build_menu_table(&snapshot)
            .into_iter()
            .map(|(title, items)| ame_ui::app::NativeMenu::new(title, native_menu_items(&items)))
            .collect()
    }

    fn on_native_menu_action(&mut self, id: &str) {
        // The framework delivers native selections only here (never also
        // as `AmeEvent::ActionInvoked`), so forward exactly once into
        // the shared dispatch the in-app menus use.
        self.on_event(&AmeEvent::ActionInvoked {
            target: ame_ui::view::ViewId(0),
            action_id: id.to_owned(),
            value: None,
        });
    }

    fn on_window_manager_ready(&mut self, _manager: ame_ui::app::WindowManager) {
        // The native window is registered by now: capture its handle
        // for ARA/VST3 editor-view attach (diagnostics card).
        self.refresh_ara_editor_parent();
    }

    /// #128: stash the primary window's content scale for the
    /// editor-scale publisher (diagnostics_card). Secondary-window
    /// keys are ignored — Hirari has one window, and a secondary
    /// scale would corrupt the editor mailbox value. Returning
    /// false keeps the default: the handler already requests a
    /// redraw for the scale change itself. The hook is called
    /// separately from `on_event`, so the stash still lands while
    /// a project transition is gating events (the AmeEvent form
    /// is dropped there; see the ScaleFactorChanged arm below).
    fn on_scale_factor_changed(&mut self, window_key: Option<&str>, scale_factor: f64) -> bool {
        if window_key.is_none() && scale_factor.is_finite() && scale_factor > 0.0 {
            self.editor_content_scale = scale_factor;
        }
        false
    }

    fn on_event(&mut self, event: &AmeEvent) {
        if self.project_transition_active() {
            match event {
                AmeEvent::ActionInvoked { action_id, .. } if action_id == "project_load.cancel" => {
                    self.cancel_project_load();
                    return;
                }
                AmeEvent::ActionInvoked { action_id, .. }
                    if action_id == "backup_restore.cancel" =>
                {
                    self.cancel_backup_restore();
                    return;
                }
                AmeEvent::AppMessage(_) | AmeEvent::Resized { .. } => {}
                _ => return,
            }
        }
        if self.freeze_track_name.get().is_some() {
            match event {
                AmeEvent::ActionInvoked { action_id, .. } if action_id == "freeze.cancel" => {
                    self.cancel_freeze();
                    return;
                }
                AmeEvent::AppMessage(_) | AmeEvent::Resized { .. } => {}
                _ => return,
            }
        }
        match event {
            AmeEvent::ActionInvoked {
                action_id, value, ..
            } => match action_id.as_str() {
                // Palette Enter (batch 435): submit carries the field
                // text as the action value; run the first match.
                "spotlight.query" => {
                    if let Some(ame_ui::event::ActionValue::Text(query)) = value {
                        self.run_first_spotlight_match(query);
                    }
                }
                "close.cancel" => self.confirm_close_cancel(),
                "close.save" => self.confirm_close_save(),
                "close.discard" => self.confirm_close_discard(),
                "about.dismiss" => self.about_open.set(false),
                "migration.dismiss" => self.migration_report.set(String::new()),
                "migration.open_arrange" => {
                    self.workspace_screen.set("ARRANGE".to_owned());
                    self.migration_report.set(String::new());
                }
                "spotlight.dismiss" => {
                    self.show_spotlight.set(false);
                    self.spotlight_query.set(String::new());
                }
                "library.scan" => self.open_library_scan_dialog(),
                "window.close" => self.request_close(),
                "project.new" | "spotlight.new project" => {
                    if self.show_spotlight.get() {
                        self.note_spotlight_special_recent(SpotlightCommand::New);
                    }
                    self.request_project_transition(ProjectTransition::New);
                }
                "export.render" | "spotlight.render master" => {
                    if self.show_spotlight.get() {
                        self.note_spotlight_special_recent(SpotlightCommand::RenderMaster);
                    }
                    self.choose_audio_export(AudioExportKind::Mix);
                }
                "export.bounce_selection" => self.choose_audio_export(AudioExportKind::Cycle),
                "export.stems" => self.choose_audio_export(AudioExportKind::Stems),
                "export.cancel" => self.cancel_audio_export(),
                "project.save" | "spotlight.save project" => {
                    if self.show_spotlight.get() {
                        self.note_spotlight_special_recent(SpotlightCommand::Save);
                    }
                    self.request_project_save();
                }
                "project.save_as" => {
                    if !self.close_confirm.get() {
                        self.request_project_save_as();
                    }
                }
                "project.save_as_template" => {
                    if !self.close_confirm.get() {
                        self.open_save_template_dialog();
                    }
                }
                "project.archive" => self.open_archive_project_dialog(),
                "project.open" => self.open_project_dialog(),
                "project.import_midi" => self.open_midi_import_dialog(),
                "project.import_musicxml" => self.open_musicxml_import_dialog(),
                "project.import_reaper" => self.open_reaper_import_dialog(),
                "project.undo" => {
                    if let Some(core) = &self.core {
                        let name = core.undo_top_name();
                        core.undo();
                        self.refresh_arrange_state(core);
                        let name = name.trim();
                        self.status.set(if name.is_empty() {
                            "UNDO".to_owned()
                        } else {
                            format!("UNDO {}", elide_browser_label(name, 48))
                        });
                    }
                }
                "project.redo" => {
                    if let Some(core) = &self.core {
                        let name = core.redo_top_name();
                        core.redo();
                        self.refresh_arrange_state(core);
                        let name = name.trim();
                        self.status.set(if name.is_empty() {
                            "REDO".to_owned()
                        } else {
                            format!("REDO {}", elide_browser_label(name, 48))
                        });
                    }
                }
                "focus.toggle" => self.toggle_focus_mode_action(),
                "view.vertical_rail" => {
                    let next = !self.vertical_rail.get();
                    self.vertical_rail.set(next);
                    self.status.set(
                        if next {
                            "VERTICAL WORKSPACES ON"
                        } else {
                            "VERTICAL WORKSPACES OFF"
                        }
                        .to_owned(),
                    );
                }
                "view.toggle_grid" => {
                    let _ = self.toggle_arrange_grid_action();
                }
                "help.shortcuts" => self.show_shortcut_help.set(true),
                "shortcuts.dismiss" => self.show_shortcut_help.set(false),
                "edit.select_all" => {
                    if !self.edit_select_all_action() {
                        self.status.set("SELECT ALL: NOTHING TO SELECT".to_owned());
                    }
                }
                "edit.invert_selection" => {
                    if !self.invert_selection_action() {
                        self.status
                            .set("INVERT SELECTION: NOTHING TO INVERT".to_owned());
                    }
                }
                "edit.duplicate" => {
                    if !self.edit_duplicate_action() {
                        self.status.set("NOTHING TO DUPLICATE".to_owned());
                    }
                }
                "edit.delete" => {
                    if !self.edit_delete_action() {
                        self.status.set("NOTHING TO DELETE".to_owned());
                    }
                }
                "edit.copy" => {
                    if !self.edit_copy_action() {
                        self.status.set("NOTHING TO COPY".to_owned());
                    }
                }
                "edit.cut" => {
                    if !self.edit_cut_action() {
                        self.status.set("NOTHING TO CUT".to_owned());
                    }
                }
                "edit.paste" => {
                    if !self.edit_paste_action() {
                        self.status.set("NOTHING TO PASTE".to_owned());
                    }
                }
                "track.mute_selected" => self.toggle_selected_track_flag(false),
                "track.solo_selected" => self.toggle_selected_track_flag(true),
                "track.rename_selected" => {
                    let selected = self.piano_track.get();
                    if selected != 0 {
                        self.open_track_rename_dialog(selected);
                    } else {
                        self.status.set("No track selected".to_owned());
                    }
                }
                "track.hide_selected" => {
                    let selected = self.piano_track.get();
                    if selected != 0 {
                        self.toggle_ctx_track_hidden(selected);
                    }
                }
                "track.rename.apply" | "track.rename.submit" => self.apply_track_rename(),
                "track.rename.cancel" => self.track_rename_target.set(0),
                "track.strip_copy_selected" => {
                    let selected = self.piano_track.get();
                    if selected != 0 {
                        self.copy_ctx_track_strip_settings(selected);
                    }
                }
                "track.strip_paste_selected" => {
                    let selected = self.piano_track.get();
                    if selected != 0 {
                        self.paste_ctx_track_strip_settings(&[selected]);
                    }
                }
                "track.strip_paste_all_selected" => {
                    self.paste_strip_settings_to_all_other_tracks();
                }
                "edit.undo_history" => self.open_undo_history_action(),
                "track.duplicate_selected" => {
                    let selected = self.piano_track.get();
                    if selected != 0 {
                        self.duplicate_track_by_id(selected);
                    } else {
                        self.status.set("No track selected".to_owned());
                    }
                }
                "track.move_up" => {
                    let _ = self.move_selected_track_action(-1);
                }
                "track.move_down" => {
                    let _ = self.move_selected_track_action(1);
                }
                "mix.reset_volume_selected" => self.reset_selected_mixer_volume(),
                "mix.reset_pan_selected" => self.reset_selected_mixer_pan(),
                "track.arm_selected" => self.toggle_selected_track_arm(),
                "track.phase_selected" => self.toggle_selected_track_phase(),
                "mix.center_selected" => self.on_mixer_header_action(
                    crate::ameui::shell::draw_mixer::MixerHeaderAction::CenterSelected,
                ),
                "mix.show_hidden" => self.on_mixer_header_action(
                    crate::ameui::shell::draw_mixer::MixerHeaderAction::ToggleShowHidden,
                ),
                "mix.strip_width_minus" => self.on_mixer_header_action(
                    crate::ameui::shell::draw_mixer::MixerHeaderAction::StripWidthMinus,
                ),
                "mix.strip_width_plus" => self.on_mixer_header_action(
                    crate::ameui::shell::draw_mixer::MixerHeaderAction::StripWidthPlus,
                ),
                "track.delete_selected" => {
                    let selected = self.piano_track.get();
                    if selected != 0 {
                        self.delete_track_by_id(selected);
                    }
                }
                "arrange.zoom_in" => {
                    self.arrange_zoom
                        .set((self.arrange_zoom.get() * 1.25).min(ARRANGE_ZOOM_MAX));
                }
                "arrange.zoom_out" => {
                    self.arrange_zoom
                        .set((self.arrange_zoom.get() / 1.25).max(ARRANGE_ZOOM_MIN));
                }
                "arrange.fit" => self.fit_arrange_zoom_action(),
                "arrange.zoom_selection" => {
                    let _ = self.zoom_arrange_to_selection_action();
                }
                "arrange.split_at_playhead" => {
                    let _ = self.split_selected_clip_at_playhead_action();
                }
                "arrange.split_crossfade" => {
                    let _ = self.split_selected_clip_with_crossfade_action();
                }
                "arrange.move_to_playhead" => {
                    let _ = self.move_selected_clips_to_playhead_action();
                }
                "arrange.auto_scroll_toggle" => {
                    let _ = self.toggle_arrange_auto_scroll_action();
                }
                "arrange.mute_selected_clip" => {
                    let _ = self.toggle_selected_clip_mute_action();
                }
                "arrange.reverse_selected_clip" => {
                    let _ = self.toggle_selected_clip_reverse_action();
                }
                "arrange.lock_selected_clip" => {
                    let _ = self.toggle_selected_clip_lock_action();
                }
                "arrange.clip_gain_up" => {
                    let _ = self.adjust_selected_clip_gain_action(0.05);
                }
                "arrange.clip_gain_down" => {
                    let _ = self.adjust_selected_clip_gain_action(-0.05);
                }
                "arrange.reset_clip_gain" => {
                    let _ = self.reset_selected_clip_gain_action();
                }
                "arrange.reset_clip_fades" => {
                    let _ = self.reset_selected_clip_fades_action();
                }
                "arrange.clip_fade_in_up" => {
                    let _ = self.adjust_selected_clip_fades_action(true, 0.05);
                }
                "arrange.clip_fade_in_down" => {
                    let _ = self.adjust_selected_clip_fades_action(true, -0.05);
                }
                "arrange.clip_fade_out_up" => {
                    let _ = self.adjust_selected_clip_fades_action(false, 0.05);
                }
                "arrange.clip_fade_out_down" => {
                    let _ = self.adjust_selected_clip_fades_action(false, -0.05);
                }
                "arrange.cycle_clip_loop" => {
                    let _ = self.cycle_selected_clip_loop_action();
                }
                "arrange.cycle_clip_fade_in_shape" => {
                    let _ = self.cycle_selected_clip_fade_shape_action(true);
                }
                "arrange.cycle_clip_fade_out_shape" => {
                    let _ = self.cycle_selected_clip_fade_shape_action(false);
                }
                "arrange.clip_pitch_up" => {
                    let _ = self.adjust_selected_clip_pitch_action(Some(1.0));
                }
                "arrange.clip_pitch_down" => {
                    let _ = self.adjust_selected_clip_pitch_action(Some(-1.0));
                }
                "arrange.reset_clip_pitch" => {
                    let _ = self.adjust_selected_clip_pitch_action(None);
                }
                "arrange.reset_clip_trim" => {
                    let _ = self.reset_selected_clip_trim_action();
                }
                "arrange.fill_cycle" => {
                    let _ = self.fill_cycle_with_selected_clip_action();
                }
                "arrange.ripple_delete" => {
                    let _ = self.ripple_delete_selected_clips_action();
                }
                "arrange.cycle_auto_curve" => {
                    let _ = self.cycle_selected_auto_curve_action();
                }
                "arrange.auto_add_point" => {
                    let _ = self.add_automation_point_at_playhead_action();
                }
                "arrange.auto_lane_clear" => {
                    let _ = self.clear_auto_lane_keyboard();
                }
                "arrange.auto_mode_cycle" => {
                    let _ = self.cycle_auto_record_mode_keyboard();
                }
                "arrange.audio_normalize" => {
                    let _ = self.selected_audio_clip_process_action("normalize");
                }
                "arrange.audio_normalize_minus1db" => {
                    let _ = self.selected_audio_clip_process_action("normalize_minus1");
                }
                "arrange.audio_remove_dc" => {
                    let _ = self.selected_audio_clip_process_action("remove_dc");
                }
                "arrange.audio_gain_plus_3db" => {
                    let _ = self.selected_audio_clip_process_action("gain_up");
                }
                "arrange.audio_gain_minus_3db" => {
                    let _ = self.selected_audio_clip_process_action("gain_down");
                }
                "arrange.audio_silence" => {
                    let _ = self.selected_audio_clip_process_action("silence");
                }
                "arrange.audio_split_silence" => {
                    let _ = self.selected_audio_clip_process_action("split_silence");
                }
                "arrange.section_move" => {
                    let _ = self.arranger_section_action("move");
                }
                "arrange.section_repeat" => {
                    let _ = self.arranger_section_action("repeat");
                }
                "arrange.section_copy" => {
                    let _ = self.arranger_section_action("copy");
                }
                "arrange.section_delete" => {
                    let _ = self.arranger_section_action("delete");
                }
                "arrange.section_bake" => {
                    let _ = self.arranger_section_action("bake");
                }
                "arrange.section_replace" => {
                    let _ = self.arranger_section_action("replace");
                }
                "track.show_all_hidden" => {
                    let _ = self.show_all_hidden_tracks_action();
                }
                "history.overlay.dismiss" => self.show_undo_history_overlay.set(false),
                "arrange.zoom_cycle" => {
                    let _ = self.zoom_arrange_to_cycle_action();
                }
                "arrange.add_marker" => {
                    let _ = self.add_marker_at_playhead_action();
                }
                "arrange.add_marker_range" => {
                    let _ = self.add_marker_range_from_cycle_action();
                }
                "arrange.cycle_from_marker" => {
                    let _ = self.set_cycle_from_marker_at_playhead_action();
                }
                "arrange.delete_marker" => {
                    let _ = self.delete_marker_at_playhead_action();
                }
                "arrange.prev_marker" => {
                    let _ = self.jump_to_adjacent_marker_action(-1);
                }
                "arrange.next_marker" => {
                    let _ = self.jump_to_adjacent_marker_action(1);
                }
                "arrange.cycle_from_selection" => {
                    let _ = self.set_cycle_from_selection_action();
                }
                "browser.search.clear" | "library.clear" => {
                    self.library_query.set(String::new());
                    self.status.set("LIBRARY SEARCH CLEARED".to_owned());
                }
                // Distinct from the transport bar's `transport.loop`
                // button (an `on_press` closure in a non-owned file):
                // adding an arm for that id would double-toggle it.
                "transport.loop_toggle" => {
                    if let Some(core) = &self.core {
                        let target = !self.loop_enabled.get();
                        core.set_loop(target);
                        if core.is_loop_enabled() == target {
                            self.loop_enabled.set(target);
                        } else {
                            self.set_transport_feedback("Could not toggle loop".to_owned());
                        }
                    }
                }
                "help.about" => self.about_open.set(true),
                "track.freeze_all" => self.freeze_all_tracks(),
                "arrange.delete_clip" => self.delete_arrange_clip(),
                "project.recover" => {
                    if let Some(path) = self.recovery_notice.clone() {
                        self.request_project_transition(ProjectTransition::Recover(path));
                    }
                }
                action => {
                    if let Some(term) = action.strip_prefix("browser.query.") {
                        // Browser category/device rows carry this id
                        // plus an `on_press` setting the same query, so
                        // press closure and action event are idempotent
                        // (a set, not a toggle), like the workspace tabs.
                        self.library_query.set(term.to_owned());
                    } else if let Some(template) = action.strip_prefix("genesis.template.") {
                        self.request_project_transition(ProjectTransition::Template(
                            template.to_owned(),
                        ));
                    } else if let Some(track) = action.strip_prefix("inspector.render.") {
                        if let Ok(track) = track.parse() {
                            self.start_render_in_place(track);
                        }
                    } else if let Some(track) = action.strip_prefix("inspector.freeze.") {
                        if let Ok(track) = track.parse() {
                            self.toggle_track_freeze(track);
                        }
                    } else if let Some(generation) = action.strip_prefix("project.restore_backup.")
                    {
                        if let Ok(generation) = generation.parse() {
                            self.start_backup_restore(generation);
                        }
                    } else if let Some(screen) = action.strip_prefix("workspace.") {
                        // The workspace tabs carry these ids plus an
                        // `on_press` that sets the same screen, so the
                        // menu path and the tab path are idempotent
                        // against each other (a set, not a toggle).
                        let screen = match screen {
                            "arrange" => "ARRANGE",
                            "mixer" => "MIXER",
                            "midi" => "MIDI",
                            "audio" => "AUDIO",
                            "plugins" => "PLUGINS",
                            "master" => "MASTER",
                            "project" => "PROJECT",
                            _ => "",
                        };
                        if !screen.is_empty() {
                            self.workspace_screen.set(screen.to_owned());
                        }
                    } else if let Some(kind) = action.strip_prefix("track.add.") {
                        let kind = match kind {
                            "audio" => Some(0),
                            "midi" => Some(1),
                            "instrument" => Some(2),
                            "vocal" => Some(3),
                            "bus" => Some(4),
                            "aux" => Some(5),
                            "video" => Some(6),
                            _ => None,
                        };
                        if let Some(kind) = kind {
                            self.add_track_of_kind(kind);
                        }
                    } else if let Some(ctx) = parse_ctx_menu_action(action) {
                        match ctx {
                            CtxMenuAction::ClipSplit {
                                track_id,
                                clip_id,
                                beat_milli,
                            } => {
                                if self.arrange_locked.get() {
                                    self.set_transport_feedback("Arrange is locked".to_owned());
                                } else if clip_id > 0 {
                                    if let Some(core) = &self.core {
                                        let beat = (beat_milli.max(0) as f64) / 1000.0;
                                        if core.split_region(track_id, clip_id as u32, beat) {
                                            self.selected_clip.set(Some((track_id, clip_id)));
                                            self.status
                                                .set(format!("CLIP SPLIT AT {beat:.2} BEATS"));
                                            self.refresh_arrange_state(core);
                                        } else {
                                            self.status.set("CLIP SPLIT REJECTED".to_owned());
                                        }
                                    }
                                }
                            }
                            CtxMenuAction::ClipDelete { track_id, clip_id } => {
                                // Aim the existing selection-based delete
                                // at exactly the right-clicked clip, then
                                // run it (it re-checks lock/workspace).
                                let onsets = self.tracks.with(|tracks| {
                                    tracks.iter().find(|track| track.id == track_id).and_then(
                                        |track| {
                                            track
                                                .clips
                                                .iter()
                                                .find(|clip| clip.id == clip_id)
                                                .and_then(|clip| clip.midi_onsets)
                                        },
                                    )
                                });
                                self.selected_clips.set(Vec::new());
                                self.selected_clip.set(Some((track_id, clip_id)));
                                self.selected_midi_onsets.set(onsets);
                                self.piano_track.set(track_id);
                                self.delete_arrange_clip();
                            }
                            CtxMenuAction::ClipCopy { track_id, clip_id } => {
                                let onsets = self.tracks.with(|tracks| {
                                    tracks.iter().find(|track| track.id == track_id).and_then(
                                        |track| {
                                            track
                                                .clips
                                                .iter()
                                                .find(|clip| clip.id == clip_id)
                                                .and_then(|clip| clip.midi_onsets)
                                        },
                                    )
                                });
                                self.selected_clips.set(Vec::new());
                                self.selected_clip.set(Some((track_id, clip_id)));
                                self.selected_midi_onsets.set(onsets);
                                self.piano_track.set(track_id);
                                self.copy_selected_clip_keyboard();
                            }
                            CtxMenuAction::ClipMute { track_id, clip_id } => {
                                self.toggle_ctx_clip_mute(track_id, clip_id);
                            }
                            CtxMenuAction::ClipReverse { track_id, clip_id } => {
                                self.toggle_ctx_clip_reverse(track_id, clip_id);
                            }
                            CtxMenuAction::ClipLock { track_id, clip_id } => {
                                self.toggle_ctx_clip_lock(track_id, clip_id);
                            }
                            CtxMenuAction::ClipResetGain { track_id, clip_id } => {
                                self.selected_clips.set(Vec::new());
                                self.selected_clip.set(Some((track_id, clip_id)));
                                let _ = self.reset_selected_clip_gain_action();
                            }
                            CtxMenuAction::ClipResetFades { track_id, clip_id } => {
                                self.selected_clips.set(Vec::new());
                                self.selected_clip.set(Some((track_id, clip_id)));
                                let _ = self.reset_selected_clip_fades_action();
                            }
                            CtxMenuAction::ClipLoopCycle { track_id, clip_id } => {
                                self.selected_clips.set(Vec::new());
                                self.selected_clip.set(Some((track_id, clip_id)));
                                let _ = self.cycle_selected_clip_loop_action();
                            }
                            CtxMenuAction::ClipFadeInShape { track_id, clip_id } => {
                                self.selected_clips.set(Vec::new());
                                self.selected_clip.set(Some((track_id, clip_id)));
                                let _ = self.cycle_selected_clip_fade_shape_action(true);
                            }
                            CtxMenuAction::ClipFadeOutShape { track_id, clip_id } => {
                                self.selected_clips.set(Vec::new());
                                self.selected_clip.set(Some((track_id, clip_id)));
                                let _ = self.cycle_selected_clip_fade_shape_action(false);
                            }
                            CtxMenuAction::ClipPitchUp { track_id, clip_id } => {
                                self.selected_clips.set(Vec::new());
                                self.selected_clip.set(Some((track_id, clip_id)));
                                let _ = self.adjust_selected_clip_pitch_action(Some(1.0));
                            }
                            CtxMenuAction::ClipPitchDown { track_id, clip_id } => {
                                self.selected_clips.set(Vec::new());
                                self.selected_clip.set(Some((track_id, clip_id)));
                                let _ = self.adjust_selected_clip_pitch_action(Some(-1.0));
                            }
                            CtxMenuAction::ClipPitchReset { track_id, clip_id } => {
                                self.selected_clips.set(Vec::new());
                                self.selected_clip.set(Some((track_id, clip_id)));
                                let _ = self.adjust_selected_clip_pitch_action(None);
                            }
                            CtxMenuAction::ClipTrimReset { track_id, clip_id } => {
                                self.selected_clips.set(Vec::new());
                                self.selected_clip.set(Some((track_id, clip_id)));
                                let _ = self.reset_selected_clip_trim_action();
                            }
                            CtxMenuAction::ClipFillCycle { track_id, clip_id } => {
                                self.selected_clips.set(Vec::new());
                                self.selected_clip.set(Some((track_id, clip_id)));
                                let _ = self.fill_cycle_with_selected_clip_action();
                            }
                            CtxMenuAction::ClipRippleDelete { track_id, clip_id } => {
                                let onsets = self.tracks.with(|tracks| {
                                    tracks
                                        .iter()
                                        .find(|track| track.id == track_id)
                                        .and_then(|track| {
                                            track.clips.iter().find(|clip| clip.id == clip_id)
                                        })
                                        .and_then(|clip| clip.midi_onsets)
                                });
                                self.selected_clips.set(Vec::new());
                                self.selected_clip.set(Some((track_id, clip_id)));
                                self.selected_midi_onsets.set(onsets);
                                let _ = self.ripple_delete_selected_clips_action();
                            }
                            CtxMenuAction::TrackMoveUp(track_id) => {
                                self.piano_track.set(track_id);
                                let _ = self.move_selected_track_action(-1);
                            }
                            CtxMenuAction::TrackMoveDown(track_id) => {
                                self.piano_track.set(track_id);
                                let _ = self.move_selected_track_action(1);
                            }
                            CtxMenuAction::ClipCut { track_id, clip_id } => {
                                let onsets = self.tracks.with(|tracks| {
                                    tracks.iter().find(|track| track.id == track_id).and_then(
                                        |track| {
                                            track
                                                .clips
                                                .iter()
                                                .find(|clip| clip.id == clip_id)
                                                .and_then(|clip| clip.midi_onsets)
                                        },
                                    )
                                });
                                self.selected_clips.set(Vec::new());
                                self.selected_clip.set(Some((track_id, clip_id)));
                                self.selected_midi_onsets.set(onsets);
                                self.piano_track.set(track_id);
                                self.cut_selected_clip_keyboard();
                            }
                            CtxMenuAction::ClipDuplicate { track_id, clip_id } => {
                                let onsets = self.tracks.with(|tracks| {
                                    tracks.iter().find(|track| track.id == track_id).and_then(
                                        |track| {
                                            track
                                                .clips
                                                .iter()
                                                .find(|clip| clip.id == clip_id)
                                                .and_then(|clip| clip.midi_onsets)
                                        },
                                    )
                                });
                                self.selected_clips.set(Vec::new());
                                self.selected_clip.set(Some((track_id, clip_id)));
                                self.selected_midi_onsets.set(onsets);
                                self.piano_track.set(track_id);
                                self.duplicate_selected_clip_keyboard();
                            }
                            CtxMenuAction::TrackDelete(track_id) => {
                                self.delete_track_by_id(track_id)
                            }
                            CtxMenuAction::TrackDuplicate(track_id) => {
                                self.duplicate_track_by_id(track_id)
                            }
                            CtxMenuAction::TrackRename(track_id) => {
                                self.open_track_rename_dialog(track_id);
                            }
                            CtxMenuAction::TrackColor { track_id, color } => {
                                self.set_ctx_track_color(track_id, color)
                            }
                            CtxMenuAction::TrackHide(track_id) => {
                                self.toggle_ctx_track_hidden(track_id)
                            }
                            CtxMenuAction::TrackMute(track_id) => {
                                self.toggle_ctx_track_flag("mute", track_id)
                            }
                            CtxMenuAction::TrackSolo(track_id) => {
                                self.toggle_ctx_track_flag("solo", track_id)
                            }
                            CtxMenuAction::TrackArm(track_id) => {
                                self.toggle_ctx_track_flag("arm", track_id)
                            }
                            CtxMenuAction::TrackStripCopy(track_id) => {
                                self.copy_ctx_track_strip_settings(track_id)
                            }
                            CtxMenuAction::TrackStripPaste(track_id) => {
                                self.paste_ctx_track_strip_settings(&[track_id])
                            }
                            CtxMenuAction::TrackStripPasteAll(_) => {
                                self.paste_strip_settings_to_all_other_tracks();
                            }
                        }
                    }
                }
            },
            AmeEvent::FileDropped { path, x, y } => {
                self.on_file_dropped(path, *x, *y);
            }
            AmeEvent::Resized { width, height } => {
                let compact = *height <= 640;
                let narrow = *width <= 1024;
                self.viewport_height.set((*height).max(480));
                self.viewport_width.set((*width).max(900));
                if compact != self.compact_layout.get() || narrow != self.narrow_layout.get() {
                    self.compact_layout.set(compact);
                    self.narrow_layout.set(narrow);
                }
            }
            // #128: same stash as the on_scale_factor_changed hook
            // (the handler delivers both); primary window only.
            AmeEvent::ScaleFactorChanged {
                window_key: None,
                scale_factor,
            } => {
                if scale_factor.is_finite() && *scale_factor > 0.0 {
                    self.editor_content_scale = *scale_factor;
                }
            }
            _ => {}
        }
    }

    fn has_global_shortcuts(&self) -> bool {
        true
    }

    /// App-wide shortcuts (parity: Space plays, L loops). The
    /// framework only calls this with no text editor focused, so the
    /// lyric field keeps Space/L as text input.
    fn on_shortcut(&mut self, key: &str, modifiers: KeyModifiers) -> bool {
        if self.project_transition_active() {
            if key == "Named(Escape)" {
                if self.project_load_request.get().is_some() {
                    self.cancel_project_load();
                } else {
                    self.cancel_backup_restore();
                }
            }
            return true;
        }
        if self.freeze_track_name.get().is_some() {
            if key == "Named(Escape)" {
                self.cancel_freeze();
            }
            return true;
        }
        if self.show_shortcut_help.get() {
            if key == "Named(Escape)" {
                self.show_shortcut_help.set(false);
            }
            return true;
        }
        if self.track_rename_target.get() != 0 {
            if key == "Named(Escape)" {
                self.track_rename_target.set(0);
            }
            return true;
        }
        if self.show_undo_history_overlay.get() {
            match key {
                "Named(Escape)" => self.show_undo_history_overlay.set(false),
                "Named(Up)" | "Named(Left)" => {
                    let _ = self.undo_history_step(-1);
                }
                "Named(Down)" | "Named(Right)" => {
                    let _ = self.undo_history_step(1);
                }
                "Named(Home)" => {
                    let _ = self.undo_history_step(-(i64::MAX / 2));
                }
                "Named(End)" => {
                    let _ = self.undo_history_step(i64::MAX / 2);
                }
                _ => {}
            }
            return true;
        }
        if self.about_open.get() {
            if key == "Named(Escape)" {
                self.about_open.set(false);
            }
            return true;
        }
        // Ctrl/Cmd+Shift+R reverses every selected audio clip in
        // ARRANGE; Ctrl/Cmd+Shift+L locks/unlocks every selected clip.
        if (modifiers.control || modifiers.super_key)
            && modifiers.shift
            && !modifiers.alt
            && self.workspace_screen.get() == "ARRANGE"
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            if matches!(key, "r" | "R") {
                let _ = self.toggle_selected_clips_reverse_action();
                return true;
            }
            if matches!(key, "l" | "L") {
                let _ = self.toggle_selected_clips_lock_action();
                return true;
            }
        }
        // Ctrl/Cmd+Alt+1..7 jumps between the main workspaces without
        // taking the plain 1..9 arrange-tool keys or Ctrl/Cmd+Z/K/S.
        if (modifiers.control || modifiers.super_key) && modifiers.alt {
            if !modifiers.shift {
                if let Some(screen) = workspace_shortcut_target(key) {
                    self.workspace_screen.set(screen.to_owned());
                    self.show_spotlight.set(false);
                    self.status.set(format!("WORKSPACE {screen}"));
                    return true;
                }
            }
            if modifiers.shift
                && matches!(key, "a" | "A")
                && self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                self.cycle_auto_lane_keyboard();
                return true;
            }
            if modifiers.shift
                && matches!(key, "h" | "H")
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                if self.workspace_screen.get() == "MIDI" {
                    self.humanize_piano_track_keyboard();
                    return true;
                }
                if self.workspace_screen.get() == "MIXER" {
                    self.on_mixer_header_action(
                        crate::ameui::shell::draw_mixer::MixerHeaderAction::ToggleShowHidden,
                    );
                    return true;
                }
                if self.workspace_screen.get() == "ARRANGE" {
                    let _ = self.move_selected_clips_to_playhead_action();
                    return true;
                }
            }
            if modifiers.shift
                && matches!(key, "w" | "W")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                self.swing_piano_track_keyboard();
                return true;
            }
            if modifiers.shift
                && matches!(key, "x" | "X")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                self.clear_selected_note_expression_keyboard();
                return true;
            }
            if modifiers.shift
                && matches!(key, "r" | "R")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                self.render_note_expression_to_lanes_keyboard();
                return true;
            }
            if modifiers.shift
                && matches!(key, "l" | "L")
                && self.workspace_screen.get() == "ARRANGE"
                && self.auto_mode.get()
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.clear_auto_lane_keyboard();
                return true;
            }
            if modifiers.shift
                && matches!(key, "m" | "M")
                && self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.set_cycle_from_marker_at_playhead_action();
                return true;
            }
            if modifiers.shift
                && matches!(key, "c" | "C")
                && self.workspace_screen.get() == "MIXER"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                self.on_mixer_header_action(
                    crate::ameui::shell::draw_mixer::MixerHeaderAction::CenterSelected,
                );
                return true;
            }
            if modifiers.shift
                && matches!(key, "e" | "E")
                && self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.split_selected_clip_with_crossfade_action();
                return true;
            }
            if modifiers.shift
                && matches!(key, "k" | "K")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.convert_controllers_to_note_expression_keyboard();
                return true;
            }
            if modifiers.shift
                && matches!(key, "j" | "J")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.humanize_selected_notes_keyboard();
                return true;
            }
            if modifiers.shift
                && matches!(key, "y" | "Y")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.copy_note_expression_to_selected_keyboard();
                return true;
            }
            if modifiers.shift
                && matches!(key, "o" | "O")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.delete_selected_note_overlaps_keyboard();
                return true;
            }
            if modifiers.shift
                && matches!(key, "v" | "V")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.ramp_selected_note_velocity_keyboard();
                return true;
            }
            if modifiers.shift
                && matches!(key, "f" | "F")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.set_selected_note_fixed_length_keyboard();
                return true;
            }
            if modifiers.shift
                && matches!(key, "p" | "P")
                && matches!(self.workspace_screen.get().as_str(), "ARRANGE" | "MIXER")
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                self.toggle_selected_track_phase();
                return true;
            }
            if modifiers.shift
                && matches!(key, "n" | "N")
                && self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.selected_audio_clip_process_action("normalize");
                return true;
            }
            if modifiers.shift
                && matches!(key, "s" | "S")
                && self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.selected_audio_clip_process_action("split_silence");
                return true;
            }
            if modifiers.shift
                && matches!(key, "d" | "D")
                && self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.arranger_section_action("copy");
                return true;
            }
            if modifiers.shift
                && matches!(
                    key,
                    "[" | "]" | "{" | "}" | "Named(BracketLeft)" | "Named(BracketRight)"
                )
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let factor = if matches!(key, "]" | "}" | "Named(BracketRight)") {
                    2.0
                } else {
                    0.5
                };
                let _ = self.scale_selected_note_lengths_keyboard(factor);
                return true;
            }
            if modifiers.shift
                && matches!(key, "Named(Delete)" | "Named(Backspace)")
                && self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.delete_marker_at_playhead_action();
                return true;
            }
            if modifiers.shift
                && matches!(key, "r" | "R")
                && self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.add_marker_range_from_cycle_action();
                return true;
            }
            if modifiers.shift
                && matches!(key, "g" | "G")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.apply_groove_piano_track_keyboard();
                return true;
            }
            if modifiers.shift
                && matches!(key, "t" | "T")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.extract_groove_piano_track_keyboard();
                return true;
            }
            if modifiers.shift
                && matches!(key, "o" | "O")
                && self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.cycle_auto_record_mode_keyboard();
                return true;
            }
            if modifiers.shift
                && matches!(key, "Named(Up)" | "Named(Down)")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let factor = if key == "Named(Up)" { 1.10 } else { 0.90 };
                let _ = self.scale_selected_note_velocity_keyboard(factor);
                return true;
            }
            if modifiers.shift
                && matches!(key, "Named(Up)" | "Named(Down)")
                && matches!(self.workspace_screen.get().as_str(), "ARRANGE" | "MIXER")
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.move_selected_track_action(if key == "Named(Up)" { -1 } else { 1 });
                return true;
            }
            if !modifiers.shift && matches!(key, "b" | "B") {
                let next = !self.vertical_rail.get();
                self.vertical_rail.set(next);
                self.status.set(
                    if next {
                        "VERTICAL WORKSPACES ON"
                    } else {
                        "VERTICAL WORKSPACES OFF"
                    }
                    .to_owned(),
                );
                return true;
            }
            if !modifiers.shift && matches!(key, "f" | "F") {
                self.toggle_focus_mode_action();
                self.status.set(
                    if self.focus_mode.get() {
                        "FOCUS MODE ON"
                    } else {
                        "FOCUS MODE OFF"
                    }
                    .to_owned(),
                );
                return true;
            }
            if !modifiers.shift && matches!(key, "r" | "R") {
                let selected = self.piano_track.get();
                if selected != 0 {
                    self.open_track_rename_dialog(selected);
                } else {
                    self.status.set("No track selected".to_owned());
                }
                return true;
            }
            if !modifiers.shift && matches!(key, "d" | "D") {
                let selected = self.piano_track.get();
                if selected != 0 {
                    self.duplicate_track_by_id(selected);
                } else {
                    self.status.set("No track selected".to_owned());
                }
                return true;
            }
            if !modifiers.shift && matches!(key, "h" | "H") {
                self.open_undo_history_action();
                return true;
            }
            if !modifiers.shift && matches!(key, "z" | "Z") {
                let _ = self.zoom_arrange_to_cycle_action();
                return true;
            }
            // 940: Ctrl/Cmd+Alt+Shift+Q cycles the MIDI quantize strength.
            if matches!(key, "q" | "Q")
                && modifiers.shift
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                const STRENGTHS: [u32; 4] = [100, 75, 50, 25];
                let next = (self.quantize_strength.get() + 1) % 4;
                self.quantize_strength.set(next);
                self.status
                    .set(format!("QUANTIZE STRENGTH {}%", STRENGTHS[next as usize]));
                return true;
            }
            if matches!(key, "n" | "N")
                && !modifiers.shift
                && self.workspace_screen.get() == "ARRANGE"
                && self.auto_mode.get()
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.add_automation_point_at_playhead_action();
                return true;
            }
            if matches!(key, "e" | "E")
                && !modifiers.shift
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                use crate::ameui::shell::draw_piano::{
                    cycle_piano_note_expression_parameter, piano_note_expression_parameter_label,
                };
                let parameter = cycle_piano_note_expression_parameter();
                self.status.set(format!(
                    "NOTE EXPRESSION {}",
                    piano_note_expression_parameter_label(parameter)
                ));
                self.dirty_piano.set((
                    self.piano_track.get(),
                    self.dirty_piano.get().1.wrapping_add(1),
                ));
                self.piano_scene_revision
                    .set(self.piano_scene_revision.get().wrapping_add(1));
                return true;
            }
            if matches!(key, "l" | "L")
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                if modifiers.shift {
                    self.clear_controller_lane_keyboard();
                } else {
                    self.cycle_controller_lane_keyboard();
                }
                return true;
            }
            // 935: Ctrl/Cmd+Alt+Shift+P selects every note of the
            // primary note's pitch on the current track.
            if matches!(key, "p" | "P")
                && modifiers.shift
                && self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                self.select_same_pitch_keyboard();
                return true;
            }
            // 939: Ctrl/Cmd+Alt+Shift+C selects clips/notes inside the
            // current cycle range.
            if matches!(key, "c" | "C")
                && modifiers.shift
                && matches!(self.workspace_screen.get().as_str(), "ARRANGE" | "MIDI")
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                self.select_in_cycle_keyboard();
                return true;
            }
            if matches!(key, "p" | "P")
                && !modifiers.shift
                && self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                self.select_clip_at_playhead_keyboard();
                return true;
            }
        }
        // Ctrl/Cmd+/ toggles the shortcut cheatsheet.
        // Ctrl/Cmd+E splits the selected audio clip at the playhead.
        if (modifiers.control || modifiers.super_key)
            && matches!(key, "e" | "E")
            && !modifiers.alt
            && matches!(self.workspace_screen.get().as_str(), "ARRANGE" | "MIDI")
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            if self.workspace_screen.get() == "MIDI" {
                self.split_selected_notes_keyboard();
            } else {
                let _ = self.split_selected_clip_at_playhead_action();
            }
            return true;
        }
        if (modifiers.control || modifiers.super_key) && matches!(key, "/" | "?") {
            let next = !self.show_shortcut_help.get();
            self.show_shortcut_help.set(next);
            self.show_spotlight.set(false);
            return true;
        }
        // Escape cancels a live canvas drag when one is active, otherwise
        // clears an active library/browser search.
        if key == "Named(Escape)" {
            if self.cancel_active_canvas_drag_keyboard() {
                return true;
            }
            if !self.library_query.get().trim().is_empty()
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                self.library_query.set(String::new());
                self.status.set("LIBRARY SEARCH CLEARED".to_owned());
                return true;
            }
            if !self.show_spotlight.get() && !self.close_confirm.get() {
                if self.workspace_screen.get() == "ARRANGE"
                    && (self.selected_clip.get().is_some() || !self.selected_clips.get().is_empty())
                {
                    self.selected_clip.set(None);
                    self.selected_clips.set(Vec::new());
                    self.selected_midi_onsets.set(None);
                    self.status.set("SELECTION CLEARED".to_owned());
                    return true;
                }
                if self.workspace_screen.get() == "MIDI"
                    && (self.selected_note.get().is_some() || !self.selected_notes.get().is_empty())
                {
                    self.selected_note.set(None);
                    self.selected_notes.set(Vec::new());
                    self.status.set("SELECTION CLEARED".to_owned());
                    return true;
                }
            }
            return false;
        }
        if (modifiers.control || modifiers.super_key) && matches!(key, "s" | "S") {
            if modifiers.shift {
                if !self.close_confirm.get() {
                    self.request_project_save_as();
                }
            } else {
                self.request_project_save();
            }
            return true;
        }

        if (modifiers.control || modifiers.super_key) && matches!(key, "k" | "K") {
            let next = !self.show_spotlight.get();
            self.show_spotlight.set(next);
            if next {
                self.spotlight_query.set(String::new());
            }
            return true;
        }
        // Cubase-standard undo: Cmd/Ctrl+Z steps back, Shift inverts to
        // redo. Only fires when no text field owns the keyboard.
        if (modifiers.control || modifiers.super_key) && matches!(key, "z" | "Z") {
            if let Some(core) = &self.core {
                let verb = if modifiers.shift { "REDO" } else { "UNDO" };
                let depth = if modifiers.shift {
                    core.redo_depth()
                } else {
                    core.undo_depth()
                };
                if depth == 0 {
                    self.status.set(format!("NOTHING TO {verb}"));
                } else {
                    let name = if modifiers.shift {
                        core.redo_top_name()
                    } else {
                        core.undo_top_name()
                    };
                    if modifiers.shift {
                        core.redo();
                    } else {
                        core.undo();
                    }
                    self.refresh_arrange_state(core);
                    let name = name.trim();
                    self.status.set(if name.is_empty() {
                        verb.to_owned()
                    } else {
                        format!("{verb} {}", elide_browser_label(name, 48))
                    });
                }
            }
            return true;
        }
        // Ctrl/Cmd+Shift+M mutes/unmutes the selected clip.
        if (modifiers.control || modifiers.super_key)
            && modifiers.shift
            && matches!(key, "m" | "M")
            && !modifiers.alt
            && self.workspace_screen.get() == "ARRANGE"
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            let _ = self.toggle_selected_clip_mute_action();
            return true;
        }
        // Ctrl/Cmd+Shift+I inverts clips (ARRANGE), notes (MIDI) or
        // automation points (ARRANGE AUTO).
        if (modifiers.control || modifiers.super_key)
            && modifiers.shift
            && !modifiers.alt
            && matches!(key, "i" | "I")
            && matches!(self.workspace_screen.get().as_str(), "ARRANGE" | "MIDI")
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            if !self.invert_selection_action() {
                self.status
                    .set("INVERT SELECTION: NOTHING TO INVERT".to_owned());
            }
            return true;
        }
        // Ctrl/Cmd+Up/Down adjusts the selected MIDI note velocity by 1.
        if (modifiers.control || modifiers.super_key)
            && !modifiers.alt
            && matches!(key, "Named(Up)" | "Named(Down)")
            && self.workspace_screen.get() == "MIDI"
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            let step = if modifiers.shift { 10 } else { 1 };
            self.adjust_selected_note_velocity_keyboard(if key == "Named(Up)" {
                step
            } else {
                -step
            });
            return true;
        }
        // Ctrl/Cmd+Shift+Q snaps the selected MIDI notes' ends to the
        // current snap grid (starts stay put), one undo entry.
        if (modifiers.control || modifiers.super_key)
            && modifiers.shift
            && !modifiers.alt
            && matches!(key, "q" | "Q")
            && self.workspace_screen.get() == "MIDI"
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            self.quantize_selected_note_ends_keyboard();
            return true;
        }
        // Ctrl/Cmd+Shift+Left/Right nudges the selected MIDI notes by one
        // snap step (plain Ctrl+Left/Right stays marker navigation).
        if (modifiers.control || modifiers.super_key)
            && modifiers.shift
            && !modifiers.alt
            && matches!(key, "Named(Left)" | "Named(Right)")
            && self.workspace_screen.get() == "MIDI"
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            self.nudge_selected_notes_keyboard(if key == "Named(Right)" { 1.0 } else { -1.0 });
            return true;
        }
        // Ctrl/Cmd+Alt+Left/Right selects the previous/next clip in the
        // arrangement (time order) or note on the current MIDI track
        // (onset then pitch) — the keyboard path into clip/note editing.
        if (modifiers.control || modifiers.super_key)
            && modifiers.alt
            && matches!(key, "Named(Left)" | "Named(Right)")
            && matches!(self.workspace_screen.get().as_str(), "ARRANGE" | "MIDI")
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            let direction = if key == "Named(Right)" { 1 } else { -1 };
            if modifiers.shift {
                if self.workspace_screen.get() == "MIDI" {
                    self.extend_adjacent_note_selection_keyboard(direction);
                } else {
                    self.extend_adjacent_clip_selection_keyboard(direction);
                }
            } else if self.workspace_screen.get() == "MIDI" {
                self.select_adjacent_note_keyboard(direction);
            } else {
                self.select_adjacent_clip_keyboard(direction);
            }
            return true;
        }
        // Ctrl/Cmd+Left/Right jumps the playhead between markers.
        if (modifiers.control || modifiers.super_key)
            && !modifiers.alt
            && matches!(key, "Named(Left)" | "Named(Right)")
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            self.jump_to_adjacent_marker_action(if key == "Named(Right)" { 1 } else { -1 });
            return true;
        }
        // Ctrl/Cmd+Shift+A selects every note/clip starting at or after
        // the playhead.
        if (modifiers.control || modifiers.super_key)
            && modifiers.shift
            && !modifiers.alt
            && matches!(key, "a" | "A")
            && matches!(self.workspace_screen.get().as_str(), "ARRANGE" | "MIDI")
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            self.select_from_playhead_keyboard();
            return true;
        }
        // Ctrl/Cmd+Alt+A selects every note on the current MIDI track or
        // every clip on the selected track.
        if (modifiers.control || modifiers.super_key)
            && modifiers.alt
            && !modifiers.shift
            && matches!(key, "a" | "A")
            && matches!(self.workspace_screen.get().as_str(), "ARRANGE" | "MIDI")
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            self.select_track_content_keyboard();
            return true;
        }
        // Ctrl/Cmd+A selects every note in the piano roll (indexes
        // into `piano_notes`) or every clip in the arrangement.
        // Selection stays available under the edit lock, as clip
        // drags remain selection-only while locked.
        if (modifiers.control || modifiers.super_key) && matches!(key, "a" | "A") {
            if self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let count = self.piano_notes.get().len();
                self.selected_notes.set((0..count).collect());
                self.status.set(format!("{count} NOTES SELECTED"));
                return true;
            }
            if self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                if self.auto_mode.get() {
                    self.select_all_auto_points_keyboard();
                    return true;
                }
                let tracks = self.tracks.get();
                let all: Vec<(u32, i32)> = tracks
                    .iter()
                    .flat_map(|track| track.clips.iter().map(|clip| (track.id, clip.id)))
                    .collect();
                let count = all.len();
                self.selected_clips.set(all);
                self.status.set(format!("{count} CLIPS SELECTED"));
                return true;
            }
        }
        // Ctrl/Cmd+D duplicates the selected notes in the piano
        // roll (right after the selection, one undo entry) and the
        // selected clip in the arrangement.
        if (modifiers.control || modifiers.super_key) && matches!(key, "d" | "D") {
            if self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                self.duplicate_selected_notes_keyboard();
                return true;
            }
            if self.workspace_screen.get() == "ARRANGE"
                && !self.auto_mode.get()
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                self.duplicate_selected_clip_keyboard();
                return true;
            }
        }
        // Ctrl/Cmd+C/X/V: the note clipboard in the piano roll, the
        // clip clipboard in the arrangement.
        // The framework only calls this with no text editor focused;
        // the helpers gate the mutating ops on the edit lock.
        if (modifiers.control || modifiers.super_key)
            && matches!(key, "c" | "C" | "x" | "X" | "v" | "V")
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            if self.workspace_screen.get() == "MIDI" {
                match key {
                    "c" | "C" => self.copy_selected_notes_keyboard(),
                    "x" | "X" => {
                        self.cut_selected_notes_keyboard();
                        true
                    }
                    _ => {
                        self.paste_notes_clipboard_keyboard();
                        true
                    }
                };
                return true;
            }
            if self.workspace_screen.get() == "ARRANGE" {
                if self.auto_mode.get() {
                    match key {
                        "c" | "C" => {
                            let _ = self.copy_selected_auto_points_keyboard();
                        }
                        "v" | "V" => {
                            let _ = self.paste_auto_points_keyboard();
                        }
                        "x" | "X" => {
                            let _ = self.cut_selected_auto_points_keyboard();
                        }
                        _ => {}
                    }
                    return true;
                }
                match key {
                    "c" | "C" => {
                        self.copy_selected_clip_keyboard();
                        return true;
                    }
                    "v" | "V" => {
                        self.paste_clip_clipboard_keyboard();
                        return true;
                    }
                    "x" | "X" => {
                        self.cut_selected_clip_keyboard();
                        return true;
                    }
                    _ => {}
                }
            }
        }
        // Alt+Shift+Up/Down and Alt+Shift+Left/Right in MIXER reset
        // the selected channel's volume to unity or pan to center.
        if modifiers.alt
            && modifiers.shift
            && !modifiers.control
            && !modifiers.super_key
            && self.workspace_screen.get() == "MIXER"
            && matches!(
                key,
                "Named(Up)" | "Named(Down)" | "Named(Left)" | "Named(Right)"
            )
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            if self.recording_active.get() {
                return true;
            }
            self.reset_selected_mixer_track_keyboard(matches!(key, "Named(Up)" | "Named(Down)"));
            return true;
        }
        // Alt+Left/Right in the piano roll: shorten/lengthen the
        // selected notes by one snap step (the keyboard sibling of
        // the right-edge resize drag). Plain Left/Right keep moving
        // the playhead below, and Alt+arrows are otherwise unhandled
        // (the ctrl/alt guard right after this block refuses them),
        // so no existing binding is stolen; Shift+arrows were
        // rejected for this because plain Left/Right move the
        // playhead regardless of Shift. Like Up/Down transpose, a
        // recording transport swallows the arrows instead of editing.
        if modifiers.alt
            && !modifiers.control
            && !modifiers.super_key
            && matches!(key, "Named(Left)" | "Named(Right)")
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
            && (self.workspace_screen.get() == "MIDI"
                || self.workspace_screen.get() == "MIXER"
                || self.workspace_screen.get() == "ARRANGE")
        {
            if self.recording_active.get() {
                return true;
            }
            let delta = if key == "Named(Right)" { 1.0 } else { -1.0 };
            match self.workspace_screen.get().as_str() {
                "MIDI" => self.resize_selected_notes_keyboard(delta),
                "MIXER" => self.adjust_selected_mixer_track(0.05 * delta, 0.0),
                _ => {
                    if self.auto_mode.get()
                        && !effective_auto_points(self.auto_point.get(), &self.auto_points.get())
                            .is_empty()
                    {
                        let _ = self.nudge_selected_auto_beats_keyboard(delta);
                    } else if !self.auto_mode.get() {
                        self.nudge_selected_clip_keyboard(delta);
                    }
                }
            }
            return true;
        }
        // Alt+Shift+Up/Down in ARRANGE automation mode scales the
        // selected automation values by 1.10 or 0.90.
        if modifiers.alt
            && modifiers.shift
            && !modifiers.control
            && !modifiers.super_key
            && matches!(key, "Named(Up)" | "Named(Down)")
            && self.workspace_screen.get() == "ARRANGE"
            && self.auto_mode.get()
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            if self.recording_active.get() {
                return true;
            }
            let scale = if key == "Named(Up)" { 1.10 } else { 0.90 };
            let _ = self.scale_selected_auto_values_keyboard(scale);
            return true;
        }
        // Alt+Up/Down in ARRANGE nudges the selected clip gain.
        if modifiers.alt
            && !modifiers.control
            && !modifiers.super_key
            && matches!(key, "Named(Up)" | "Named(Down)")
            && self.workspace_screen.get() == "ARRANGE"
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            if self.recording_active.get() {
                return true;
            }
            let delta = if key == "Named(Up)" { 0.05 } else { -0.05 };
            if self.auto_mode.get()
                && !effective_auto_points(self.auto_point.get(), &self.auto_points.get()).is_empty()
            {
                let _ = self.adjust_selected_auto_values_keyboard(delta);
                return true;
            }
            let _ = self.adjust_selected_clip_gain_action(delta);
            return true;
        }
        // Alt+Up/Down on the Mixer page nudges the selected track volume.
        if modifiers.alt
            && !modifiers.control
            && !modifiers.super_key
            && matches!(key, "Named(Up)" | "Named(Down)")
            && self.workspace_screen.get() == "MIXER"
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            if self.recording_active.get() {
                return true;
            }
            let delta = if key == "Named(Up)" { 0.05 } else { -0.05 };
            self.adjust_selected_mixer_track(0.0, delta);
            return true;
        }
        if modifiers.control || modifiers.alt || modifiers.super_key {
            return false;
        }
        if matches!(key, "Named(Delete)" | "Named(Backspace)")
            && modifiers.shift
            && self.workspace_screen.get() == "ARRANGE"
            && !self.auto_mode.get()
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            let _ = self.ripple_delete_selected_clips_action();
            return true;
        }
        if matches!(key, "Named(Delete)" | "Named(Backspace)")
            && self.workspace_screen.get() == "ARRANGE"
            && self.selected_clip.get().is_some()
            && !self.auto_mode.get()
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            self.delete_arrange_clip();
            return true;
        }
        // Delete in automation mode removes the selected automation
        // point instead of a clip (the toolbar DEL PT path).
        if matches!(key, "Named(Delete)" | "Named(Backspace)")
            && self.workspace_screen.get() == "ARRANGE"
            && self.auto_mode.get()
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            self.delete_selected_auto_point_keyboard();
            return true;
        }
        // Delete in the piano roll removes the selected notes (the
        // DELETE button path). The framework only calls this with no
        // text editor focused, so Backspace still edits lyric text.
        if matches!(key, "Named(Delete)" | "Named(Backspace)")
            && self.workspace_screen.get() == "MIDI"
            && !self.show_spotlight.get()
            && !self.close_confirm.get()
        {
            self.delete_selected_notes_keyboard();
            return true;
        }
        // T taps tempo from the keyboard (any workspace), sharing the
        // TAP TEMPO button's handler and status feedback.
        if matches!(key, "t" | "T") {
            if !self.show_spotlight.get() && !self.close_confirm.get() {
                crate::ameui::cards::tempo_card::apply_tap_tempo(
                    &self.tempo_taps,
                    &self.core,
                    &self.status,
                );
                return true;
            }
            return false;
        }
        // J extends the selected MIDI notes to the next same-pitch note
        // (the LEGATO tool's keyboard sibling).
        if matches!(key, "j" | "J") {
            if self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                self.legato_selected_notes_keyboard();
                return true;
            }
            return false;
        }
        // F toggles the piano-roll follow window in the MIDI editor.
        if matches!(key, "f" | "F") {
            if self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let follow = crate::ameui::shell::draw_piano::piano_view_toggle_follow();
                self.status.set(
                    if follow {
                        "PIANO FOLLOW ON"
                    } else {
                        "PIANO FOLLOW OFF"
                    }
                    .to_owned(),
                );
                return true;
            }
            if self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.toggle_arrange_auto_scroll_action();
                return true;
            }
            return false;
        }
        // Shift+C cycles the selected track color; plain C toggles Click.
        if matches!(key, "c" | "C") {
            if modifiers.shift
                && matches!(self.workspace_screen.get().as_str(), "ARRANGE" | "MIXER")
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let _ = self.cycle_selected_track_color_action();
                return true;
            }
            if let Some(core) = &self.core {
                let click = !core.is_metronome_enabled();
                core.set_metronome_enabled(click);
                self.metronome_enabled.set(click);
            }
            return true;
        }
        // +/- zoom: in the MIDI editor they step the piano window span
        // (32/64/128 beats); elsewhere they zoom the arrange anchored
        // mid-viewport like the toolbar buttons.
        if matches!(key, "=" | "+" | "-") {
            if self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let span = crate::ameui::shell::draw_piano::piano_view_step_zoom(key != "-");
                self.status.set(format!("PIANO ZOOM {span:.0} BEATS"));
                self.dirty_piano.set((
                    self.piano_track.get(),
                    self.dirty_piano.get().1.wrapping_add(1),
                ));
                self.piano_scene_revision
                    .set(self.piano_scene_revision.get().wrapping_add(1));
                return true;
            }
            let width = self.arrange_canvas_width.get() as f32;
            if width > 0.0 {
                let center = self.arrange_geometry.header_width + width * 0.5;
                self.zoom_arrange_at(center, if key == "-" { 0.8 } else { 1.25 });
            }
            return true;
        }
        // [ / ] scroll the piano window by 16 beats (the header < > buttons).
        if matches!(
            key,
            "[" | "]" | "{" | "}" | "Named(BracketLeft)" | "Named(BracketRight)"
        ) {
            if self.workspace_screen.get() == "MIDI"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let delta = if matches!(key, "[" | "{" | "Named(BracketLeft)") {
                    -16.0
                } else {
                    16.0
                };
                let start = crate::ameui::shell::draw_piano::piano_view_scroll_by(delta);
                self.status
                    .set(format!("PIANO WINDOW FROM {start:.0} BEATS"));
                self.dirty_piano.set((
                    self.piano_track.get(),
                    self.dirty_piano.get().1.wrapping_add(1),
                ));
                self.piano_scene_revision
                    .set(self.piano_scene_revision.get().wrapping_add(1));
                return true;
            }
            if self.workspace_screen.get() == "MIXER"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                self.on_mixer_header_action(if matches!(key, "[" | "{" | "Named(BracketLeft)") {
                    crate::ameui::shell::draw_mixer::MixerHeaderAction::StripWidthMinus
                } else {
                    crate::ameui::shell::draw_mixer::MixerHeaderAction::StripWidthPlus
                });
                return true;
            }
            if self.workspace_screen.get() == "ARRANGE"
                && !self.show_spotlight.get()
                && !self.close_confirm.get()
            {
                let increasing = matches!(key, "]" | "}" | "Named(BracketRight)");
                let delta = if increasing { 0.05 } else { -0.05 };
                let _ = self.adjust_selected_clip_fades_action(!modifiers.shift, delta);
                return true;
            }
            return false;
        }
        if self.recording_active.get()
            && matches!(
                key,
                "l" | "L"
                    | "Named(Left)"
                    | "Named(Right)"
                    | "Named(Return)"
                    | "Named(Home)"
                    | "Named(End)"
                    | "Named(Up)"
                    | "Named(Down)"
            )
        {
            return true;
        }
        // Arrange tools 1-9, in toolbar order (1=Select .. 9=Warp).
        // Like the letters below, this only fires when no text field
        // owns the keyboard, and the toolbar buttons themselves stay
        // enabled under the edit lock, so tool selection is not
        // lock-gated either; AUTO follows tool 6 (index 5), exactly
        // as the toolbar buttons set it.
        if matches!(key, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9") {
            let tool = match key {
                "1" => 0,
                "2" => 1,
                "3" => 2,
                "4" => 3,
                "5" => 4,
                "6" => 5,
                "7" => 6,
                "8" => 7,
                _ => 8,
            };
            self.arrange_tool.set(tool);
            self.auto_mode.set(tool == 5);
            self.dirty_layout
                .set(self.dirty_layout.get().wrapping_add(1));
            return true;
        }
        match key {
            "i" | "I" if modifiers.shift => {
                self.set_cycle_locator_keyboard(true);
                true
            }
            "o" | "O" if modifiers.shift => {
                self.set_cycle_locator_keyboard(false);
                true
            }
            "e" | "E" => {
                if self.workspace_screen.get() == "ARRANGE"
                    && self.auto_mode.get()
                    && !self.show_spotlight.get()
                    && !self.close_confirm.get()
                {
                    let _ = self.cycle_selected_auto_curve_action();
                    true
                } else {
                    false
                }
            }
            "i" | "I" => {
                self.set_punch_point_keyboard(true);
                true
            }
            "o" | "O" => {
                self.set_punch_point_keyboard(false);
                true
            }
            "p" | "P" => {
                self.toggle_punch_keyboard();
                true
            }
            "Named(Space)" => {
                self.transport_commands
                    .borrow_mut()
                    .push(TransportCommand::TogglePlay);
                true
            }
            "r" | "R" => {
                if self.show_spotlight.get() || self.close_confirm.get() {
                    return false;
                }
                self.transport_commands
                    .borrow_mut()
                    .push(TransportCommand::ToggleRecord);
                true
            }
            "l" | "L" => {
                if modifiers.shift
                    && self.workspace_screen.get() == "ARRANGE"
                    && !self.show_spotlight.get()
                    && !self.close_confirm.get()
                {
                    let _ = self.set_cycle_from_selection_action();
                    return true;
                }
                if let Some(core) = &self.core {
                    let loop_on = !self.loop_enabled.get();
                    core.set_loop(loop_on);
                    self.loop_enabled.set(loop_on);
                }
                true
            }
            // Q quantizes the current MIDI track at the cycled strength.
            "q" | "Q" => {
                if self.workspace_screen.get() == "MIDI"
                    && !self.show_spotlight.get()
                    && !self.close_confirm.get()
                {
                    if modifiers.shift {
                        self.quantize_selected_note_keyboard();
                    } else {
                        self.quantize_piano_track_keyboard();
                    }
                    true
                } else {
                    false
                }
            }
            // Arrow nudge moves the playhead one grid step, as Cubase's
            // Left/Right; the grid step follows the ruler's beat step.
            "Named(Left)" | "Named(Right)" => {
                if let Some(core) = &self.core {
                    let step = f64::from(self.arrange_geometry.beat_step.max(0.05));
                    let current = f64::from(self.playhead_beats.get());
                    let next = if key == "Named(Left)" {
                        (current - step).max(0.0)
                    } else {
                        current + step
                    };
                    core.set_playhead(core.beats_to_samples(next));
                    self.playhead_beats.set(next);
                }
                true
            }
            // Return rewinds to the project start, as Cubase's Enter.
            "Named(Return)" => {
                if let Some(core) = &self.core {
                    core.set_playhead(0);
                    self.playhead_beats.set(0.0);
                }
                true
            }
            // Up/Down nudge the selected piano note by a semitone
            // (Shift: an octave), as the roll's TR-/TR+ buttons do.
            "Named(Up)" | "Named(Down)" => {
                if self.show_spotlight.get() || self.close_confirm.get() {
                    return false;
                }
                if self.workspace_screen.get() == "MIDI" {
                    let step = if modifiers.shift { 12 } else { 1 };
                    let delta = if key == "Named(Up)" { step } else { -step };
                    self.transpose_selected_note_keyboard(delta);
                    true
                } else if matches!(self.workspace_screen.get().as_str(), "ARRANGE" | "MIXER")
                    && !modifiers.shift
                {
                    self.select_adjacent_track_keyboard(if key == "Named(Up)" { -1 } else { 1 });
                    true
                } else {
                    false
                }
            }
            // Cubase-standard transport edits: Home rewinds to the project
            // start, End jumps to the timeline end.
            // Z zooms the arrangement to the selected clip (one clip
            // span with context); Shift+Z fits the whole arrangement.
            "z" | "Z" => {
                if self.workspace_screen.get() == "ARRANGE"
                    && !self.show_spotlight.get()
                    && !self.close_confirm.get()
                {
                    if modifiers.shift {
                        self.fit_arrange_zoom_action();
                    } else {
                        let _ = self.zoom_arrange_to_selection_action();
                    }
                    true
                } else {
                    false
                }
            }
            "Named(Home)" => {
                if modifiers.shift {
                    let start = f64::from(self.cycle_start_beats.get());
                    let end = f64::from(self.cycle_end_beats.get());
                    if start.is_finite() && end > start + 1.0e-4 {
                        if let Some(core) = &self.core {
                            core.set_playhead(core.beats_to_samples(start));
                        }
                        self.playhead_beats.set(start);
                        self.status.set(format!("CYCLE START {start:.2}"));
                    } else {
                        self.set_transport_feedback("No cycle range".to_owned());
                    }
                    return true;
                }
                if let Some(core) = &self.core {
                    core.set_playhead(0);
                    self.playhead_beats.set(0.0);
                }
                true
            }
            "Named(End)" => {
                if modifiers.shift {
                    let start = f64::from(self.cycle_start_beats.get());
                    let end = f64::from(self.cycle_end_beats.get());
                    if start.is_finite() && end > start + 1.0e-4 {
                        if let Some(core) = &self.core {
                            core.set_playhead(core.beats_to_samples(end));
                        }
                        self.playhead_beats.set(end);
                        self.status.set(format!("CYCLE END {end:.2}"));
                    } else {
                        self.set_transport_feedback("No cycle range".to_owned());
                    }
                    return true;
                }
                if let Some(core) = &self.core {
                    let end_beat = f64::from(self.timeline_end_beats.get().max(1.0));
                    core.set_playhead(core.beats_to_samples(end_beat));
                    self.playhead_beats.set(end_beat);
                }
                true
            }
            // The selected channel's mute/solo, as on a Cubase desk.
            "a" | "A" => {
                self.toggle_selected_track_arm();
                true
            }
            "m" | "M" => {
                if modifiers.shift
                    && self.workspace_screen.get() == "ARRANGE"
                    && !self.show_spotlight.get()
                    && !self.close_confirm.get()
                {
                    let _ = self.add_marker_at_playhead_action();
                } else {
                    self.toggle_selected_track_flag(false);
                }
                true
            }
            // H hides/shows the selected track; Shift+H unhides all.
            "h" | "H" => {
                let selected = self.piano_track.get();
                if modifiers.shift {
                    let _ = self.show_all_hidden_tracks_action();
                } else if selected != 0 {
                    self.toggle_ctx_track_hidden(selected);
                } else {
                    self.status.set("No track selected".to_owned());
                }
                true
            }
            "s" | "S" => {
                if modifiers.shift
                    && matches!(self.workspace_screen.get().as_str(), "ARRANGE" | "MIDI")
                    && !self.show_spotlight.get()
                    && !self.close_confirm.get()
                {
                    self.cycle_snap_division_action();
                } else {
                    self.toggle_selected_track_flag(true);
                }
                true
            }
            "g" | "G" => {
                if modifiers.shift
                    || self.workspace_screen.get() != "ARRANGE"
                    || self.show_spotlight.get()
                    || self.close_confirm.get()
                {
                    return false;
                }
                let _ = self.toggle_arrange_grid_action();
                true
            }
            _ => false,
        }
    }

    fn on_canvas_scroll(&mut self, canvas_id: &str, event: CanvasScrollEvent) -> bool {
        if self.project_transition_active() {
            return false;
        }
        if canvas_id == "eq_dock" {
            return self.on_eq_dock_scroll(event);
        }
        if canvas_id == "piano" || canvas_id == "notation" {
            let zoom = event.modifiers.control || event.modifiers.super_key;
            let status = if canvas_id == "piano" {
                if zoom {
                    let span =
                        crate::ameui::shell::draw_piano::piano_view_step_zoom(event.delta_y < 0.0);
                    Some(format!("PIANO ZOOM {span:.0} BEATS"))
                } else {
                    let geometry = self.piano_geometry;
                    let delta = if event.delta_x != 0.0 {
                        event.delta_x
                    } else {
                        event.delta_y
                    };
                    if geometry.px_per_beat > 0.0 && delta.is_finite() && delta != 0.0 {
                        let start = crate::ameui::shell::draw_piano::piano_view_scroll_by(
                            -delta / f64::from(geometry.px_per_beat),
                        );
                        Some(format!("PIANO WINDOW FROM {start:.0} BEATS"))
                    } else {
                        None
                    }
                }
            } else if zoom {
                let span = crate::ameui::shell::draw_notation::notation_view_step_zoom(
                    event.delta_y < 0.0,
                );
                Some(format!("SCORE ZOOM {span:.0} BEATS"))
            } else {
                let delta = if event.delta_x != 0.0 {
                    event.delta_x
                } else {
                    event.delta_y
                };
                crate::ameui::shell::draw_notation::notation_view_scroll_wheel(delta)
            };
            if let Some(status) = status {
                self.status.set(status);
                self.dirty_piano.set((
                    self.piano_track.get(),
                    self.dirty_piano.get().1.wrapping_add(1),
                ));
                self.piano_scene_revision
                    .set(self.piano_scene_revision.get().wrapping_add(1));
                return true;
            }
            return false;
        }
        if canvas_id != "arrange" {
            return false;
        }
        let geometry = self.arrange_geometry;
        if geometry.px_per_beat <= 0.0 {
            return false;
        }
        if event.modifiers.control || event.modifiers.super_key {
            // Zoom anchored at the pointer beat, same factor curve as the
            // timeline ruler's wheel handling.
            let factor = (1.0 - event.delta_y / 400.0).clamp(0.25, 4.0) as f32;
            self.zoom_arrange_at(event.x as f32, factor);
        } else {
            if self.arrange_canvas_scrolls
                && !event.modifiers.shift
                && event.delta_y.abs() > event.delta_x.abs()
            {
                // Let the lane viewport consume vertical wheel input when
                // the project has more rows than can be edited at this height.
                return false;
            }
            // Horizontal or Shift-wheel pans time without moving the lanes.
            let timeline_end = self.timeline_end_beats.get();
            let slot_width = (self.arrange_bounds.2 - geometry.header_width).max(0.0);
            let visible = if geometry.px_per_beat > 0.0 {
                f64::from(slot_width / geometry.px_per_beat)
            } else {
                f64::from(timeline_end)
            };
            let max_offset = (f64::from(timeline_end) - visible).max(0.0);
            let delta = if event.delta_x != 0.0 {
                event.delta_x
            } else {
                event.delta_y
            };
            let offset = f64::from(self.arrange_scroll_beats.get())
                - delta / f64::from(geometry.px_per_beat);
            self.arrange_scroll_beats
                .set(offset.clamp(0.0, max_offset) as f32);
        }
        true
    }

    fn on_canvas_gesture(&mut self, canvas_id: &str, event: CanvasGestureEvent) -> bool {
        if self.project_transition_active() {
            return false;
        }
        if canvas_id != "arrange" {
            return false;
        }
        match event.gesture {
            CanvasGestureKind::Pinch { delta, .. } => {
                self.zoom_arrange_at(event.x as f32, (1.0 + delta) as f32);
                true
            }
            CanvasGestureKind::Pan { delta_x, .. } => {
                let px_per_beat = self.arrange_geometry.px_per_beat;
                if px_per_beat > 0.0 {
                    let delta_beats = (delta_x / f64::from(px_per_beat)) as f32;
                    self.arrange_scroll_beats
                        .set((self.arrange_scroll_beats.get() - delta_beats).max(0.0));
                }
                true
            }
            CanvasGestureKind::Rotate { .. } => false,
        }
    }

    fn view(&mut self) -> View {
        // While a load worker owns the Core, skip building the whole
        // workspace: describe() would read Core state mid-hydration
        // every frame for a tree the overlay immediately covers. The
        // overlay's flex_grow under the definite window shell keeps
        // the scrim and centered card full-window over a Spacer base
        // (verified by the HIRARI_PROJECT_LOAD_SHOT harness test).
        if let Some((path, _)) = self.project_load_request.get() {
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "project".to_owned());
            return View::Overlay {
                base: Box::new(View::Spacer),
                foreground: Box::new(View::Center(vec![self.project_load_progress_view(name)])),
                dismiss_action_id: None,
            };
        }
        if let Some((_, generation)) = self.backup_restore_request.get() {
            return View::Overlay {
                base: Box::new(View::Spacer),
                foreground: Box::new(View::Center(vec![
                    self.backup_restore_progress_view(generation)
                ])),
                dismiss_action_id: None,
            };
        }
        let workspace = self.describe();
        if let Some(name) = self.freeze_track_name.get() {
            View::Overlay {
                base: Box::new(workspace),
                foreground: Box::new(View::Center(vec![self.freeze_progress_view(name)])),
                dismiss_action_id: None,
            }
        } else {
            workspace
        }
    }

    /// Redraws canvases only when their inputs changed, using the landed
    /// dirty-canvas API: the waveform always animates (meters), while
    /// arrange/piano replay their cached scenes when idle. Geometry and
    /// scale changes re-record regardless (framework behavior).
    /// Position-aware cursor: resize over Audio/Vocal/Video trim edges,
    /// pointer over clips/notes, default elsewhere. Uses the landed
    /// per-region cursor API (previously a static per-slot icon).
    fn canvas_cursor(&self, canvas_id: &str, x: f64, y: f64) -> Option<ame_ui::CursorIcon> {
        // While loading or freezing, pointer interaction with the
        // workspace is suspended: report the default cursor instead
        // of interactive affordances (grab / resize / pointer)
        // computed from state the user cannot currently act on.
        if self.project_transition_active() || self.freeze_track_name.get().is_some() {
            return None;
        }
        match canvas_id {
            "notation" => None,
            "arrange_overview" => Some(ame_ui::CursorIcon::EwResize),
            "arrange" => {
                if self.move_clip.is_some() {
                    return Some(
                        if self.clip_drop_track(y).is_some() && !self.arrange_locked.get() {
                            ame_ui::CursorIcon::Grabbing
                        } else {
                            ame_ui::CursorIcon::NotAllowed
                        },
                    );
                }
                let geometry = self.arrange_geometry;
                if geometry.lane_height <= 0.0 || (y as f32) < geometry.ruler_height {
                    return None;
                }
                let lane = ((y as f32 - geometry.ruler_height) / geometry.lane_height) as usize;
                let tracks = visible_arrange_tracks(self.tracks.get());
                let track = tracks.get(lane)?;
                if self.arrange_tool.get() == 1 && x >= f64::from(geometry.header_width) {
                    return Some(
                        if !self.arrange_locked.get()
                            && geometry.midi_pencil_pitch(lane, track, y as f32).is_some()
                        {
                            ame_ui::CursorIcon::Crosshair
                        } else {
                            ame_ui::CursorIcon::NotAllowed
                        },
                    );
                }
                let hit = clip_at(&tracks, &geometry, x as f32, y as f32);
                let Some((_, clip_id)) = hit else {
                    return None;
                };
                let clip = track.clips.iter().find(|clip| clip.id == clip_id)?;
                // Locked clips and the global lock only select on
                // Down — never advertise move/trim affordances.
                if clip.locked || self.arrange_locked.get() {
                    return Some(ame_ui::CursorIcon::Pointer);
                }
                // Warp-tool hitpoint fallback: resize over a tick
                // (or for the whole hitpoint drag), matching the
                // 7px grab radius in `hitpoint_down`.
                if self.arrange_tool.get() == 8
                    && (self
                        .warp_working
                        .as_ref()
                        .is_some_and(|drag| drag.hitpoint_mode)
                        || self.hitpoint_tick_at(clip, x))
                {
                    return Some(ame_ui::CursorIcon::EwResize);
                }
                // Non-select tools act on click; trim/move/resize
                // affordances would promise gestures they won't do.
                if self.arrange_tool.get() != 0 {
                    return Some(ame_ui::CursorIcon::Pointer);
                }
                if clip.midi {
                    return Some(if clip.midi_onsets.is_some() {
                        ame_ui::CursorIcon::Grab
                    } else {
                        ame_ui::CursorIcon::Pointer
                    });
                }
                // Fade/gain cursors stay Audio/Vocal-only (matching the
                // draw and hit-test gates); the trim-edge cursor also
                // covers Video lanes, whose edge zones trim.
                if track.kind == "Audio" || track.kind == "Vocal" {
                    let handles_visible = self.selected_clip.get() == Some((track.id, clip.id))
                        || (self.selected_clip.get().is_none()
                            && self.piano_track.get() == track.id);
                    if handles_visible {
                        let (lane_top, lane_height) =
                            geometry.clip_lane(lane, track.has_mixed_clips(), clip.midi);
                        if clip_fade_handle_at(
                            &geometry,
                            lane_top,
                            lane_height,
                            clip,
                            x as f32,
                            y as f32,
                        )
                        .is_some()
                        {
                            return Some(ame_ui::CursorIcon::EwResize);
                        }
                        if clip_gain_handle_at(
                            &geometry,
                            lane_top,
                            lane_height,
                            clip,
                            x as f32,
                            y as f32,
                        ) {
                            return Some(ame_ui::CursorIcon::NsResize);
                        }
                    }
                }
                if (track.kind == "Audio" || track.kind == "Vocal" || track.kind == "Video")
                    && trim_edge_at(&geometry, clip, x as f32).is_some()
                {
                    return Some(ame_ui::CursorIcon::EwResize);
                }
                Some(ame_ui::CursorIcon::Pointer)
            }
            "piano" => {
                let geometry = self.piano_geometry;
                if geometry.px_per_pitch <= 0.0 {
                    return None;
                }
                let track_id = self.piano_track.get();
                let locked = self.arrange_locked.get();
                let notes = self.piano_notes.get();
                let visible: Vec<PianoNote> = notes
                    .iter()
                    .filter(|note| note.track_id == track_id)
                    .cloned()
                    .collect();
                if let Some(index) = note_at(&visible, &geometry, x as f32, y as f32) {
                    if locked {
                        return Some(ame_ui::CursorIcon::Pointer);
                    }
                    let note = &visible[index];
                    let right_edge = geometry.x_for_beat(note.start_beat + note.length_beats);
                    if (x as f32 - right_edge).abs() <= 6.0 {
                        return Some(ame_ui::CursorIcon::EwResize);
                    }
                    return Some(ame_ui::CursorIcon::Pointer);
                }
                if locked {
                    return None;
                }
                // The velocity controller lane owns the bottom strip
                // and rides vertically there.
                let lane_height = f64::from(crate::ameui::shell::draw_piano::PIANO_VELOCITY_LANE)
                    .min(f64::from(self.piano_canvas_height) * 0.4);
                if self.piano_canvas_height > 0.0
                    && y > f64::from(self.piano_canvas_height) - lane_height
                    && y <= f64::from(self.piano_canvas_height)
                {
                    return Some(ame_ui::CursorIcon::NsResize);
                }
                // Empty grid draws a note on Down (the painted hint
                // promises as much): advertise crosshair, not default.
                Some(ame_ui::CursorIcon::Crosshair)
            }
            _ => None,
        }
    }

    /// Declares the arrange/piano elements as screen-reader regions,
    /// using the landed canvas accessibility API (bounds are slot-local,
    /// matching pointer coordinates).
    fn canvas_accessibility_items(&self, canvas_id: &str) -> Vec<CanvasAccessibilityItem> {
        // Nothing to announce mid-hydration: the overlay covers the
        // workspace and the mirrored track/note state is in flight.
        if self.project_transition_active() {
            return Vec::new();
        }
        const MAX_ITEMS: usize = 512;
        match canvas_id {
            "notation" => Vec::new(),
            "arrange" => {
                let geometry = self.arrange_geometry;
                let tracks = visible_arrange_tracks(self.tracks.get());
                let selected = self.selected_clip.get();
                let mut items = Vec::new();
                for (index, track) in tracks.iter().enumerate() {
                    let top = geometry.y_for_lane(index);
                    items.push(CanvasAccessibilityItem {
                        tooltip: None,
                        action: None,
                        label: track.name.clone(),
                        role: CanvasItemRole::Label,
                        x: 0.0,
                        y: top,
                        width: geometry.header_width,
                        height: geometry.lane_height,
                        value: Some(format!("{} · {} clips", track.kind, track.clips.len())),
                        selected: None,
                    });
                    let mixed = track.has_mixed_clips();
                    for clip in &track.clips {
                        if items.len() >= MAX_ITEMS {
                            return items;
                        }
                        let start = geometry.x_for_beat(clip.start_beat);
                        let width = (clip.length_beats * geometry.px_per_beat).max(4.0) - 2.0;
                        let (clip_top, clip_lane_height) =
                            geometry.clip_lane(index, mixed, clip.midi);
                        let height = (clip_lane_height - 4.0).clamp(2.0, 42.0);
                        let y = clip_top + (clip_lane_height - height) / 2.0;
                        items.push(CanvasAccessibilityItem {
                            tooltip: None,
                            action: None,
                            label: if clip.midi {
                                "MIDI clip".to_owned()
                            } else {
                                clip.name.clone()
                            },
                            role: CanvasItemRole::Button,
                            x: start,
                            y,
                            width,
                            height,
                            value: None,
                            selected: Some(selected == Some((track.id, clip.id))),
                        });
                    }
                }
                items
            }
            "eq_dock" => {
                use crate::ameui::shell::draw_eq::{
                    eq_dock_parameters, EqDockGeometry, EqDockTarget,
                };
                use hirari_core_bridge::parametric_eq as eq_params;
                let track_id = self
                    .selected_clip
                    .get()
                    .map(|(track_id, _)| track_id)
                    .unwrap_or_else(|| self.piano_track.get());
                let tracks = self.tracks.get();
                let Some((_, parameters)) =
                    eq_dock_parameters(self.core.as_ref(), &tracks, track_id)
                else {
                    return Vec::new();
                };
                let Some((_, _, width, height)) = self.eq_dock_bounds else {
                    return Vec::new();
                };
                let _ = (width, height);
                let geometry = EqDockGeometry::local(f64::from(width), f64::from(height));
                let describe = |frequency: f32, gain: f32| {
                    format!(
                        "{} Hz {:+.1} dB",
                        if frequency >= 1_000.0 {
                            format!("{:.1}k", frequency / 1_000.0)
                        } else {
                            format!("{frequency:.0}")
                        },
                        gain
                    )
                };
                let dragged = self.eq_dock_drag.map(|drag| drag.target);
                let mut items = Vec::new();
                for (band, (x, y)) in geometry.band_nodes(&parameters).iter().enumerate() {
                    let base = 2 + band * 4;
                    let frequency =
                        eq_params::from_normalized_parameter(base + 1, parameters[base + 1])
                            .unwrap_or(100.0);
                    let gain = eq_params::from_normalized_parameter(base + 2, parameters[base + 2])
                        .unwrap_or(0.0);
                    items.push(CanvasAccessibilityItem {
                        tooltip: None,
                        action: None,
                        label: format!("EQ band {} {}", band + 1, describe(frequency, gain)),
                        role: CanvasItemRole::Button,
                        x: *x as f32 - 9.0,
                        y: *y as f32 - 9.0,
                        width: 18.0,
                        height: 18.0,
                        value: None,
                        selected: Some(dragged == Some(EqDockTarget::Band(band as u8))),
                    });
                }
                for (target, enabled_id, freq_id, label) in [
                    (
                        EqDockTarget::HighPass,
                        eq_params::ID_HPF_ENABLED,
                        eq_params::ID_HPF_FREQ,
                        "EQ high-pass handle",
                    ),
                    (
                        EqDockTarget::LowPass,
                        eq_params::ID_LPF_ENABLED,
                        eq_params::ID_LPF_FREQ,
                        "EQ low-pass handle",
                    ),
                ] {
                    let enabled = parameters[enabled_id] >= 0.5;
                    let frequency =
                        eq_params::from_normalized_parameter(freq_id, parameters[freq_id])
                            .unwrap_or(1_000.0);
                    let x = geometry.x_at_freq(frequency);
                    let y = geometry.y_at_gain(if enabled { -3.0 } else { 0.0 });
                    items.push(CanvasAccessibilityItem {
                        tooltip: None,
                        action: None,
                        label: format!(
                            "{label} {}{}",
                            describe(frequency, 0.0),
                            if enabled { "" } else { " (inactive)" }
                        ),
                        role: CanvasItemRole::Button,
                        x: x as f32 - 9.0,
                        y: y as f32 - 9.0,
                        width: 18.0,
                        height: 18.0,
                        value: None,
                        selected: Some(dragged == Some(target)),
                    });
                }
                items.truncate(MAX_ITEMS);
                items
            }
            "piano" => {
                let geometry = self.piano_geometry;
                let track_id = self.piano_track.get();
                let selected = self.selected_note.get();
                let notes = self.piano_notes.get();
                let visible_notes: Vec<PianoNote> = notes
                    .iter()
                    .filter(|note| note.track_id == track_id)
                    .cloned()
                    .collect();
                let mut items: Vec<CanvasAccessibilityItem> = visible_notes
                    .iter()
                    .take(MAX_ITEMS)
                    .map(|note| CanvasAccessibilityItem {
                        tooltip: None,
                        action: None,
                        label: format!(
                            "Note {} velocity {}",
                            midi_pitch_label(note.pitch),
                            note.velocity
                        ),
                        role: CanvasItemRole::Button,
                        x: geometry.x_for_beat(note.start_beat),
                        y: geometry.y_for_pitch(note.pitch),
                        width: (note.length_beats * geometry.px_per_beat).max(2.0),
                        height: geometry.px_per_pitch.max(1.0),
                        value: None,
                        selected: Some(
                            notes
                                .iter()
                                .position(|probe| {
                                    probe.track_id == track_id
                                        && probe.start_beat == note.start_beat
                                        && probe.pitch == note.pitch
                                })
                                .map(|index| selected == Some(index))
                                .unwrap_or(false),
                        ),
                    })
                    .collect();
                // The velocity lane participates too: one controller bar per
                // note with its velocity exposed as the label.
                if self.piano_canvas_height > 0.0 {
                    for note in &visible_notes {
                        let x = f64::from(velocity_bar_x(&geometry, note));
                        if x < 0.0 {
                            continue;
                        }
                        let bar_top = lane_y_for_velocity(self.piano_canvas_height, note.velocity);
                        let bar_height = self.piano_canvas_height - bar_top;
                        items.push(CanvasAccessibilityItem {
                            tooltip: None,
                            action: None,
                            label: format!("Velocity bar {}", note.velocity),
                            role: CanvasItemRole::Button,
                            x: x as f32,
                            y: bar_top,
                            width: 4.0,
                            height: bar_height,
                            value: None,
                            selected: None,
                        });
                    }
                }
                items
            }
            _ => Vec::new(),
        }
    }

    /// Non-destructive scene revision (#111): the renderer compares the
    /// returned value against the last drawn revision, so this `&self`
    /// query must never consume snapshot state. The seen-snapshot
    /// comparison that used to live here now runs at poll time
    /// (`refresh_canvas_scene_revisions`) and bumps the arrange/piano
    /// revision cells. Waveform/spectrum ride the shared plot-frame
    /// revision; notation draws only the piano track, its measures
    /// and its notes (no playhead), so it shares the piano revision —
    /// folded with the notation window state (see
    /// `notation_scene_revision`) so a header scroll/zoom repaints
    /// even while paused, when no snapshot diff would bump it. The
    /// piano canvas folds its own window state the same way (see
    /// `piano_scene_revision` in `draw_piano.rs`) so its header
    /// scroll/zoom/follow presses repaint while paused too.
    /// During a project transition
    /// there is no settled revision (`None` → the dirty fallback).
    fn canvas_scene_revision(&self, canvas_id: &str) -> Option<u64> {
        if self.project_transition_active() {
            return None;
        }
        match canvas_id {
            "waveform" | "spectrum" => Some(self.plots.snapshot().revision),
            "arrange" => Some(self.arrange_scene_revision.get()),
            "piano" => Some(crate::ameui::shell::draw_piano::piano_scene_revision(
                self.piano_scene_revision.get(),
            )),
            "notation" => Some(crate::ameui::shell::draw_notation::notation_scene_revision(
                self.piano_scene_revision.get(),
            )),
            _ => None,
        }
    }

    /// Fallback dirty query for canvases without a scene revision. The
    /// renderer only consults this when `canvas_scene_revision` returns
    /// `None` (its `Some` arm compares revisions instead), so canvases
    /// with a revision report clean here and revision-less canvases
    /// stay always-dirty, as before.
    fn canvas_scene_dirty(&self, canvas_id: &str) -> bool {
        if self.project_transition_active() {
            return true;
        }
        self.canvas_scene_revision(canvas_id).is_none()
    }

    /// Right-click menu for the arrangement canvas. The framework
    /// offers a Secondary press to `on_canvas_pointer_event` first;
    /// the arrange entry rejects Secondary (see canvas_impl), so this
    /// query is reached. Header hits build the track menu, clip hits
    /// the clip menu, everything else (ruler, empty lanes) is empty.
    /// Rename/color/hide items are omitted on purpose: the core has
    /// `set_track_name` but no UI text-entry path for it exists to
    /// reuse, and there is no track-color setter or hide field at all.
    fn on_canvas_context_menu(
        &mut self,
        canvas_id: &str,
        x: f64,
        y: f64,
    ) -> Vec<ame_ui::view::ContextMenuItem> {
        type Item = ame_ui::view::ContextMenuItem;
        if canvas_id != "arrange"
            || self.project_transition_active()
            || self.freeze_track_name.get().is_some()
            || !x.is_finite()
            || !y.is_finite()
        {
            return Vec::new();
        }
        let geometry = self.arrange_geometry;
        if geometry.lane_height <= 0.0 || (y as f32) < geometry.ruler_height {
            return Vec::new();
        }
        let (x, y) = (x as f32, y as f32);
        let tracks = visible_arrange_tracks(self.tracks.get());
        let locked = self.arrange_locked.get();
        let strip_clipboard_empty = self.strip_settings_clipboard.get().is_none();
        let frozen = |track_id: u32| {
            self.core
                .as_ref()
                .is_some_and(|core| core.is_track_frozen(track_id))
        };
        let freezable =
            |kind: &str| matches!(kind.trim(), "Audio" | "Vocal" | "Midi" | "Instrument");
        // Track header lane: left of the clip area, below the ruler.
        if x < geometry.header_width {
            let lane = ((y - geometry.ruler_height) / geometry.lane_height).floor() as usize;
            let Some(track) = tracks.get(lane) else {
                return Vec::new();
            };
            self.piano_track.set(track.id);
            let track_id = track.id;
            let mut items = Vec::new();
            if freezable(&track.kind) {
                let is_frozen = frozen(track_id);
                items.push(
                    Item::new(
                        format!("inspector.freeze.{track_id}"),
                        if is_frozen {
                            "Unfreeze track"
                        } else {
                            "Freeze track"
                        },
                    )
                    .checked(is_frozen),
                );
            }
            items
                .push(Item::new(format!("ctx.track.mute.{track_id}"), "Mute").checked(track.muted));
            items.push(Item::new(format!("ctx.track.solo.{track_id}"), "Solo").checked(track.solo));
            if matches!(track.kind.trim(), "Audio" | "Vocal") {
                items.push(
                    Item::new(format!("ctx.track.arm.{track_id}"), "Arm recording")
                        .checked(track.record_armed),
                );
            }
            // Strip-settings clipboard: copy is read-only (never locked
            // out); the pastes apply the copied chain + strip to this
            // track, or to every track except the copied source, as one
            // undo step with kind mismatches refused by name. No
            // Ctrl+C/V binding: those keys already own the clip/note
            // clipboards in ARRANGE/MIDI.
            items.push(Item::new(
                format!("ctx.track.strip_copy.{track_id}"),
                "Copy Strip Settings",
            ));
            items.push(
                Item::new(
                    format!("ctx.track.strip_paste.{track_id}"),
                    "Paste Strip Settings",
                )
                .disabled(locked || strip_clipboard_empty),
            );
            items.push(
                Item::new(
                    format!("ctx.track.strip_paste_all.{track_id}"),
                    "Paste Strip Settings to All Other Tracks",
                )
                .disabled(locked || strip_clipboard_empty),
            );
            items.push(
                Item::new(format!("ctx.track.rename.{track_id}"), "Rename track").disabled(locked),
            );
            let (can_move_up, can_move_down) = self.tracks.with(|tracks| {
                tracks
                    .iter()
                    .position(|candidate| candidate.id == track_id)
                    .map(|index| (index > 0, index + 1 < tracks.len()))
                    .unwrap_or((false, false))
            });
            items.push(
                Item::new(format!("ctx.track.move_up.{track_id}"), "Move track up")
                    .disabled(locked || !can_move_up),
            );
            items.push(
                Item::new(format!("ctx.track.move_down.{track_id}"), "Move track down")
                    .disabled(locked || !can_move_down),
            );
            for (label, color) in crate::ui_shared::arrange_model::TRACK_COLOR_PALETTE {
                items.push(
                    Item::new(
                        format!("ctx.track.color.{track_id}.{color:06x}"),
                        format!("Color: {label}"),
                    )
                    .disabled(locked)
                    .checked(
                        track.visual_color
                            == Some(crate::ui_shared::arrange_model::packed_track_color(color)),
                    ),
                );
            }
            // No "Default" color item: the Core setter has no clear
            // operation (color 0 is valid black, not a sentinel), so
            // palette-by-index cannot be restored via the bridge yet.
            items.push(
                Item::new(
                    format!("ctx.track.hide.{track_id}"),
                    if track.hidden {
                        "Show track"
                    } else {
                        "Hide track"
                    },
                )
                .disabled(locked)
                .checked(track.hidden),
            );
            items.push(Item::separator());
            items.push(
                Item::new(format!("ctx.track.duplicate.{track_id}"), "Duplicate track")
                    .disabled(locked),
            );
            items.push(
                Item::new(format!("ctx.track.delete.{track_id}"), "Delete track").disabled(locked),
            );
            return items;
        }
        // Clip area: empty lane space gets no menu.
        let Some((track_id, clip_id)) = clip_at(&tracks, &geometry, x, y) else {
            return Vec::new();
        };
        let Some(track) = tracks.iter().find(|track| track.id == track_id) else {
            return Vec::new();
        };
        let Some(clip) = track.clips.iter().find(|clip| clip.id == clip_id) else {
            return Vec::new();
        };
        // Mirror a plain left-click selection so the inspector and the
        // delete arm below agree on the target.
        self.selected_clips.set(Vec::new());
        self.selected_clip.set(Some((track_id, clip_id)));
        self.selected_midi_onsets.set(clip.midi_onsets);
        self.piano_track.set(track_id);
        let beat_milli = (f64::from(geometry.beat_for_x(x).max(0.0)) * 1000.0).round() as i64;
        let split_disabled = locked || clip.locked || clip.midi || clip_id <= 0;
        let delete_disabled = locked || clip.locked || (clip_id <= 0 && clip.midi_onsets.is_none());
        let mut items = vec![
            Item::new(
                format!("ctx.clip.split.{track_id}.{clip_id}.{beat_milli}"),
                "Split at click beat",
            )
            .disabled(split_disabled),
            Item::separator(),
            Item::new(format!("ctx.clip.copy.{track_id}.{clip_id}"), "Copy clip")
                .disabled(locked || clip.locked),
            Item::new(format!("ctx.clip.cut.{track_id}.{clip_id}"), "Cut clip")
                .disabled(locked || clip.locked),
            Item::new(
                format!("ctx.clip.mute.{track_id}.{clip_id}"),
                if clip.muted {
                    "Unmute clip"
                } else {
                    "Mute clip"
                },
            )
            .checked(clip.muted)
            .disabled(locked),
            Item::new(
                format!("ctx.clip.reverse.{track_id}.{clip_id}"),
                if clip.reverse {
                    "Unreverse clip"
                } else {
                    "Reverse clip"
                },
            )
            .checked(clip.reverse)
            .disabled(locked || clip.locked || clip.midi || clip_id <= 0),
            Item::new(
                format!("ctx.clip.lock.{track_id}.{clip_id}"),
                if clip.locked {
                    "Unlock clip"
                } else {
                    "Lock clip"
                },
            )
            .checked(clip.locked)
            .disabled(locked),
            Item::new(
                format!("ctx.clip.gain_reset.{track_id}.{clip_id}"),
                "Reset clip gain",
            )
            .disabled(locked || clip.locked),
            Item::new(
                format!("ctx.clip.fades_reset.{track_id}.{clip_id}"),
                "Reset clip fades",
            )
            .disabled(locked || clip.locked || clip.midi || clip_id <= 0),
            Item::new(
                format!("ctx.clip.loop_cycle.{track_id}.{clip_id}"),
                "Cycle clip loop",
            )
            .disabled(locked || clip.locked || clip.midi || clip_id <= 0),
            Item::new(
                format!("ctx.clip.fill_cycle.{track_id}.{clip_id}"),
                "Fill cycle with clip",
            )
            .disabled(locked || clip.locked || clip.midi || clip_id <= 0),
            Item::new(
                format!("ctx.clip.ripple_delete.{track_id}.{clip_id}"),
                "Ripple delete clip",
            )
            .disabled(locked || clip.locked || clip.midi || clip_id <= 0),
            Item::new(
                format!("ctx.clip.fade_in_shape.{track_id}.{clip_id}"),
                "Cycle fade in shape",
            )
            .disabled(locked || clip.locked || clip.midi || clip_id <= 0),
            Item::new(
                format!("ctx.clip.fade_out_shape.{track_id}.{clip_id}"),
                "Cycle fade out shape",
            )
            .disabled(locked || clip.locked || clip.midi || clip_id <= 0),
            Item::new(
                format!("ctx.clip.pitch_up.{track_id}.{clip_id}"),
                "Raise clip pitch +1",
            )
            .disabled(locked || clip.locked || clip.midi || clip_id <= 0),
            Item::new(
                format!("ctx.clip.pitch_down.{track_id}.{clip_id}"),
                "Lower clip pitch -1",
            )
            .disabled(locked || clip.locked || clip.midi || clip_id <= 0),
            Item::new(
                format!("ctx.clip.pitch_reset.{track_id}.{clip_id}"),
                "Reset clip pitch",
            )
            .disabled(locked || clip.locked || clip.midi || clip_id <= 0),
            Item::new(
                format!("ctx.clip.trim_reset.{track_id}.{clip_id}"),
                "Reset clip trim",
            )
            .disabled(locked || clip.locked || clip.midi || clip_id <= 0),
            Item::new(
                format!("ctx.clip.duplicate.{track_id}.{clip_id}"),
                "Duplicate clip",
            )
            .disabled(locked || clip.locked),
            Item::new(
                format!("ctx.clip.delete.{track_id}.{clip_id}"),
                "Delete clip",
            )
            .disabled(delete_disabled),
        ];
        if freezable(&track.kind) {
            let is_frozen = frozen(track_id);
            items.push(
                Item::new(
                    format!("inspector.freeze.{track_id}"),
                    if is_frozen {
                        "Unfreeze track"
                    } else {
                        "Freeze track"
                    },
                )
                .checked(is_frozen),
            );
        }
        items
    }

    fn on_canvas_pointer_event(&mut self, canvas_id: &str, event: CanvasPointerEvent) -> bool {
        if self.project_transition_active() {
            return false;
        }
        if self.freeze_track_name.get().is_some() {
            return false;
        }
        self.canvas_pointer_event_impl(canvas_id, event)
    }

    fn canvas_move_coalescing_ms(&self) -> Option<f64> {
        // A held preview must paint even when the pointer moves just once.
        if self.move_clip.is_some()
            || self.clip_fade_drag.is_some()
            || self.clip_gain_drag.is_some()
            // Hitpoint drags paint a live working set each move
            // (local only, no core write until release).
            || self
                .warp_working
                .as_ref()
                .is_some_and(|drag| drag.hitpoint_mode)
        {
            None
        } else {
            Some(8.0)
        }
    }

    fn draw_canvas(
        &mut self,
        canvas_id: &str,
        scene: &mut vello::Scene,
        bounds: CanvasBounds,
        context: &mut CanvasContext<'_>,
        _viewport: Viewport,
        _tree: &ViewTree,
    ) {
        // While a load worker owns the Core, painting canvases would
        // read mid-hydration mirrors into a scene the overlay covers.
        if self.project_transition_active() {
            return;
        }
        self.draw_canvas_impl(canvas_id, scene, bounds, context, _viewport, _tree)
    }
}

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

#[cfg(test)]
mod canvas_draw_error_tests {
    use super::{canvas_draw_error_status, clear_canvas_draw_error};
    use std::collections::HashMap;

    fn last_by_canvas(entries: &[(&str, &str)]) -> HashMap<String, String> {
        entries
            .iter()
            .map(|(canvas_id, message)| (canvas_id.to_string(), message.to_string()))
            .collect()
    }

    #[test]
    fn first_error_surfaces_formatted() {
        let mut last = HashMap::new();
        assert_eq!(
            canvas_draw_error_status(&mut last, "waveform", "boom").as_deref(),
            Some("Canvas waveform error: boom")
        );
        assert_eq!(
            last.get("waveform").map(String::as_str),
            Some("Canvas waveform error: boom")
        );
    }

    #[test]
    fn repeat_of_same_error_is_deduped() {
        let mut last = last_by_canvas(&[("waveform", "Canvas waveform error: boom")]);
        assert_eq!(
            canvas_draw_error_status(&mut last, "waveform", "boom"),
            None
        );
    }

    #[test]
    fn distinct_error_or_canvas_surfaces_again() {
        let mut last = last_by_canvas(&[("waveform", "Canvas waveform error: boom")]);
        assert_eq!(
            canvas_draw_error_status(&mut last, "waveform", "bang").as_deref(),
            Some("Canvas waveform error: bang")
        );

        let mut last = last_by_canvas(&[("waveform", "Canvas waveform error: boom")]);
        assert_eq!(
            canvas_draw_error_status(&mut last, "spectrum", "boom").as_deref(),
            Some("Canvas spectrum error: boom")
        );
        // The spectrum surfacing is recorded under its own canvas and
        // leaves the waveform entry intact (still deduped).
        assert_eq!(
            canvas_draw_error_status(&mut last, "waveform", "boom"),
            None
        );
    }

    #[test]
    fn cleared_last_error_surfaces_again() {
        // A successful upload clears that canvas's stored error: the
        // same failure after recovery is a new surfacing.
        let mut last = last_by_canvas(&[("waveform", "Canvas waveform error: boom")]);
        clear_canvas_draw_error(&mut last, "waveform");
        assert_eq!(
            canvas_draw_error_status(&mut last, "waveform", "boom").as_deref(),
            Some("Canvas waveform error: boom")
        );
    }

    #[test]
    fn success_on_one_canvas_does_not_clear_another_canvas_dedupe() {
        // Round-11 B1 sequence: fail(video) → fail(spectrum) →
        // success(spectrum) → fail(video). The spectrum success must
        // clear ONLY the spectrum entry, so the repeated video
        // failure stays deduped instead of re-surfacing every cycle.
        let mut last = HashMap::new();
        assert_eq!(
            canvas_draw_error_status(&mut last, "video", "boom").as_deref(),
            Some("Canvas video error: boom")
        );
        assert_eq!(
            canvas_draw_error_status(&mut last, "spectrum", "bang").as_deref(),
            Some("Canvas spectrum error: bang")
        );
        clear_canvas_draw_error(&mut last, "spectrum");
        assert_eq!(canvas_draw_error_status(&mut last, "video", "boom"), None);
        // The spectrum recurrence after its own success does surface.
        assert_eq!(
            canvas_draw_error_status(&mut last, "spectrum", "bang").as_deref(),
            Some("Canvas spectrum error: bang")
        );
        assert_eq!(
            last.get("video").map(String::as_str),
            Some("Canvas video error: boom")
        );
    }

    #[test]
    fn success_on_same_canvas_rearms_its_error() {
        // Round-11 B1 sequence: success(video) → fail(video) MUST
        // surface, and the same failure dedupes again afterwards.
        let mut last = HashMap::new();
        assert!(canvas_draw_error_status(&mut last, "video", "boom").is_some());
        clear_canvas_draw_error(&mut last, "video");
        assert_eq!(
            canvas_draw_error_status(&mut last, "video", "boom").as_deref(),
            Some("Canvas video error: boom")
        );
        assert_eq!(canvas_draw_error_status(&mut last, "video", "boom"), None);
    }
}

#[cfg(test)]
mod keyboard_shortcut_tests {
    use super::*;
    use std::rc::Rc;

    fn press(app: &mut HirariAmeApp, key: &str, modifiers: KeyModifiers) -> bool {
        <HirariAmeApp as ame_ui::app::App>::on_shortcut(app, key, modifiers)
    }

    fn ctrl() -> KeyModifiers {
        KeyModifiers {
            control: true,
            ..Default::default()
        }
    }

    /// App on the MIDI screen with one track holding `pitches` at
    /// beats 0, 1, 2, ...; returns the app, its engine and the track.
    fn app_with_notes(pitches: &[u8]) -> (HirariAmeApp, Rc<HirariCore>, u32) {
        let context = StateContext::default();
        let app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let duration = core.beats_to_samples(0.5);
        for (index, pitch) in pitches.iter().enumerate() {
            core.set_midi_note(
                track,
                *pitch,
                100,
                core.beats_to_samples(index as f64),
                duration,
            );
        }
        // Leak the context so the app's states outlive this helper;
        // the states are reference-counted cells, so this is the same
        // lifetime the harness tests get from their local context.
        std::mem::forget(context);
        app.workspace_screen.set("MIDI".to_owned());
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        assert_eq!(app.piano_notes.get().len(), pitches.len());
        (app, core, track)
    }

    fn note_index(app: &HirariAmeApp, pitch: u8) -> usize {
        app.piano_notes
            .get()
            .iter()
            .position(|note| note.pitch == pitch)
            .expect("seeded note must be mirrored")
    }

    fn engine_pitches(core: &HirariCore) -> Vec<u8> {
        let mut pitches: Vec<u8> = parse_midi_notes(&core.midi_notes_json(), |samples| {
            core.samples_to_beats(samples)
        })
        .into_iter()
        .map(|note| note.pitch)
        .collect();
        pitches.sort_unstable();
        pitches
    }

    fn alt() -> KeyModifiers {
        KeyModifiers {
            alt: true,
            ..Default::default()
        }
    }

    fn engine_length_by_pitch(core: &HirariCore, pitch: u8) -> f32 {
        parse_midi_notes(&core.midi_notes_json(), |samples| {
            core.samples_to_beats(samples)
        })
        .into_iter()
        .find(|note| note.pitch == pitch)
        .expect("seeded note must exist in the engine")
        .length_beats
    }

    fn assert_length(core: &HirariCore, pitch: u8, expected: f32) {
        let actual = engine_length_by_pitch(core, pitch);
        assert!(
            (actual - expected).abs() < 0.001,
            "pitch {pitch} length must be {expected} beats, got {actual}"
        );
    }

    #[test]
    fn tool_keys_set_arrange_tool_and_auto_mode() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());

        assert!(press(&mut app, "6", KeyModifiers::default()));
        assert_eq!(app.arrange_tool.get(), 5);
        assert!(app.auto_mode.get());

        assert!(press(&mut app, "1", KeyModifiers::default()));
        assert_eq!(app.arrange_tool.get(), 0);
        assert!(!app.auto_mode.get());

        assert!(press(&mut app, "9", KeyModifiers::default()));
        assert_eq!(app.arrange_tool.get(), 8);
        assert!(!app.auto_mode.get());

        // Ctrl+digit is not a tool key: the control guard refuses it.
        assert!(!press(&mut app, "2", ctrl()));
        assert_eq!(app.arrange_tool.get(), 8);
    }

    #[test]
    fn piano_delete_removes_selected_notes_and_respects_lock() {
        let (mut app, core, _track) = app_with_notes(&[60, 64, 72]);
        let primary = note_index(&app, 64);
        let extra = note_index(&app, 72);
        app.selected_note.set(Some(primary));
        app.selected_notes.set(vec![extra]);

        // Locked: refused on the feedback line, notes untouched.
        app.arrange_locked.set(true);
        assert!(press(&mut app, "Named(Delete)", KeyModifiers::default()));
        assert_eq!(engine_pitches(&core), vec![60, 64, 72]);
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Arrange is locked")
        );

        app.arrange_locked.set(false);
        assert!(press(&mut app, "Named(Backspace)", KeyModifiers::default()));
        assert_eq!(engine_pitches(&core), vec![60]);
        assert_eq!(app.selected_note.get(), None);
        assert!(app.selected_notes.get().is_empty());
    }

    #[test]
    fn ctrl_a_selects_all_notes_then_all_clips() {
        let (mut app, core, _track) = app_with_notes(&[60, 64, 72]);

        assert!(press(&mut app, "a", ctrl()));
        assert_eq!(app.selected_notes.get(), vec![0, 1, 2]);

        app.workspace_screen.set("ARRANGE".to_owned());
        app.refresh_arrange_state(&core);
        let total_clips: usize = app.tracks.get().iter().map(|track| track.clips.len()).sum();
        assert!(total_clips > 0);
        assert!(press(&mut app, "a", ctrl()));
        assert_eq!(app.selected_clips.get().len(), total_clips);
    }

    #[test]
    fn up_down_transpose_selected_note_by_semitone_and_octave() {
        let (mut app, core, _track) = app_with_notes(&[60, 64]);
        let index = note_index(&app, 60);
        app.selected_note.set(Some(index));

        assert!(press(&mut app, "Named(Up)", KeyModifiers::default()));
        assert_eq!(engine_pitches(&core), vec![61, 64]);

        let shift_up = KeyModifiers {
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "Named(Up)", shift_up));
        assert_eq!(engine_pitches(&core), vec![64, 73]);

        assert!(press(&mut app, "Named(Down)", KeyModifiers::default()));
        assert_eq!(engine_pitches(&core), vec![64, 72]);
    }

    #[test]
    fn ctrl_shift_arrows_nudge_selected_notes_by_a_snap_step() {
        let (mut app, _core, _track) = app_with_notes(&[60, 64]);
        app.arrange_snap_division.set(16.0);
        app.selected_note.set(Some(0));
        app.selected_notes.set(vec![0, 1]);
        let ctrl_shift = KeyModifiers {
            control: true,
            shift: true,
            ..Default::default()
        };
        let starts_before: Vec<f32> = app
            .piano_notes
            .get()
            .iter()
            .map(|note| note.start_beat)
            .collect();
        assert!(press(&mut app, "Named(Right)", ctrl_shift));
        let starts_after: Vec<f32> = app
            .piano_notes
            .get()
            .iter()
            .map(|note| note.start_beat)
            .collect();
        assert_eq!(app.status.get(), "2 NOTES NUDGED +0.25 BEATS");
        assert!(
            (starts_after[0] - (starts_before[0] + 0.25)).abs() < 0.001
                && (starts_after[1] - (starts_before[1] + 0.25)).abs() < 0.001,
            "both selected notes move one 16th right: {starts_before:?} -> {starts_after:?}"
        );
        assert!(press(&mut app, "Named(Left)", ctrl_shift));
        let starts_back: Vec<f32> = app
            .piano_notes
            .get()
            .iter()
            .map(|note| note.start_beat)
            .collect();
        assert!(
            (starts_back[0] - starts_before[0]).abs() < 0.001
                && (starts_back[1] - starts_before[1]).abs() < 0.001,
            "left nudge returns to the original starts"
        );
    }

    #[test]
    fn ctrl_e_splits_selected_notes_at_playhead() {
        let (mut app, core, track) = app_with_notes(&[60]);
        app.selected_note.set(Some(0));
        app.playhead_beats.set(0.25);
        let ctrl = KeyModifiers {
            control: true,
            ..Default::default()
        };
        assert!(press(&mut app, "e", ctrl));
        let notes = parse_midi_notes(&core.midi_notes_json(), |samples| {
            core.samples_to_beats(samples)
        })
        .into_iter()
        .filter(|note| note.track_id == track)
        .count();
        assert_eq!(notes, 2, "Ctrl+E splits the selected note into two halves");
        assert!(app.status.get().starts_with("NOTE SPLIT AT 0.25 BEATS"));
        assert_eq!(app.piano_notes.get().len(), 2);
    }

    #[test]
    fn j_extends_selected_notes_to_the_next_same_pitch_note() {
        let (mut app, _core, _track) = app_with_notes(&[60, 60]);
        app.selected_note.set(Some(0));
        let before = app.piano_notes.get()[0].length_beats;
        assert!(press(&mut app, "j", KeyModifiers::default()));
        assert_eq!(app.status.get(), "LEGATO APPLIED");
        let after = app.piano_notes.get()[0].length_beats;
        assert!(
            after > before + 0.4,
            "legato extends the first note to the next same-pitch onset: {before} -> {after}"
        );
    }

    #[test]
    fn ctrl_alt_arrows_select_adjacent_notes() {
        let (mut app, _core, _track) = app_with_notes(&[60, 64, 67]);
        app.selected_note.set(None);
        let ctrl_alt = KeyModifiers {
            control: true,
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "Named(Right)", ctrl_alt));
        let first = app.selected_note.get().expect("first note selected");
        assert_eq!(app.piano_notes.get()[first].pitch, 60);
        assert!(
            app.status.get().starts_with("NOTE SELECTED"),
            "note selection reports the note: {}",
            app.status.get()
        );
        assert!(press(&mut app, "Named(Right)", ctrl_alt));
        let second = app.selected_note.get().expect("second note selected");
        assert_eq!(app.piano_notes.get()[second].pitch, 64);
        assert!(app.selected_notes.get().is_empty());
        assert!(press(&mut app, "Named(Left)", ctrl_alt));
        assert_eq!(app.selected_note.get(), Some(first));
    }

    #[test]
    fn ctrl_alt_l_cycles_the_midi_controller_lane() {
        use crate::ameui::shell::draw_piano::{
            piano_controller_lane, set_piano_controller_lane, PianoControllerLane,
        };
        let (mut app, _core, _track) = app_with_notes(&[60]);
        set_piano_controller_lane(PianoControllerLane::Velocity);
        let ctrl_alt = KeyModifiers {
            control: true,
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "l", ctrl_alt));
        assert_eq!(piano_controller_lane(), PianoControllerLane::PitchBend);
        assert_eq!(app.status.get(), "CONTROLLER LANE PITCHBEND");
        assert!(press(&mut app, "l", ctrl_alt));
        assert_eq!(piano_controller_lane(), PianoControllerLane::Mod);
        assert!(press(&mut app, "l", ctrl_alt));
        assert_eq!(piano_controller_lane(), PianoControllerLane::Expression);
        assert!(press(&mut app, "l", ctrl_alt));
        assert_eq!(piano_controller_lane(), PianoControllerLane::NoteExpression);
        assert!(press(&mut app, "l", ctrl_alt));
        assert_eq!(piano_controller_lane(), PianoControllerLane::Velocity);
        assert_eq!(app.status.get(), "CONTROLLER LANE VELOCITY");
    }

    #[test]
    fn ctrl_shift_up_down_adjusts_velocity_in_tens() {
        let (mut app, _core, _track) = app_with_notes(&[60]);
        app.selected_note.set(Some(0));
        let ctrl_shift = KeyModifiers {
            control: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "Named(Up)", ctrl_shift));
        assert_eq!(app.piano_notes.get()[0].velocity, 110);
        assert_eq!(app.status.get(), "NOTE VELOCITY 110");
        assert!(press(&mut app, "Named(Down)", ctrl_shift));
        assert_eq!(app.piano_notes.get()[0].velocity, 100);
        assert_eq!(app.status.get(), "NOTE VELOCITY 100");
    }

    #[test]
    fn shift_q_quantizes_every_selected_note_start() {
        let (mut app, _core, _track) = app_with_notes(&[60, 64]);
        app.arrange_snap_division.set(16.0);
        let mut notes = app.piano_notes.get();
        notes[0].start_beat = 0.13;
        notes[1].start_beat = 1.13;
        app.piano_notes.set(notes);
        app.selected_note.set(Some(0));
        app.selected_notes.set(vec![1]);
        let shift = KeyModifiers {
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "q", shift));
        assert_eq!(app.status.get(), "2 NOTES QUANTIZED");
        let starts: Vec<f32> = app
            .piano_notes
            .get()
            .iter()
            .map(|note| note.start_beat)
            .collect();
        assert!(
            (starts[0] - 0.25).abs() < 0.001 && (starts[1] - 1.25).abs() < 0.001,
            "both selected note starts snap to the 16th grid: {starts:?}"
        );
        assert!(app.selected_note.get().is_some());
        assert_eq!(app.selected_notes.get().len(), 1);
    }

    #[test]
    fn ctrl_shift_q_quantizes_note_ends() {
        let (mut app, _core, _track) = app_with_notes(&[60]);
        app.arrange_snap_division.set(16.0);
        let mut notes = app.piano_notes.get();
        notes[0].length_beats = 0.6;
        app.piano_notes.set(notes);
        app.selected_note.set(Some(0));
        let ctrl_shift = KeyModifiers {
            control: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "q", ctrl_shift));
        assert_eq!(app.status.get(), "NOTE END QUANTIZED");
        let length = app.piano_notes.get()[0].length_beats;
        assert!(
            (length - 0.5).abs() < 0.001,
            "0.6-beat end snaps to the 16th grid at 0.5: {length}"
        );
    }

    #[test]
    fn ctrl_alt_a_selects_only_the_current_track_content() {
        let (mut app, core, track_a) = app_with_notes(&[60, 64]);
        let track_b = core.add_midi_track();
        assert_ne!(track_b, 0);
        core.set_midi_note(
            track_b,
            67,
            100,
            core.beats_to_samples(0.0),
            core.beats_to_samples(1.0),
        );
        app.refresh_arrange_state(&core);
        app.piano_track.set(track_a);
        let ctrl_alt = KeyModifiers {
            control: true,
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "a", ctrl_alt));
        assert_eq!(app.status.get(), "2 NOTES SELECTED");
        assert!(
            app.selected_notes
                .get()
                .iter()
                .all(|index| app.piano_notes.get()[*index].track_id == track_a),
            "Ctrl+Alt+A selects only notes on the current track"
        );
        app.workspace_screen.set("ARRANGE".to_owned());
        app.selected_clip.set(None);
        app.selected_clips.set(Vec::new());
        assert!(press(&mut app, "a", ctrl_alt));
        assert!(
            app.selected_clips
                .get()
                .iter()
                .all(|(track_id, _)| *track_id == track_a),
            "Ctrl+Alt+A selects only clips on the selected track: {:?}",
            app.selected_clips.get()
        );
        assert!(app
            .selected_clip
            .get()
            .is_none_or(|(track_id, _)| track_id == track_a));
    }

    #[test]
    fn ctrl_alt_shift_arrows_extend_note_selection() {
        let (mut app, _core, _track) = app_with_notes(&[60, 64, 67]);
        app.selected_note.set(Some(0));
        app.selected_notes.set(Vec::new());
        let extend = KeyModifiers {
            control: true,
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "Named(Right)", extend));
        let second = app.selected_note.get().expect("primary moved");
        assert_eq!(app.piano_notes.get()[second].pitch, 64);
        assert_eq!(app.selected_notes.get(), vec![0]);
        assert!(app.status.get().ends_with("2 SELECTED"));
        assert!(press(&mut app, "Named(Right)", extend));
        let third = app.selected_note.get().expect("primary moved again");
        assert_eq!(app.piano_notes.get()[third].pitch, 67);
        assert_eq!(app.selected_notes.get(), vec![0, 1]);
        assert!(app.status.get().ends_with("3 SELECTED"));
    }

    #[test]
    fn alt_shift_arrows_reset_mixer_volume_and_pan() {
        let (mut app, core, track) = app_with_notes(&[60]);
        assert!(core.set_volume(track, 0.5));
        assert!(core.set_pan(track, 0.5));
        app.refresh_arrange_state(&core);
        app.workspace_screen.set("MIXER".to_owned());
        app.piano_track.set(track);
        let alt_shift = KeyModifiers {
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "Named(Up)", alt_shift));
        assert_eq!(app.status.get(), "TRACK VOLUME 1.00");
        assert!(
            app.tracks.with(
                |tracks| tracks
                    .iter()
                    .find(|t| t.id == track)
                    .is_some_and(|t| (t.volume - 1.0).abs() < 1.0e-4)
            ),
            "Alt+Shift+Up resets the selected track volume to unity"
        );
        assert!(press(&mut app, "Named(Left)", alt_shift));
        assert_eq!(app.status.get(), "TRACK PAN +0.00");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .is_some_and(|t| t.pan.abs() < 1.0e-4)),
            "Alt+Shift+Left centers the selected track pan"
        );
    }

    #[test]
    fn escape_clears_midi_selection() {
        let (mut app, _core, _track) = app_with_notes(&[60, 64]);
        app.selected_note.set(Some(0));
        app.selected_notes.set(vec![0, 1]);
        assert!(press(&mut app, "Named(Escape)", KeyModifiers::default()));
        assert_eq!(app.selected_note.get(), None);
        assert!(app.selected_notes.get().is_empty());
        assert_eq!(app.status.get(), "SELECTION CLEARED");
    }

    #[test]
    fn ctrl_alt_shift_l_clears_the_controller_lane() {
        use crate::ameui::shell::draw_piano::{
            piano_controller_lane, set_piano_controller_lane, PianoControllerLane,
        };
        use hirari_core_bridge::project_contracts::{
            ClipControllerEventContract, ClipControllerKind,
        };
        let (mut app, core, track) = app_with_notes(&[60]);
        let lane_before = piano_controller_lane();
        set_piano_controller_lane(PianoControllerLane::Mod);
        let event = ClipControllerEventContract {
            track_id: track,
            region_id: 0,
            kind: ClipControllerKind::Cc { number: 1 },
            sample: core.beats_to_samples(0.0),
            value: 64,
        };
        assert!(core.set_clip_controller_events(
            track,
            0,
            ClipControllerKind::Cc { number: 1 },
            vec![event],
        ));
        let ctrl_alt_shift = KeyModifiers {
            control: true,
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "l", ctrl_alt_shift));
        assert_eq!(app.status.get(), "MOD CC1 CLEARED (not undoable): 0 POINTS");
        assert!(
            core.clip_controller_events_lane(track, 0, ClipControllerKind::Cc { number: 1 })
                .is_empty(),
            "Ctrl+Alt+Shift+L clears the selected controller lane"
        );
        set_piano_controller_lane(lane_before);
    }

    #[test]
    fn ctrl_alt_shift_p_selects_same_pitch_notes() {
        let (mut app, _core, _track) = app_with_notes(&[60, 64, 60]);
        app.selected_note.set(Some(0));
        app.selected_notes.set(Vec::new());
        let ctrl_alt_shift = KeyModifiers {
            control: true,
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "p", ctrl_alt_shift));
        assert_eq!(app.status.get(), "2 NOTES OF PITCH 60 SELECTED");
        assert_eq!(app.selected_notes.get(), vec![0, 2]);
    }

    #[test]
    fn ctrl_alt_shift_c_selects_notes_in_the_cycle() {
        let (mut app, _core, _track) = app_with_notes(&[60, 64, 67]);
        app.cycle_start_beats.set(0.5);
        app.cycle_end_beats.set(2.5);
        let ctrl_alt_shift = KeyModifiers {
            control: true,
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "c", ctrl_alt_shift));
        assert_eq!(app.status.get(), "2 NOTES IN CYCLE");
        assert_eq!(app.selected_notes.get(), vec![1, 2]);
        assert_eq!(app.selected_note.get(), Some(1));
        app.cycle_start_beats.set(0.0);
        app.cycle_end_beats.set(0.0);
        assert!(press(&mut app, "c", ctrl_alt_shift));
        assert_eq!(app.status.get(), "NO CYCLE RANGE");
    }

    #[test]
    fn ctrl_shift_a_selects_notes_from_the_playhead() {
        let (mut app, _core, _track) = app_with_notes(&[60, 64, 67]);
        app.playhead_beats.set(1.5);
        let ctrl_shift = KeyModifiers {
            control: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "a", ctrl_shift));
        assert_eq!(app.status.get(), "1 NOTES SELECTED FROM PLAYHEAD");
        assert_eq!(app.selected_notes.get(), vec![2]);
        app.playhead_beats.set(0.0);
        assert!(press(&mut app, "a", ctrl_shift));
        assert_eq!(app.status.get(), "3 NOTES SELECTED FROM PLAYHEAD");
    }

    #[test]
    fn ctrl_alt_shift_q_cycles_quantize_strength() {
        let (mut app, _core, _track) = app_with_notes(&[60]);
        app.quantize_strength.set(0);
        let ctrl_alt_shift = KeyModifiers {
            control: true,
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "q", ctrl_alt_shift));
        assert_eq!(app.status.get(), "QUANTIZE STRENGTH 75%");
        assert_eq!(app.quantize_strength.get(), 1);
        assert!(press(&mut app, "q", ctrl_alt_shift));
        assert_eq!(app.status.get(), "QUANTIZE STRENGTH 50%");
        assert!(press(&mut app, "q", ctrl_alt_shift));
        assert_eq!(app.status.get(), "QUANTIZE STRENGTH 25%");
        assert!(press(&mut app, "q", ctrl_alt_shift));
        assert_eq!(app.status.get(), "QUANTIZE STRENGTH 100%");
        assert_eq!(app.quantize_strength.get(), 0);
    }

    #[test]
    fn ctrl_alt_shift_arrows_reorder_the_selected_track_with_undo() {
        let (mut app, core, track_a) = app_with_notes(&[60]);
        let track_b = core.add_audio_track();
        let track_c = core.add_audio_track();
        assert_ne!(track_b, 0);
        assert_ne!(track_c, 0);
        app.refresh_arrange_state(&core);
        let order = |app: &HirariAmeApp| -> Vec<u32> {
            app.tracks.get().iter().map(|track| track.id).collect()
        };
        let index = |app: &HirariAmeApp, id: u32| {
            app.tracks
                .get()
                .iter()
                .position(|track| track.id == id)
                .expect("track present")
        };
        let start = order(&app);
        app.piano_track.set(track_b);
        app.workspace_screen.set("ARRANGE".to_owned());
        let ctrl_alt_shift = KeyModifiers {
            control: true,
            alt: true,
            shift: true,
            ..Default::default()
        };
        let moved = index(&app, track_b) - 1;
        assert!(press(&mut app, "Named(Up)", ctrl_alt_shift));
        assert_eq!(app.status.get(), "TRACK MOVED UP");
        assert_eq!(
            index(&app, track_b),
            moved,
            "selected track moved up one slot"
        );
        assert_eq!(
            app.piano_track.get(),
            track_b,
            "selection follows the track id"
        );
        assert_ne!(order(&app), start);
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(order(&app), start, "undo restores the previous track order");
        core.redo();
        app.refresh_arrange_state(&core);
        assert_eq!(index(&app, track_b), moved, "redo reapplies the reorder");
        let before_down = index(&app, track_b);
        assert!(press(&mut app, "Named(Down)", ctrl_alt_shift));
        assert_eq!(app.status.get(), "TRACK MOVED DOWN");
        assert_eq!(index(&app, track_b), before_down + 1);
        app.on_event(&ame_ui::event::AmeEvent::ActionInvoked {
            target: ame_ui::view::ViewId(0),
            action_id: format!("ctx.track.move_up.{track_b}"),
            value: None,
        });
        assert_eq!(app.status.get(), "TRACK MOVED UP");
        assert_eq!(index(&app, track_b), before_down);
        app.on_event(&ame_ui::event::AmeEvent::ActionInvoked {
            target: ame_ui::view::ViewId(0),
            action_id: format!("ctx.track.move_down.{track_b}"),
            value: None,
        });
        assert_eq!(app.status.get(), "TRACK MOVED DOWN");
        assert_eq!(index(&app, track_b), before_down + 1);
        let _ = track_a;
    }

    #[test]
    fn up_down_transposes_every_selected_note() {
        let (mut app, core, _track) = app_with_notes(&[60, 64, 67]);
        app.selected_note.set(Some(0));
        app.selected_notes.set(vec![2]);
        assert!(press(&mut app, "Named(Up)", KeyModifiers::default()));
        assert_eq!(engine_pitches(&core), vec![61, 64, 68]);
        assert_eq!(app.status.get(), "2 NOTES TRANSPOSED +1");
        assert_eq!(app.selected_notes.get().len(), 1);
        assert!(app.selected_note.get().is_some());
        assert!(press(
            &mut app,
            "Named(Up)",
            KeyModifiers {
                shift: true,
                ..Default::default()
            }
        ));
        assert_eq!(engine_pitches(&core), vec![64, 73, 80]);
        assert_eq!(app.status.get(), "2 NOTES TRANSPOSED +12");
    }

    #[test]
    fn shift_i_o_set_the_cycle_locators_at_the_playhead() {
        let (mut app, core, _track) = app_with_notes(&[60]);
        app.workspace_screen.set("ARRANGE".to_owned());
        let shift = KeyModifiers {
            shift: true,
            ..Default::default()
        };
        app.playhead_beats.set(2.0);
        assert!(press(&mut app, "i", shift));
        assert!((app.cycle_start_beats.get() - 2.0).abs() < 0.01);
        assert!((app.cycle_end_beats.get() - 6.0).abs() < 0.01);
        assert_eq!(core.cycle_start_sample(), core.beats_to_samples(2.0));
        assert_eq!(app.status.get(), "CYCLE RANGE 2.00–6.00");
        app.playhead_beats.set(8.0);
        assert!(press(&mut app, "o", shift));
        assert!((app.cycle_start_beats.get() - 2.0).abs() < 0.01);
        assert!((app.cycle_end_beats.get() - 8.0).abs() < 0.01);
        assert_eq!(app.status.get(), "CYCLE RANGE 2.00–8.00");
        assert!(app.loop_enabled.get());
        app.playhead_beats.set(0.5);
        assert!(press(&mut app, "o", shift));
        assert!((app.cycle_start_beats.get() - 0.0).abs() < 0.01);
        assert!((app.cycle_end_beats.get() - 0.5).abs() < 0.01);
        assert_eq!(app.status.get(), "CYCLE RANGE 0.00–0.50");
    }

    fn ctrl_alt_shift_combo() -> KeyModifiers {
        KeyModifiers {
            control: true,
            alt: true,
            shift: true,
            ..Default::default()
        }
    }

    #[test]
    fn ctrl_alt_shift_h_and_w_humanize_and_swing_the_piano_track() {
        let snapshot = |app: &HirariAmeApp| {
            let mut notes: Vec<(u8, f32, u8)> = app
                .piano_notes
                .get()
                .iter()
                .map(|note| (note.pitch, note.start_beat, note.velocity))
                .collect();
            notes.sort_by_key(|(pitch, _, _)| *pitch);
            notes
        };
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        for (index, pitch) in [60u8, 62, 64, 65].into_iter().enumerate() {
            core.set_midi_note(
                track,
                pitch,
                100,
                core.beats_to_samples((4 + index) as f64),
                core.beats_to_samples(0.5),
            );
        }
        app.workspace_screen.set("MIDI".to_owned());
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        let before = snapshot(&app);
        let undo_before = core.undo_depth();
        assert!(press(&mut app, "h", ctrl_alt_shift_combo()));
        assert_eq!(app.status.get(), "HUMANIZED · 5% / 20 VEL");
        assert!(
            core.undo_depth() > undo_before,
            "humanize must be one engine undo step"
        );
        assert_ne!(
            snapshot(&app),
            before,
            "humanize shifts the seeded notes timing and velocity"
        );
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(snapshot(&app), before, "one undo restores the notes");

        let (mut app, core, _track) = app_with_notes(&[60, 62, 64, 65]);
        app.arrange_snap_division.set(4.0);
        assert!(press(&mut app, "w", ctrl_alt_shift_combo()));
        assert_eq!(app.status.get(), "SWUNG · 50% @ 1/4");
        let beat_of = |app: &HirariAmeApp, pitch: u8| {
            app.piano_notes
                .get()
                .iter()
                .find(|note| note.pitch == pitch)
                .map(|note| note.start_beat)
                .expect("seeded note must exist")
        };
        assert!(
            (beat_of(&app, 62) - 1.25).abs() < 0.01,
            "off-beat note 62 swings to beat 1.25 at 50%"
        );
        assert!(
            (beat_of(&app, 64) - 2.0).abs() < 0.01,
            "on-beat note 64 stays on beat 2.0"
        );
        assert!(
            (beat_of(&app, 65) - 3.25).abs() < 0.01,
            "off-beat note 65 swings to beat 3.25 at 50%"
        );
        core.undo();
        app.refresh_arrange_state(&core);
        assert!(
            (beat_of(&app, 62) - 1.0).abs() < 0.01,
            "one undo restores the swung note start"
        );
    }

    #[test]
    fn ctrl_alt_shift_x_clears_selected_note_expression_in_one_undo() {
        use hirari_core_bridge::mpe::{NoteExpressionParameter, NoteExpressionPoint};
        let (mut app, core, track) = app_with_notes(&[60, 64]);
        let start60 = core.beats_to_samples(0.0);
        let start64 = core.beats_to_samples(1.0);
        let len = core.beats_to_samples(0.125);
        for (start, pitch) in [(start60, 60), (start64, 64)] {
            assert!(core.set_midi_note_expression(
                track,
                start,
                pitch,
                NoteExpressionParameter::Pitch,
                vec![
                    NoteExpressionPoint {
                        offset_samples: 0,
                        value: 0.0,
                    },
                    NoteExpressionPoint {
                        offset_samples: len,
                        value: 1.0,
                    },
                ],
            ));
        }
        app.refresh_arrange_state(&core);
        let first = note_index(&app, 60);
        let second = note_index(&app, 64);
        app.selected_note.set(Some(first));
        app.selected_notes.set(vec![second]);
        assert!(press(&mut app, "x", ctrl_alt_shift_combo()));
        assert_eq!(app.status.get(), "2 NOTES NOTE EXPRESSION CLEARED");
        assert_eq!(core.midi_note_expression_json(track, start60, 60), "[]");
        assert_eq!(core.midi_note_expression_json(track, start64, 64), "[]");
        core.undo();
        assert_ne!(
            core.midi_note_expression_json(track, start60, 60),
            "[]",
            "one undo restores the first cleared curve"
        );
        assert_ne!(
            core.midi_note_expression_json(track, start64, 64),
            "[]",
            "one undo restores the second cleared curve too"
        );
        app.selected_note.set(None);
        app.selected_notes.set(Vec::new());
        assert!(press(&mut app, "x", ctrl_alt_shift_combo()));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("No note selected")
        );
    }

    #[test]
    fn ctrl_alt_shift_r_renders_note_expression_to_controller_lanes() {
        use hirari_core_bridge::mpe::{NoteExpressionParameter, NoteExpressionPoint};
        use hirari_core_bridge::project_contracts::ClipControllerKind;
        let (mut app, core, track) = app_with_notes(&[60]);
        let start = core.beats_to_samples(0.0);
        let len = core.beats_to_samples(0.125);
        assert!(core.set_midi_note_expression(
            track,
            start,
            60,
            NoteExpressionParameter::Pitch,
            vec![
                NoteExpressionPoint {
                    offset_samples: 0,
                    value: 0.0,
                },
                NoteExpressionPoint {
                    offset_samples: len,
                    value: 1.0,
                },
            ],
        ));
        app.refresh_arrange_state(&core);
        assert!(press(&mut app, "r", ctrl_alt_shift_combo()));
        assert_eq!(app.status.get(), "NOTE EXPR RENDERED · 2 PTS / 1 LANES");
        assert!(
            core.clip_controller_events_lane(track, 0, ClipControllerKind::PitchBend)
                .len()
                >= 2,
            "rendered pitch curve must land in the pitch-bend lane"
        );
    }

    #[test]
    fn automation_clipboard_select_all_copy_paste_cut_and_clear_shortcuts() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let mut native = Vec::new();
        for (beat, value, curve) in [(0.0, 0.5, 0.0), (2.0, 1.0, 0.0), (4.0, 1.5, 0.0)] {
            native.extend_from_slice(&[core.beats_to_samples(beat) as f64, value, curve]);
        }
        assert!(core.set_automation_data(track, 0, native));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.auto_mode.set(true);
        app.auto_track.set(track);
        app.auto_lane.set(0);
        let ctrl = KeyModifiers {
            control: true,
            ..Default::default()
        };
        let lane_len = |app: &HirariAmeApp| {
            app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .map(|candidate| candidate.volume_automation.len())
                    .unwrap_or(0)
            })
        };
        let lane_beats = |app: &HirariAmeApp| {
            app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|t| t.id == track)
                    .map(|t| {
                        t.volume_automation
                            .iter()
                            .map(|point| point.beat)
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
            })
        };

        assert!(press(&mut app, "a", ctrl));
        assert_eq!(app.status.get(), "3 AUTOMATION POINTS SELECTED");
        assert_eq!(app.auto_point.get(), Some(0));
        assert_eq!(app.auto_points.get(), vec![1, 2]);

        app.auto_point.set(Some(0));
        app.auto_points.set(vec![1]);
        assert!(press(&mut app, "c", ctrl));
        assert_eq!(app.status.get(), "2 AUTOMATION POINTS COPIED");
        app.playhead_beats.set(8.0);
        assert!(press(&mut app, "v", ctrl));
        assert_eq!(app.status.get(), "2 AUTOMATION POINTS PASTED @ 8.00");
        let beats = lane_beats(&app);
        assert_eq!(
            beats.len(),
            5,
            "two pasted points land beside the three originals"
        );
        assert!(beats.iter().any(|beat| (*beat - 8.0).abs() < 0.01));
        assert!(
            beats.iter().any(|beat| (*beat - 10.0).abs() < 0.01),
            "relative offset is preserved when pasting at the playhead"
        );
        assert!(app.auto_point.get().is_some());
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(lane_len(&app), 3, "one undo removes the pasted points");

        app.auto_point.set(Some(1));
        app.auto_points.set(Vec::new());
        assert!(press(&mut app, "x", ctrl));
        assert_eq!(app.status.get(), "1 AUTOMATION POINTS CUT");
        assert_eq!(lane_len(&app), 2, "cut removes the selected point");
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(lane_len(&app), 3, "one undo restores the cut point");

        assert!(press(&mut app, "l", ctrl_alt_shift_combo()));
        assert_eq!(app.status.get(), "AUTOMATION LANE CLEARED");
        assert_eq!(lane_len(&app), 0, "Ctrl+Alt+Shift+L clears the lane");
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(lane_len(&app), 3, "one undo restores the cleared lane");
        ame_ui::app::App::on_native_menu_action(&mut app, "arrange.auto_lane_clear");
        assert_eq!(app.status.get(), "AUTOMATION LANE CLEARED");
        assert_eq!(
            lane_len(&app),
            0,
            "Arrange menu clear shares the lane clear"
        );
    }

    #[test]
    fn ctrl_alt_shift_m_sets_cycle_from_ranged_marker_at_playhead() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        assert!(core.upsert_marker_with_end_beat(1, "Verse", 2.0, "#646496", Some(6.0)));
        assert!(core.upsert_marker(2, "Solo", 10.0, "#646496"));
        app.markers.set(parse_markers(&core.markers_json()));
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.playhead_beats.set(2.0);
        assert!(press(&mut app, "m", ctrl_alt_shift_combo()));
        assert_eq!(app.status.get(), "CYCLE FROM MARKER · Verse");
        assert!(app.loop_enabled.get());
        assert!((app.cycle_start_beats.get() - 2.0).abs() < 0.01);
        assert!((app.cycle_end_beats.get() - 6.0).abs() < 0.01);
        app.playhead_beats.set(10.0);
        assert!(press(&mut app, "m", ctrl_alt_shift_combo()));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Marker has no range")
        );
        app.playhead_beats.set(20.0);
        assert!(press(&mut app, "m", ctrl_alt_shift_combo()));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("No marker at playhead")
        );
        app.playhead_beats.set(2.0);
        app.loop_enabled.set(false);
        ame_ui::app::App::on_native_menu_action(&mut app, "arrange.cycle_from_marker");
        assert!(app.loop_enabled.get());
        assert_eq!(app.status.get(), "CYCLE FROM MARKER · Verse");
    }

    #[test]
    fn mixer_strip_width_and_show_hidden_shortcuts() {
        let _env = crate::ui_shared::preferences::IsolatedConfigEnv::enter("view-mixer-shortcuts");
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("MIXER".to_owned());
        app.mixer_strip_width_percent.set(100);
        app.mixer_show_hidden.set(false);
        assert!(press(&mut app, "]", KeyModifiers::default()));
        assert_eq!(app.mixer_strip_width_percent.get(), 110);
        assert_eq!(app.status.get(), "MIXER STRIP WIDTH 110%");
        assert!(press(&mut app, "[", KeyModifiers::default()));
        assert_eq!(app.mixer_strip_width_percent.get(), 100);
        assert!(press(&mut app, "h", ctrl_alt_shift_combo()));
        assert!(app.mixer_show_hidden.get());
        assert_eq!(app.status.get(), "MIXER SHOW HIDDEN ON");
        assert!(press(&mut app, "h", ctrl_alt_shift_combo()));
        assert!(!app.mixer_show_hidden.get());
        assert_eq!(app.status.get(), "MIXER SHOW HIDDEN OFF");
    }

    #[test]
    fn g_toggles_grid_and_f_toggles_auto_scroll_in_arrange() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.arrange_grid_visible.set(true);
        assert!(press(&mut app, "g", KeyModifiers::default()));
        assert!(!app.arrange_grid_visible.get());
        assert_eq!(app.status.get(), "GRID OFF");
        assert!(press(&mut app, "g", KeyModifiers::default()));
        assert!(app.arrange_grid_visible.get());
        assert_eq!(app.status.get(), "GRID ON");
        app.arrange_auto_scroll.set(true);
        assert!(press(&mut app, "f", KeyModifiers::default()));
        assert!(!app.arrange_auto_scroll.get());
        assert_eq!(app.status.get(), "AUTO-SCROLL OFF");
        assert!(press(&mut app, "f", KeyModifiers::default()));
        assert!(app.arrange_auto_scroll.get());
        assert_eq!(app.status.get(), "AUTO-SCROLL ON");
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        assert!(
            table.iter().any(|(name, items)| name == "View"
                && items
                    .iter()
                    .any(|item| item.action_id == "view.toggle_grid")),
            "View menu must carry view.toggle_grid"
        );
        ame_ui::app::App::on_native_menu_action(&mut app, "view.toggle_grid");
        assert!(!app.arrange_grid_visible.get());
        assert_eq!(app.status.get(), "GRID OFF");
    }

    #[test]
    fn alt_shift_up_down_scales_selected_automation_values() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let mut native = Vec::new();
        for (beat, value, curve) in [(0.0, 0.5, 0.0), (2.0, 1.0, 0.0)] {
            native.extend_from_slice(&[core.beats_to_samples(beat) as f64, value, curve]);
        }
        assert!(core.set_automation_data(track, 0, native));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.auto_mode.set(true);
        app.auto_track.set(track);
        app.auto_lane.set(0);
        app.auto_point.set(Some(1));
        app.auto_points.set(Vec::new());
        let alt_shift = KeyModifiers {
            alt: true,
            shift: true,
            ..Default::default()
        };
        let value_of = |app: &HirariAmeApp| {
            app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .map(|candidate| candidate.volume_automation[1].value)
                    .unwrap_or(0.0)
            })
        };
        assert!(press(&mut app, "Named(Up)", alt_shift));
        assert_eq!(app.status.get(), "AUTOMATION SCALE 1.10x");
        assert!(
            (value_of(&app) - 1.10).abs() < 1.0e-3,
            "Alt+Shift+Up scales the selected value up: {}",
            value_of(&app)
        );
        assert!(press(&mut app, "Named(Down)", alt_shift));
        assert_eq!(app.status.get(), "AUTOMATION SCALE 0.90x");
        assert!(
            (value_of(&app) - 0.99).abs() < 1.0e-3,
            "Alt+Shift+Down scales the selected value down: {}",
            value_of(&app)
        );
        core.undo();
        app.refresh_arrange_state(&core);
        assert!(
            (value_of(&app) - 1.10).abs() < 1.0e-3,
            "one undo restores the previous automation value: {}",
            value_of(&app)
        );
        core.undo();
        app.refresh_arrange_state(&core);
        assert!(
            (value_of(&app) - 1.0).abs() < 1.0e-3,
            "a second undo restores the original automation value"
        );
        app.auto_point.set(None);
        app.auto_points.set(Vec::new());
        assert!(press(&mut app, "Named(Up)", alt_shift));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("No automation point selected")
        );
    }

    #[test]
    fn ctrl_alt_shift_up_down_scales_selected_note_velocity() {
        let (mut app, core, _track) = app_with_notes(&[60, 64]);
        let first = note_index(&app, 60);
        let second = note_index(&app, 64);
        app.selected_note.set(Some(first));
        app.selected_notes.set(vec![second]);
        let combo = ctrl_alt_shift_combo();
        let velocities = |app: &HirariAmeApp| {
            let mut values: Vec<(u8, u8)> = app
                .piano_notes
                .get()
                .iter()
                .map(|note| (note.pitch, note.velocity))
                .collect();
            values.sort_unstable();
            values
        };
        assert!(press(&mut app, "Named(Up)", combo));
        assert_eq!(app.status.get(), "2 NOTES VELOCITY SCALED ×1.10");
        assert_eq!(velocities(&app), vec![(60, 110), (64, 110)]);
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(velocities(&app), vec![(60, 100), (64, 100)]);
        assert!(press(&mut app, "Named(Down)", combo));
        assert_eq!(app.status.get(), "2 NOTES VELOCITY SCALED ×0.90");
        assert_eq!(velocities(&app), vec![(60, 90), (64, 90)]);
        app.selected_notes.set(Vec::new());
        app.selected_note.set(Some(note_index(&app, 60)));
        assert!(press(&mut app, "Named(Up)", combo));
        assert_eq!(app.status.get(), "NOTE VELOCITY 99");
    }

    #[test]
    fn ctrl_alt_shift_r_and_delete_edit_marker_ranges() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        app.markers.set(parse_markers(&core.markers_json()));
        let initial_count = app.markers.get().len();
        let next_id = app
            .markers
            .get()
            .iter()
            .map(|marker| marker.id)
            .max()
            .unwrap_or(0)
            + 1;
        let name = format!("Marker {next_id}");
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let combo = ctrl_alt_shift_combo();
        app.cycle_start_beats.set(2.0);
        app.cycle_end_beats.set(8.0);
        assert!(press(&mut app, "r", combo));
        assert_eq!(
            app.status.get(),
            format!("MARKER RANGE ADDED · {name} @ 2.00–8.00")
        );
        assert_eq!(app.markers.get().len(), initial_count + 1);
        let added = app
            .markers
            .get()
            .into_iter()
            .find(|marker| marker.id == next_id)
            .expect("new ranged marker must exist");
        assert_eq!(added.end_beat, Some(8.0));
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        assert!(
            table.iter().any(|(name, items)| name == "Arrange"
                && items
                    .iter()
                    .any(|item| item.action_id == "arrange.add_marker_range")),
            "Arrange menu must carry arrange.add_marker_range"
        );
        app.playhead_beats.set(2.0);
        assert!(press(&mut app, "Named(Delete)", combo));
        assert_eq!(app.status.get(), format!("MARKER DELETED · {name}"));
        assert_eq!(app.markers.get().len(), initial_count);
        app.cycle_start_beats.set(0.0);
        app.cycle_end_beats.set(0.0);
        assert!(press(&mut app, "r", combo));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Set a cycle range first")
        );
        app.cycle_start_beats.set(4.0);
        app.cycle_end_beats.set(6.0);
        ame_ui::app::App::on_native_menu_action(&mut app, "arrange.add_marker_range");
        assert_eq!(app.markers.get().len(), initial_count + 1);
        assert_eq!(
            app.status.get(),
            format!("MARKER RANGE ADDED · {name} @ 4.00–6.00")
        );
    }

    #[test]
    fn ctrl_alt_shift_g_and_t_apply_and_extract_groove() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        for (pitch, beat) in [(60u8, 0.375f64), (64, 1.375), (67, 2.375)] {
            let start = core.beats_to_samples(beat);
            let end = core.beats_to_samples(beat + 0.25);
            core.set_midi_note(track, pitch, 100, start, end - start);
        }
        app.workspace_screen.set("MIDI".to_owned());
        app.piano_track.set(track);
        app.arrange_snap_division.set(16.0);
        app.refresh_arrange_state(&core);
        let starts = |app: &HirariAmeApp| {
            let mut values: Vec<f32> = app
                .piano_notes
                .get()
                .iter()
                .filter(|note| note.track_id == track)
                .map(|note| note.start_beat)
                .collect();
            values.sort_by(|a, b| a.total_cmp(b));
            values
        };
        let combo = ctrl_alt_shift_combo();
        assert!(press(&mut app, "t", combo));
        assert!(
            app.status.get().starts_with("GROOVE EXTRACTED:"),
            "extract status: {}",
            app.status.get()
        );
        assert_eq!(app.groove_templates.get().len(), 1);
        assert_ne!(app.groove_selected.get(), 0);
        let before = starts(&app);
        assert!(press(&mut app, "g", combo));
        assert!(
            app.status.get().starts_with("GROOVE APPLIED:"),
            "apply status: {}",
            app.status.get()
        );
        let after = starts(&app);
        assert!(
            after
                .iter()
                .zip(&before)
                .any(|(moved, original)| (moved - original).abs() > 0.01),
            "applying the extracted groove must move notes: before={before:?} after={after:?}"
        );
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(starts(&app), before);
        app.groove_selected.set(0);
        assert!(press(&mut app, "g", combo));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("No groove selected")
        );
    }

    #[test]
    fn ctrl_alt_shift_o_cycles_automation_record_mode() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let combo = ctrl_alt_shift_combo();
        app.auto_record_mode.set(0);
        for (expected_index, expected_label) in [
            (1u32, "AUTO WRITE"),
            (2, "AUTO TOUCH"),
            (3, "AUTO LATCH"),
            (4, "AUTO AUTO-PUNCH"),
            (0, "AUTO READ"),
        ] {
            assert!(press(&mut app, "o", combo));
            assert_eq!(app.auto_record_mode.get(), expected_index);
            assert_eq!(app.status.get(), expected_label);
        }
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        assert!(
            table.iter().any(|(name, items)| name == "Arrange"
                && items
                    .iter()
                    .any(|item| item.action_id == "arrange.auto_mode_cycle")),
            "Arrange menu must carry arrange.auto_mode_cycle"
        );
        ame_ui::app::App::on_native_menu_action(&mut app, "arrange.auto_mode_cycle");
        assert_eq!(app.auto_record_mode.get(), 1);
        assert_eq!(app.status.get(), "AUTO WRITE");
    }

    #[test]
    fn ctrl_shift_i_inverts_note_selection_and_automation_points() {
        let (mut app, core, _track) = app_with_notes(&[60, 62, 64]);
        let ctrl_shift = KeyModifiers {
            control: true,
            shift: true,
            ..Default::default()
        };
        let effective_notes = |app: &HirariAmeApp| {
            let mut values = app.keyboard_effective_selected_notes();
            values.sort_unstable();
            values
        };
        let middle = note_index(&app, 62);
        app.selected_note.set(Some(middle));
        app.selected_notes.set(Vec::new());
        assert!(press(&mut app, "i", ctrl_shift));
        assert_eq!(app.status.get(), "2 NOTES SELECTION INVERTED");
        let selected_pitches: Vec<u8> = effective_notes(&app)
            .into_iter()
            .map(|index| app.piano_notes.get()[index].pitch)
            .collect();
        assert_eq!(selected_pitches, vec![60, 64]);
        assert!(press(&mut app, "i", ctrl_shift));
        assert_eq!(app.status.get(), "1 NOTES SELECTION INVERTED");
        let selected_pitches: Vec<u8> = effective_notes(&app)
            .into_iter()
            .map(|index| app.piano_notes.get()[index].pitch)
            .collect();
        assert_eq!(selected_pitches, vec![62]);

        let auto_track = core.add_audio_track();
        assert_ne!(auto_track, 0);
        let mut native = Vec::new();
        for (beat, value, curve) in [(0.0, 0.5, 0.0), (2.0, 1.0, 0.0), (4.0, 1.5, 0.0)] {
            native.extend_from_slice(&[core.beats_to_samples(beat) as f64, value, curve]);
        }
        assert!(core.set_automation_data(auto_track, 0, native));
        app.refresh_arrange_state(&core);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.auto_mode.set(true);
        app.auto_track.set(auto_track);
        app.auto_lane.set(0);
        app.auto_point.set(Some(1));
        app.auto_points.set(Vec::new());
        assert!(press(&mut app, "i", ctrl_shift));
        assert_eq!(app.status.get(), "2 AUTOMATION POINTS SELECTION INVERTED");
        assert_eq!(app.auto_point.get(), Some(0));
        assert_eq!(app.auto_points.get(), vec![2]);
        assert!(press(&mut app, "i", ctrl_shift));
        assert_eq!(app.status.get(), "1 AUTOMATION POINTS SELECTION INVERTED");
        assert_eq!(app.auto_point.get(), Some(1));
        assert!(app.auto_points.get().is_empty());
    }

    #[test]
    fn mixer_center_selected_shortcut_reports_selection() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("MIXER".to_owned());
        app.piano_track.set(track);
        let combo = ctrl_alt_shift_combo();
        assert!(press(&mut app, "c", combo));
        let status = app.status.get();
        assert!(
            status.starts_with("CENTERED SELECTED STRIP")
                || status.starts_with("SELECTED STRIP ALREADY VISIBLE"),
            "center selected status: {status}"
        );
        app.piano_track.set(0);
        assert!(press(&mut app, "c", combo));
        assert_eq!(app.status.get(), "NO TRACK SELECTED");
    }

    #[test]
    fn ctrl_alt_shift_k_converts_controllers_to_note_expression() {
        use hirari_core_bridge::project_contracts::{
            ClipControllerEventContract, ClipControllerKind,
        };
        let (mut app, core, track) = app_with_notes(&[60]);
        let sample = core.beats_to_samples(0.25);
        assert!(core.set_clip_controller_events(
            track,
            0,
            ClipControllerKind::PitchBend,
            vec![ClipControllerEventContract {
                track_id: track,
                region_id: 0,
                kind: ClipControllerKind::PitchBend,
                sample,
                value: 4096,
            }],
        ));
        app.refresh_arrange_state(&core);
        assert!(press(&mut app, "k", ctrl_alt_shift_combo()));
        assert!(
            app.status.get().starts_with("NOTE EXPRESSION:"),
            "convert status: {}",
            app.status.get()
        );
        let start = core.beats_to_samples(0.0);
        assert_ne!(
            core.midi_note_expression_json(track, start, 60),
            "[]",
            "pitch bend controller must convert into a note expression curve"
        );
    }

    #[test]
    fn ctrl_alt_shift_j_humanizes_only_selected_notes() {
        let (mut app, core, _track) = app_with_notes(&[60, 64, 67]);
        let snapshot = |app: &HirariAmeApp| {
            let mut values: Vec<(u8, f32, u8)> = app
                .piano_notes
                .get()
                .iter()
                .map(|note| (note.pitch, note.start_beat, note.velocity))
                .collect();
            values.sort_by_key(|(pitch, _, _)| *pitch);
            values
        };
        let before = snapshot(&app);
        let first = note_index(&app, 60);
        let second = note_index(&app, 64);
        app.selected_note.set(Some(first));
        app.selected_notes.set(vec![second]);
        assert!(press(&mut app, "j", ctrl_alt_shift_combo()));
        assert_eq!(app.status.get(), "2 NOTES HUMANIZED");
        let after = snapshot(&app);
        assert_ne!(
            after, before,
            "humanize must shift selected note timing or velocity"
        );
        let untouched_before = before.iter().find(|(pitch, _, _)| *pitch == 67).copied();
        let untouched_after = after.iter().find(|(pitch, _, _)| *pitch == 67).copied();
        assert_eq!(
            untouched_before, untouched_after,
            "the unselected note must stay untouched"
        );
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(
            snapshot(&app),
            before,
            "one undo restores the humanized selected notes"
        );
    }

    #[test]
    fn ctrl_alt_shift_y_copies_note_expression_to_selected() {
        use hirari_core_bridge::mpe::{NoteExpressionParameter, NoteExpressionPoint};
        let (mut app, core, track) = app_with_notes(&[60, 64]);
        let start60 = core.beats_to_samples(0.0);
        let start64 = core.beats_to_samples(1.0);
        let len = core.beats_to_samples(0.125);
        assert!(core.set_midi_note_expression(
            track,
            start60,
            60,
            NoteExpressionParameter::Pitch,
            vec![
                NoteExpressionPoint {
                    offset_samples: 0,
                    value: 0.25,
                },
                NoteExpressionPoint {
                    offset_samples: len,
                    value: 0.75,
                },
            ],
        ));
        app.refresh_arrange_state(&core);
        let first = note_index(&app, 60);
        let second = note_index(&app, 64);
        app.selected_note.set(Some(first));
        app.selected_notes.set(vec![second]);
        assert!(press(&mut app, "y", ctrl_alt_shift_combo()));
        assert_eq!(app.status.get(), "NOTE EXPRESSION COPIED TO 1 NOTES");
        assert_ne!(
            core.midi_note_expression_json(track, start64, 64),
            "[]",
            "target note must receive the source expression curves"
        );
        core.undo();
        assert_eq!(
            core.midi_note_expression_json(track, start64, 64),
            "[]",
            "one undo removes the copied curves from the target"
        );
        assert_ne!(
            core.midi_note_expression_json(track, start60, 60),
            "[]",
            "source note keeps its curves"
        );
    }

    #[test]
    fn ctrl_alt_shift_o_removes_same_pitch_note_overlaps() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        core.set_midi_note(
            track,
            60,
            100,
            core.beats_to_samples(0.0),
            core.beats_to_samples(1.0),
        );
        core.set_midi_note(
            track,
            60,
            100,
            core.beats_to_samples(0.5),
            core.beats_to_samples(0.5),
        );
        app.workspace_screen.set("MIDI".to_owned());
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        assert_eq!(app.piano_notes.get().len(), 2);
        app.selected_note.set(Some(0));
        app.selected_notes.set(vec![1]);
        assert!(press(&mut app, "o", ctrl_alt_shift_combo()));
        assert_eq!(app.status.get(), "1 NOTE OVERLAPS REMOVED");
        let lengths: Vec<f32> = app
            .piano_notes
            .get()
            .iter()
            .map(|note| note.length_beats)
            .collect();
        assert!(
            lengths.iter().all(|length| (*length - 0.5).abs() < 0.01),
            "earlier overlapping note must be trimmed to the next start: {lengths:?}"
        );
        core.undo();
        app.refresh_arrange_state(&core);
        let longest = app
            .piano_notes
            .get()
            .iter()
            .map(|note| note.length_beats)
            .fold(0.0_f32, f32::max);
        assert!(
            (longest - 1.0).abs() < 0.01,
            "one undo restores the original overlap: {longest}"
        );
    }

    #[test]
    fn ctrl_alt_shift_v_ramps_selected_note_velocity() {
        let (mut app, core, _track) = app_with_notes(&[60, 64, 67]);
        app.selected_note.set(Some(note_index(&app, 60)));
        app.selected_notes
            .set(vec![note_index(&app, 64), note_index(&app, 67)]);
        assert!(press(&mut app, "v", ctrl_alt_shift_combo()));
        assert_eq!(app.status.get(), "3 NOTES VELOCITY RAMPED 40→120");
        let velocity_of = |app: &HirariAmeApp, pitch: u8| {
            app.piano_notes
                .get()
                .iter()
                .find(|note| note.pitch == pitch)
                .map(|note| note.velocity)
                .expect("seeded note must exist")
        };
        assert_eq!(velocity_of(&app, 60), 40);
        assert_eq!(velocity_of(&app, 64), 80);
        assert_eq!(velocity_of(&app, 67), 120);
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(
            velocity_of(&app, 60),
            100,
            "one undo restores the pre-ramp velocities"
        );
    }

    #[test]
    fn ctrl_alt_shift_f_sets_selected_note_fixed_length() {
        let (mut app, core, _track) = app_with_notes(&[60, 64]);
        app.arrange_snap_division.set(16.0);
        app.selected_note.set(Some(note_index(&app, 60)));
        app.selected_notes.set(vec![note_index(&app, 64)]);
        assert!(press(&mut app, "f", ctrl_alt_shift_combo()));
        assert_eq!(app.status.get(), "2 NOTES LENGTH SET TO 0.25 BEATS");
        assert!(
            app.piano_notes
                .get()
                .iter()
                .all(|note| (note.length_beats - 0.25).abs() < 0.001),
            "every selected note must take the 1/16 snap length"
        );
        core.undo();
        app.refresh_arrange_state(&core);
        assert!(
            app.piano_notes
                .get()
                .iter()
                .all(|note| (note.length_beats - 0.5).abs() < 0.001),
            "one undo restores the original lengths"
        );
    }

    #[test]
    fn ctrl_alt_shift_p_phase_inverts_selected_track() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("MIXER".to_owned());
        app.piano_track.set(track);
        let combo = ctrl_alt_shift_combo();
        assert!(press(&mut app, "p", combo));
        assert_eq!(app.status.get(), "TRACK PHASE INVERTED ON");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|candidate| candidate.id == track)
                .is_some_and(|candidate| candidate.phase_inverted)),
            "phase invert must reach the arrange mirror"
        );
        assert!(press(&mut app, "p", combo));
        assert_eq!(app.status.get(), "TRACK PHASE INVERTED OFF");
    }

    #[test]
    fn shift_home_end_jump_to_cycle_locators() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.cycle_start_beats.set(2.0);
        app.cycle_end_beats.set(8.0);
        let shift = KeyModifiers {
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "Named(End)", shift));
        assert!((app.playhead_beats.get() - 8.0).abs() < 0.001);
        assert_eq!(app.status.get(), "CYCLE END 8.00");
        assert!(press(&mut app, "Named(Home)", shift));
        assert!((app.playhead_beats.get() - 2.0).abs() < 0.001);
        assert_eq!(app.status.get(), "CYCLE START 2.00");
        app.cycle_start_beats.set(0.0);
        app.cycle_end_beats.set(0.0);
        assert!(press(&mut app, "Named(End)", shift));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("No cycle range")
        );
    }

    #[test]
    fn ctrl_alt_shift_brackets_double_and_halve_selected_note_lengths() {
        let (mut app, core, _track) = app_with_notes(&[60, 64]);
        let combo = ctrl_alt_shift_combo();
        let length_of = |app: &HirariAmeApp, pitch: u8| {
            app.piano_notes
                .get()
                .iter()
                .find(|note| note.pitch == pitch)
                .map(|note| note.length_beats)
                .expect("seeded note must exist")
        };
        app.selected_note.set(Some(note_index(&app, 60)));
        app.selected_notes.set(Vec::new());
        assert!(press(&mut app, "]", combo));
        assert_eq!(app.status.get(), "NOTE LENGTH 1.00 BEATS");
        assert!((length_of(&app, 60) - 1.0).abs() < 0.001);
        assert!(press(&mut app, "[", combo));
        assert_eq!(app.status.get(), "NOTE LENGTH 0.50 BEATS");
        assert!((length_of(&app, 60) - 0.5).abs() < 0.001);
        app.selected_note.set(Some(note_index(&app, 60)));
        app.selected_notes.set(vec![note_index(&app, 64)]);
        assert!(press(&mut app, "}", combo));
        assert_eq!(app.status.get(), "2 NOTES LENGTHS DOUBLED");
        assert!((length_of(&app, 60) - 1.0).abs() < 0.001);
        assert!((length_of(&app, 64) - 1.0).abs() < 0.001);
        core.undo();
        app.refresh_arrange_state(&core);
        assert!(
            (length_of(&app, 60) - 0.5).abs() < 0.001,
            "one undo restores the pre-double lengths"
        );
    }

    #[test]
    fn r_queues_record_toggle_and_ctrl_alt_shift_a_cycles_auto_lane() {
        let (mut app, _core, _track) = app_with_notes(&[60]);
        app.transport_commands.borrow_mut().clear();
        assert!(press(&mut app, "r", KeyModifiers::default()));
        assert!(
            matches!(
                app.transport_commands.borrow_mut().pop(),
                Some(TransportCommand::ToggleRecord)
            ),
            "R queues a record start/stop command"
        );
        app.workspace_screen.set("ARRANGE".to_owned());
        app.auto_lane.set(0);
        let ctrl_alt_shift = KeyModifiers {
            control: true,
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "a", ctrl_alt_shift));
        assert_eq!(app.auto_lane.get(), 1);
        assert_eq!(app.status.get(), "AUTOMATION LANE PAN");
        assert!(press(&mut app, "a", ctrl_alt_shift));
        assert_eq!(app.auto_lane.get(), 0);
        assert_eq!(app.status.get(), "AUTOMATION LANE VOL");
    }

    #[test]
    fn punch_keys_set_locators_and_toggle_punch() {
        let (mut app, core, _track) = app_with_notes(&[60]);
        let in_sample = core.beats_to_samples(2.0);
        let out_sample = core.beats_to_samples(4.0);
        core.set_playhead(in_sample);
        assert!(press(&mut app, "i", KeyModifiers::default()));
        assert_eq!(core.punch_start_sample(), Some(in_sample));
        assert!(
            app.transport_feedback
                .get()
                .is_some_and(|msg| msg.starts_with("Punch in ")),
            "punch-in reports through feedback: {:?}",
            app.transport_feedback.get()
        );
        core.set_playhead(out_sample);
        assert!(press(&mut app, "o", KeyModifiers::default()));
        assert_eq!(core.punch_end_sample(), Some(out_sample));
        assert!(
            app.transport_feedback
                .get()
                .is_some_and(|msg| msg.starts_with("Punch out ")),
            "punch-out reports through feedback: {:?}",
            app.transport_feedback.get()
        );
        assert!(press(&mut app, "p", KeyModifiers::default()));
        assert!(core.is_punch_enabled());
        assert!(
            app.transport_feedback
                .get()
                .is_some_and(|msg| msg.starts_with("Punch on ")),
            "punch toggle reports on: {:?}",
            app.transport_feedback.get()
        );
        assert!(press(&mut app, "p", KeyModifiers::default()));
        assert!(!core.is_punch_enabled());
        assert!(
            app.transport_feedback
                .get()
                .is_some_and(|msg| msg.starts_with("Punch off ")),
            "punch toggle reports off: {:?}",
            app.transport_feedback.get()
        );
    }

    #[test]
    fn t_taps_tempo_from_the_keyboard() {
        let (mut app, core, _track) = app_with_notes(&[60]);
        app.tempo_taps.borrow_mut().clear();
        assert!(press(&mut app, "t", KeyModifiers::default()));
        assert_eq!(app.status.get(), "TAP TEMPO: TAP AGAIN");
        app.tempo_taps.borrow_mut().clear();
        app.tempo_taps
            .borrow_mut()
            .push_back(std::time::Instant::now() - std::time::Duration::from_millis(500));
        assert!(press(&mut app, "t", KeyModifiers::default()));
        let status = app.status.get();
        assert!(
            status.starts_with("TAP TEMPO: ") && status.ends_with(" BPM"),
            "second tap must report the tapped tempo: {status}"
        );
        assert!(
            (core.get_tempo() - 120.0).abs() < 6.0,
            "tapped tempo ~120: {}",
            core.get_tempo()
        );
    }

    #[test]
    fn piano_zoom_and_scroll_keys_step_the_window() {
        let (mut app, _core, _track) = app_with_notes(&[60]);
        assert!(press(&mut app, "=", KeyModifiers::default()));
        assert_eq!(app.status.get(), "PIANO ZOOM 32 BEATS");
        assert_eq!(
            crate::ameui::shell::draw_piano::piano_view_snapshot().window_beats,
            32.0
        );
        assert!(press(&mut app, "=", KeyModifiers::default()));
        assert_eq!(app.status.get(), "PIANO ZOOM 32 BEATS");
        assert!(press(&mut app, "-", KeyModifiers::default()));
        assert_eq!(app.status.get(), "PIANO ZOOM 64 BEATS");
        assert!(press(&mut app, "-", KeyModifiers::default()));
        assert_eq!(app.status.get(), "PIANO ZOOM 128 BEATS");
        assert!(press(&mut app, "]", KeyModifiers::default()));
        assert!(
            app.status.get().starts_with("PIANO WINDOW FROM "),
            "bracket scroll reports the new window start: {}",
            app.status.get()
        );
        let right = crate::ameui::shell::draw_piano::piano_resolved_window_start();
        assert!(right > 0.0, "] scrolls the window forward: {right}");
        assert!(press(&mut app, "[", KeyModifiers::default()));
        assert_eq!(
            crate::ameui::shell::draw_piano::piano_resolved_window_start(),
            0.0,
            "[ scrolls back to the start"
        );
    }

    #[test]
    fn f_toggles_midi_piano_follow() {
        let (mut app, _core, _track) = app_with_notes(&[60]);
        let before = crate::ameui::shell::draw_piano::piano_view_snapshot().follow;
        assert!(press(&mut app, "f", KeyModifiers::default()));
        assert_eq!(
            crate::ameui::shell::draw_piano::piano_view_snapshot().follow,
            !before
        );
        assert!(press(&mut app, "f", KeyModifiers::default()));
        assert_eq!(
            crate::ameui::shell::draw_piano::piano_view_snapshot().follow,
            before
        );
    }

    #[test]
    fn shift_q_snaps_the_selected_note_to_the_grid() {
        let (mut app, _core, _track) = app_with_notes(&[60]);
        let mut notes = app.piano_notes.get();
        notes[0].start_beat = 0.13;
        app.piano_notes.set(notes);
        app.selected_note.set(Some(0));
        let shift = KeyModifiers {
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "q", shift));
        assert_eq!(
            app.status.get(),
            "NOTE QUANTIZED",
            "Shift+Q must snap the selected note"
        );
        let snapped = app.piano_notes.get()[0].start_beat;
        assert!(
            (snapped - 0.25).abs() < 0.001,
            "0.13 snaps to the nearest 16th-grid beat (0.25): {snapped}"
        );
    }

    #[test]
    fn ctrl_up_down_adjusts_multi_selected_note_velocity() {
        let (mut app, _core, _track) = app_with_notes(&[60, 64]);
        app.selected_note.set(Some(0));
        app.selected_notes.set(vec![0, 1]);
        let ctrl = KeyModifiers {
            control: true,
            ..Default::default()
        };
        assert!(press(&mut app, "Named(Down)", ctrl));
        let notes = app.piano_notes.get();
        assert_eq!(notes[0].velocity, 99);
        assert_eq!(notes[1].velocity, 99);
        assert_eq!(app.status.get(), "2 NOTES VELOCITY -1");
        assert!(press(&mut app, "Named(Up)", ctrl));
        let notes = app.piano_notes.get();
        assert_eq!(notes[0].velocity, 100);
        assert_eq!(notes[1].velocity, 100);
    }

    #[test]
    fn ctrl_up_down_adjust_selected_note_velocity() {
        let (mut app, _core, _track) = app_with_notes(&[60]);
        let index = note_index(&app, 60);
        app.selected_note.set(Some(index));
        let before = app.piano_notes.get()[index].velocity;
        let ctrl = KeyModifiers {
            control: true,
            ..Default::default()
        };
        assert!(press(&mut app, "Named(Up)", ctrl));
        assert_eq!(
            i32::from(app.piano_notes.get()[index].velocity),
            i32::from(before) + 1.0_f32.ceil() as i32
        );
        assert!(app.status.get().starts_with("NOTE VELOCITY"));
        assert!(press(&mut app, "Named(Down)", ctrl));
        assert_eq!(app.piano_notes.get()[index].velocity, before);
    }

    #[test]
    fn q_quantizes_the_piano_track_and_reports() {
        let (mut app, _core, _track) = app_with_notes(&[60, 64]);
        assert!(press(&mut app, "q", KeyModifiers::default()));
        assert!(
            app.status.get().starts_with("QUANTIZED"),
            "Q must report the quantize strength: {}",
            app.status.get()
        );
    }

    #[test]
    fn keyboard_transpose_bumps_piano_counter_and_revision_in_lockstep() {
        // Round 10 R7: a keyboard transpose goes through
        // `keyboard_replace_notes`, which must bump the dirty piano
        // counter and the piano scene revision together (the same
        // lockstep as the piano pointer site).
        let (mut app, _core, _track) = app_with_notes(&[60, 64]);
        let index = note_index(&app, 60);
        app.selected_note.set(Some(index));
        let counter_before = app.dirty_piano.get().1;
        let revision_before = app.piano_scene_revision.get();

        assert!(press(&mut app, "Named(Up)", KeyModifiers::default()));

        assert_eq!(
            app.dirty_piano.get().1,
            counter_before.wrapping_add(1),
            "the dirty counter must bump"
        );
        assert_eq!(
            app.piano_scene_revision.get(),
            revision_before.wrapping_add(1),
            "the piano scene revision must bump in lockstep"
        );
    }

    #[test]
    fn alt_arrows_lengthen_and_shorten_selected_note_by_one_snap_step() {
        let (mut app, core, _track) = app_with_notes(&[60, 64]);
        // 16th-note snap: one step is exactly 0.25 beats, and the
        // seeded notes are 0.5 beats long.
        app.arrange_snap_division.set(16.0);
        let index = note_index(&app, 60);
        app.selected_note.set(Some(index));
        assert_length(&core, 60, 0.5);

        assert!(press(&mut app, "Named(Right)", alt()));
        assert_length(&core, 60, 0.75);
        assert_length(&core, 64, 0.5);
        assert_eq!(app.status.get(), "1 NOTE LENGTHENED BY 0.25 BEATS");
        // The selection survives the republish on the same note.
        assert_eq!(
            app.piano_notes.get()[app.selected_note.get().expect("selection kept")].pitch,
            60
        );

        assert!(press(&mut app, "Named(Right)", alt()));
        assert_length(&core, 60, 1.0);

        // Per-press undo granularity, like transpose: one undo
        // reverts exactly one press, redo replays it.
        core.undo();
        assert_length(&core, 60, 0.75);
        core.redo();
        assert_length(&core, 60, 1.0);

        assert!(press(&mut app, "Named(Left)", alt()));
        assert_length(&core, 60, 0.75);
        assert_eq!(app.status.get(), "1 NOTE SHORTENED BY 0.25 BEATS");
        core.undo();
        assert_length(&core, 60, 1.0);
    }

    #[test]
    fn alt_left_clamps_at_contract_floor_then_refuses_without_undo_entry() {
        let (mut app, core, _track) = app_with_notes(&[60]);
        app.arrange_snap_division.set(16.0);
        app.selected_note.set(Some(note_index(&app, 60)));

        assert!(press(&mut app, "Named(Left)", alt()));
        assert_length(&core, 60, 0.25);
        assert_eq!(app.status.get(), "1 NOTE SHORTENED BY 0.25 BEATS");

        // 0.25 - 0.25 would be zero: clamped at the contract floor.
        assert!(press(&mut app, "Named(Left)", alt()));
        assert_length(&core, 60, 0.015625);
        assert_eq!(app.status.get(), "NOTE LENGTH AT MINIMUM 0.015625 BEATS");

        // Already at the floor: the press is consumed and refused on
        // the feedback line, and mints no undo entry — the next undo
        // still reverts the clamping press.
        let top_before = core.undo_top_name();
        assert!(press(&mut app, "Named(Left)", alt()));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Note length at minimum")
        );
        assert_length(&core, 60, 0.015625);
        assert_eq!(core.undo_top_name(), top_before);
        core.undo();
        assert_length(&core, 60, 0.25);
        core.redo();
        assert_length(&core, 60, 0.015625);
    }

    #[test]
    fn alt_right_lengthens_effective_selection_in_one_undo_entry() {
        let (mut app, core, _track) = app_with_notes(&[60, 64, 72]);
        app.arrange_snap_division.set(16.0);
        app.selected_note.set(Some(note_index(&app, 60)));
        app.selected_notes.set(vec![note_index(&app, 72)]);

        assert!(press(&mut app, "Named(Right)", alt()));
        assert_length(&core, 60, 0.75);
        assert_length(&core, 64, 0.5);
        assert_length(&core, 72, 0.75);
        assert_eq!(app.status.get(), "2 NOTES LENGTHENED BY 0.25 BEATS");
        // Both selected notes stay selected after the republish.
        let notes = app.piano_notes.get();
        let effective_pitches: Vec<u8> = app
            .selected_note
            .get()
            .into_iter()
            .chain(app.selected_notes.get())
            .map(|index| notes[index].pitch)
            .collect();
        assert!(effective_pitches.contains(&60));
        assert!(effective_pitches.contains(&72));

        // One press, one undo entry for the whole selection.
        core.undo();
        assert_length(&core, 60, 0.5);
        assert_length(&core, 72, 0.5);
        core.redo();
        assert_length(&core, 60, 0.75);
        assert_length(&core, 72, 0.75);
    }

    #[test]
    fn alt_arrows_skip_selected_notes_on_other_tracks() {
        let (mut app, core, _track) = app_with_notes(&[60, 64]);
        app.arrange_snap_division.set(16.0);
        let other = core.add_midi_track();
        assert_ne!(other, 0);
        core.set_midi_note(
            other,
            72,
            100,
            core.beats_to_samples(0.0),
            core.beats_to_samples(0.5),
        );
        app.refresh_arrange_state(&core);
        app.selected_note.set(Some(note_index(&app, 60)));
        app.selected_notes.set(vec![note_index(&app, 72)]);

        assert!(press(&mut app, "Named(Right)", alt()));
        assert_length(&core, 60, 0.75);
        assert_length(&core, 72, 0.5);
        assert_eq!(
            app.status.get(),
            "1 NOTE LENGTHENED BY 0.25 BEATS; 1 SELECTED ON OTHER TRACKS SKIPPED"
        );
        // The skipped note keeps its selection for its own track.
        let notes = app.piano_notes.get();
        let effective_pitches: Vec<u8> = app
            .selected_note
            .get()
            .into_iter()
            .chain(app.selected_notes.get())
            .map(|index| notes[index].pitch)
            .collect();
        assert!(effective_pitches.contains(&72));
    }

    #[test]
    fn alt_arrows_refuse_locked_and_without_selection() {
        let (mut app, core, _track) = app_with_notes(&[60]);
        app.arrange_snap_division.set(16.0);
        app.selected_note.set(Some(note_index(&app, 60)));

        app.arrange_locked.set(true);
        assert!(press(&mut app, "Named(Right)", alt()));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Arrange is locked")
        );
        assert_length(&core, 60, 0.5);

        app.arrange_locked.set(false);
        app.selected_note.set(None);
        app.selected_notes.set(Vec::new());
        assert!(press(&mut app, "Named(Right)", alt()));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("No note selected")
        );
        assert_length(&core, 60, 0.5);

        // In the arrangement the same Alt+arrow press nudges the
        // selected clip via the shared binding: with nothing selected
        // it is handled and reports the missing clip (plain Left/Right
        // still move the playhead there).
        app.workspace_screen.set("ARRANGE".to_owned());
        app.transport_feedback.set(None);
        assert!(press(&mut app, "Named(Right)", alt()));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("No clip selected")
        );
        assert_length(&core, 60, 0.5);
    }

    #[test]
    fn escape_cancels_active_drag_state() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.tempo_drag = Some((4.0, 120.0));
        app.move_clip = Some((1, 2));
        app.move_delta_beats = 1.5;
        app.trim_clip = Some((1, 2));
        app.seeking = true;

        assert!(press(&mut app, "Named(Escape)", KeyModifiers::default()));
        assert!(app.tempo_drag.is_none());
        assert!(app.move_clip.is_none());
        assert_eq!(app.move_delta_beats, 0.0);
        assert!(app.trim_clip.is_none());
        assert!(!app.seeking);

        // Nothing left to cancel: Escape is unhandled again.
        assert!(!press(&mut app, "Named(Escape)", KeyModifiers::default()));
    }

    #[test]
    fn ctrl_d_duplicates_selected_audio_clip_after_itself() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_audio_track();
        let media = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/demo_audio/drums_short.wav");
        assert!(core.add_region_at_beat(track, media.to_str().unwrap(), 2.0));
        app.workspace_screen.set("ARRANGE".to_owned());
        app.refresh_arrange_state(&core);
        let audio = app
            .tracks
            .get()
            .iter()
            .flat_map(|item| item.clips.iter().map(|clip| (item.id, clip.id, clip.midi)))
            .find(|(_, _, midi)| !*midi)
            .expect("audio clip must be mirrored");
        app.selected_clip.set(Some((audio.0, audio.1)));

        assert!(press(&mut app, "d", ctrl()));
        let clips: Vec<(u32, i32)> = HirariAmeApp::read_arrange_tracks(&core)
            .iter()
            .flat_map(|item| item.clips.iter().map(|clip| (item.id, clip.id)))
            .filter(|(track_id, _)| *track_id == track)
            .collect();
        assert_eq!(clips.len(), 2, "duplicate must add one region");
        let selected = app.selected_clip.get().expect("duplicate selected");
        assert_ne!(selected.1, audio.1);
        assert!(clips.contains(&selected));
    }

    #[test]
    fn delete_in_auto_mode_removes_selected_automation_point() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_audio_track();
        let native = vec![
            core.beats_to_samples(0.0) as f64,
            0.75,
            0.0,
            core.beats_to_samples(2.0) as f64,
            0.5,
            0.0,
        ];
        assert!(core.set_automation_data(track, 0, native));
        app.workspace_screen.set("ARRANGE".to_owned());
        app.auto_mode.set(true);
        app.auto_track.set(track);
        app.auto_lane.set(0);
        app.auto_point.set(Some(0));
        app.refresh_arrange_state(&core);
        // refresh may reseat the point index semantics; re-arm it.
        app.auto_point.set(Some(0));
        let before = app
            .tracks
            .get()
            .iter()
            .find(|item| item.id == track)
            .map(|item| item.volume_automation.len())
            .unwrap_or(0);
        assert_eq!(before, 2);

        assert!(press(&mut app, "Named(Delete)", KeyModifiers::default()));
        let after_track = HirariAmeApp::read_arrange_tracks(&core);
        let after = after_track
            .iter()
            .find(|item| item.id == track)
            .map(|item| item.volume_automation.len())
            .unwrap_or(0);
        assert_eq!(after, 1);
        assert_eq!(app.auto_point.get(), None);
    }

    #[test]
    fn delete_in_auto_mode_removes_group_selection_in_one_undo() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_audio_track();
        let mut native = Vec::new();
        for (beat, value, curve) in [
            (0.0, 0.75, 0.5),
            (2.0, 1.0, -0.25),
            (4.0, 1.25, 0.25),
            (6.0, 0.5, 0.0),
        ] {
            native.extend_from_slice(&[core.beats_to_samples(beat) as f64, value, curve]);
        }
        assert!(core.set_automation_data(track, 0, native));
        app.workspace_screen.set("ARRANGE".to_owned());
        app.auto_mode.set(true);
        app.auto_track.set(track);
        app.auto_lane.set(0);
        app.auto_point.set(Some(0));
        app.refresh_arrange_state(&core);
        // refresh may reseat the point index semantics; re-arm the
        // whole effective selection (primary + marquee extra).
        app.auto_point.set(Some(0));
        app.auto_points.set(vec![1]);
        let before = app
            .tracks
            .get()
            .iter()
            .find(|item| item.id == track)
            .map(|item| item.volume_automation.len())
            .unwrap_or(0);
        assert_eq!(before, 4);

        assert!(press(&mut app, "Named(Delete)", KeyModifiers::default()));
        let after: Vec<crate::ui_shared::arrange_model::AutomationPoint> =
            HirariAmeApp::read_arrange_tracks(&core)
                .iter()
                .find(|item| item.id == track)
                .map(|item| item.volume_automation.clone())
                .unwrap_or_default();
        assert_eq!(after.len(), 2, "both selected points must be deleted");
        assert!((after[0].beat - 4.0).abs() < 0.01);
        assert!((after[0].value - 1.25).abs() < 0.001);
        assert!((after[1].beat - 6.0).abs() < 0.01);
        assert!((after[1].value - 0.5).abs() < 0.001);
        assert_eq!(app.auto_point.get(), None);
        assert!(
            app.auto_points.get().is_empty(),
            "extras must clear with the primary, not go stale"
        );
        assert_eq!(app.status.get(), "AUTOMATION POINT DELETED");

        // Both deletions undo in a single step.
        core.undo();
        let restored = HirariAmeApp::read_arrange_tracks(&core)
            .iter()
            .find(|item| item.id == track)
            .map(|item| item.volume_automation.len())
            .unwrap_or(0);
        assert_eq!(restored, 4, "one undo must restore the whole group");
    }

    #[test]
    fn piano_clipboard_copy_cut_then_paste_at_playhead() {
        let (mut app, core, _track) = app_with_notes(&[60, 64, 72]);
        let primary = note_index(&app, 64);
        let extra = note_index(&app, 72);
        app.selected_note.set(Some(primary));
        app.selected_notes.set(vec![extra]);

        // Ctrl+C snapshots relative beats (64@1 -> 0, 72@2 -> 1) and
        // leaves the engine untouched.
        assert!(press(&mut app, "c", ctrl()));
        assert_eq!(engine_pitches(&core), vec![60, 64, 72]);
        let clipboard = app.piano_notes_clipboard.get();
        assert_eq!(clipboard.len(), 2);
        assert_eq!(clipboard[0].pitch, 64);
        assert!((clipboard[0].start_beat - 0.0).abs() < 0.01);
        assert_eq!(clipboard[1].pitch, 72);
        assert!((clipboard[1].start_beat - 1.0).abs() < 0.01);

        // Ctrl+X copies again and deletes the selection.
        assert!(press(&mut app, "x", ctrl()));
        assert_eq!(engine_pitches(&core), vec![60]);
        assert_eq!(app.selected_note.get(), None);
        assert!(app.selected_notes.get().is_empty());

        // Ctrl+V pastes at the snapped playhead and selects the result.
        app.playhead_beats.set(8.0);
        assert!(press(&mut app, "v", ctrl()));
        assert_eq!(engine_pitches(&core), vec![60, 64, 72]);
        let notes = app.piano_notes.get();
        let pasted: Vec<(u8, f32)> = app
            .selected_notes
            .get()
            .iter()
            .filter_map(|index| notes.get(*index))
            .map(|note| (note.pitch, note.start_beat))
            .collect();
        assert_eq!(pasted.len(), 2);
        assert_eq!(pasted[0].0, 64);
        assert!(
            (pasted[0].1 - 8.0).abs() < 0.01,
            "first pasted at {:?}",
            pasted[0]
        );
        assert_eq!(pasted[1].0, 72);
        assert!(
            (pasted[1].1 - 9.0).abs() < 0.01,
            "second pasted at {:?}",
            pasted[1]
        );
        assert_eq!(
            app.selected_note.get(),
            app.selected_notes.get().first().copied()
        );
    }

    #[test]
    fn piano_clipboard_empty_and_lock_guards() {
        let (mut app, core, _track) = app_with_notes(&[60, 64]);

        // Empty clipboard paste and copy with no selection refuse.
        assert!(press(&mut app, "v", ctrl()));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Clipboard empty")
        );
        assert!(press(&mut app, "c", ctrl()));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("No note selected")
        );
        assert!(app.piano_notes_clipboard.get().is_empty());

        // Copy is read-only and works under the lock; cut and paste
        // are mutating and refuse without touching notes/clipboard.
        let index = note_index(&app, 60);
        app.selected_note.set(Some(index));
        app.arrange_locked.set(true);
        assert!(press(&mut app, "c", ctrl()));
        assert_eq!(app.piano_notes_clipboard.get().len(), 1);
        assert!(press(&mut app, "x", ctrl()));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Arrange is locked")
        );
        assert_eq!(engine_pitches(&core), vec![60, 64]);
        app.playhead_beats.set(8.0);
        assert!(press(&mut app, "v", ctrl()));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Arrange is locked")
        );
        assert_eq!(engine_pitches(&core), vec![60, 64]);
    }

    #[test]
    fn arrange_clipboard_copy_paste_audio_at_playhead() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_audio_track();
        let media = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/demo_audio/drums_short.wav");
        assert!(core.add_region_at_beat(track, media.to_str().unwrap(), 2.0));
        app.workspace_screen.set("ARRANGE".to_owned());
        app.refresh_arrange_state(&core);
        let audio = app
            .tracks
            .get()
            .iter()
            .flat_map(|item| item.clips.iter().map(|clip| (item.id, clip.id, clip.midi)))
            .find(|(_, _, midi)| !*midi)
            .expect("audio clip must be mirrored");
        app.selected_clip.set(Some((audio.0, audio.1)));

        // Empty clipboard refuses before any copy.
        assert!(press(&mut app, "v", ctrl()));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Clipboard empty")
        );

        // Copy works under the lock; paste refuses while locked.
        app.arrange_locked.set(true);
        assert!(press(&mut app, "c", ctrl()));
        let snapshot = app.arrange_clip_clipboard.get().expect("clip copied");
        assert!(!snapshot.is_midi);
        assert_eq!(snapshot.track_id, audio.0);
        assert_eq!(snapshot.clip_id, audio.1);
        app.playhead_beats.set(8.0);
        assert!(press(&mut app, "v", ctrl()));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Arrange is locked")
        );
        app.arrange_locked.set(false);

        assert!(press(&mut app, "v", ctrl()));
        let clips: Vec<(i32, f32)> = HirariAmeApp::read_arrange_tracks(&core)
            .iter()
            .find(|item| item.id == track)
            .map(|item| {
                item.clips
                    .iter()
                    .filter(|clip| !clip.midi)
                    .map(|clip| (clip.id, clip.start_beat))
                    .collect()
            })
            .expect("track must be mirrored");
        assert_eq!(clips.len(), 2, "paste must add one region: {clips:?}");
        let selected = app.selected_clip.get().expect("pasted clip selected");
        assert_eq!(selected.0, track);
        assert_ne!(selected.1, audio.1);
        let pasted_start = clips
            .iter()
            .find(|(id, _)| *id == selected.1)
            .map(|(_, start)| *start)
            .expect("selected clip must exist");
        assert!(
            (pasted_start - 8.0).abs() < 0.05,
            "pasted at playhead, got {pasted_start}"
        );
    }

    #[test]
    fn arrange_clipboard_copy_paste_midi_at_playhead_and_refuses_in_place() {
        let (mut app, core, track) = app_with_notes(&[60]);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.refresh_arrange_state(&core);
        let midi = app
            .tracks
            .get()
            .iter()
            .find(|item| item.id == track)
            .and_then(|item| {
                item.clips
                    .iter()
                    .find(|clip| clip.midi)
                    .map(|clip| (clip.id, clip.midi_onsets))
            })
            .expect("midi clip must be mirrored");
        assert!(midi.1.is_some(), "standalone note group carries onsets");
        app.selected_clip.set(Some((track, midi.0)));
        app.selected_midi_onsets.set(midi.1);

        assert!(press(&mut app, "c", ctrl()));
        let snapshot = app.arrange_clip_clipboard.get().expect("clip copied");
        assert!(snapshot.is_midi);
        assert_eq!(snapshot.midi_onsets, midi.1);

        app.playhead_beats.set(8.0);
        assert!(press(&mut app, "v", ctrl()));
        assert_eq!(engine_pitches(&core), vec![60, 60]);
        let notes = app.piano_notes.get();
        let starts: Vec<f32> = notes.iter().map(|note| note.start_beat).collect();
        assert!(
            starts.iter().any(|start| (*start - 8.0).abs() < 0.01),
            "{starts:?}"
        );
        let selected = app.selected_clip.get().expect("pasted clip selected");
        assert_eq!(selected.0, track);
        let selected_start = app
            .tracks
            .get()
            .iter()
            .find(|item| item.id == track)
            .and_then(|item| {
                item.clips
                    .iter()
                    .find(|clip| clip.id == selected.1)
                    .map(|clip| clip.start_beat)
            })
            .expect("selected clip must exist");
        assert!(
            (selected_start - 8.0).abs() < 0.05,
            "pasted at playhead, got {selected_start}"
        );

        // Pasting back onto the source fails atomically: no new notes,
        // FAILED feedback (no compensating undo is needed).
        app.playhead_beats.set(0.0);
        assert!(press(&mut app, "v", ctrl()));
        assert_eq!(engine_pitches(&core), vec![60, 60]);
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Paste clip FAILED")
        );
    }

    #[test]
    fn ctrl_d_duplicates_selected_notes_after_selection_in_one_undo() {
        let (mut app, core, _track) = app_with_notes(&[60, 64, 72]);
        app.arrange_snap_division.set(16.0);
        let primary = note_index(&app, 60);
        let extra = note_index(&app, 64);
        app.selected_note.set(Some(primary));
        app.selected_notes.set(vec![extra]);

        assert!(press(&mut app, "d", ctrl()));
        // Count doubles for the selection; the unselected note stays.
        assert_eq!(engine_pitches(&core), vec![60, 60, 64, 64, 72]);
        let notes = app.piano_notes.get();
        assert_eq!(notes.len(), 5);
        // Originals unchanged at their beats (0.5-long notes at 0, 1).
        assert!(
            notes
                .iter()
                .any(|note| note.pitch == 60 && (note.start_beat - 0.0).abs() < 0.01),
            "original 60 must stay at beat 0: {notes:?}"
        );
        assert!(
            notes
                .iter()
                .any(|note| note.pitch == 64 && (note.start_beat - 1.0).abs() < 0.01),
            "original 64 must stay at beat 1: {notes:?}"
        );
        // Copies land right after the selection span (end 1.5 snapped
        // at step 0.25) and become the selection.
        let selected: Vec<(u8, f32)> = app
            .selected_notes
            .get()
            .iter()
            .filter_map(|index| notes.get(*index))
            .map(|note| (note.pitch, note.start_beat))
            .collect();
        assert_eq!(selected.len(), 2, "copies must be selected: {selected:?}");
        assert_eq!(selected[0].0, 60);
        assert!(
            (selected[0].1 - 1.5).abs() < 0.01,
            "first copy: {:?}",
            selected[0]
        );
        assert_eq!(selected[1].0, 64);
        assert!(
            (selected[1].1 - 2.5).abs() < 0.01,
            "second copy: {:?}",
            selected[1]
        );
        assert_eq!(
            app.selected_note.get(),
            app.selected_notes.get().first().copied()
        );
        assert_eq!(app.status.get(), "2 NOTES DUPLICATED");

        // One undo restores the pre-duplicate notes.
        core.undo();
        assert_eq!(engine_pitches(&core), vec![60, 64, 72]);
    }

    #[test]
    fn arrange_ctrl_x_copies_then_deletes_clip_in_one_undo() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_audio_track();
        let media = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/demo_audio/drums_short.wav");
        assert!(core.add_region_at_beat(track, media.to_str().unwrap(), 2.0));
        app.workspace_screen.set("ARRANGE".to_owned());
        app.refresh_arrange_state(&core);
        let audio = app
            .tracks
            .get()
            .iter()
            .flat_map(|item| item.clips.iter().map(|clip| (item.id, clip.id, clip.midi)))
            .find(|(_, _, midi)| !*midi)
            .expect("audio clip must be mirrored");
        let audio_clips = |core: &HirariCore| {
            HirariAmeApp::read_arrange_tracks(core)
                .iter()
                .find(|item| item.id == track)
                .map(|item| item.clips.iter().filter(|clip| !clip.midi).count())
                .unwrap_or(0)
        };

        // Nothing selected: the copy's feedback idiom, no deletion.
        app.selected_clip.set(None);
        app.selected_clips.set(Vec::new());
        assert!(press(&mut app, "x", ctrl()));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("No clip selected")
        );
        assert!(app.arrange_clip_clipboard.get().is_none());
        assert_eq!(audio_clips(&core), 1);

        app.selected_clip.set(Some((audio.0, audio.1)));
        assert!(press(&mut app, "x", ctrl()));
        let snapshot = app
            .arrange_clip_clipboard
            .get()
            .expect("clip copied by cut");
        assert!(!snapshot.is_midi);
        assert_eq!(snapshot.track_id, audio.0);
        assert_eq!(snapshot.clip_id, audio.1);
        assert_eq!(audio_clips(&core), 0, "cut must delete the clip");

        // One undo restores the clip (the delete's single entry; the
        // copy added none).
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(audio_clips(&core), 1, "one undo must restore the cut clip");
    }
}

#[cfg(test)]
mod menu_table_tests {
    use super::*;

    fn find<'a>(
        table: &'a [(String, Vec<ame_ui::view::ContextMenuItem>)],
        menu: &str,
        action_id: &str,
    ) -> &'a ame_ui::view::ContextMenuItem {
        table
            .iter()
            .find(|(title, _)| title == menu)
            .and_then(|(_, items)| items.iter().find(|item| item.action_id == action_id))
            .unwrap_or_else(|| panic!("{action_id} must be in the {menu} menu"))
    }

    #[test]
    fn titles_keep_order_and_drop_modulate() {
        let table = HirariAmeApp::build_menu_table(&MenuSnapshot::default());
        let titles: Vec<&str> = table.iter().map(|(title, _)| title.as_str()).collect();
        assert_eq!(
            titles,
            ["File", "Edit", "Track", "Arrange", "Mix", "View", "Help"]
        );
    }

    #[test]
    fn undo_redo_disabled_only_at_zero_depth() {
        let mut snapshot = MenuSnapshot::default();
        let table = HirariAmeApp::build_menu_table(&snapshot);
        assert!(find(&table, "Edit", "project.undo").disabled);
        assert!(find(&table, "Edit", "project.redo").disabled);
        assert!(find(&table, "Edit", "project.undo")
            .label
            .contains("Ctrl+Z"));

        snapshot.undo_depth = 2;
        snapshot.redo_depth = 1;
        let table = HirariAmeApp::build_menu_table(&snapshot);
        assert!(!find(&table, "Edit", "project.undo").disabled);
        assert!(!find(&table, "Edit", "project.redo").disabled);
    }

    #[test]
    fn undo_redo_labels_carry_the_top_step_names() {
        let mut snapshot = MenuSnapshot::default();
        // Nameless/empty stacks keep the bare historical labels.
        let table = HirariAmeApp::build_menu_table(&snapshot);
        assert_eq!(find(&table, "Edit", "project.undo").label, "Undo  Ctrl+Z");
        assert_eq!(
            find(&table, "Edit", "project.redo").label,
            "Redo  Ctrl+Shift+Z"
        );

        snapshot.undo_depth = 2;
        snapshot.redo_depth = 1;
        snapshot.undo_name = "Set Tempo".to_owned();
        snapshot.redo_name = "A Very Long Operation Name That Keeps Going".to_owned();
        let table = HirariAmeApp::build_menu_table(&snapshot);
        assert_eq!(
            find(&table, "Edit", "project.undo").label,
            "Undo Set Tempo  Ctrl+Z"
        );
        let redo_label = &find(&table, "Edit", "project.redo").label;
        assert!(
            redo_label.starts_with("Redo A Very Long"),
            "long redo name must be elided into the label, got {redo_label}"
        );
        assert!(redo_label.contains('…'));
        assert!(
            redo_label.ends_with("Ctrl+Shift+Z"),
            "shortcut suffix must survive elision, got {redo_label}"
        );
        assert!(!find(&table, "Edit", "project.undo").disabled);
        assert!(!find(&table, "Edit", "project.redo").disabled);
    }

    #[test]
    fn undo_action_status_names_the_step_it_undid() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        core.begin_undo_transaction("History Step Alpha");
        assert!(core.set_tempo(91.0));
        assert!(core.end_undo_transaction());
        assert_eq!(app.menu_snapshot().undo_name, "History Step Alpha");

        invoke(&mut app, "project.undo");
        assert_eq!(app.status.get(), "UNDO History Step Alpha");
        assert_eq!(app.menu_snapshot().redo_name, "History Step Alpha");

        invoke(&mut app, "project.redo");
        assert_eq!(app.status.get(), "REDO History Step Alpha");
        assert_eq!(core.get_tempo(), 91.0);
    }

    #[test]
    fn archive_project_disabled_without_a_project_path() {
        let mut snapshot = MenuSnapshot::default();
        let table = HirariAmeApp::build_menu_table(&snapshot);
        let archive = find(&table, "File", "project.archive");
        assert!(archive.disabled, "archive needs a saved project path");
        assert_eq!(archive.label, "Archive Project…");
        // Save as Template follows Save As; Archive follows it.
        let file_items = &table
            .iter()
            .find(|(title, _)| title == "File")
            .expect("File menu")
            .1;
        let save_as_at = file_items
            .iter()
            .position(|item| item.action_id == "project.save_as")
            .expect("Save As item");
        assert_eq!(
            file_items[save_as_at + 1].action_id,
            "project.save_as_template",
            "Save as Template sits directly after Save As"
        );
        assert_eq!(file_items[save_as_at + 1].label, "Save as Template…");
        assert!(!file_items[save_as_at + 1].disabled);
        assert_eq!(file_items[save_as_at + 2].action_id, "project.archive");

        snapshot.has_project_path = true;
        let table = HirariAmeApp::build_menu_table(&snapshot);
        assert!(
            !find(&table, "File", "project.archive").disabled,
            "a saved project path enables Archive Project"
        );
    }

    #[test]
    fn archive_arm_launches_once_with_a_project_path_and_never_without() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        // Synthetic folder outcomes so the launch spawns no real OS
        // dialog (same test-hook pattern as the library scan tests).
        ame_ui::platform::test_hooks::set_next_folder_dialog(std::env::temp_dir());

        // No project path: the arm must not launch (the menu item is
        // disabled in this state, and the launch helper re-checks).
        assert!(!app.menu_snapshot().has_project_path);
        invoke(&mut app, "project.archive");
        assert!(
            app.pending_archive.borrow().is_empty(),
            "archive must not launch without a project path"
        );

        *app.project_path.borrow_mut() = Some(
            std::env::temp_dir()
                .join("hirari-archive-arm.hirari")
                .to_string_lossy()
                .into_owned(),
        );
        assert!(app.menu_snapshot().has_project_path);
        invoke(&mut app, "project.archive");
        assert_eq!(
            app.pending_archive.borrow().len(),
            1,
            "archive arm must occupy the pending archive slot"
        );
        assert!(dialog_slot_pending(&app.pending_archive));
        // A second activation while pending must not stack.
        invoke(&mut app, "project.archive");
        assert_eq!(app.pending_archive.borrow().len(), 1);

        // While the save dialog is open the launch is refused too.
        app.pending_archive.borrow_mut().clear();
        app.save_dialog_open.set(true);
        invoke(&mut app, "project.archive");
        assert!(
            app.pending_archive.borrow().is_empty(),
            "archive must not launch behind the save dialog"
        );
        app.save_dialog_open.set(false);
    }

    #[test]
    fn suggested_template_name_uses_project_stem_then_untitled_name() {
        assert_eq!(
            suggested_template_file_name(Some("/tmp/My Song.hirari"), "UNTITLED SESSION"),
            "My Song Template.hirari"
        );
        assert_eq!(
            suggested_template_file_name(None, "Mesa Bloom"),
            "Mesa Bloom Template.hirari"
        );
        assert_eq!(
            suggested_template_file_name(Some(""), "UNTITLED SESSION"),
            "UNTITLED SESSION Template.hirari"
        );
        assert_eq!(
            suggested_template_file_name(None, ""),
            "Untitled Template.hirari"
        );
    }

    /// Serializes the tests that root the user templates directory in
    /// a temp config dir via `HIRARI_CONFIG_DIR` (process-global env:
    /// the set/restore window must not overlap another such test).
    fn with_temp_config_dir<F: FnOnce(&std::path::Path)>(body: F) {
        let _guard = crate::ui_shared::preferences::lock_config_env();
        let previous = std::env::var_os("HIRARI_CONFIG_DIR");
        let root = std::env::temp_dir().join(format!(
            "hirari-template-config-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let config = root.join("config");
        std::fs::create_dir_all(&config).unwrap();
        std::env::set_var("HIRARI_CONFIG_DIR", &config);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| body(&config)));
        match previous {
            Some(value) => std::env::set_var("HIRARI_CONFIG_DIR", value),
            None => std::env::remove_var("HIRARI_CONFIG_DIR"),
        }
        let _ = std::fs::remove_dir_all(&root);
        if let Err(panic) = result {
            std::panic::resume_unwind(panic);
        }
    }

    #[test]
    fn save_as_template_arm_launches_once_under_guards() {
        with_temp_config_dir(|config| {
            let context = StateContext::default();
            let mut app = create_app(&context, None, None);
            app.show_genesis.set(false);

            // Close-confirm overlay up: the arm refuses (Save As parity).
            app.close_confirm.set(true);
            invoke(&mut app, "project.save_as_template");
            assert!(
                app.pending_template.borrow().is_empty(),
                "close-confirm must refuse the template launch"
            );
            app.close_confirm.set(false);

            // Save dialog already open: refused too.
            app.save_dialog_open.set(true);
            invoke(&mut app, "project.save_as_template");
            assert!(
                app.pending_template.borrow().is_empty(),
                "must not launch behind the save dialog"
            );
            app.save_dialog_open.set(false);

            // Unguarded: launches once, creating the user templates
            // directory, and a second activation while pending does
            // not stack a second dialog behind the first.
            ame_ui::platform::test_hooks::set_next_save_dialog(
                config
                    .join("hirari-ui")
                    .join("templates")
                    .join("Seeded Template.hirari"),
            );
            invoke(&mut app, "project.save_as_template");
            assert_eq!(app.pending_template.borrow().len(), 1);
            assert!(dialog_slot_pending(&app.pending_template));
            assert!(
                config.join("hirari-ui").join("templates").is_dir(),
                "the launch must create the user templates directory"
            );
            invoke(&mut app, "project.save_as_template");
            assert_eq!(
                app.pending_template.borrow().len(),
                1,
                "a second activation must not stack behind the pending dialog"
            );
        });
    }

    #[test]
    fn genesis_lists_user_templates_and_loads_them() {
        with_temp_config_dir(|config| {
            let templates_dir = config.join("hirari-ui").join("templates");
            std::fs::create_dir_all(&templates_dir).unwrap();
            // Seed a valid template project and a corrupt one.
            let seeded = templates_dir.join("Seeded.hirari");
            let seed_core = hirari_core_bridge::HirariCore::new_offline().expect("seed engine");
            let track = seed_core.add_audio_track();
            assert_ne!(track, 0);
            assert!(seed_core.set_track_name(track, "Seeded Track"));
            assert!(seed_core.save_project(seeded.to_str().unwrap()));
            let broken = templates_dir.join("Broken.hirari");
            std::fs::write(&broken, b"not a project").unwrap();

            let context = StateContext::default();
            let app = create_app(&context, None, None);
            assert!(app.show_genesis.get(), "the start page shows first");
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1240,
                    height: 806,
                },
            )
            .unwrap();

            // Both seeded files list as template buttons alongside the
            // built-ins, carrying their paths on the shared dispatch.
            let seeded_action = format!("genesis.template.{}", seeded.display());
            assert!(
                harness.find_button_by_action(&seeded_action).is_some(),
                "the seeded user template must list on the start page"
            );
            assert!(
                harness
                    .find_button_by_action(&format!("genesis.template.{}", broken.display()))
                    .is_some(),
                "the corrupt template lists too (failure comes at load)"
            );
            assert!(
                harness
                    .find_button_by_action("genesis.template.BLANK")
                    .is_some(),
                "built-in templates stay"
            );

            // Loading the seeded template leaves the start page,
            // carries its tracks, and binds no project path: like a
            // built-in template it is an untitled seeded copy, and a
            // later Save prompts for a fresh location instead of
            // overwriting the template file.
            invoke(harness.app_mut(), &seeded_action);
            assert!(!harness.app().show_genesis.get());
            assert!(harness.app().project_path.borrow().is_none());
            assert!(
                harness
                    .app()
                    .tracks
                    .get()
                    .iter()
                    .any(|track| track.name == "Seeded Track"),
                "the template's tracks must carry over"
            );
        });
    }

    #[test]
    fn corrupt_user_template_fails_like_a_builtin_failure() {
        with_temp_config_dir(|config| {
            let templates_dir = config.join("hirari-ui").join("templates");
            std::fs::create_dir_all(&templates_dir).unwrap();
            let broken = templates_dir.join("Broken.hirari");
            std::fs::write(&broken, b"not a project").unwrap();

            let context = StateContext::default();
            let mut app = create_app(&context, None, None);
            assert!(app.show_genesis.get());
            invoke(&mut app, &format!("genesis.template.{}", broken.display()));
            assert!(
                app.status.get().starts_with("TEMPLATE FAILED"),
                "status must report the load failure: {}",
                app.status.get()
            );
            assert!(
                app.show_genesis.get(),
                "a failed template load stays on the start page"
            );
            assert!(app.project_path.borrow().is_none());
        });
    }

    #[test]
    fn import_items_follow_open_in_file_menu() {
        let table = HirariAmeApp::build_menu_table(&MenuSnapshot::default());
        let file_items = &table
            .iter()
            .find(|(title, _)| title == "File")
            .expect("File menu")
            .1;
        let open_at = file_items
            .iter()
            .position(|item| item.action_id == "project.open")
            .expect("Open item");
        assert_eq!(file_items[open_at + 1].action_id, "project.import_midi");
        assert_eq!(file_items[open_at + 1].label, "Import MIDI…");
        assert_eq!(file_items[open_at + 2].action_id, "project.import_musicxml");
        assert_eq!(file_items[open_at + 2].label, "Import MusicXML…");
        assert_eq!(file_items[open_at + 3].action_id, "project.import_reaper");
        assert_eq!(file_items[open_at + 3].label, "Import REAPER Project…");
        assert!(!file_items[open_at + 1].disabled);
        assert!(!file_items[open_at + 2].disabled);
        assert!(!file_items[open_at + 3].disabled);
    }

    #[test]
    fn import_arms_launch_once_and_refuse_when_locked_or_save_open() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        // Synthetic pick outcomes so launches spawn no real OS dialog.
        ame_ui::platform::test_hooks::set_next_file_dialog(
            std::env::temp_dir().join("hirari-import-arm.mid"),
        );

        invoke(&mut app, "project.import_midi");
        assert_eq!(
            app.pending_midi_import.borrow().len(),
            1,
            "MIDI import arm must occupy its slot"
        );
        // A second activation while pending must not stack.
        invoke(&mut app, "project.import_midi");
        assert_eq!(app.pending_midi_import.borrow().len(), 1);

        invoke(&mut app, "project.import_musicxml");
        assert_eq!(
            app.pending_musicxml_import.borrow().len(),
            1,
            "MusicXML import arm must occupy its slot"
        );

        // Locked arrange: refused with feedback, nothing launches.
        app.pending_midi_import.borrow_mut().clear();
        app.pending_musicxml_import.borrow_mut().clear();
        app.arrange_locked.set(true);
        app.transport_feedback.set(None);
        invoke(&mut app, "project.import_midi");
        assert!(app.pending_midi_import.borrow().is_empty());
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Arrange is locked")
        );
        invoke(&mut app, "project.import_musicxml");
        assert!(app.pending_musicxml_import.borrow().is_empty());
        app.arrange_locked.set(false);

        // While the save dialog is open the launch is refused too.
        app.save_dialog_open.set(true);
        invoke(&mut app, "project.import_midi");
        assert!(app.pending_midi_import.borrow().is_empty());
        invoke(&mut app, "project.import_musicxml");
        assert!(app.pending_musicxml_import.borrow().is_empty());
        app.save_dialog_open.set(false);
    }

    /// Minimal format-0 SMF: explicit 120 BPM tempo, then pitch 60 for
    /// one beat and pitch 64 for one beat (PPQ 480).
    fn tiny_smf_bytes() -> Vec<u8> {
        let mut track: Vec<u8> = Vec::new();
        // Tempo meta: delta 0, FF 51 03, 500_000 us.
        track.extend_from_slice(&[0x00, 0xff, 0x51, 0x03, 0x07, 0xa1, 0x20]);
        // Note on/off pitch 60 (delta 0, then 480 = 0x83 0x60).
        track.extend_from_slice(&[0x00, 0x90, 60, 100]);
        track.extend_from_slice(&[0x83, 0x60, 0x80, 60, 0]);
        // Note pitch 64 for one beat.
        track.extend_from_slice(&[0x00, 0x90, 64, 90]);
        track.extend_from_slice(&[0x83, 0x60, 0x80, 64, 0]);
        track.extend_from_slice(&[0x00, 0xff, 0x2f, 0x00]);
        let mut out: Vec<u8> = Vec::new();
        out.extend_from_slice(b"MThd");
        out.extend_from_slice(&6u32.to_be_bytes());
        out.extend_from_slice(&0u16.to_be_bytes());
        out.extend_from_slice(&1u16.to_be_bytes());
        out.extend_from_slice(&480u16.to_be_bytes());
        out.extend_from_slice(b"MTrk");
        out.extend_from_slice(&(track.len() as u32).to_be_bytes());
        out.extend_from_slice(&track);
        out
    }

    #[test]
    fn dropped_note_files_route_to_note_importers_and_audio_stays_audio() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");

        // Dropped .mid: note importer runs, tracks/notes land.
        let mid_path = std::env::temp_dir().join(format!(
            "hirari-drop-import-{}-{}.mid",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::write(&mid_path, tiny_smf_bytes()).expect("fixture must write");
        app.on_file_dropped(&mid_path.to_string_lossy(), None, None);
        assert!(
            app.status.get().contains("MIDI IMPORTED: 1 TRACK(S)"),
            "dropped .mid must report the note import: {}",
            app.status.get()
        );
        assert!(
            core.midi_notes_json().contains("\"pitch\":60"),
            "dropped .mid notes must land on the timeline"
        );

        // Dropped .wav: the historical audio path (queued region import
        // on the piano track) — the ticket is accepted asynchronously,
        // so the status reads IMPORTING rather than a note-import line.
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        app.piano_track.set(track);
        app.on_file_dropped("/nonexistent/hirari-drop-missing.wav", None, None);
        assert!(
            app.status.get().starts_with("IMPORTING:"),
            "dropped .wav must keep the audio import path: {}",
            app.status.get()
        );

        // Dropped .mxl while locked: refused with the lock feedback
        // before the importer is touched.
        app.arrange_locked.set(true);
        app.transport_feedback.set(None);
        app.on_file_dropped("/nonexistent/hirari-drop-score.mxl", None, None);
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Arrange is locked")
        );
        app.arrange_locked.set(false);

        let _ = std::fs::remove_file(&mid_path);
    }

    #[test]
    fn note_import_status_text_keeps_zero_controller_strings_and_appends_counts() {
        // Zero controllers (the MusicXML path): byte-identical to the
        // pre-controller status/feedback strings, tempo variant too.
        assert_eq!(
            note_import_status_text("MusicXML", 2, 10, 0, 0, 0, 0),
            (
                "MusicXML IMPORTED: 2 TRACK(S) · 10 NOTE(S)".to_owned(),
                "Imported 2 track(s), 10 note(s) from MusicXML.".to_owned(),
            )
        );
        assert_eq!(
            note_import_status_text("MusicXML", 2, 10, 3, 0, 0, 0),
            (
                "MusicXML IMPORTED: 2 TRACK(S) · 10 NOTE(S)".to_owned(),
                "Imported 2 track(s), 10 note(s) from MusicXML; \
                 the file's tempo map replaced the project tempo (one Undo restores it)."
                    .to_owned(),
            )
        );

        // Written controllers and both drop counts append to both lines.
        assert_eq!(
            note_import_status_text("MIDI", 1, 4, 0, 12, 2, 3),
            (
                "MIDI IMPORTED: 1 TRACK(S) · 4 NOTE(S) · 12 controller points \
                 · 2 dropped out of range · 3 dropped over lane caps"
                    .to_owned(),
                "Imported 1 track(s), 4 note(s) from MIDI; 12 controller points; \
                 2 dropped out of range; 3 dropped over lane caps."
                    .to_owned(),
            )
        );
        // Drops alone (nothing written) still append, tempo clause kept.
        assert_eq!(
            note_import_status_text("MIDI", 1, 4, 1, 0, 0, 3),
            (
                "MIDI IMPORTED: 1 TRACK(S) · 4 NOTE(S) · 3 dropped over lane caps".to_owned(),
                "Imported 1 track(s), 4 note(s) from MIDI; \
                 the file's tempo map replaced the project tempo (one Undo restores it); \
                 3 dropped over lane caps."
                    .to_owned(),
            )
        );
    }

    #[test]
    fn library_import_disabled_without_a_track_and_enabled_with_one() {
        fn import_disabled(harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>) -> Option<bool> {
            fn walk(node: &ame_ui::view::ViewNode, found: &mut Option<bool>) {
                if let ame_ui::view::ViewKind::Button {
                    action_id: Some(id),
                    disabled,
                    ..
                } = &node.kind
                {
                    if id == "library.import.7" {
                        *found = Some(*disabled);
                    }
                }
                for child in &node.children {
                    walk(child, found);
                }
            }
            let mut found = None;
            walk(&harness.tree().root, &mut found);
            found
        }

        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        app.show_genesis.set(false);
        app.workspace_screen.set("AUDIO".to_owned());
        app.show_spectrum.set(false);
        app.piano_track.set(0);
        app.library_assets.set(vec![LibraryAsset {
            id: 7,
            name: "tone".to_owned(),
            path: "/tmp/hirari-library-import-tone.wav".to_owned(),
            sample_rate: 48_000.0,
            size_bytes: 42,
        }]);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 2200,
                height: 1400,
            },
        )
        .expect("harness must build");
        assert_eq!(
            import_disabled(&harness),
            Some(true),
            "IMPORT must be disabled while no track is selected"
        );

        let track = core.add_audio_track();
        assert_ne!(track, 0);
        harness.app_mut().piano_track.set(track);
        let _ = harness.refresh();
        assert_eq!(
            import_disabled(&harness),
            Some(false),
            "IMPORT must enable once a track is selected"
        );

        harness.app_mut().piano_track.set(0);
        let _ = harness.refresh();
        assert_eq!(
            import_disabled(&harness),
            Some(true),
            "IMPORT must disable again when the selection clears"
        );
    }

    #[test]
    fn checked_and_freeze_state_come_from_the_snapshot() {
        let mut snapshot = MenuSnapshot {
            focus_mode: true,
            loop_enabled: true,
            selected_track: 7,
            selected_track_freezable: true,
            selected_track_frozen: true,
            workspace_screen: "MIXER".to_owned(),
            ..Default::default()
        };
        let table = HirariAmeApp::build_menu_table(&snapshot);
        assert!(find(&table, "View", "focus.toggle").checked);
        assert!(find(&table, "Arrange", "transport.loop_toggle").checked);
        assert!(find(&table, "View", "workspace.mixer").checked);
        assert!(!find(&table, "View", "workspace.arrange").checked);
        let freeze = find(&table, "Track", "inspector.freeze.7");
        assert!(freeze.checked && !freeze.disabled);
        assert_eq!(freeze.label, "Unfreeze selected track");
        // Freeze-all rides the same table: disabled while the snapshot
        // says no live freezable track exists, enabled when one does.
        assert!(find(&table, "Track", "track.freeze_all").disabled);
        snapshot.can_freeze_all = true;
        let table = HirariAmeApp::build_menu_table(&snapshot);
        let freeze_all = find(&table, "Track", "track.freeze_all");
        assert!(!freeze_all.disabled);
        assert_eq!(freeze_all.label, "Freeze all tracks");

        snapshot.selected_track = 0;
        snapshot.loop_enabled = false;
        let table = HirariAmeApp::build_menu_table(&snapshot);
        assert!(find(&table, "Track", "inspector.freeze.0").disabled);
        assert!(!find(&table, "Arrange", "transport.loop_toggle").checked);
    }

    #[test]
    fn ctx_action_ids_round_trip() {
        assert_eq!(
            parse_ctx_menu_action("ctx.clip.split.3.9.12500"),
            Some(CtxMenuAction::ClipSplit {
                track_id: 3,
                clip_id: 9,
                beat_milli: 12500,
            })
        );
        assert_eq!(
            parse_ctx_menu_action("ctx.clip.delete.3.-2"),
            Some(CtxMenuAction::ClipDelete {
                track_id: 3,
                clip_id: -2,
            })
        );
        assert_eq!(
            parse_ctx_menu_action("ctx.track.delete.4"),
            Some(CtxMenuAction::TrackDelete(4))
        );
        assert_eq!(
            parse_ctx_menu_action("ctx.track.rename.4"),
            Some(CtxMenuAction::TrackRename(4))
        );
        assert_eq!(
            parse_ctx_menu_action("ctx.track.color.4.3366cc"),
            Some(CtxMenuAction::TrackColor {
                track_id: 4,
                color: 0x3366CC,
            })
        );
        assert_eq!(
            parse_ctx_menu_action("ctx.track.hide.4"),
            Some(CtxMenuAction::TrackHide(4))
        );
        assert_eq!(
            parse_ctx_menu_action("ctx.track.strip_copy.4"),
            Some(CtxMenuAction::TrackStripCopy(4))
        );
        assert_eq!(
            parse_ctx_menu_action("ctx.track.strip_paste.4"),
            Some(CtxMenuAction::TrackStripPaste(4))
        );
        assert_eq!(
            parse_ctx_menu_action("ctx.track.strip_paste_all.4"),
            Some(CtxMenuAction::TrackStripPasteAll(4))
        );
        // Above the Core's 0x00RRGGBB ceiling, non-hex, and bad ids refuse.
        assert_eq!(parse_ctx_menu_action("ctx.track.color.4.1000000"), None);
        assert_eq!(parse_ctx_menu_action("ctx.track.color.4.zzzzzz"), None);
        assert_eq!(parse_ctx_menu_action("ctx.track.rename.x"), None);
        assert_eq!(parse_ctx_menu_action("ctx.clip.split.3"), None);
        assert_eq!(parse_ctx_menu_action("ctx.track.mute.x"), None);
        assert_eq!(parse_ctx_menu_action("ctx.track.strip_copy.x"), None);
        assert_eq!(parse_ctx_menu_action("project.open"), None);
    }

    fn invoke(app: &mut HirariAmeApp, action_id: &str) {
        app.on_event(&AmeEvent::ActionInvoked {
            target: ame_ui::view::ViewId(0),
            action_id: action_id.to_owned(),
            value: None,
        });
    }

    #[test]
    fn menu_only_actions_dispatch_through_on_event() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.refresh_arrange_state(&core);

        invoke(&mut app, "workspace.mixer");
        assert_eq!(app.workspace_screen.get(), "MIXER");
        invoke(&mut app, "workspace.arrange");
        assert_eq!(app.workspace_screen.get(), "ARRANGE");

        invoke(&mut app, "help.about");
        assert!(
            app.about_open.get(),
            "help.about must open the About overlay"
        );
        invoke(&mut app, "about.dismiss");
        assert!(
            !app.about_open.get(),
            "about.dismiss must clear the About overlay"
        );

        // Per-kind add from the Track menu, then the header-menu mute
        // toggle on the original track, both via ActionInvoked only.
        invoke(&mut app, "track.add.midi");
        let added = app.piano_track.get();
        assert_ne!(added, 0);
        assert_ne!(added, track);
        assert_eq!(app.status.get(), "MIDI TRACK ADDED");

        invoke(&mut app, &format!("ctx.track.mute.{track}"));
        let muted = app
            .tracks
            .get()
            .iter()
            .find(|item| item.id == track)
            .map(|item| item.muted);
        assert_eq!(muted, Some(true));
    }

    #[test]
    fn add_track_action_reports_while_arrange_is_locked() {
        // delete_track_by_id and the import/arrange actions report
        // "Arrange is locked" on the feedback line; the Track-menu
        // track.add.* arm returned silently while locked (the menu
        // items paint disabled, but the arm re-checks for direct
        // action dispatch). The refusal must report and leave the
        // track list untouched, and unlocking restores the add.
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let before = app.tracks.get().len();
        app.arrange_locked.set(true);
        invoke(&mut app, "track.add.midi");
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Arrange is locked"),
            "a locked track add must report the refusal"
        );
        assert_eq!(
            app.tracks.get().len(),
            before,
            "no track may be added while the arrange is locked"
        );
        app.arrange_locked.set(false);
        app.transport_feedback.set(None);
        invoke(&mut app, "track.add.midi");
        assert_ne!(app.piano_track.get(), 0);
        assert_eq!(app.tracks.get().len(), before + 1);
        assert!(app.transport_feedback.get().is_none());
    }

    #[test]
    fn ctx_track_rename_color_hide_arms_update_mirror() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.refresh_arrange_state(&core);

        // Rename arm: selects the track and opens the rename overlay
        // with the current name prefilled.
        let original_name = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|item| item.id == track)
                    .map(|t| t.name.clone())
            })
            .expect("track exists");
        invoke(&mut app, &format!("ctx.track.rename.{track}"));
        assert_eq!(app.piano_track.get(), track);
        assert_eq!(app.selected_clip.get(), None);
        assert_eq!(app.track_rename_target.get(), track);
        assert_eq!(app.track_rename_text.get(), original_name);
        assert_eq!(app.status.get(), "RENAME TRACK");
        invoke(&mut app, "track.rename.cancel");
        assert_eq!(app.track_rename_target.get(), 0);

        // Color arm: checked diagnostic writes the mirror row and the
        // arrange mirror picks the custom color up.
        invoke(&mut app, &format!("ctx.track.color.{track}.3366cc"));
        let visuals: Vec<hirari_core_bridge::project_contracts::TrackVisualContract> =
            serde_json::from_str(&core.track_visuals_json()).unwrap();
        let row = visuals.iter().find(|row| row.track_id == track).unwrap();
        assert_eq!(row.color, Some(0x3366CC));
        assert!(!row.hidden);
        let mirrored = app
            .tracks
            .get()
            .iter()
            .find(|item| item.id == track)
            .cloned()
            .unwrap();
        assert_eq!(mirrored.visual_color, Some([0x33, 0x66, 0xCC]));
        assert_eq!(mirrored.color, [0x33, 0x66, 0xCC]);
        assert_eq!(mirrored.effective_color(), [0x33, 0x66, 0xCC]);
        assert!(!mirrored.hidden);
        assert_eq!(app.status.get(), "TRACK COLOR #3366CC");

        // Hide arm: lane filtering drops it, the full mirror (mixer
        // and track lists) keeps it, and the color row survives.
        invoke(&mut app, &format!("ctx.track.hide.{track}"));
        assert!(core.track_hidden(track));
        assert_eq!(app.status.get(), "TRACK HIDDEN");
        let mirrored = app
            .tracks
            .get()
            .iter()
            .find(|item| item.id == track)
            .cloned()
            .unwrap();
        assert!(mirrored.hidden);
        assert_eq!(mirrored.visual_color, Some([0x33, 0x66, 0xCC]));
        assert!(
            !visible_arrange_tracks(app.tracks.get())
                .iter()
                .any(|item| item.id == track),
            "hidden track must leave the arrange lanes"
        );

        // Toggling again shows it in the lanes (and the mixer mirror
        // never lost it).
        invoke(&mut app, &format!("ctx.track.hide.{track}"));
        assert!(!core.track_hidden(track));
        assert_eq!(app.status.get(), "TRACK SHOWN");
        assert!(
            visible_arrange_tracks(app.tracks.get())
                .iter()
                .any(|item| item.id == track),
            "shown track must return to the arrange lanes"
        );
    }

    #[test]
    fn ctx_strip_copy_paste_all_applies_as_one_undo_and_names_mismatch() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");

        let source = core.add_audio_track();
        assert_ne!(source, 0);
        assert!(core.set_track_name(source, "Source Vox"));
        assert!(core.add_plugin(source, 1), "compressor must add");
        assert!(core.set_plugin_parameter(source, 0, 0, 0.25));
        core.set_track_fader(source, 0.42);
        core.set_track_pan(source, -0.3);
        core.set_mute(source, true);

        let target_a = core.add_audio_track();
        assert_ne!(target_a, 0);
        assert!(core.set_track_name(target_a, "Target A"));
        assert!(
            core.add_plugin(target_a, 2),
            "gate must add as the old chain"
        );
        let target_b = core.add_audio_track();
        assert_ne!(target_b, 0);
        assert!(core.set_track_name(target_b, "Target B"));
        let instrument = core.add_instrument_track();
        assert_ne!(instrument, 0);
        assert!(core.set_track_name(instrument, "Keys Inst"));

        app.workspace_screen.set("ARRANGE".to_owned());
        app.refresh_arrange_state(&core);

        let document_track = |track_id: u32| {
            let document = core
                .project_document_snapshot_v2("Strip Clipboard Test", core.get_tempo())
                .expect("document snapshot must succeed");
            document
                .tracks
                .into_iter()
                .find(|track| track.id == track_id)
                .expect("track must be in the document snapshot")
        };

        // No-source feedback: paste before any copy, and copy with no
        // track selected, both refuse by name without touching tracks.
        invoke(&mut app, &format!("ctx.track.strip_paste.{target_a}"));
        assert_eq!(app.status.get(), "STRIP PASTE FAILED");
        let feedback = app.transport_feedback.get().unwrap_or_default();
        assert!(
            feedback.contains("clipboard empty"),
            "empty-clipboard paste must say so: {feedback}"
        );
        invoke(&mut app, "ctx.track.strip_copy.0");
        assert_eq!(app.status.get(), "STRIP COPY FAILED");
        let feedback = app.transport_feedback.get().unwrap_or_default();
        assert!(
            feedback.contains("no track selected"),
            "zero-track copy must say so: {feedback}"
        );
        assert_eq!(
            document_track(target_a).plugin_types,
            vec![2],
            "the refused attempts must leave chains untouched"
        );

        // Copy the source strip, then paste to all other tracks: both
        // audio targets take chain + strip, the instrument is refused
        // by name, and the whole paste is one undo step.
        let depth_before = core.undo_depth();
        invoke(&mut app, &format!("ctx.track.strip_copy.{source}"));
        assert_eq!(
            app.status.get(),
            "STRIP SETTINGS COPIED · Source Vox (Audio, 1 plugin(s))"
        );
        assert_eq!(app.transport_feedback.get(), None);
        assert_eq!(
            app.strip_settings_clipboard
                .get()
                .map(|snapshot| snapshot.source_track_id),
            Some(source)
        );

        invoke(&mut app, &format!("ctx.track.strip_paste_all.{source}"));
        assert_eq!(app.status.get(), "STRIP SETTINGS PASTED · 2 of 3 track(s)");
        let feedback = app.transport_feedback.get().unwrap_or_default();
        assert!(
            feedback.contains("Keys Inst"),
            "refusal must name the track: {feedback}"
        );
        assert!(
            feedback.contains("kind mismatch"),
            "refusal must name the reason: {feedback}"
        );
        assert!(feedback.contains("Audio"), "{feedback}");
        assert!(feedback.contains("Instrument"), "{feedback}");

        for target in [target_a, target_b] {
            let after = document_track(target);
            assert_eq!(
                after.plugin_types,
                vec![1],
                "chain must come from the source"
            );
            assert!(
                (after.volume - 0.42).abs() < 1e-4,
                "fader must paste: {}",
                after.volume
            );
            assert!(
                (after.pan + 0.3).abs() < 1e-4,
                "pan must paste: {}",
                after.pan
            );
            assert!(after.muted, "mute is part of the copied strip");
        }
        assert!(
            document_track(instrument).plugin_types.is_empty(),
            "the refused instrument must stay untouched"
        );

        assert_eq!(
            core.undo_depth(),
            depth_before + 1,
            "the whole paste must be exactly one undo step"
        );
        core.undo();
        assert_eq!(
            document_track(target_a).plugin_types,
            vec![2],
            "one undo must restore target A's chain"
        );
        assert!(
            document_track(target_b).plugin_types.is_empty(),
            "one undo must restore target B's chain"
        );
    }

    fn harness_texts(harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>) -> Vec<String> {
        // Upstream `texts()` (#132) supersedes the local tree walk:
        // it also covers SelectableText/TextWeighted/Markdown leaves
        // the old collector missed.
        harness.texts()
    }

    #[test]
    fn scale_factor_hook_and_event_stash_primary_scale_only() {
        // Batch 432 (#128): both delivery forms stash the primary
        // window's scale for the editor-scale publisher; secondary
        // windows and garbage values never land.
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        assert!(!app.on_scale_factor_changed(None, 2.0));
        assert_eq!(app.editor_content_scale, 2.0);
        assert!(!app.on_scale_factor_changed(Some("other"), 3.0));
        assert_eq!(app.editor_content_scale, 2.0);
        assert!(!app.on_scale_factor_changed(None, f64::NAN));
        assert!(!app.on_scale_factor_changed(None, 0.0));
        assert_eq!(app.editor_content_scale, 2.0);
        app.on_event(&ame_ui::event::AmeEvent::ScaleFactorChanged {
            window_key: None,
            scale_factor: 1.5,
        });
        assert_eq!(app.editor_content_scale, 1.5);
        app.on_event(&ame_ui::event::AmeEvent::ScaleFactorChanged {
            window_key: Some("other".to_owned()),
            scale_factor: 4.0,
        });
        assert_eq!(app.editor_content_scale, 1.5);
    }

    #[test]
    fn notation_key_button_writes_timeline_event_at_playhead_bar() {
        // Batch 478: KEY+ at bar 0 writes a beat-0 event one fifth
        // up from the derived C major (G major) through the core.
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.show_notation.set(true);
        app.workspace_screen.set("MIDI".to_owned());
        let core = app.core.clone().expect("headless core must exist");
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1600,
                height: 1200,
            },
        )
        .unwrap();
        harness.refresh().unwrap();
        let key_up = harness
            .find_button_by_action("notation.key_up")
            .expect("key-up button must paint in the notation header");
        assert!(harness.click_button(key_up).unwrap());
        assert_eq!(harness.app().status.get(), "KEY SIGNATURE G major AT BAR 0");
        let events: serde_json::Value =
            serde_json::from_str(&core.key_signature_events_json()).unwrap();
        assert_eq!(events.as_array().unwrap().len(), 1);
        assert_eq!(events[0]["beat"], 0.0);
        assert_eq!(events[0]["fifths"], 1);
        assert_eq!(events[0]["minor"], false);
    }

    #[test]
    fn notation_repeat_buttons_author_clear_and_undo_sections() {
        // Batch 573: ADD REPEAT authors the cycle range as a
        // persisted section (overlap refused), CLR REPEAT
        // clears all, and both edits undo through core history.
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.show_notation.set(true);
        app.workspace_screen.set("MIDI".to_owned());
        app.cycle_start_beats.set(4.0);
        app.cycle_end_beats.set(12.0);
        let core = app.core.clone().expect("headless core must exist");
        let section_count = |core: &HirariCore| -> usize {
            serde_json::from_str::<Vec<serde_json::Value>>(&core.repeat_sections_json())
                .map(|sections| sections.len())
                .unwrap_or(usize::MAX)
        };
        assert_eq!(section_count(&core), 0);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1600,
                height: 1200,
            },
        )
        .unwrap();
        harness.refresh().unwrap();
        let add_button = harness
            .find_button_by_action("notation.add_repeat_section")
            .expect("add-repeat button must paint in the notation header");
        assert!(harness.click_button(add_button).unwrap());
        assert_eq!(harness.app().status.get(), "REPEAT SECTION ADDED 4-12");
        assert_eq!(section_count(&core), 1);
        let stored: Vec<serde_json::Value> =
            serde_json::from_str(&core.repeat_sections_json()).unwrap();
        assert_eq!(stored[0]["start_beat"], 4.0);
        assert_eq!(stored[0]["end_beat"], 12.0);

        // Same range again: overlap refused, table unchanged.
        harness.refresh().unwrap();
        let add_again = harness
            .find_button_by_action("notation.add_repeat_section")
            .expect("add-repeat button must repaint");
        assert!(harness.click_button(add_again).unwrap());
        assert_eq!(
            section_count(&core),
            1,
            "overlap refusal leaves the table intact"
        );

        harness.refresh().unwrap();
        let clear_button = harness
            .find_button_by_action("notation.clear_repeat_sections")
            .expect("clear-repeat button must paint in the notation header");
        assert!(harness.click_button(clear_button).unwrap());
        assert_eq!(harness.app().status.get(), "REPEAT SECTIONS CLEARED (1)");
        assert_eq!(section_count(&core), 0);

        // One undo restores the clear; the next undoes the add.
        core.undo();
        assert_eq!(section_count(&core), 1, "undo restores the cleared section");
        core.undo();
        assert_eq!(
            section_count(&core),
            0,
            "second undo removes the added section"
        );
    }

    #[test]
    fn browser_column_footer_categories_packs_and_nav() {
        // The full ARRANGE tree needs more stack than the default test
        // thread on Linux (same reason as the centering scenario).
        let handle = std::thread::Builder::new()
            .stack_size(64 * 1024 * 1024)
            .spawn(browser_column_run)
            .unwrap();
        if let Err(panic) = handle.join() {
            std::panic::resume_unwind(panic);
        }
    }

    #[test]
    fn dialog_launchers_report_while_another_file_dialog_is_open() {
        // The remaining dialog launchers (AUDIO library SCAN button and
        // browser footer `+`, plus the File-menu archive / save-template
        // / MIDI import / MusicXML import arms) already refuse behind
        // the open save dialog or their own pending slot; they must
        // report that refusal like the Save As / project Open / export
        // / video cards' dialog-busy reports instead of dead-clicking
        // quietly (or stacking a picker behind the save dialog), and a
        // launch with no dialog open must still be admitted.
        let dir = std::env::temp_dir();
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.save_dialog_open.set(true);
        app.workspace_screen.set("AUDIO".to_owned());
        let viewport = ame_ui::app::Viewport {
            width: 2200,
            height: 1400,
        };
        let mut harness =
            ame_ui::testing::UiTestHarness::new(app, viewport).expect("harness must build");
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();
        ame_ui::platform::test_hooks::set_next_folder_dialog(&dir);
        let scan = harness
            .find_button_by_action("library.scan")
            .expect("AUDIO library SCAN button must paint");
        assert!(harness.click_button(scan).unwrap());
        assert_eq!(
            harness.app().status.get(),
            "LIBRARY SCAN: ANOTHER FILE DIALOG IS OPEN",
            "the SCAN button must report the dialog conflict"
        );
        assert!(
            harness.app().pending_library.borrow().is_empty(),
            "the SCAN button must not stack a folder picker behind the save dialog"
        );

        harness.app_mut().status.set(String::new());
        invoke(harness.app_mut(), "library.scan");
        assert_eq!(
            harness.app().status.get(),
            "LIBRARY SCAN: ANOTHER FILE DIALOG IS OPEN",
            "the library.scan action must report the dialog conflict"
        );
        assert!(harness.app().pending_library.borrow().is_empty());

        harness.app_mut().status.set(String::new());
        harness.app_mut().workspace_screen.set("ARRANGE".to_owned());
        let _ = harness.refresh();
        let footer = harness
            .find_button_by_action("library.scan")
            .expect("browser footer + must paint on ARRANGE");
        assert!(harness.click_button(footer).unwrap());
        assert_eq!(
            harness.app().status.get(),
            "LIBRARY SCAN: ANOTHER FILE DIALOG IS OPEN",
            "the browser footer + must report the dialog conflict"
        );
        assert!(
            harness.app().pending_library.borrow().is_empty(),
            "the browser footer + must not stack a folder picker"
        );

        let app = harness.app_mut();
        app.transport_feedback.set(None);
        app.open_archive_project_dialog();
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("ARCHIVE PROJECT: ANOTHER FILE DIALOG IS OPEN"),
        );
        assert!(app.pending_archive.borrow().is_empty());
        app.transport_feedback.set(None);
        app.open_save_template_dialog();
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("SAVE AS TEMPLATE: ANOTHER FILE DIALOG IS OPEN"),
        );
        assert!(app.pending_template.borrow().is_empty());
        app.transport_feedback.set(None);
        app.open_midi_import_dialog();
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("IMPORT MIDI: ANOTHER FILE DIALOG IS OPEN"),
        );
        assert!(app.pending_midi_import.borrow().is_empty());
        app.transport_feedback.set(None);
        app.open_musicxml_import_dialog();
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("IMPORT MUSICXML: ANOTHER FILE DIALOG IS OPEN"),
        );
        assert!(app.pending_musicxml_import.borrow().is_empty());
        assert!(
            app.save_dialog_open.get(),
            "the open dialog session stays owned by the save dialog"
        );

        // With no dialog open the same launcher still admits a launch.
        app.save_dialog_open.set(false);
        ame_ui::platform::test_hooks::set_next_file_dialog(dir.join("hirari-import.mid"));
        app.open_midi_import_dialog();
        assert_eq!(
            app.pending_midi_import.borrow().len(),
            1,
            "a MIDI import dialog must still launch while no other dialog is open"
        );
    }

    fn browser_column_run() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let viewport = ame_ui::app::Viewport {
            width: 2200,
            height: 1400,
        };
        let mut harness =
            ame_ui::testing::UiTestHarness::new(app, viewport).expect("harness must build");
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();

        // Favorites/Recent are removed (the preview catalog carries no
        // favorite flag or timestamp); Library/Projects remain.
        assert!(
            harness.find_button("Favorites").is_none(),
            "Favorites nav must be removed, not faked"
        );
        assert!(
            harness.find_button("Recent").is_none(),
            "Recent nav must be removed, not faked"
        );
        assert!(
            harness.find_button("Library").is_some(),
            "Library nav must remain"
        );
        assert!(
            harness.find_button("Projects").is_some(),
            "Projects nav must remain"
        );
        // The handler-less footer overflow glyph is gone.
        assert!(
            harness.find_button("•••").is_none(),
            "footer overflow glyph must be removed"
        );
        // Packs are de-styled labels: text paints, no button exists.
        assert!(
            harness.find_button("Luminé Core").is_none(),
            "pack rows must not be buttons"
        );
        let texts = harness_texts(&harness);
        assert!(
            texts.iter().any(|text| text == "Luminé Core"),
            "pack name must still paint as a label: {texts:?}"
        );
        assert!(
            texts.iter().any(|text| text == "Velvet Keys"),
            "pack name must still paint as a label"
        );

        // Sounds tier: a real button setting the same library_query
        // state the AUDIO library filter reads. Activation is pinned
        // through the button's action id (the close_guard overlay
        // precedent): the harness cannot retain layout for this
        // scroll-nested row, so a physical centre-click errors with
        // "missing retained layout node" even though the button
        // paints — the action event is the contract the runtime
        // dispatches, and the row's `on_press` sets the same state.
        assert!(
            harness.find_button("Drums").is_some(),
            "Sounds category row must paint as a button"
        );
        assert!(
            harness
                .find_button_by_action("browser.query.Drums")
                .is_some(),
            "Sounds category button must carry its query action"
        );
        invoke(harness.app_mut(), "browser.query.Drums");
        assert_eq!(harness.app().library_query.get(), "Drums");

        // Devices tier: likewise a query-setting button (the catalog
        // has no device-kind field, so this is the search-box term).
        harness.app_mut().library_query.set(String::new());
        let _ = harness.refresh();
        assert!(
            harness.find_button("Instruments").is_some(),
            "Devices row must paint as a button"
        );
        assert!(
            harness
                .find_button_by_action("browser.query.Instruments")
                .is_some(),
            "Devices button must carry its query action"
        );
        invoke(harness.app_mut(), "browser.query.Instruments");
        assert_eq!(harness.app().library_query.get(), "Instruments");

        // Footer `+`: same folder-pick slot as SCAN, once only while
        // that dialog is pending.
        harness.app_mut().library_query.set(String::new());
        let _ = harness.refresh();
        ame_ui::platform::test_hooks::set_next_folder_dialog(std::env::temp_dir());
        assert!(
            harness.find_button_by_action("library.scan").is_some(),
            "browser footer + must paint on ARRANGE"
        );
        invoke(harness.app_mut(), "library.scan");
        assert_eq!(
            harness.app().pending_library.borrow().len(),
            1,
            "footer + must occupy the pending library dialog slot"
        );
        assert!(dialog_slot_pending(&harness.app().pending_library));
        invoke(harness.app_mut(), "library.scan");
        assert_eq!(
            harness.app().pending_library.borrow().len(),
            1,
            "a second footer + activation must not stack behind the pending dialog"
        );

        // Batch 434 (#131): the real click path is LocalOnly — one
        // click launches exactly one folder dialog through the
        // guarded on_press, and a repeat click while pending does
        // not stack another.
        clear_dialog_slot(&harness.app().pending_library);
        let footer = harness
            .find_button_by_action("library.scan")
            .expect("browser footer + must paint on ARRANGE");
        assert!(harness.click_button(footer).unwrap());
        assert_eq!(
            harness.app().pending_library.borrow().len(),
            1,
            "one click must launch exactly one folder dialog"
        );
        let _ = harness.refresh();
        let footer = harness
            .find_button_by_action("library.scan")
            .expect("browser footer + must repaint on ARRANGE");
        let _ = harness.click_button(footer);
        assert_eq!(
            harness.app().pending_library.borrow().len(),
            1,
            "a second click while pending must not stack another dialog"
        );
    }

    #[test]
    fn native_menus_empty_on_linux_so_no_duplicate_fallback_bar() {
        // Batch 436 (#151/#201): on Linux AmeUI wraps the root view
        // in a menu bar built from native_menus(); Hirari's in-app
        // bar already serves Linux, so the native table must be
        // empty there (and remain the real table elsewhere).
        let context = StateContext::default();
        let app = create_app(&context, None, None);
        #[cfg(target_os = "linux")]
        assert!(
            app.native_menus().is_empty(),
            "Linux must not feed the in-window fallback bar (in-app bar only)"
        );
        #[cfg(not(target_os = "linux"))]
        assert!(
            !app.native_menus().is_empty(),
            "non-Linux platforms keep the real native menu table"
        );
    }

    #[test]
    fn about_modal_shows_version_and_project_and_dismisses() {
        let handle = std::thread::Builder::new()
            .stack_size(64 * 1024 * 1024)
            .spawn(about_modal_run)
            .unwrap();
        if let Err(panic) = handle.join() {
            std::panic::resume_unwind(panic);
        }
    }

    fn about_modal_run() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let viewport = ame_ui::app::Viewport {
            width: 2200,
            height: 1400,
        };
        let mut harness =
            ame_ui::testing::UiTestHarness::new(app, viewport).expect("harness must build");
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();
        let version_text = format!("Version {}", env!("CARGO_PKG_VERSION"));

        let texts = harness_texts(&harness);
        assert!(
            !texts.iter().any(|text| text == &version_text),
            "About version must not paint before help.about"
        );

        invoke(harness.app_mut(), "help.about");
        assert!(harness.app().about_open.get());
        let _ = harness.refresh();
        let texts = harness_texts(&harness);
        assert!(
            texts.iter().any(|text| text == &version_text),
            "About overlay must show the version: {texts:?}"
        );
        assert!(
            texts.iter().any(|text| text == "Untitled session"),
            "About overlay must name an untitled project"
        );
        assert!(
            texts.iter().any(|text| text == "Hirari"),
            "About overlay must show the app name"
        );

        assert!(
            harness.find_button_by_action("about.dismiss").is_some(),
            "About Dismiss button must paint"
        );
        // Dismissal is dispatched by action id exactly like
        // `close.cancel` (see the close_guard overlay test); the
        // harness centre-click does not retain layout for the
        // overlay foreground button in this tree.
        invoke(harness.app_mut(), "about.dismiss");
        assert!(
            !harness.app().about_open.get(),
            "Dismiss must clear the About overlay"
        );
        let _ = harness.refresh();
        let texts = harness_texts(&harness);
        assert!(
            !texts.iter().any(|text| text == &version_text),
            "About overlay must clear after Dismiss"
        );

        // With a project path open, About shows that path instead.
        *harness.app().project_path.borrow_mut() = Some("/tmp/about-modal-check.hirari".to_owned());
        invoke(harness.app_mut(), "help.about");
        assert!(harness.app().about_open.get());
        let _ = harness.refresh();
        let texts = harness_texts(&harness);
        assert!(
            texts
                .iter()
                .any(|text| text == "/tmp/about-modal-check.hirari"),
            "About overlay must show the current project path: {texts:?}"
        );
        invoke(harness.app_mut(), "about.dismiss");
        assert!(!harness.app().about_open.get());
    }
}

#[cfg(test)]
mod preview_tests {
    use super::*;

    #[test]
    fn previews_genesis_start_page() {
        let Ok(output) = std::env::var("HIRARI_GENESIS_SHOT") else {
            return;
        };
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        app.show_genesis.set(true);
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

#[cfg(test)]
mod migration_ui_tests {
    use super::*;

    fn invoke(app: &mut HirariAmeApp, action_id: &str) {
        app.on_event(&ame_ui::event::AmeEvent::ActionInvoked {
            target: ame_ui::view::ViewId(0),
            action_id: action_id.to_owned(),
            value: None,
        });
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
        std::fs::write(path, wav).expect("arrange test wav must be writable");
    }

    fn clip_start(app: &HirariAmeApp, track_id: u32, clip_id: i32) -> Option<f32> {
        app.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|track| track.id == track_id)
                .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
                .map(|clip| clip.start_beat)
        })
    }

    #[test]
    fn reaper_import_dialog_reports_and_overlay_opens_arrangement() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("MIDI".to_owned());
        ame_ui::platform::test_hooks::set_next_file_dialog(
            std::env::temp_dir().join("hirari-migration-arm.rpp"),
        );
        invoke(&mut app, "project.import_reaper");
        assert_eq!(
            app.pending_daw_import.borrow().len(),
            1,
            "the migration pick must occupy the pending slot"
        );
        app.save_dialog_open.set(true);
        invoke(&mut app, "project.import_reaper");
        assert_eq!(
            app.pending_daw_import.borrow().len(),
            1,
            "a second pick while a dialog is open must not stack"
        );
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("IMPORT REAPER: ANOTHER FILE DIALOG IS OPEN")
        );
        app.pending_daw_import.borrow_mut().clear();
        app.save_dialog_open.set(false);

        app.migration_report.set(
            serde_json::json!({
                "ok": true,
                "source": "REAPER .RPP",
                "file": "session.RPP",
                "tracks": 2,
                "regions": 1,
                "markers": 1,
                "skipped_items": 1,
                "missing_files": ["missing.wav"],
                "tempo_imported": true,
            })
            .to_string(),
        );
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1440,
                height: 900,
            },
        )
        .unwrap();
        let dismiss = harness
            .find_button_by_action("migration.dismiss")
            .expect("migration report Dismiss must paint");
        assert!(harness.click_button(dismiss).unwrap());
        assert!(harness.app().migration_report.get().is_empty());

        harness.app().migration_report.set(
            serde_json::json!({
                "ok": true,
                "source": "REAPER .RPP",
                "file": "session.RPP",
                "tracks": 2,
                "regions": 1,
                "markers": 1,
                "missing_files": [],
                "tempo_imported": false,
            })
            .to_string(),
        );
        harness.refresh().unwrap();
        let open = harness
            .find_button_by_action("migration.open_arrange")
            .expect("migration report Open Arrangement must paint");
        assert!(harness.click_button(open).unwrap());
        assert_eq!(harness.app().workspace_screen.get(), "ARRANGE");
        assert!(harness.app().migration_report.get().is_empty());
    }
}

#[cfg(test)]
mod screen_preview_tests {
    use super::*;

    fn preview_wav(path: &std::path::Path, frequency: f64, frames: u32) {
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
            let sample = (2.0 * std::f64::consts::PI * frequency * time).sin() * 0.5;
            wav.extend_from_slice(&((sample * 32_767.0) as i16).to_le_bytes());
        }
        std::fs::write(path, wav).expect("preview wav must write");
    }

    #[test]
    fn previews_workspace_screens() {
        let Ok(dir) = std::env::var("HIRARI_SCREEN_DIR") else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).expect("preview dir must create");
        let base =
            std::env::temp_dir().join(format!("hirari-screen-preview-{}", std::process::id()));
        std::fs::create_dir_all(&base).expect("preview temp dir must create");
        for (screen, name) in [
            ("ARRANGE", "arrange"),
            ("MIDI", "midi"),
            ("MIXER", "mixer"),
            ("AUDIO", "audio"),
            ("PROJECT", "project"),
            ("PLUGINS", "plugins"),
        ] {
            let context = ame_ui::app::StateContext::default();
            let app = create_app(&context, None, None);
            let core = app.core.clone().expect("headless core must exist");
            assert!(core.apply_audio_config(48_000, 512));
            let drums = core.add_audio_track();
            let synth = core.add_midi_track();
            let _ = core.set_track_name(drums, "DRUMS");
            let _ = core.set_track_name(synth, "SYNTH");
            let wav = base.join(format!("{name}-kick.wav"));
            preview_wav(&wav, 220.0, 24_000);
            let _ = core.add_region_at_beat(drums, wav.to_str().expect("path"), 4.0);
            let _ = core.upsert_marker(1, "Chorus", 8.0, "#646496");
            app.refresh_arrange_state(&core);
            app.markers.set(parse_markers(&core.markers_json()));
            app.show_genesis.set(false);
            app.workspace_screen.set(screen.to_owned());
            // Previews capture a settled screen, not a mid-fade frame.
            app.screen_fade_from.set(screen.to_owned());
            app.screen_fade.set(1.0);
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1440,
                    height: 900,
                },
            )
            .unwrap();
            harness
                .render_frame_png(&dir.join(format!("{name}.png")))
                .unwrap();
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn audits_workspace_screens() {
        if std::env::var("HIRARI_SCREEN_AUDIT").is_err() {
            return;
        }
        let context = ame_ui::app::StateContext::default();
        for screen in ["ARRANGE", "MIDI", "MIXER", "AUDIO", "PROJECT", "PLUGINS"] {
            let app = create_app(&context, None, None);
            let core = app.core.clone().expect("headless core must exist");
            let _ = core.apply_audio_config(48_000, 512);
            let drums = core.add_audio_track();
            let synth = core.add_midi_track();
            let _ = core.set_track_name(drums, "DRUMS");
            let _ = core.set_track_name(synth, "SYNTH");
            app.refresh_arrange_state(&core);
            app.show_genesis.set(false);
            app.workspace_screen.set(screen.to_owned());
            app.screen_fade_from.set(screen.to_owned());
            app.screen_fade.set(1.0);
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1440,
                    height: 900,
                },
            )
            .unwrap();
            let overflows = harness.layout_overflows();
            let clips = harness.paint_clips().unwrap_or_default();
            let a11y = harness.audit_accessibility();
            eprintln!(
                "SCREEN {screen}: overflows={} clips={} a11y_unlabeled={}/{}",
                overflows.len(),
                clips.len(),
                a11y.unlabeled_interactive_count,
                a11y.interactive_nodes
            );
            let find_desc = |id: ame_ui::view::ViewId| -> String {
                let mut stack = vec![&harness.tree().root];
                while let Some(node) = stack.pop() {
                    if node.id == id {
                        return format!("{:?}", node.kind).chars().take(140).collect();
                    }
                    stack.extend(&node.children);
                }
                String::new()
            };
            for (i, o) in overflows.iter().take(12).enumerate() {
                let pb = harness.layout_metrics(o.parent).map(|m| m.bounds);
                let nb = harness.layout_metrics(o.node).map(|m| m.bounds);
                eprintln!(
                    "  overflow[{i}] parent={:?} node={:?} x={:.1} y={:.1} pb={:?} nb={:?} p={} n={}",
                    o.parent, o.node, o.overflow_x, o.overflow_y, pb, nb, find_desc(o.parent), find_desc(o.node)
                );
            }
            for (i, c) in clips.iter().take(12).enumerate() {
                eprintln!("  clip[{i}] {:?}", c);
            }
            for role in a11y.unlabeled_roles.iter().take(20) {
                eprintln!("  unlabeled role={role}");
            }
        }
    }

    #[cfg(test)]
    mod layout_fit_tests {
        use super::*;

        #[test]
        fn wide_top_chrome_keeps_the_master_button_on_window() {
            let context = StateContext::default();
            let app = create_app(&context, None, None);
            app.show_genesis.set(false);
            app.workspace_screen.set("MASTER".to_owned());
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1440,
                    height: 900,
                },
            )
            .unwrap();
            let button = harness
                .find_button("MASTER")
                .expect("master knob must paint");
            let metrics = harness
                .layout_metrics(button)
                .expect("master knob must have layout metrics");
            let [x, _y, width, _height] = metrics.bounds;
            assert!(
                x >= 0.0 && x + width <= 1441.0,
                "master knob must stay inside the 1440px window: {:?}",
                metrics.bounds
            );
        }
    }
}

#[cfg(test)]
mod overflow_regression_tests {
    use super::*;

    #[test]
    fn all_workspace_screens_fit_with_no_overflows_or_unlabeled_controls() {
        let context = ame_ui::app::StateContext::default();
        for screen in ["ARRANGE", "MIDI", "MIXER", "AUDIO", "PROJECT", "PLUGINS"] {
            let app = create_app(&context, None, None);
            let core = app.core.clone().expect("headless core must exist");
            let _ = core.apply_audio_config(48_000, 512);
            let drums = core.add_audio_track();
            let synth = core.add_midi_track();
            let _ = core.set_track_name(drums, "DRUMS");
            let _ = core.set_track_name(synth, "SYNTH");
            app.refresh_arrange_state(&core);
            app.show_genesis.set(false);
            app.workspace_screen.set(screen.to_owned());
            app.screen_fade_from.set(screen.to_owned());
            app.screen_fade.set(1.0);
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1440,
                    height: 900,
                },
            )
            .unwrap();
            let overflows = harness.layout_overflows();
            assert!(
                overflows.is_empty(),
                "{screen} must have no layout overflows: {overflows:?}"
            );
            let a11y = harness.audit_accessibility();
            assert_eq!(
                a11y.unlabeled_interactive_count, 0,
                "{screen} interactive controls must be labeled: {:?}",
                a11y.unlabeled_roles
            );
        }
    }

    #[cfg(test)]
    mod focus_mode_layout_tests {
        use super::*;

        #[test]
        fn focus_mode_hides_the_side_panels_and_bottom_dock() {
            let context = StateContext::default();
            let app = create_app(&context, None, None);
            let core = app.core.clone().expect("headless core must exist");
            let _ = core.apply_audio_config(48_000, 512);
            let track = core.add_audio_track();
            let _ = core.set_track_name(track, "DRUMS");
            app.refresh_arrange_state(&core);
            app.show_genesis.set(false);
            app.workspace_screen.set("ARRANGE".to_owned());
            app.focus_mode.set(true);
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1440,
                    height: 900,
                },
            )
            .unwrap();
            assert!(
                harness.find_button("Library").is_none(),
                "focus mode must hide the browser column"
            );
            assert!(
                harness.find_button("Hide track").is_none(),
                "focus mode must hide the track inspector"
            );
            assert!(
                harness
                    .find_button_by_action("arrange.lock_toggle")
                    .is_some(),
                "the timeline toolbar must still paint"
            );
            assert!(
                harness.layout_overflows().is_empty(),
                "the focused desk must fit the window: {:?}",
                harness.layout_overflows()
            );

            harness.app_mut().focus_mode.set(false);
            harness.refresh().unwrap();
            assert!(
                harness.find_button("Library").is_some(),
                "leaving focus mode restores the browser"
            );
        }
    }
}

#[cfg(test)]
mod workspace_shortcut_tests {
    use super::*;

    #[test]
    fn workspace_shortcuts_reach_every_main_workspace() {
        for (key, screen) in [
            ("1", "ARRANGE"),
            ("2", "MIXER"),
            ("3", "MIDI"),
            ("4", "AUDIO"),
            ("5", "PLUGINS"),
            ("6", "MASTER"),
            ("7", "PROJECT"),
        ] {
            assert_eq!(workspace_shortcut_target(key), Some(screen));
        }
        assert_eq!(workspace_shortcut_target("8"), None);
        assert_eq!(workspace_shortcut_target("k"), None);
    }

    #[test]
    fn workspace_shortcut_switches_screen_and_keeps_plain_digits_for_tools() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.arrange_tool.set(0);
        let alt_ctrl = KeyModifiers {
            control: true,
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "3", alt_ctrl));
        assert_eq!(app.workspace_screen.get(), "MIDI");
        assert_eq!(
            app.arrange_tool.get(),
            0,
            "shortcut must not change the tool"
        );
        assert!(press(&mut app, "1", alt_ctrl));
        assert_eq!(app.workspace_screen.get(), "ARRANGE");
        assert!(press(&mut app, "2", KeyModifiers::default()));
        assert_eq!(app.arrange_tool.get(), 1, "plain digit stays the tool key");
    }

    fn press(app: &mut HirariAmeApp, key: &str, modifiers: KeyModifiers) -> bool {
        <HirariAmeApp as ame_ui::app::App>::on_shortcut(app, key, modifiers)
    }
}

impl HirariAmeApp {
    fn drain_spotlight_pending(&mut self) {
        let pending = self.spotlight_pending.get();
        if pending.is_empty() {
            return;
        }
        self.spotlight_pending.set(Vec::new());
        for key in pending {
            self.run_spotlight_selection_key(&key);
        }
    }
}

#[cfg(test)]
mod shell_ux_tests {
    use super::*;

    fn press(app: &mut HirariAmeApp, key: &str, modifiers: KeyModifiers) -> bool {
        <HirariAmeApp as ame_ui::app::App>::on_shortcut(app, key, modifiers)
    }

    fn invoke(app: &mut HirariAmeApp, action_id: &str) {
        app.on_event(&ame_ui::event::AmeEvent::ActionInvoked {
            target: ame_ui::view::ViewId(0),
            action_id: action_id.to_owned(),
            value: None,
        });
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
        std::fs::write(path, wav).expect("arrange test wav must be writable");
    }

    fn clip_start(app: &HirariAmeApp, track_id: u32, clip_id: i32) -> Option<f32> {
        app.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|track| track.id == track_id)
                .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
                .map(|clip| clip.start_beat)
        })
    }

    #[test]
    fn vertical_rail_toggles_from_keyboard_and_reaches_all_workspaces() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let alt_ctrl = KeyModifiers {
            control: true,
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "b", alt_ctrl));
        assert!(app.vertical_rail.get());
        let viewport = ame_ui::app::Viewport {
            width: 1440,
            height: 900,
        };
        let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();
        let mut placed = Vec::new();
        for id in [
            "workspace.arrange",
            "workspace.mixer",
            "workspace.midi",
            "workspace.audio",
            "workspace.plugins",
            "workspace.master",
            "workspace.project",
        ] {
            let button = harness
                .find_button_by_action(id)
                .unwrap_or_else(|| panic!("rail must carry {id}"));
            let bounds = harness.layout_metrics(button).unwrap().bounds;
            placed.push((id, f64::from(bounds[0]), f64::from(bounds[1])));
        }
        assert!(
            placed.iter().all(|(_, x, _)| (x - placed[0].1).abs() < 0.5),
            "rail buttons must share one column: {placed:?}"
        );
        assert!(
            placed.windows(2).all(|pair| pair[1].2 > pair[0].2),
            "rail buttons must stack downward: {placed:?}"
        );
        assert!(
            harness.layout_overflows().is_empty(),
            "the rail desk must fit the window: {:?}",
            harness.layout_overflows()
        );
        if let Ok(path) = std::env::var("HIRARI_RAIL_SHOT") {
            let _ = harness.render_frame_png(std::path::Path::new(&path));
        }
        for (id, screen) in [
            ("workspace.mixer", "MIXER"),
            ("workspace.midi", "MIDI"),
            ("workspace.audio", "AUDIO"),
            ("workspace.plugins", "PLUGINS"),
            ("workspace.master", "MASTER"),
            ("workspace.project", "PROJECT"),
            ("workspace.arrange", "ARRANGE"),
        ] {
            invoke(harness.app_mut(), id);
            harness.refresh().unwrap();
            assert_eq!(harness.app().workspace_screen.get(), screen, "{id}");
            let overflows = harness.layout_overflows();
            assert!(
                overflows.is_empty(),
                "the rail {screen} page must fit the window: {overflows:?}"
            );
            let a11y = harness.audit_accessibility();
            assert_eq!(
                a11y.unlabeled_interactive_count, 0,
                "the rail {screen} page must keep its controls labeled: {:?}",
                a11y.unlabeled_roles
            );
        }

        assert!(press(harness.app_mut(), "b", alt_ctrl));
        harness.refresh().unwrap();
        assert!(!harness.app().vertical_rail.get());
        let arrange = harness.find_button_by_action("workspace.arrange").unwrap();
        let mixer = harness.find_button_by_action("workspace.mixer").unwrap();
        let arrange_x = harness.layout_metrics(arrange).unwrap().bounds[0];
        let mixer_x = harness.layout_metrics(mixer).unwrap().bounds[0];
        assert!(
            mixer_x > arrange_x,
            "leaving the rail restores side-by-side tabs: {arrange_x} {mixer_x}"
        );
    }

    #[test]
    fn shortcut_help_opens_with_ctrl_slash_lists_bindings_and_closes() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let ctrl = KeyModifiers {
            control: true,
            ..Default::default()
        };
        assert!(press(&mut app, "/", ctrl));
        assert!(app.show_shortcut_help.get());
        let viewport = ame_ui::app::Viewport {
            width: 1440,
            height: 900,
        };
        let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();
        assert!(
            harness.find_button_by_action("shortcuts.dismiss").is_some(),
            "the cheatsheet must paint a Dismiss button"
        );
        let texts = harness.texts();
        for expected in [
            "Keyboard Shortcuts",
            "Play / Stop",
            "Cycle start / end",
            "Toggle vertical workspaces",
            "Command palette",
            "Duplicate selection",
            "Select previous / next track",
            "Track volume ±0.05",
            "Track pan ±0.05",
            "Arm / disarm selected track",
            "Duplicate selected track",
            "Undo history",
            "Previous / next marker",
            "Set cycle from selected clip",
            "Split clip / MIDI note at playhead",
            "Mute / unmute selected clip",
            "Hide track / show all hidden",
            "Adjust clip gain ±0.05",
            "Note velocity ±1 / Shift ±10",
            "Nudge selected notes",
            "Follow / legato selected notes",
            "Cycle snap division",
            "Cycle track color",
            "Zoom clip / fit / cycle",
            "Marker add / cycle / delete",
            "Scale automation ×1.10/×0.90",
            "Quantize track / snap ends",
            "Auto-scroll / toggle grid",
            "Hum / swing / groove / render",
            "Clear automation lane",
            "Strip width / hidden tracks",
        ] {
            assert!(
                texts.iter().any(|text| text == expected),
                "the cheatsheet must list {expected}: {texts:?}"
            );
        }
        let overflows = harness.layout_overflows();
        assert!(
            overflows.is_empty(),
            "the cheatsheet must fit the window: {overflows:?}"
        );
        if let Ok(path) = std::env::var("HIRARI_SHORTCUTS_SHOT") {
            let _ = harness.render_frame_png(std::path::Path::new(&path));
        }
        invoke(harness.app_mut(), "shortcuts.dismiss");
        assert!(!harness.app().show_shortcut_help.get());
        assert!(press(harness.app_mut(), "/", ctrl));
        assert!(press(
            harness.app_mut(),
            "Named(Escape)",
            KeyModifiers::default()
        ));
        assert!(
            !harness.app().show_shortcut_help.get(),
            "Escape closes the cheatsheet"
        );
    }

    #[test]
    fn arrange_keyboard_selects_tracks_and_nudges_clips() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let first = core.add_audio_track();
        let second = core.add_audio_track();
        assert_ne!(first, 0);
        assert_ne!(second, 0);
        assert!(core.set_track_name(first, "ALPHA"));
        assert!(core.set_track_name(second, "BETA"));
        let path = std::env::temp_dir().join(format!(
            "hirari-arrange-key-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 440.0, 4_800);
        assert!(core.add_region(first, path.to_str().expect("path"), 4.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.piano_track.set(first);

        assert!(press(&mut app, "Named(Down)", KeyModifiers::default()));
        assert_eq!(app.piano_track.get(), second, "Down selects the next track");
        assert!(press(&mut app, "Named(Up)", KeyModifiers::default()));
        assert_eq!(
            app.piano_track.get(),
            first,
            "Up selects the previous track"
        );
        assert!(press(&mut app, "Named(Up)", KeyModifiers::default()));
        assert_eq!(app.piano_track.get(), first, "Up clamps at the first track");
        app.workspace_screen.set("MIXER".to_owned());
        assert!(press(&mut app, "Named(Down)", KeyModifiers::default()));
        assert_eq!(
            app.piano_track.get(),
            second,
            "Down selects the next track on the Mixer page too"
        );
        assert!(press(&mut app, "Named(Up)", KeyModifiers::default()));
        assert_eq!(app.piano_track.get(), first);
        app.workspace_screen.set("ARRANGE".to_owned());

        let clip_id = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|track| track.id == first)
                    .and_then(|track| track.clips.first())
                    .map(|clip| clip.id)
            })
            .expect("seeded region publishes a clip");
        app.selected_clip.set(Some((first, clip_id)));
        let before = clip_start(&app, first, clip_id).expect("clip exists");
        let alt = KeyModifiers {
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "Named(Right)", alt));
        let after = clip_start(&app, first, clip_id).expect("clip exists");
        assert!(
            after > before,
            "Alt+Right nudges the clip right: {before} -> {after}"
        );
        assert!(core.undo_depth() > 0, "the nudge is one undo step");
        let ctrl = KeyModifiers {
            control: true,
            ..Default::default()
        };
        assert!(press(&mut app, "z", ctrl));
        assert!(
            app.status.get().starts_with("UNDO"),
            "Ctrl+Z reports the undo on the status line: {}",
            app.status.get()
        );
        let undone = clip_start(&app, first, clip_id).expect("clip exists after undo");
        assert!(
            (undone - before).abs() < 0.001,
            "undo restores the clip start: {undone} vs {before}"
        );
        assert!(press(&mut app, "Named(Left)", alt));
        let left = clip_start(&app, first, clip_id).expect("clip exists");
        assert!(
            left < before,
            "Alt+Left nudges the clip left: {before} -> {left}"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn edit_and_track_menu_actions_match_the_keyboard_paths() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let snapshot = app.menu_snapshot();
        let table = HirariAmeApp::build_menu_table(&snapshot);
        let has = |section: &str, id: &str| {
            table.iter().any(|(name, items)| {
                name == section && items.iter().any(|item| item.action_id == id)
            })
        };
        for id in [
            "edit.select_all",
            "edit.duplicate",
            "edit.delete",
            "edit.cut",
            "edit.copy",
            "edit.paste",
            "edit.undo_history",
        ] {
            assert!(has("Edit", id), "Edit menu must carry {id}");
        }
        assert!(has("Track", "track.rename_selected"));
        assert!(has("Track", "track.duplicate_selected"));
        assert!(has("Track", "track.show_all_hidden"));
        assert!(has("Track", "track.mute_selected"));
        assert!(has("Track", "track.solo_selected"));
        assert!(has("Track", "track.arm_selected"));
        assert!(has("Track", "track.phase_selected"));
        assert!(has("Track", "track.hide_selected"));
        for id in [
            "mix.center_selected",
            "mix.reset_volume_selected",
            "mix.reset_pan_selected",
            "mix.show_hidden",
            "mix.strip_width_minus",
            "mix.strip_width_plus",
        ] {
            assert!(has("Mix", id), "Mix menu must carry {id}");
        }
        assert!(has("Track", "track.strip_copy_selected"));
        assert!(has("Track", "track.strip_paste_selected"));
        assert!(has("Track", "track.strip_paste_all_selected"));
        assert!(has("Track", "track.delete_selected"));
        let color_submenu = table
            .iter()
            .find(|(name, _)| name == "Track")
            .and_then(|(_, items)| items.iter().find(|item| item.label == "Track Color"))
            .map(|item| item.submenu.len())
            .unwrap_or(0);
        assert!(
            color_submenu == crate::ui_shared::arrange_model::TRACK_COLOR_PALETTE.len(),
            "Track Color submenu must carry every palette color: {color_submenu}"
        );
        assert!(has("View", "workspace.master"));
        assert!(has("View", "workspace.project"));
        for id in [
            "arrange.zoom_in",
            "arrange.zoom_out",
            "arrange.fit",
            "arrange.zoom_selection",
            "arrange.prev_marker",
            "arrange.next_marker",
            "arrange.cycle_from_selection",
        ] {
            assert!(has("Arrange", id), "Arrange menu must carry {id}");
        }

        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-edit-menu-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 220.0, 4_800);
        assert!(core.add_region(track, path.to_str().expect("path"), 4.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.piano_track.set(track);

        invoke(&mut app, "edit.select_all");
        assert_eq!(
            app.selected_clips.get().len(),
            1,
            "Select All grabs the clip"
        );
        assert_eq!(app.status.get(), "1 CLIPS SELECTED");
        let clip_id = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|t| t.id == track)
                    .and_then(|t| t.clips.first())
                    .map(|clip| clip.id)
            })
            .expect("seeded region publishes a clip");
        app.selected_clip.set(Some((track, clip_id)));
        invoke(&mut app, "edit.copy");
        assert_eq!(app.status.get(), "CLIP COPIED");
        assert!(app.arrange_clip_clipboard.get().is_some());
        invoke(&mut app, "edit.duplicate");
        let after_duplicate = app.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|t| t.id == track)
                .map_or(0, |t| t.clips.len())
        });
        assert_eq!(after_duplicate, 2, "Duplicate adds a second clip");
        assert!(
            app.selected_clip.get().is_some(),
            "duplicate selects its copy"
        );
        invoke(&mut app, "edit.delete");
        let after_delete = app.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|t| t.id == track)
                .map_or(0, |t| t.clips.len())
        });
        assert_eq!(
            after_delete, 0,
            "Delete removes the whole effective selection (Select All plus the duplicate)"
        );
        assert!(
            app.effective_selected_clips().is_empty(),
            "Delete clears the selection"
        );

        invoke(&mut app, "track.mute_selected");
        let muted = app
            .tracks
            .with(|tracks| tracks.iter().find(|t| t.id == track).map(|t| t.muted));
        assert_eq!(muted, Some(true), "Track menu mutes the selected track");
        invoke(&mut app, "track.mute_selected");
        let muted = app
            .tracks
            .with(|tracks| tracks.iter().find(|t| t.id == track).map(|t| t.muted));
        assert_eq!(muted, Some(false));
        invoke(&mut app, "track.solo_selected");
        let solo = app
            .tracks
            .with(|tracks| tracks.iter().find(|t| t.id == track).map(|t| t.solo));
        assert_eq!(solo, Some(true), "Track menu solos the selected track");
        invoke(&mut app, "track.solo_selected");
        invoke(&mut app, "track.arm_selected");
        let armed = app.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|t| t.id == track)
                .map(|t| t.record_armed)
        });
        assert_eq!(armed, Some(true), "Track menu arms the selected track");
        invoke(&mut app, "track.phase_selected");
        let phase = app.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|t| t.id == track)
                .map(|t| t.phase_inverted)
        });
        assert_eq!(phase, Some(true), "Track menu inverts the selected phase");
        assert!(press(&mut app, "a", KeyModifiers::default()));
        let armed = app.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|t| t.id == track)
                .map(|t| t.record_armed)
        });
        assert_eq!(armed, Some(false), "A key toggles record arm");
        invoke(&mut app, "track.strip_copy_selected");
        assert!(
            app.strip_settings_clipboard.get().is_some(),
            "Track menu copies the selected track strip settings"
        );
        invoke(&mut app, "track.hide_selected");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .is_some_and(|t| t.hidden)),
            "Track menu hides the selected track"
        );
        invoke(&mut app, "track.show_all_hidden");
        assert!(
            app.tracks.with(|tracks| tracks.iter().all(|t| !t.hidden)),
            "Show All Hidden Tracks restores every hidden track"
        );
        assert!(press(&mut app, "h", KeyModifiers::default()));
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .is_some_and(|t| t.hidden)),
            "H hides the selected track"
        );
        assert!(press(&mut app, "h", KeyModifiers::default()));
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .is_some_and(|t| !t.hidden)),
            "H shows the selected track again"
        );
        assert!(press(
            &mut app,
            "H",
            KeyModifiers {
                shift: true,
                ..Default::default()
            }
        ));
        let first_color = {
            assert!(press(
                &mut app,
                "c",
                KeyModifiers {
                    shift: true,
                    ..Default::default()
                }
            ));
            app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|t| t.id == track)
                    .and_then(|t| t.visual_color)
            })
        };
        assert!(first_color.is_some(), "Shift+C applies a track color");
        assert!(press(
            &mut app,
            "c",
            KeyModifiers {
                shift: true,
                ..Default::default()
            }
        ));
        let second_color = app.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|t| t.id == track)
                .and_then(|t| t.visual_color)
        });
        assert!(
            second_color.is_some() && second_color != first_color,
            "Shift+C cycles to the next palette color: {first_color:?} -> {second_color:?}"
        );
        invoke(&mut app, "track.delete_selected");
        assert!(
            app.tracks
                .with(|tracks| tracks.iter().all(|t| t.id != track)),
            "Track menu deletes the selected track"
        );
        assert_eq!(app.piano_track.get(), 0, "deleting clears the selection");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn arrange_zoom_frames_the_selected_clip_and_fit_restores_the_desk() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-zoom-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 440.0, 96_000);
        assert!(core.add_region(track, path.to_str().expect("path"), 8.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.timeline_end_beats.set(32.0);
        let clip = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|t| t.id == track)
                    .and_then(|t| t.clips.first())
                    .map(|clip| (clip.id, clip.start_beat, clip.length_beats))
            })
            .expect("seeded region publishes a clip");
        app.selected_clip.set(Some((track, clip.0)));
        assert!(press(&mut app, "z", KeyModifiers::default()));
        let zoom = app.arrange_zoom.get();
        let scroll = app.arrange_scroll_beats.get();
        assert!(zoom > 1.0, "Z zooms past the fit view: {zoom}");
        let visible = 32.0 / f64::from(zoom);
        let start = f64::from(clip.1);
        let end = start + f64::from(clip.2);
        assert!(
            f64::from(scroll) <= start + 0.001 && f64::from(scroll) + visible >= end - 0.001,
            "the zoomed viewport must show the clip: scroll {scroll} visible {visible} clip {start}..{end}"
        );
        let shift = KeyModifiers {
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "Z", shift));
        assert_eq!(app.arrange_zoom.get(), 1.0, "Shift+Z fits the timeline");
        assert_eq!(app.arrange_scroll_beats.get(), 0.0);
        app.selected_clip.set(None);
        app.transport_feedback.set(None);
        assert!(press(&mut app, "z", KeyModifiers::default()));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("No clip selected")
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn track_rename_overlay_commits_and_cancels() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.set_track_name(track, "ALPHA"));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.piano_track.set(track);
        let alt_ctrl = KeyModifiers {
            control: true,
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "r", alt_ctrl));
        assert_eq!(app.track_rename_target.get(), track);
        assert_eq!(app.track_rename_text.get(), "ALPHA");
        let viewport = ame_ui::app::Viewport {
            width: 1440,
            height: 900,
        };
        let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();
        assert!(
            harness
                .find_button_by_action("track.rename.apply")
                .is_some(),
            "rename overlay must paint its Apply button"
        );
        let texts = harness.texts();
        assert!(
            texts.iter().any(|text| text == "Rename Track"),
            "rename overlay must paint its title: {texts:?}"
        );
        assert!(
            texts.iter().any(|text| text == "Current name: ALPHA"),
            "rename overlay must show the current name: {texts:?}"
        );
        assert!(
            harness.layout_overflows().is_empty(),
            "rename overlay must fit: {:?}",
            harness.layout_overflows()
        );
        if let Ok(path) = std::env::var("HIRARI_RENAME_SHOT") {
            let _ = harness.render_frame_png(std::path::Path::new(&path));
        }
        harness.app_mut().track_rename_text.set("  ".to_owned());
        invoke(harness.app_mut(), "track.rename.apply");
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("Track name cannot be empty")
        );
        assert_eq!(harness.app().track_rename_target.get(), track);
        harness.app_mut().track_rename_text.set("PADS".to_owned());
        invoke(harness.app_mut(), "track.rename.apply");
        assert_eq!(harness.app().track_rename_target.get(), 0);
        let renamed = harness.app().tracks.with(|tracks| {
            tracks
                .iter()
                .find(|item| item.id == track)
                .map(|item| item.name.clone())
        });
        assert_eq!(renamed.as_deref(), Some("PADS"));
        assert!(
            harness.app().status.get().contains("TRACK RENAMED"),
            "rename must report success: {}",
            harness.app().status.get()
        );

        // Menu-selected rename opens the overlay, Esc cancels it.
        harness.app_mut().piano_track.set(track);
        invoke(harness.app_mut(), "track.rename_selected");
        assert_eq!(harness.app().track_rename_target.get(), track);
        assert_eq!(harness.app().track_rename_text.get(), "PADS");
        assert!(press(
            harness.app_mut(),
            "Named(Escape)",
            KeyModifiers::default()
        ));
        assert_eq!(harness.app().track_rename_target.get(), 0);
    }

    #[test]
    fn mixer_shortcuts_adjust_selected_track_volume_and_pan() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.set_volume(track, 1.0));
        assert!(core.set_pan(track, 0.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("MIXER".to_owned());
        app.piano_track.set(track);
        let alt = KeyModifiers {
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "Named(Up)", alt));
        let volume = app
            .tracks
            .with(|tracks| tracks.iter().find(|t| t.id == track).map(|t| t.volume))
            .unwrap();
        assert!(
            volume > 1.0,
            "Alt+Up raises the selected track volume: {volume}"
        );
        assert!(
            app.status.get().starts_with("TRACK VOLUME"),
            "volume nudge must report: {}",
            app.status.get()
        );
        assert!(press(&mut app, "Named(Down)", alt));
        let volume = app
            .tracks
            .with(|tracks| tracks.iter().find(|t| t.id == track).map(|t| t.volume))
            .unwrap();
        assert!(
            (volume - 1.0).abs() < 0.001,
            "Alt+Down lowers it back: {volume}"
        );
        assert!(press(&mut app, "Named(Right)", alt));
        let pan = app
            .tracks
            .with(|tracks| tracks.iter().find(|t| t.id == track).map(|t| t.pan))
            .unwrap();
        assert!(pan > 0.0, "Alt+Right pans right: {pan}");
        assert!(
            app.status.get().starts_with("TRACK PAN"),
            "pan nudge must report: {}",
            app.status.get()
        );
        assert!(press(&mut app, "Named(Left)", alt));
        let pan = app
            .tracks
            .with(|tracks| tracks.iter().find(|t| t.id == track).map(|t| t.pan))
            .unwrap();
        assert!((pan - 0.0).abs() < 0.001, "Alt+Left pans back: {pan}");
        assert!(core.set_volume(track, 2.0));
        app.refresh_arrange_state(&core);
        assert!(press(&mut app, "Named(Up)", alt));
        assert_eq!(app.status.get(), "VOLUME AT MAXIMUM");
        app.piano_track.set(0);
        assert!(press(&mut app, "Named(Up)", alt));
        assert_eq!(app.status.get(), "No track selected");
    }

    #[test]
    fn audio_clip_process_menu_actions_normalize_gain_silence_and_undo() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-audio-process-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 220.0, 48_000);
        assert!(core.add_region(track, path.to_str().expect("path"), 4.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let clip = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .and_then(|candidate| candidate.clips.first())
                    .map(|clip| (track, clip.id))
            })
            .expect("seeded region must publish a clip");
        app.selected_clip.set(Some(clip));
        app.refresh_arrange_state(&core);
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        for id in [
            "arrange.audio_normalize",
            "arrange.audio_normalize_minus1db",
            "arrange.audio_remove_dc",
            "arrange.audio_gain_plus_3db",
            "arrange.audio_gain_minus_3db",
            "arrange.audio_silence",
            "arrange.audio_split_silence",
        ] {
            assert!(
                table.iter().any(|(name, items)| name == "Arrange"
                    && items.iter().any(|item| item.action_id == id)),
                "Arrange menu must carry {id}"
            );
        }
        let depth = core.undo_depth();
        let combo = KeyModifiers {
            control: true,
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "n", combo));
        assert_eq!(app.status.get(), "CLIP NORMALIZED");
        assert!(
            core.undo_depth() > depth,
            "normalize must record one undo step"
        );
        assert!(press(&mut app, "s", combo));
        assert!(
            app.transport_feedback.get().as_deref() == Some("No silence found in clip")
                || app.status.get().starts_with("CLIP SPLIT AT SILENCE"),
            "split-silence shortcut must report split or no-silence: status={} feedback={:?}",
            app.status.get(),
            app.transport_feedback.get()
        );
        invoke(&mut app, "arrange.audio_gain_plus_3db");
        assert_eq!(app.status.get(), "CLIP GAIN +3 dB");
        invoke(&mut app, "arrange.audio_remove_dc");
        assert_eq!(app.status.get(), "CLIP DC REMOVED");
        invoke(&mut app, "arrange.audio_silence");
        assert_eq!(app.status.get(), "CLIP SILENCED");
        app.selected_clip.set(None);
        invoke(&mut app, "arrange.audio_silence");
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("No clip selected")
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn arranger_section_menu_actions_edit_cycle_range_and_menu_ids() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-section-menu-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 330.0, 48_000);
        assert!(core.add_region_at_beat(track, path.to_str().expect("path"), 0.0));
        assert!(core.add_region_at_beat(track, path.to_str().expect("path"), 8.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        for id in [
            "arrange.section_move",
            "arrange.section_repeat",
            "arrange.section_copy",
            "arrange.section_delete",
            "arrange.section_bake",
            "arrange.section_replace",
        ] {
            assert!(
                table.iter().any(|(name, items)| name == "Arrange"
                    && items.iter().any(|item| item.action_id == id)),
                "Arrange menu must carry {id}"
            );
        }
        let clip_count = |app: &HirariAmeApp| {
            app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .map(|candidate| candidate.clips.len())
                    .unwrap_or(0)
            })
        };
        assert_eq!(clip_count(&app), 2);
        app.cycle_start_beats.set(0.0);
        app.cycle_end_beats.set(0.0);
        invoke(&mut app, "arrange.section_delete");
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Set a cycle range before editing a section")
        );
        app.cycle_start_beats.set(4.0);
        app.cycle_end_beats.set(12.0);
        invoke(&mut app, "arrange.section_delete");
        assert_eq!(app.status.get(), "SECTION DELETED");
        assert_eq!(
            clip_count(&app),
            1,
            "section delete removes the region starting inside the cycle"
        );
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(clip_count(&app), 2, "one undo restores the deleted section");
        app.cycle_start_beats.set(4.0);
        app.cycle_end_beats.set(12.0);
        let combo = KeyModifiers {
            control: true,
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "d", combo));
        assert_eq!(app.status.get(), "SECTION DUPLICATED");
        assert_eq!(
            clip_count(&app),
            3,
            "duplicate cycle range copies the enclosed region after the range"
        );
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(
            clip_count(&app),
            2,
            "one undo removes the duplicated section"
        );
        app.cycle_start_beats.set(4.0);
        app.cycle_end_beats.set(12.0);
        invoke(&mut app, "arrange.section_copy");
        assert_eq!(app.status.get(), "SECTION DUPLICATED");
        assert_eq!(clip_count(&app), 3);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn edit_invert_selection_inverts_clips_and_menu_exposes_invert() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-invert-clips-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 220.0, 4_800);
        assert!(core.add_region_at_beat(track, path.to_str().expect("path"), 0.0));
        assert!(core.add_region_at_beat(track, path.to_str().expect("path"), 6.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let clips: Vec<(u32, i32)> = app.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|candidate| candidate.id == track)
                .map(|candidate| {
                    candidate
                        .clips
                        .iter()
                        .map(|clip| (track, clip.id))
                        .collect()
                })
                .unwrap_or_default()
        });
        assert_eq!(clips.len(), 2);
        app.selected_clip.set(Some(clips[0]));
        app.selected_clips.set(Vec::new());
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        assert!(
            table.iter().any(|(name, items)| name == "Edit"
                && items
                    .iter()
                    .any(|item| item.action_id == "edit.invert_selection")),
            "Edit menu must carry edit.invert_selection"
        );
        let ctrl_shift = KeyModifiers {
            control: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "i", ctrl_shift));
        assert_eq!(app.status.get(), "1 CLIPS SELECTION INVERTED");
        assert_eq!(app.effective_selected_clips(), vec![clips[1]]);
        invoke(&mut app, "edit.invert_selection");
        assert_eq!(app.status.get(), "1 CLIPS SELECTION INVERTED");
        assert_eq!(app.effective_selected_clips(), vec![clips[0]]);
        app.selected_clip.set(None);
        app.selected_clips.set(Vec::new());
        assert!(press(&mut app, "i", ctrl_shift));
        assert_eq!(app.status.get(), "2 CLIPS SELECTION INVERTED");
        let mut selected = app.effective_selected_clips();
        selected.sort_unstable();
        let mut expected = clips.clone();
        expected.sort_unstable();
        assert_eq!(selected, expected);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn ctrl_alt_shift_e_splits_clips_with_crossfade_in_one_undo() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track_a = core.add_audio_track();
        let track_b = core.add_audio_track();
        assert_ne!(track_a, 0);
        assert_ne!(track_b, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-crossfade-split-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 220.0, 48_000);
        assert!(core.add_region_at_beat(track_a, path.to_str().expect("path"), 0.0));
        assert!(core.add_region_at_beat(track_b, path.to_str().expect("path"), 0.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let clip_for = |app: &HirariAmeApp, track: u32| {
            app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .and_then(|candidate| candidate.clips.first())
                    .map(|clip| (track, clip.id, clip.start_beat, clip.length_beats))
            })
        };
        let clip_a = clip_for(&app, track_a).expect("track A must publish a clip");
        let clip_b = clip_for(&app, track_b).expect("track B must publish a clip");
        app.selected_clip.set(Some((clip_a.0, clip_a.1)));
        app.selected_clips.set(vec![(clip_b.0, clip_b.1)]);
        app.playhead_beats.set(f64::from(clip_a.2 + clip_a.3 * 0.5));
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        assert!(
            table.iter().any(|(name, items)| name == "Arrange"
                && items
                    .iter()
                    .any(|item| item.action_id == "arrange.split_crossfade")),
            "Arrange menu must carry arrange.split_crossfade"
        );
        let clip_count = |app: &HirariAmeApp, track: u32| {
            app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .map(|candidate| candidate.clips.len())
                    .unwrap_or(0)
            })
        };
        assert_eq!(clip_count(&app, track_a), 1);
        assert_eq!(clip_count(&app, track_b), 1);
        let combo = KeyModifiers {
            control: true,
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "e", combo));
        assert!(
            app.status.get().starts_with("2 CLIPS SPLIT AT")
                && app.status.get().ends_with("WITH CROSSFADE"),
            "batch crossfade split status: {}",
            app.status.get()
        );
        assert_eq!(clip_count(&app, track_a), 2);
        assert_eq!(clip_count(&app, track_b), 2);
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(clip_count(&app, track_a), 1, "one undo restores track A");
        assert_eq!(clip_count(&app, track_b), 1, "one undo restores track B");
        app.selected_clip.set(None);
        app.selected_clips.set(Vec::new());
        assert!(press(&mut app, "e", combo));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("No clip selected")
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn bracket_keys_adjust_selected_clip_fades_and_menu() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-clip-fade-keys-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 220.0, 48_000);
        assert!(core.add_region_at_beat(track, path.to_str().expect("path"), 0.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let clip = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .and_then(|candidate| candidate.clips.first())
                    .map(|clip| (track, clip.id))
            })
            .expect("seeded region must publish a clip");
        app.selected_clip.set(Some(clip));
        app.refresh_arrange_state(&core);
        let fades = |app: &HirariAmeApp| {
            app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .and_then(|candidate| candidate.clips.first())
                    .map(|clip| (clip.fade_in, clip.fade_out))
                    .unwrap_or((0.0, 0.0))
            })
        };
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        for id in [
            "arrange.clip_fade_in_up",
            "arrange.clip_fade_in_down",
            "arrange.clip_fade_out_up",
            "arrange.clip_fade_out_down",
        ] {
            assert!(
                table.iter().any(|(name, items)| name == "Arrange"
                    && items.iter().any(|item| item.action_id == id)),
                "Arrange menu must carry {id}"
            );
        }
        assert!(press(&mut app, "]", KeyModifiers::default()));
        assert_eq!(app.status.get(), "CLIP FADE IN 5%");
        assert!((fades(&app).0 - 0.05).abs() < 1.0e-3);
        assert!(press(&mut app, "]", KeyModifiers::default()));
        assert_eq!(app.status.get(), "CLIP FADE IN 10%");
        assert!((fades(&app).0 - 0.10).abs() < 1.0e-3);
        assert!(press(&mut app, "[", KeyModifiers::default()));
        assert_eq!(app.status.get(), "CLIP FADE IN 5%");
        let shift = KeyModifiers {
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "]", shift));
        assert_eq!(app.status.get(), "CLIP FADE OUT 5%");
        assert!((fades(&app).1 - 0.05).abs() < 1.0e-3);
        invoke(&mut app, "arrange.clip_fade_out_down");
        assert_eq!(app.status.get(), "CLIP FADE OUT 0%");
        assert!(fades(&app).1.abs() < 1.0e-3);
        invoke(&mut app, "arrange.clip_fade_in_up");
        assert_eq!(app.status.get(), "CLIP FADE IN 10%");
        core.undo();
        app.refresh_arrange_state(&core);
        assert!(
            (fades(&app).0 - 0.05).abs() < 1.0e-3,
            "one undo restores the previous fade: {:?}",
            fades(&app)
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn ctrl_alt_shift_h_moves_selected_clips_to_playhead_as_a_group() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-move-playhead-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 220.0, 4_800);
        assert!(core.add_region_at_beat(track, path.to_str().expect("path"), 0.0));
        assert!(core.add_region_at_beat(track, path.to_str().expect("path"), 6.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let clips = |app: &HirariAmeApp| {
            let mut values: Vec<(u32, i32, f32)> = app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .map(|candidate| {
                        candidate
                            .clips
                            .iter()
                            .map(|clip| (track, clip.id, clip.start_beat))
                            .collect()
                    })
                    .unwrap_or_default()
            });
            values.sort_by(|a, b| a.2.total_cmp(&b.2));
            values
        };
        let before = clips(&app);
        assert_eq!(before.len(), 2);
        app.selected_clip.set(Some((before[0].0, before[0].1)));
        app.selected_clips.set(vec![(before[1].0, before[1].1)]);
        app.playhead_beats.set(20.0);
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        assert!(
            table.iter().any(|(name, items)| name == "Arrange"
                && items
                    .iter()
                    .any(|item| item.action_id == "arrange.move_to_playhead")),
            "Arrange menu must carry arrange.move_to_playhead"
        );
        let combo = KeyModifiers {
            control: true,
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "h", combo));
        assert_eq!(app.status.get(), "2 CLIPS MOVED TO PLAYHEAD @ 20.00 BEATS");
        let after = clips(&app);
        assert!((after[0].2 - 20.0).abs() < 0.05);
        assert!(
            (after[1].2 - 26.0).abs() < 0.05,
            "relative offset is preserved: {after:?}"
        );
        core.undo();
        app.refresh_arrange_state(&core);
        let restored = clips(&app);
        assert!((restored[0].2 - before[0].2).abs() < 0.05);
        assert!((restored[1].2 - before[1].2).abs() < 0.05);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn marker_navigation_and_cycle_from_selection_shortcuts() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        assert!(core.upsert_marker(1, "Intro", 4.0, "#646496"));
        assert!(core.upsert_marker(2, "Chorus", 8.0, "#646496"));
        let snapshot = app.menu_snapshot();
        let table = HirariAmeApp::build_menu_table(&snapshot);
        let arrange_has = |id: &str| {
            table.iter().any(|(name, items)| {
                name == "Arrange" && items.iter().any(|item| item.action_id == id)
            })
        };
        for id in [
            "arrange.add_marker",
            "arrange.prev_marker",
            "arrange.next_marker",
            "arrange.cycle_from_selection",
            "arrange.split_at_playhead",
            "arrange.mute_selected_clip",
            "arrange.reverse_selected_clip",
            "arrange.lock_selected_clip",
            "arrange.clip_gain_up",
            "arrange.clip_gain_down",
            "arrange.reset_clip_gain",
            "arrange.reset_clip_fades",
            "arrange.cycle_clip_loop",
            "arrange.cycle_clip_fade_in_shape",
            "arrange.cycle_clip_fade_out_shape",
            "arrange.clip_pitch_up",
            "arrange.clip_pitch_down",
            "arrange.reset_clip_pitch",
            "arrange.reset_clip_trim",
            "arrange.fill_cycle",
            "arrange.ripple_delete",
            "arrange.cycle_auto_curve",
            "arrange.auto_add_point",
            "arrange.auto_lane_clear",
            "arrange.cycle_from_marker",
            "arrange.zoom_cycle",
            "arrange.delete_marker",
            "arrange.auto_scroll_toggle",
        ] {
            assert!(arrange_has(id), "Arrange menu must carry {id}");
        }
        app.refresh_arrange_state(&core);
        app.markers.set(parse_markers(&core.markers_json()));
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.playhead_beats.set(0.0);
        let ctrl = KeyModifiers {
            control: true,
            ..Default::default()
        };
        assert!(press(&mut app, "Named(Right)", ctrl));
        assert!((app.playhead_beats.get() - 4.0).abs() < 0.001);
        assert!(app.status.get().contains("Intro"));
        assert!(press(&mut app, "Named(Right)", ctrl));
        assert!((app.playhead_beats.get() - 8.0).abs() < 0.001);
        assert!(press(&mut app, "Named(Right)", ctrl));
        assert_eq!(app.status.get(), "NO NEXT MARKER");
        assert!(press(&mut app, "Named(Left)", ctrl));
        assert!((app.playhead_beats.get() - 4.0).abs() < 0.001);
        invoke(&mut app, "arrange.next_marker");
        assert!((app.playhead_beats.get() - 8.0).abs() < 0.001);
        invoke(&mut app, "arrange.prev_marker");
        assert!((app.playhead_beats.get() - 4.0).abs() < 0.001);
        app.playhead_beats.set(3.0);
        let shift_m = KeyModifiers {
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "m", shift_m));
        assert_eq!(app.markers.get().len(), 3, "Shift+M adds a marker");
        assert!(
            app.markers.get().iter().any(|marker| marker.beat == 3.0),
            "the new marker lands on the playhead beat"
        );
        assert!(app.status.get().contains("MARKER ADDED"));
        invoke(&mut app, "arrange.add_marker");
        assert_eq!(app.markers.get().len(), 4, "Arrange menu adds a marker too");
        invoke(&mut app, "arrange.delete_marker");
        assert_eq!(
            app.markers.get().len(),
            3,
            "Delete Marker at Playhead removes the marker on the playhead"
        );
        assert!(app.status.get().starts_with("MARKER DELETED"));

        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-cycle-sel-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 330.0, 4_800);
        assert!(core.add_region(track, path.to_str().expect("path"), 4.0));
        app.refresh_arrange_state(&core);
        let clip = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|t| t.id == track)
                    .and_then(|t| t.clips.first())
                    .map(|clip| (clip.id, clip.start_beat, clip.length_beats))
            })
            .expect("seeded region publishes a clip");
        app.selected_clip.set(Some((track, clip.0)));
        let shift = KeyModifiers {
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "l", shift));
        assert!(app.loop_enabled.get(), "Shift+L enables the cycle");
        assert!((app.cycle_start_beats.get() - clip.1).abs() < 0.001);
        assert!((app.cycle_end_beats.get() - (clip.1 + clip.2)).abs() < 0.001);
        assert!(
            app.status.get().starts_with("CYCLE RANGE"),
            "cycle from selection must report: {}",
            app.status.get()
        );
        let alt_ctrl = KeyModifiers {
            control: true,
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "z", alt_ctrl));
        assert!(
            app.arrange_zoom.get() > 1.0,
            "Ctrl+Alt+Z zooms to the cycle range"
        );
        assert!(
            app.status.get().starts_with("ZOOM TO CYCLE"),
            "zoom to cycle must report: {}",
            app.status.get()
        );
        let gain_before = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|t| t.id == track)
                    .and_then(|t| t.clips.first())
                    .map(|clip| clip.gain)
            })
            .unwrap();
        let alt_key = KeyModifiers {
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "Named(Up)", alt_key));
        let gain_up = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|t| t.id == track)
                    .and_then(|t| t.clips.first())
                    .map(|clip| clip.gain)
            })
            .unwrap();
        assert!(
            gain_up > gain_before,
            "Alt+Up raises the selected clip gain: {gain_before} -> {gain_up}"
        );
        assert!(
            app.status.get().starts_with("CLIP GAIN"),
            "gain nudge must report dB: {}",
            app.status.get()
        );
        assert!(press(&mut app, "Named(Down)", alt_key));
        let gain_back = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|t| t.id == track)
                    .and_then(|t| t.clips.first())
                    .map(|clip| clip.gain)
            })
            .unwrap();
        assert!((gain_back - gain_before).abs() < 0.001);
        app.playhead_beats.set(f64::from(clip.1 + clip.2 * 0.5));
        assert!(press(&mut app, "e", ctrl));
        let split_count = app.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|t| t.id == track)
                .map_or(0, |t| t.clips.len())
        });
        assert_eq!(split_count, 2, "Ctrl+E splits the selected clip");
        assert!(
            app.status.get().starts_with("CLIP SPLIT"),
            "split must report: {}",
            app.status.get()
        );
        invoke(&mut app, "arrange.split_at_playhead");
        assert!(
            app.transport_feedback
                .get()
                .as_deref()
                .is_some_and(|msg| msg.contains("Playhead must be inside")),
            "menu split outside the clip reports the playhead rule"
        );
        app.selected_clip.set(None);
        app.transport_feedback.set(None);
        assert!(press(&mut app, "l", shift));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("No clip selected")
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn track_duplicate_mixer_reset_and_undo_history_actions() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.set_track_name(track, "ALPHA"));
        assert!(core.set_volume(track, 0.5));
        assert!(core.set_pan(track, -0.5));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.piano_track.set(track);
        let before_tracks = app.tracks.get().len();
        let alt_ctrl = KeyModifiers {
            control: true,
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "d", alt_ctrl));
        assert_eq!(
            app.tracks.get().len(),
            before_tracks + 1,
            "Ctrl+Alt+D duplicates the selected track"
        );
        let copy = app.piano_track.get();
        assert_ne!(copy, track, "the duplicate becomes selected");
        let copy_name = app
            .tracks
            .with(|tracks| tracks.iter().find(|t| t.id == copy).map(|t| t.name.clone()))
            .unwrap_or_default();
        assert!(
            copy_name.contains("ALPHA"),
            "duplicate keeps the source name with a copy suffix: {copy_name}"
        );
        assert!(core.undo_depth() > 0, "duplicate records one undo step");

        invoke(&mut app, "mix.reset_volume_selected");
        assert_eq!(
            app.tracks
                .with(|tracks| tracks.iter().find(|t| t.id == copy).map(|t| t.volume)),
            Some(1.0),
            "Mix menu reset returns the selected fader to unity"
        );
        invoke(&mut app, "mix.reset_pan_selected");
        assert_eq!(
            app.tracks
                .with(|tracks| tracks.iter().find(|t| t.id == copy).map(|t| t.pan)),
            Some(0.0),
            "Mix menu reset centers the selected pan"
        );
        assert!(press(&mut app, "h", alt_ctrl));
        assert!(
            app.show_undo_history_overlay.get(),
            "Ctrl+Alt+H opens the Undo History overlay"
        );
        assert_eq!(app.status.get(), "UNDO HISTORY");
        assert_eq!(
            app.workspace_screen.get(),
            "ARRANGE",
            "Undo History no longer leaves the current workspace"
        );
        invoke(&mut app, "history.overlay.dismiss");
        assert!(!app.show_undo_history_overlay.get());
        invoke(&mut app, "edit.undo_history");
        assert!(app.show_undo_history_overlay.get());
        app.workspace_screen.set("PROJECT".to_owned());
        invoke(&mut app, "edit.undo_history");
        assert_eq!(app.workspace_screen.get(), "PROJECT");
        let viewport = ame_ui::app::Viewport {
            width: 1440,
            height: 900,
        };
        let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();
        assert!(
            harness
                .find_button_by_action("history.overlay.dismiss")
                .is_some(),
            "Undo History overlay must paint a Close button"
        );
        assert!(
            harness.layout_overflows().is_empty(),
            "Undo History overlay must fit the window: {:?}",
            harness.layout_overflows()
        );
        let depth_before = core.undo_depth();
        assert!(
            depth_before > 0,
            "duplicate step must leave an undo entry to step through"
        );
        assert!(press(
            harness.app_mut(),
            "Named(Up)",
            KeyModifiers::default()
        ));
        assert_eq!(
            core.undo_depth(),
            depth_before - 1,
            "Up in the Undo History overlay steps one undo back"
        );
        assert!(
            harness.app().show_undo_history_overlay.get(),
            "stepping keeps the Undo History overlay open"
        );
        assert!(press(
            harness.app_mut(),
            "Named(Down)",
            KeyModifiers::default()
        ));
        assert_eq!(
            core.undo_depth(),
            depth_before,
            "Down in the Undo History overlay steps one redo forward"
        );
        assert!(press(
            harness.app_mut(),
            "Named(Escape)",
            KeyModifiers::default()
        ));
        assert!(!harness.app().show_undo_history_overlay.get());
        assert_eq!(
            parse_ctx_menu_action("ctx.track.duplicate.4"),
            Some(CtxMenuAction::TrackDuplicate(4))
        );
    }

    #[test]
    fn mixer_keyboard_selection_centers_the_strip_in_a_large_session() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let mut ids = Vec::new();
        for _ in 0..24 {
            let id = core.add_audio_track();
            assert_ne!(id, 0);
            ids.push(id);
        }
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("MIXER".to_owned());
        app.viewport_width.set(1024);
        app.mixer_canvas_scale_x = 1.0;
        app.mixer_scroll_offset.set(0.0);
        app.piano_track.set(ids[19]);
        assert!(press(&mut app, "Named(Down)", KeyModifiers::default()));
        assert_eq!(app.piano_track.get(), ids[20]);
        assert!(
            app.mixer_scroll_offset.get() > 0.0,
            "arrow selection must center the off-screen strip: {}",
            app.mixer_scroll_offset.get()
        );
        assert!(
            app.status.get().starts_with("TRACK "),
            "selection status must still name the track: {}",
            app.status.get()
        );
    }

    #[test]
    fn context_menu_duplicates_the_clicked_clip() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-ctx-dup-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 330.0, 4_800);
        assert!(core.add_region(track, path.to_str().expect("path"), 4.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let clip_id = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|t| t.id == track)
                    .and_then(|t| t.clips.first())
                    .map(|clip| clip.id)
            })
            .expect("seeded region publishes a clip");
        invoke(&mut app, &format!("ctx.clip.duplicate.{track}.{clip_id}"));
        let clips = app.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|t| t.id == track)
                .map_or(0, |t| t.clips.len())
        });
        assert_eq!(clips, 2, "context Duplicate clip adds one region");
        let selected = app.selected_clip.get().expect("duplicate selects its copy");
        invoke(&mut app, "ctx.clip.copy.placeholder");
        assert!(app.arrange_clip_clipboard.get().is_none());
        invoke(
            &mut app,
            &format!("ctx.clip.copy.{}.{}", selected.0, selected.1),
        );
        assert!(
            app.arrange_clip_clipboard.get().is_some(),
            "context Copy clip fills the clip clipboard"
        );
        invoke(
            &mut app,
            &format!("ctx.clip.cut.{}.{}", selected.0, selected.1),
        );
        let clips = app.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|t| t.id == track)
                .map_or(0, |t| t.clips.len())
        });
        assert_eq!(clips, 1, "context Cut clip removes the cut clip");
        let remaining = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|t| t.id == track)
                    .and_then(|t| t.clips.first())
                    .map(|clip| clip.id)
            })
            .unwrap();
        invoke(&mut app, &format!("ctx.clip.mute.{track}.{remaining}"));
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .and_then(|t| t.clips.first())
                .is_some_and(|clip| clip.muted)),
            "context Mute clip mutes the clip"
        );
        assert_eq!(app.status.get(), "CLIP MUTED");
        app.selected_clip.set(Some((track, remaining)));
        assert!(press(
            &mut app,
            "m",
            KeyModifiers {
                control: true,
                shift: true,
                ..Default::default()
            }
        ));
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .and_then(|t| t.clips.first())
                .is_some_and(|clip| !clip.muted)),
            "Ctrl+Shift+M unmutes the selected clip"
        );
        invoke(&mut app, "arrange.mute_selected_clip");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .and_then(|t| t.clips.first())
                .is_some_and(|clip| clip.muted)),
            "Arrange menu mutes the selected clip"
        );
        invoke(&mut app, &format!("ctx.clip.reverse.{track}.{remaining}"));
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .and_then(|t| t.clips.first())
                .is_some_and(|clip| clip.reverse)),
            "context Reverse clip reverses the clip"
        );
        assert_eq!(app.status.get(), "CLIP REVERSED");
        invoke(&mut app, &format!("ctx.clip.lock.{track}.{remaining}"));
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .and_then(|t| t.clips.first())
                .is_some_and(|clip| clip.locked)),
            "context Lock clip locks the clip"
        );
        assert_eq!(app.status.get(), "CLIP LOCKED");
        app.transport_feedback.set(None);
        invoke(&mut app, "arrange.reverse_selected_clip");
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Selected clip is locked"),
            "a locked clip refuses reverse"
        );
        invoke(&mut app, "arrange.lock_selected_clip");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .and_then(|t| t.clips.first())
                .is_some_and(|clip| !clip.locked)),
            "Arrange menu unlocks the selected clip"
        );
        invoke(&mut app, "arrange.reverse_selected_clip");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .and_then(|t| t.clips.first())
                .is_some_and(|clip| !clip.reverse)),
            "Arrange menu unreverses the selected clip"
        );
        assert_eq!(app.status.get(), "CLIP UNREVERSED");
        assert!(core.set_region_gain(track, remaining as u32, 0.5));
        assert!(core.set_region_fades(track, remaining as u32, 0.2, 0.3));
        assert!(core.set_region_loop_count(track, remaining as u32, 2));
        app.refresh_arrange_state(&core);
        app.selected_clip.set(Some((track, remaining)));
        invoke(
            &mut app,
            &format!("ctx.clip.gain_reset.{track}.{remaining}"),
        );
        assert_eq!(app.status.get(), "CLIP GAIN RESET");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .and_then(|t| t.clips.first())
                .is_some_and(|clip| (clip.gain - 1.0).abs() < 1.0e-5)),
            "context Reset clip gain restores unity gain"
        );
        invoke(
            &mut app,
            &format!("ctx.clip.fades_reset.{track}.{remaining}"),
        );
        assert_eq!(app.status.get(), "CLIP FADES RESET");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .and_then(|t| t.clips.first())
                .is_some_and(|clip| clip.fade_in.abs() < 1.0e-5 && clip.fade_out.abs() < 1.0e-5)),
            "context Reset clip fades clears both fades"
        );
        invoke(
            &mut app,
            &format!("ctx.clip.loop_cycle.{track}.{remaining}"),
        );
        assert_eq!(app.status.get(), "CLIP LOOP 4×");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .and_then(|t| t.clips.first())
                .is_some_and(|clip| clip.loop_count == 4)),
            "context Cycle clip loop advances 2 -> 4"
        );
        invoke(&mut app, "arrange.cycle_clip_loop");
        assert_eq!(app.status.get(), "CLIP LOOP 1×");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .and_then(|t| t.clips.first())
                .is_some_and(|clip| clip.loop_count == 1)),
            "Arrange menu Cycle Clip Loop wraps 4 -> 1"
        );
        invoke(
            &mut app,
            &format!("ctx.clip.fade_in_shape.{track}.{remaining}"),
        );
        assert_eq!(app.status.get(), "FADE IN SHAPE S-CURVE");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .and_then(|t| t.clips.first())
                .is_some_and(|clip| clip.fade_in_shape == 1)),
            "context Cycle fade in shape advances the in-edge shape"
        );
        invoke(&mut app, "arrange.cycle_clip_fade_out_shape");
        assert_eq!(app.status.get(), "FADE OUT SHAPE S-CURVE");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .and_then(|t| t.clips.first())
                .is_some_and(|clip| clip.fade_out_shape == 1)),
            "Arrange menu Cycle Clip Fade Out Shape advances the out-edge shape"
        );
        invoke(&mut app, &format!("ctx.clip.pitch_up.{track}.{remaining}"));
        assert_eq!(app.status.get(), "CLIP PITCH +1.0 st");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .and_then(|t| t.clips.first())
                .is_some_and(|clip| (clip.pitch_semitones - 1.0).abs() < 1.0e-4)),
            "context Raise clip pitch +1 shifts pitch"
        );
        invoke(&mut app, "arrange.clip_pitch_down");
        assert_eq!(app.status.get(), "CLIP PITCH +0.0 st");
        assert!(core.set_region_trim(track, remaining as u32, 0.25, 0.75));
        app.refresh_arrange_state(&core);
        app.selected_clip.set(Some((track, remaining)));
        invoke(
            &mut app,
            &format!("ctx.clip.trim_reset.{track}.{remaining}"),
        );
        assert_eq!(app.status.get(), "CLIP TRIM RESET");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .and_then(|t| t.clips.first())
                .is_some_and(
                    |clip| clip.trim_start.abs() < 1.0e-5 && (clip.trim_end - 1.0).abs() < 1.0e-5
                )),
            "context Reset clip trim restores the full source window"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn modal_entrance_fade_starts_partial_and_settles() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.about_open.set(true);
        let _ = app.describe();
        assert_eq!(
            app.modal_fade.get(),
            0.2,
            "a freshly opened modal starts partially faded in"
        );
        for _ in 0..4 {
            let _ = app.describe();
        }
        assert_eq!(app.modal_fade.get(), 1.0, "the modal reaches full opacity");
        app.about_open.set(false);
        let _ = app.describe();
        assert_eq!(app.modal_fade.get(), 1.0);
    }

    #[test]
    fn clip_drag_preview_reports_live_status() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-drag-status-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 440.0, 96_000);
        assert!(core.add_region(track, path.to_str().expect("path"), 4.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 32.0, 1, 1.0, 0.0);
        app.arrange_geometry = geometry;
        app.arrange_bounds = (0.0, 0.0, 1100.0, 400.0);
        app.arrange_snap_division.set(16.0);
        let (clip_id, clip_start) = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|t| t.id == track)
                    .and_then(|t| t.clips.first())
                    .map(|clip| (clip.id, clip.start_beat))
            })
            .expect("seeded region publishes a clip");
        let down_x = f64::from(geometry.header_width)
            + f64::from(clip_start) * f64::from(geometry.px_per_beat);
        let down_y = f64::from(geometry.ruler_height + geometry.lane_height * 0.5);
        app.move_clip = Some((track, clip_id));
        app.move_start_beat = clip_start;
        app.down_x = down_x;
        app.down_y = down_y;
        app.move_delta_beats = 0.0;
        app.move_destination = Some(track);
        let event = CanvasPointerEvent {
            phase: CanvasPointerPhase::Moved,
            kind: ame_ui::app::CanvasPointerKind::Mouse,
            pointer_id: None,
            x: down_x + 2.0 * f64::from(geometry.px_per_beat),
            y: down_y,
            button: Some(ame_ui::event::PointerButton::Primary),
            modifiers: KeyModifiers::default(),
            pressure: None,
            tilt: None,
            coalesced_samples: Vec::new(),
            click_count: 1,
            space_pressed: false,
            delta_x: 0.0,
            delta_y: 0.0,
            locked: false,
        };
        app.update_clip_move_preview(&event);
        assert!(
            app.status.get().starts_with("MOVE "),
            "dragging a clip reports its live target: {}",
            app.status.get()
        );
        let expected = format!("@ {:.2} BEATS", clip_start + 2.0);
        assert!(
            app.status.get().contains(&expected),
            "the snapped target beat is shown ({expected}): {}",
            app.status.get()
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn arrange_hover_tracks_clips_and_headers() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-hover-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 440.0, 96_000);
        assert!(core.add_region(track, path.to_str().expect("path"), 4.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let lane_count = app.tracks.get().len().max(1);
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 32.0, lane_count, 1.0, 0.0);
        app.arrange_geometry = geometry;
        app.arrange_bounds = (0.0, 0.0, 1100.0, 400.0);
        let (clip_id, start) = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|t| t.id == track)
                    .and_then(|t| t.clips.first())
                    .map(|clip| (clip.id, clip.start_beat))
            })
            .expect("seeded region publishes a clip");
        let event = |phase: CanvasPointerPhase, x: f64, y: f64| CanvasPointerEvent {
            phase,
            kind: ame_ui::app::CanvasPointerKind::Mouse,
            pointer_id: None,
            x,
            y,
            button: None,
            modifiers: KeyModifiers::default(),
            pressure: None,
            tilt: None,
            coalesced_samples: Vec::new(),
            click_count: 1,
            space_pressed: false,
            delta_x: 0.0,
            delta_y: 0.0,
            locked: false,
        };
        let y = f64::from(geometry.ruler_height + geometry.lane_height * 0.5);
        let clip_x = f64::from(geometry.header_width)
            + f64::from(start) * f64::from(geometry.px_per_beat)
            + 10.0;
        assert!(
            app.canvas_pointer_event_impl("arrange", event(CanvasPointerPhase::Moved, clip_x, y))
        );
        assert_eq!(app.arrange_hover_clip.get(), (track, clip_id));
        assert_eq!(app.arrange_hover_track.get(), 0);
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            event(
                CanvasPointerPhase::Moved,
                f64::from(geometry.header_width * 0.5),
                y
            )
        ));
        assert_eq!(app.arrange_hover_track.get(), track);
        assert_eq!(app.arrange_hover_clip.get(), (0, 0));
        assert!(
            app.canvas_pointer_event_impl("arrange", event(CanvasPointerPhase::Leave, 0.0, 0.0))
        );
        assert_eq!(app.arrange_hover_track.get(), 0);
        assert_eq!(app.arrange_hover_clip.get(), (0, 0));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn arrange_hover_highlights_marker_chip_in_ruler() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.timeline_end_beats.set(64.0);
        app.markers
            .set(vec![crate::ui_shared::arrange_model::ArrangeMarker {
                id: 77,
                label: "Verse".to_owned(),
                beat: 4.0,
                color: [166, 111, 245],
                end_beat: Some(8.0),
            }]);
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 64.0, 1, 1.0, 0.0);
        app.arrange_geometry = geometry;
        app.arrange_bounds = (0.0, 0.0, 1100.0, 400.0);
        let event = |phase: CanvasPointerPhase, x: f64, y: f64| CanvasPointerEvent {
            phase,
            kind: ame_ui::app::CanvasPointerKind::Mouse,
            pointer_id: None,
            x,
            y,
            button: None,
            modifiers: KeyModifiers::default(),
            pressure: None,
            tilt: None,
            coalesced_samples: Vec::new(),
            click_count: 1,
            space_pressed: false,
            delta_x: 0.0,
            delta_y: 0.0,
            locked: false,
        };
        let x_for_beat = |beat: f32| f64::from(geometry.header_width + beat * geometry.px_per_beat);
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            event(CanvasPointerPhase::Moved, x_for_beat(5.0), 6.0)
        ));
        assert_eq!(app.arrange_hover_marker.get(), 77);
        assert_eq!(app.arrange_hover_clip.get(), (0, 0));
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            event(CanvasPointerPhase::Moved, x_for_beat(10.0), 6.0)
        ));
        assert_eq!(app.arrange_hover_marker.get(), 0);
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            event(CanvasPointerPhase::Moved, x_for_beat(6.0), 6.0)
        ));
        assert_eq!(app.arrange_hover_marker.get(), 77);
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            event(
                CanvasPointerPhase::Moved,
                f64::from(geometry.header_width * 0.5),
                6.0
            )
        ));
        assert_eq!(app.arrange_hover_marker.get(), 0);
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            event(CanvasPointerPhase::Moved, x_for_beat(6.0), 6.0)
        ));
        assert_eq!(app.arrange_hover_marker.get(), 77);
        assert!(
            app.canvas_pointer_event_impl("arrange", event(CanvasPointerPhase::Leave, 0.0, 0.0))
        );
        assert_eq!(app.arrange_hover_marker.get(), 0);
    }

    #[test]
    fn arrange_hover_highlights_automation_point() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let mut native = Vec::new();
        for (beat, value, curve) in [
            (0.0, 0.75, 0.5),
            (2.0, 1.0, -0.25),
            (4.0, 1.25, 0.25),
            (6.0, 0.5, 0.0),
        ] {
            native.extend_from_slice(&[core.beats_to_samples(beat) as f64, value, curve]);
        }
        assert!(core.set_automation_data(track, 0, native));
        app.auto_mode.set(true);
        app.auto_lane.set(0);
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        let lanes = app.tracks.get().len().max(1);
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 32.0, lanes, 1.0, 0.0);
        app.arrange_geometry = geometry;
        app.arrange_bounds = (0.0, 0.0, 1100.0, 400.0);
        let event = |phase: CanvasPointerPhase, x: f64, y: f64| CanvasPointerEvent {
            phase,
            kind: ame_ui::app::CanvasPointerKind::Mouse,
            pointer_id: None,
            x,
            y,
            button: None,
            modifiers: KeyModifiers::default(),
            pressure: None,
            tilt: None,
            coalesced_samples: Vec::new(),
            click_count: 1,
            space_pressed: false,
            delta_x: 0.0,
            delta_y: 0.0,
            locked: false,
        };
        let lane_top = geometry.ruler_height;
        let inner = (geometry.lane_height - 8.0).max(4.0);
        let point_x = f64::from(geometry.x_for_beat(4.0));
        let point_y = f64::from(lane_top + 4.0 + inner * (1.0 - 1.25 / 2.0));
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            event(CanvasPointerPhase::Moved, point_x, point_y)
        ));
        assert_eq!(app.arrange_hover_auto.get(), (track, 3));
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            event(CanvasPointerPhase::Moved, point_x, point_y + 40.0)
        ));
        assert_eq!(app.arrange_hover_auto.get(), (0, 0));
        app.auto_mode.set(false);
        let _ = app.canvas_pointer_event_impl(
            "arrange",
            event(CanvasPointerPhase::Moved, point_x, point_y),
        );
        assert_eq!(app.arrange_hover_auto.get(), (0, 0));
        app.arrange_geometry = geometry;
        app.auto_mode.set(true);
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            event(CanvasPointerPhase::Moved, point_x, point_y),
        ));
        assert_eq!(app.arrange_hover_auto.get(), (track, 3));
        assert!(
            app.canvas_pointer_event_impl("arrange", event(CanvasPointerPhase::Leave, 0.0, 0.0))
        );
        assert_eq!(app.arrange_hover_auto.get(), (0, 0));
    }

    #[test]
    fn arrange_hover_highlights_clip_fade_and_gain_handles() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-handle-hover-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 440.0, 96_000);
        assert!(core.add_region(track, path.to_str().expect("path"), 4.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let lane_count = app.tracks.get().len().max(1);
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 32.0, lane_count, 1.0, 0.0);
        app.arrange_geometry = geometry;
        app.arrange_bounds = (0.0, 0.0, 1100.0, 400.0);
        let tracks = app.tracks.get();
        let track_view = tracks
            .iter()
            .find(|candidate| candidate.id == track)
            .expect("seeded track exists");
        let clip = track_view
            .clips
            .first()
            .expect("seeded region publishes a clip")
            .clone();
        let clip_id = clip.id;
        app.selected_clip.set(Some((track, clip_id)));
        app.selected_clips.set(Vec::new());
        app.auto_track.set(track);
        let (lane_top, lane_height) =
            geometry.clip_lane(0, track_view.has_mixed_clips(), clip.midi);
        let (clip_x, clip_y, clip_width, _) = crate::ui_shared::arrange_model::clip_body_rect(
            &geometry,
            lane_top,
            lane_height,
            &clip,
        );
        let event = |phase: CanvasPointerPhase, x: f64, y: f64| CanvasPointerEvent {
            phase,
            kind: ame_ui::app::CanvasPointerKind::Mouse,
            pointer_id: None,
            x,
            y,
            button: None,
            modifiers: KeyModifiers::default(),
            pressure: None,
            tilt: None,
            coalesced_samples: Vec::new(),
            click_count: 1,
            space_pressed: false,
            delta_x: 0.0,
            delta_y: 0.0,
            locked: false,
        };
        let gain_y = f64::from(crate::ui_shared::arrange_model::clip_gain_line_y(
            lane_top,
            lane_height,
            clip.gain,
        ));
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            event(
                CanvasPointerPhase::Moved,
                f64::from(clip_x + clip_width * 0.5),
                gain_y
            )
        ));
        assert_eq!(app.arrange_hover_handle.get(), (track, clip_id, 3));
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            event(
                CanvasPointerPhase::Moved,
                f64::from(clip_x + clip.fade_in * clip_width),
                f64::from(clip_y + 2.0)
            )
        ));
        assert_eq!(app.arrange_hover_handle.get(), (track, clip_id, 1));
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            event(
                CanvasPointerPhase::Moved,
                f64::from(clip_x + clip_width * 0.5),
                f64::from(clip_y + 40.0)
            )
        ));
        assert_eq!(app.arrange_hover_handle.get(), (0, 0, 0));
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            event(
                CanvasPointerPhase::Moved,
                f64::from(clip_x + clip.fade_in * clip_width),
                f64::from(clip_y + 2.0)
            )
        ));
        assert_eq!(app.arrange_hover_handle.get(), (track, clip_id, 1));
        assert!(
            app.canvas_pointer_event_impl("arrange", event(CanvasPointerPhase::Leave, 0.0, 0.0))
        );
        assert_eq!(app.arrange_hover_handle.get(), (0, 0, 0));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn arrange_hover_highlights_arranger_section() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.timeline_end_beats.set(64.0);
        app.arranger_sections
            .set(vec![crate::ui_shared::arrange_model::ArrangeSection {
                id: 31,
                name: "Verse".to_owned(),
                start_beat: 4.0,
                end_beat: 12.0,
            }]);
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 64.0, 1, 1.0, 0.0);
        app.arrange_geometry = geometry;
        app.arrange_bounds = (0.0, 0.0, 1100.0, 400.0);
        let event = |phase: CanvasPointerPhase, x: f64, y: f64| CanvasPointerEvent {
            phase,
            kind: ame_ui::app::CanvasPointerKind::Mouse,
            pointer_id: None,
            x,
            y,
            button: None,
            modifiers: KeyModifiers::default(),
            pressure: None,
            tilt: None,
            coalesced_samples: Vec::new(),
            click_count: 1,
            space_pressed: false,
            delta_x: 0.0,
            delta_y: 0.0,
            locked: false,
        };
        let x_for_beat = |beat: f32| f64::from(geometry.header_width + beat * geometry.px_per_beat);
        let band_y = f64::from(geometry.ruler_height - 3.0);
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            event(CanvasPointerPhase::Moved, x_for_beat(6.0), band_y)
        ));
        assert_eq!(app.arrange_hover_section.get(), 31);
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            event(CanvasPointerPhase::Moved, x_for_beat(20.0), band_y)
        ));
        assert_eq!(app.arrange_hover_section.get(), 0);
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            event(CanvasPointerPhase::Moved, x_for_beat(8.0), band_y)
        ));
        assert_eq!(app.arrange_hover_section.get(), 31);
        assert!(
            app.canvas_pointer_event_impl("arrange", event(CanvasPointerPhase::Leave, 0.0, 0.0))
        );
        assert_eq!(app.arrange_hover_section.get(), 0);
    }

    #[test]
    fn ctrl_alt_p_selects_the_clip_at_the_playhead() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-clip-at-ph-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 440.0, 48_000);
        assert!(core.add_region(track, path.to_str().expect("path"), 0.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let (clip_id, start, length) = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|t| t.id == track)
                    .and_then(|t| t.clips.first())
                    .map(|clip| (clip.id, clip.start_beat, clip.length_beats))
            })
            .expect("seeded region publishes a clip");
        app.playhead_beats.set(f64::from(start + length * 0.5));
        app.selected_clip.set(None);
        app.piano_track.set(0);
        let ctrl_alt = KeyModifiers {
            control: true,
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "p", ctrl_alt));
        assert_eq!(app.selected_clip.get(), Some((track, clip_id)));
        assert_eq!(app.piano_track.get(), track);
        assert!(app.status.get().starts_with("CLIP SELECTED"));
        app.playhead_beats.set(10_000.0);
        assert!(press(&mut app, "p", ctrl_alt));
        assert_eq!(app.status.get(), "NO CLIP AT PLAYHEAD");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn ctrl_alt_arrows_select_adjacent_clips() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track_a = core.add_audio_track();
        let track_b = core.add_audio_track();
        assert_ne!(track_a, 0);
        assert_ne!(track_b, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-clip-nav-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 440.0, 48_000);
        assert!(core.add_region(track_a, path.to_str().expect("path"), 0.0));
        assert!(core.add_region(track_b, path.to_str().expect("path"), 0.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.selected_clip.set(None);
        let ctrl_alt = KeyModifiers {
            control: true,
            alt: true,
            ..Default::default()
        };
        let clips = app
            .tracks
            .get()
            .iter()
            .flat_map(|track| track.clips.iter().map(move |clip| (track.id, clip.id)))
            .collect::<Vec<_>>();
        assert_eq!(clips.len(), 2, "two seeded regions publish two clips");
        assert!(press(&mut app, "Named(Right)", ctrl_alt));
        let first = app.selected_clip.get().expect("first clip selected");
        assert_eq!(first, clips[0]);
        assert!(
            app.status.get().starts_with("CLIP SELECTED"),
            "selection reports the clip: {}",
            app.status.get()
        );
        assert_eq!(app.piano_track.get(), first.0);
        assert!(press(&mut app, "Named(Right)", ctrl_alt));
        let second = app.selected_clip.get().expect("second clip selected");
        assert_eq!(second, clips[1]);
        assert!(press(&mut app, "Named(Left)", ctrl_alt));
        assert_eq!(app.selected_clip.get(), Some(first));
        let ctrl_alt_shift = KeyModifiers {
            control: true,
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "Named(Right)", ctrl_alt_shift));
        assert_eq!(app.selected_clip.get(), Some(second));
        assert_eq!(app.selected_clips.get(), vec![first]);
        assert!(
            app.status.get().ends_with("2 SELECTED"),
            "extended clip selection reports the count: {}",
            app.status.get()
        );
        assert!(press(
            &mut app,
            "m",
            KeyModifiers {
                control: true,
                shift: true,
                ..Default::default()
            }
        ));
        assert_eq!(app.status.get(), "2 CLIPS MUTED");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .all(|track| { track.clips.iter().all(|clip| clip.muted) })),
            "Ctrl+Shift+M mutes every selected clip"
        );
        assert!(press(
            &mut app,
            "Named(Up)",
            KeyModifiers {
                alt: true,
                ..Default::default()
            }
        ));
        assert_eq!(app.status.get(), "2 CLIPS GAIN ADJUSTED");
        assert!(
            app.tracks.with(|tracks| tracks.iter().all(|track| {
                track
                    .clips
                    .iter()
                    .all(|clip| (clip.gain - 1.05).abs() < 1.0e-4)
            })),
            "Alt+Up adjusts gain on every selected clip"
        );
        invoke(&mut app, "arrange.cycle_clip_loop");
        assert_eq!(app.status.get(), "2 CLIPS LOOP CYCLED");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .all(|track| { track.clips.iter().all(|clip| clip.loop_count == 2) })),
            "Cycle Clip Loop applies to every selected clip"
        );
        invoke(&mut app, "arrange.cycle_clip_fade_in_shape");
        assert_eq!(app.status.get(), "2 CLIPS FADE IN SHAPE CYCLED");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .all(|track| { track.clips.iter().all(|clip| clip.fade_in_shape == 1) })),
            "Cycle Clip Fade In Shape applies to every selected clip"
        );
        invoke(&mut app, "arrange.reset_clip_gain");
        assert_eq!(app.status.get(), "2 CLIPS GAIN RESET");
        assert!(
            app.tracks.with(|tracks| tracks.iter().all(|track| {
                track
                    .clips
                    .iter()
                    .all(|clip| (clip.gain - 1.0).abs() < 1.0e-5)
            })),
            "Reset Clip Gain applies to every selected clip"
        );
        assert!(press(
            &mut app,
            "r",
            KeyModifiers {
                control: true,
                shift: true,
                ..Default::default()
            }
        ));
        assert_eq!(app.status.get(), "2 CLIPS REVERSED");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .all(|track| { track.clips.iter().all(|clip| clip.reverse) })),
            "Ctrl+Shift+R reverses every selected clip"
        );
        assert!(press(
            &mut app,
            "l",
            KeyModifiers {
                control: true,
                shift: true,
                ..Default::default()
            }
        ));
        assert_eq!(app.status.get(), "2 CLIPS LOCKED");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .all(|track| { track.clips.iter().all(|clip| clip.locked) })),
            "Ctrl+Shift+L locks every selected clip"
        );
        assert!(press(&mut app, "Named(Escape)", KeyModifiers::default()));
        assert_eq!(app.selected_clip.get(), None);
        assert!(app.selected_clips.get().is_empty());
        assert_eq!(app.status.get(), "SELECTION CLEARED");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn wheel_scrolls_and_zooms_piano_and_notation_windows() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("MIDI".to_owned());
        app.piano_geometry = PianoRollGeometry {
            px_per_beat: 10.0,
            px_per_pitch: 10.0,
            top_pitch: 72,
            bottom_pitch: 60,
        };
        let wheel = |delta_x: f64, delta_y: f64, control: bool| CanvasScrollEvent {
            x: 0.0,
            y: 0.0,
            delta_x,
            delta_y,
            modifiers: KeyModifiers {
                control,
                ..Default::default()
            },
        };
        assert!(app.on_canvas_scroll("piano", wheel(0.0, -50.0, false)));
        assert_eq!(app.status.get(), "PIANO WINDOW FROM 5 BEATS");
        assert!(app.on_canvas_scroll("piano", wheel(0.0, -100.0, true)));
        assert_eq!(app.status.get(), "PIANO ZOOM 32 BEATS");
        assert!(app.on_canvas_scroll("notation", wheel(0.0, -50.0, false)));
        assert!(
            app.status.get().starts_with("SCORE WINDOW FROM "),
            "notation wheel scroll reports the new start: {}",
            app.status.get()
        );
        assert!(app.on_canvas_scroll("notation", wheel(0.0, -100.0, true)));
        assert_eq!(app.status.get(), "SCORE ZOOM 32 BEATS");
    }

    #[test]
    fn fill_cycle_repeats_clip_and_batch_split_handles_multiple_clips() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track_a = core.add_audio_track();
        let track_b = core.add_audio_track();
        assert_ne!(track_a, 0);
        assert_ne!(track_b, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-fill-cycle-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 440.0, 48_000);
        assert!(core.add_region(track_a, path.to_str().expect("path"), 0.0));
        assert!(core.add_region(track_b, path.to_str().expect("path"), 0.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let clip_a = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|track| track.id == track_a)
                    .and_then(|track| track.clips.first())
                    .map(|clip| (clip.id, clip.start_beat, clip.length_beats))
            })
            .expect("track A region publishes a clip");
        let clip_b = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|track| track.id == track_b)
                    .and_then(|track| track.clips.first())
                    .map(|clip| (clip.id, clip.start_beat, clip.length_beats))
            })
            .expect("track B region publishes a clip");
        assert!(
            clip_a.2 > 0.5,
            "seeded wav must publish a measurable clip length: {:?}",
            clip_a
        );
        app.cycle_start_beats.set(clip_a.1);
        app.cycle_end_beats.set(clip_a.1 + clip_a.2 * 3.0);
        app.selected_clip.set(Some((track_a, clip_a.0)));
        app.selected_clips.set(Vec::new());
        invoke(&mut app, "arrange.fill_cycle");
        assert_eq!(app.status.get(), "FILLED CYCLE WITH 2 COPIES");
        let count_a = |app: &HirariAmeApp| {
            app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|track| track.id == track_a)
                    .map_or(0, |track| track.clips.len())
            })
        };
        assert_eq!(count_a(&app), 3, "fill cycle adds two copies of the clip");
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(count_a(&app), 1, "one undo removes every fill copy");

        app.playhead_beats.set(f64::from(clip_b.1 + clip_b.2 * 0.5));
        app.selected_clip.set(Some((track_a, clip_a.0)));
        app.selected_clips.set(vec![(track_b, clip_b.0)]);
        let ctrl_e = KeyModifiers {
            control: true,
            ..Default::default()
        };
        assert!(press(&mut app, "e", ctrl_e));
        assert!(
            app.status.get().starts_with("2 CLIPS SPLIT AT "),
            "Ctrl+E splits both selected clips: {}",
            app.status.get()
        );
        let total_clips = app
            .tracks
            .with(|tracks| tracks.iter().map(|track| track.clips.len()).sum::<usize>());
        assert_eq!(total_clips, 4, "both audio clips split into two halves");
        core.undo();
        app.refresh_arrange_state(&core);
        let total_after_undo = app
            .tracks
            .with(|tracks| tracks.iter().map(|track| track.clips.len()).sum::<usize>());
        assert_eq!(total_after_undo, 2, "one undo restores both unsplit clips");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn shift_delete_ripples_clips_and_closes_the_gap() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-ripple-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 440.0, 48_000);
        let path_text = path.to_str().expect("path");
        assert!(core.add_region_at_beat(track, path_text, 0.0));
        assert!(core.add_region_at_beat(track, path_text, 6.0));
        assert!(core.add_region_at_beat(track, path_text, 12.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let clips = app.tracks.with(|tracks| {
            let mut clips = tracks
                .iter()
                .find(|t| t.id == track)
                .map(|t| t.clips.clone())
                .unwrap_or_default();
            clips.sort_by(|a, b| a.start_beat.total_cmp(&b.start_beat));
            clips
        });
        assert_eq!(clips.len(), 3, "three seeded regions publish three clips");
        let middle = clips[1].clone();
        let tail_before = clips[2].start_beat;
        let length = middle.length_beats;
        assert!(length > 0.5);
        app.selected_clip.set(Some((track, middle.id)));
        app.selected_clips.set(Vec::new());
        assert!(press(
            &mut app,
            "Named(Delete)",
            KeyModifiers {
                shift: true,
                ..Default::default()
            }
        ));
        assert_eq!(app.status.get(), "CLIP RIPPLE DELETED");
        let after = app.tracks.with(|tracks| {
            let mut clips = tracks
                .iter()
                .find(|t| t.id == track)
                .map(|t| t.clips.clone())
                .unwrap_or_default();
            clips.sort_by(|a, b| a.start_beat.total_cmp(&b.start_beat));
            clips
        });
        assert_eq!(after.len(), 2, "ripple delete removes the selected clip");
        assert!(
            (after[1].start_beat - (tail_before - length)).abs() < 0.05,
            "the later clip pulls left by the removed length: {} -> {}",
            tail_before,
            after[1].start_beat
        );
        assert_eq!(app.selected_clip.get(), None);
        core.undo();
        app.refresh_arrange_state(&core);
        let restored = app.tracks.with(|tracks| {
            let mut clips = tracks
                .iter()
                .find(|t| t.id == track)
                .map(|t| t.clips.clone())
                .unwrap_or_default();
            clips.sort_by(|a, b| a.start_beat.total_cmp(&b.start_beat));
            clips
        });
        assert_eq!(restored.len(), 3, "one undo restores the rippled clip");
        assert!(
            (restored[2].start_beat - tail_before).abs() < 0.05,
            "undo restores the following clip position: {} vs {}",
            restored[2].start_beat,
            tail_before
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn batch_clip_nudge_duplicate_zoom_and_cycle_use_selection_bounds() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-batch-clips-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 440.0, 48_000);
        let path_text = path.to_str().expect("path");
        assert!(core.add_region_at_beat(track, path_text, 0.0));
        assert!(core.add_region_at_beat(track, path_text, 6.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.arrange_snap_division.set(4.0);
        let clip_pairs = |app: &HirariAmeApp| -> Vec<(u32, i32, f32, f32)> {
            let mut rows: Vec<(u32, i32, f32, f32)> = app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .filter(|t| t.id == track)
                    .flat_map(|t| {
                        t.clips
                            .iter()
                            .map(|c| (t.id, c.id, c.start_beat, c.length_beats))
                    })
                    .collect()
            });
            rows.sort_by(|a, b| a.2.total_cmp(&b.2));
            rows
        };
        let start_rows = clip_pairs(&app);
        assert_eq!(start_rows.len(), 2);
        app.selected_clip
            .set(Some((start_rows[1].0, start_rows[1].1)));
        app.selected_clips
            .set(vec![(start_rows[0].0, start_rows[0].1)]);
        let alt_right = KeyModifiers {
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "Named(Right)", alt_right));
        assert_eq!(app.status.get(), "2 CLIPS MOVED +1.00 BEATS");
        let nudged = clip_pairs(&app);
        assert!(
            (nudged[0].2 - (start_rows[0].2 + 1.0)).abs() < 0.05
                && (nudged[1].2 - (start_rows[1].2 + 1.0)).abs() < 0.05,
            "both selected clips nudge right by the snap step: {:?} -> {:?}",
            start_rows,
            nudged
        );
        core.undo();
        app.refresh_arrange_state(&core);
        app.selected_clip
            .set(Some((start_rows[1].0, start_rows[1].1)));
        app.selected_clips
            .set(vec![(start_rows[0].0, start_rows[0].1)]);
        let ctrl_d = KeyModifiers {
            control: true,
            ..Default::default()
        };
        assert!(press(&mut app, "d", ctrl_d));
        assert_eq!(app.status.get(), "2 CLIPS DUPLICATED");
        assert_eq!(
            clip_pairs(&app).len(),
            4,
            "batch duplicate copies both clips"
        );
        assert!(app.selected_clip.get().is_some());
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(clip_pairs(&app).len(), 2, "one undo removes both copies");
        app.selected_clip
            .set(Some((start_rows[1].0, start_rows[1].1)));
        app.selected_clips
            .set(vec![(start_rows[0].0, start_rows[0].1)]);
        let shift = KeyModifiers {
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "l", shift));
        let expected_end = start_rows[1].2 + start_rows[1].3;
        assert!(
            (app.cycle_start_beats.get() - 0.0).abs() < 0.05
                && (app.cycle_end_beats.get() - expected_end).abs() < 0.05,
            "cycle spans the whole multi-selection: {}..{} expected 0..{}",
            app.cycle_start_beats.get(),
            app.cycle_end_beats.get(),
            expected_end
        );
        assert!(press(&mut app, "z", KeyModifiers::default()));
        assert!(
            app.status.get().starts_with("ZOOM TO 2 CLIPS"),
            "zoom reports the multi-selection bounds: {}",
            app.status.get()
        );
        assert!(app.arrange_zoom.get() > 1.0);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn e_cycles_automation_point_curves_on_the_active_lane() {
        use hirari_core_bridge::project_contracts::Curve;
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let mut native = Vec::new();
        for (beat, value, curve) in [(0.0, 0.75, 0.5), (2.0, 1.0, -0.25), (4.0, 1.25, 0.25)] {
            native.extend_from_slice(&[core.beats_to_samples(beat) as f64, value, curve]);
        }
        assert!(core.set_automation_data(track, 0, native));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.auto_mode.set(true);
        app.auto_track.set(track);
        app.auto_lane.set(0);
        app.auto_point.set(Some(1));
        app.auto_points.set(Vec::new());
        assert!(press(&mut app, "e", KeyModifiers::default()));
        assert_eq!(app.status.get(), "AUTOMATION CURVE Shortcut (0.00)");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .is_some_and(|t| t.volume_automation[1].curve == Curve::Shortcut(0.0))),
            "E advances the selected automation point to zero curvature"
        );
        assert!(press(&mut app, "e", KeyModifiers::default()));
        assert_eq!(app.status.get(), "AUTOMATION CURVE Shortcut (0.50)");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .is_some_and(|t| t.volume_automation[1].curve == Curve::Shortcut(0.5))),
            "second press reaches the positive curvature"
        );
        app.auto_points.set(vec![2]);
        assert!(press(&mut app, "e", KeyModifiers::default()));
        assert_eq!(app.status.get(), "2 POINTS CURVE Shortcut (-0.50)");
        assert!(
            app.tracks.with(
                |tracks| tracks
                    .iter()
                    .find(|t| t.id == track)
                    .is_some_and(|t| t.volume_automation[1].curve == Curve::Shortcut(-0.5)
                        && t.volume_automation[2].curve == Curve::Shortcut(-0.5))
            ),
            "both selected points cycle together and round-trip through the core"
        );
        core.undo();
        app.refresh_arrange_state(&core);
        assert!(
            app.tracks.with(
                |tracks| tracks
                    .iter()
                    .find(|t| t.id == track)
                    .is_some_and(|t| t.volume_automation[1].curve == Curve::Shortcut(0.5)
                        && t.volume_automation[2].curve == Curve::Shortcut(0.25))
            ),
            "one undo restores the previous point curves"
        );
    }

    #[test]
    fn ctrl_alt_n_adds_an_automation_point_at_the_playhead() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let mut native = Vec::new();
        for (beat, value, curve) in [(0.0, 0.5, 0.0), (2.0, 1.5, 0.0)] {
            native.extend_from_slice(&[core.beats_to_samples(beat) as f64, value, curve]);
        }
        assert!(core.set_automation_data(track, 0, native));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.auto_mode.set(true);
        app.auto_track.set(track);
        app.auto_lane.set(0);
        app.playhead_beats.set(1.0);
        let ctrl_alt = KeyModifiers {
            control: true,
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "n", ctrl_alt));
        assert_eq!(app.status.get(), "AUTOMATION POINT 1.00 @ 1.00 BEATS");
        assert!(
            app.tracks.with(
                |tracks| tracks.iter().find(|t| t.id == track).is_some_and(|t| t
                    .volume_automation
                    .len()
                    == 3
                    && (t.volume_automation[1].beat - 1.0).abs() < 0.01
                    && (t.volume_automation[1].value - 1.0).abs() < 0.01)
            ),
            "N inserts the interpolated point at the playhead"
        );
        assert_eq!(app.auto_point.get(), Some(1));
        assert!(press(&mut app, "n", ctrl_alt));
        assert_eq!(app.status.get(), "AUTOMATION POINT ALREADY HERE");
        core.undo();
        app.refresh_arrange_state(&core);
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .is_some_and(|t| t.volume_automation.len() == 2)),
            "one undo removes the inserted automation point"
        );
    }

    #[test]
    fn alt_left_right_nudges_selected_automation_beats() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let mut native = Vec::new();
        for (beat, value, curve) in [(0.0, 0.75, 0.0), (2.0, 1.0, 0.0), (4.0, 0.5, 0.0)] {
            native.extend_from_slice(&[core.beats_to_samples(beat) as f64, value, curve]);
        }
        assert!(core.set_automation_data(track, 0, native));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.arrange_snap_division.set(4.0);
        app.auto_mode.set(true);
        app.auto_track.set(track);
        app.auto_lane.set(0);
        app.auto_point.set(Some(1));
        app.auto_points.set(Vec::new());
        let alt_right = KeyModifiers {
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "Named(Right)", alt_right));
        assert_eq!(app.status.get(), "AUTOMATION BEAT 3.00");
        assert!(
            app.tracks.with(
                |tracks| tracks.iter().find(|t| t.id == track).is_some_and(|t| (t
                    .volume_automation[1]
                    .beat
                    - 3.0)
                    .abs()
                    < 0.01)
            ),
            "Alt+Right nudges the selected automation point by the snap step"
        );
        assert_eq!(app.auto_point.get(), Some(1));
        assert!(press(&mut app, "Named(Right)", alt_right));
        assert_eq!(app.status.get(), "AUTOMATION BEAT OCCUPIED");
        core.undo();
        app.refresh_arrange_state(&core);
        assert!(
            app.tracks.with(
                |tracks| tracks.iter().find(|t| t.id == track).is_some_and(|t| (t
                    .volume_automation[1]
                    .beat
                    - 2.0)
                    .abs()
                    < 0.01)
            ),
            "undo restores the previous point beat"
        );
    }

    #[test]
    fn alt_up_down_adjusts_selected_automation_values() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let mut native = Vec::new();
        for (beat, value, curve) in [(0.0, 0.75, 0.5), (2.0, 1.0, 0.0)] {
            native.extend_from_slice(&[core.beats_to_samples(beat) as f64, value, curve]);
        }
        assert!(core.set_automation_data(track, 0, native));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.auto_mode.set(true);
        app.auto_track.set(track);
        app.auto_lane.set(0);
        app.auto_point.set(Some(1));
        app.auto_points.set(Vec::new());
        let alt_up = KeyModifiers {
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "Named(Up)", alt_up));
        assert_eq!(app.status.get(), "AUTOMATION VALUE 1.05");
        assert!(
            app.tracks.with(
                |tracks| tracks.iter().find(|t| t.id == track).is_some_and(|t| (t
                    .volume_automation[1]
                    .value
                    - 1.05)
                    .abs()
                    < 1.0e-4)
            ),
            "Alt+Up raises the selected automation point value"
        );
        assert!(press(&mut app, "Named(Down)", alt_up));
        assert_eq!(app.status.get(), "AUTOMATION VALUE 1.00");
        app.auto_points.set(vec![0]);
        assert!(press(&mut app, "Named(Up)", alt_up));
        assert_eq!(app.status.get(), "2 POINTS VALUE ADJUSTED");
    }

    #[test]
    fn ctrl_alt_e_cycles_note_expression_parameter() {
        use crate::ameui::shell::draw_piano::{
            piano_note_expression_parameter, set_piano_note_expression_parameter,
        };
        use hirari_core_bridge::mpe::NoteExpressionParameter;
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("MIDI".to_owned());
        set_piano_note_expression_parameter(NoteExpressionParameter::Pitch);
        let ctrl_alt = KeyModifiers {
            control: true,
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "e", ctrl_alt));
        assert_eq!(
            piano_note_expression_parameter(),
            NoteExpressionParameter::Pressure
        );
        assert_eq!(app.status.get(), "NOTE EXPRESSION PRESSURE");
        assert!(press(&mut app, "e", ctrl_alt));
        assert_eq!(
            piano_note_expression_parameter(),
            NoteExpressionParameter::Timbre
        );
        assert!(press(&mut app, "e", ctrl_alt));
        assert_eq!(
            piano_note_expression_parameter(),
            NoteExpressionParameter::Controller(74)
        );
        assert_eq!(app.status.get(), "NOTE EXPRESSION CC74");
        assert!(press(&mut app, "e", ctrl_alt));
        assert_eq!(
            piano_note_expression_parameter(),
            NoteExpressionParameter::Pitch
        );
        assert_eq!(app.status.get(), "NOTE EXPRESSION PITCH");
    }

    #[test]
    fn multi_clip_copy_and_paste_preserves_relative_offsets() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-multipaste-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 440.0, 48_000);
        let text = path.to_str().expect("path");
        assert!(core.add_region_at_beat(track, text, 0.0));
        assert!(core.add_region_at_beat(track, text, 6.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let rows = |app: &HirariAmeApp| -> Vec<(f32, i32)> {
            let mut out: Vec<(f32, i32)> = app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .filter(|t| t.id == track)
                    .flat_map(|t| t.clips.iter().map(|c| (c.start_beat, c.id)))
                    .collect()
            });
            out.sort_by(|a, b| a.0.total_cmp(&b.0));
            out
        };
        let before = rows(&app);
        assert_eq!(before.len(), 2);
        app.selected_clip.set(Some((track, before[1].1)));
        app.selected_clips.set(vec![(track, before[0].1)]);
        let ctrl = KeyModifiers {
            control: true,
            ..Default::default()
        };
        assert!(press(&mut app, "c", ctrl));
        assert_eq!(app.status.get(), "2 CLIPS COPIED");
        app.playhead_beats.set(20.0);
        assert!(press(&mut app, "v", ctrl));
        assert_eq!(app.status.get(), "2 CLIPS PASTED");
        let after = rows(&app);
        assert_eq!(after.len(), 4, "both copied clips paste at the playhead");
        assert!(
            (after[2].0 - 20.0).abs() < 0.05 && (after[3].0 - 26.0).abs() < 0.05,
            "pasted clips keep their relative six-beat offset: {:?}",
            after
        );
        assert_eq!(app.selected_clips.get().len(), 1);
        assert_eq!(app.selected_clip.get(), Some((track, after[2].1)));
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(rows(&app).len(), 2, "one undo removes both pasted clips");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn mixer_hover_tracks_channels_and_master() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.mixer_canvas_scale_x = 1.0;
        let tracks = app.tracks.get();
        let columns = crate::ameui::shell::draw_mixer::mixer_columns(&tracks);
        let column = columns
            .iter()
            .position(|(_, candidate)| candidate.id == track)
            .expect("seeded track is a mixer column");
        let event = |phase: CanvasPointerPhase, x: f64, y: f64| CanvasPointerEvent {
            phase,
            kind: ame_ui::app::CanvasPointerKind::Mouse,
            pointer_id: None,
            x,
            y,
            button: None,
            modifiers: KeyModifiers::default(),
            pressure: None,
            tilt: None,
            coalesced_samples: Vec::new(),
            click_count: 1,
            space_pressed: false,
            delta_x: 0.0,
            delta_y: 0.0,
            locked: false,
        };
        let strip_x = 2.0 + (column as f64 * 63.0) + 30.0;
        assert!(app.canvas_pointer_event_impl(
            "mixer_dock",
            event(CanvasPointerPhase::Moved, strip_x, 120.0)
        ));
        assert_eq!(app.mixer_hover_track.get(), track);
        let master_x = 2.0 + columns.len() as f64 * 63.0 + 70.0;
        assert!(app.canvas_pointer_event_impl(
            "mixer_dock",
            event(CanvasPointerPhase::Moved, master_x, 120.0)
        ));
        assert_eq!(
            app.mixer_hover_track.get(),
            crate::ameui::shell::draw_mixer::MIXER_HOVER_MASTER
        );
        assert!(app.canvas_pointer_event_impl(
            "mixer_dock",
            event(CanvasPointerPhase::Moved, master_x + 200.0, 120.0)
        ));
        assert_eq!(app.mixer_hover_track.get(), 0);
        assert!(app.canvas_pointer_event_impl(
            "mixer_dock",
            event(CanvasPointerPhase::Moved, strip_x, 120.0)
        ));
        assert_eq!(app.mixer_hover_track.get(), track);
        assert!(
            app.canvas_pointer_event_impl("mixer_dock", event(CanvasPointerPhase::Leave, 0.0, 0.0))
        );
        assert_eq!(app.mixer_hover_track.get(), 0);
    }

    #[test]
    fn auto_scroll_follows_playhead_when_enabled() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.timeline_end_beats.set(64.0);
        app.arrange_geometry = arrange_canvas_geometry(1000.0, 600.0, 64.0, 2, 4.0, 0.0);
        app.arrange_bounds = (0.0, 20.0, 1000.0, 600.0);
        app.arrange_auto_scroll.set(true);
        app.arrange_scroll_beats.set(0.0);
        app.auto_scroll_playhead(5.0);
        assert_eq!(
            app.arrange_scroll_beats.get(),
            0.0,
            "a playhead already visible must not scroll"
        );
        app.auto_scroll_playhead(50.0);
        let scrolled = app.arrange_scroll_beats.get();
        assert!(
            scrolled > 0.0,
            "playhead past the right band scrolls the view: {scrolled}"
        );
        app.arrange_scroll_beats.set(0.0);
        app.arrange_auto_scroll.set(false);
        app.auto_scroll_playhead(50.0);
        assert_eq!(
            app.arrange_scroll_beats.get(),
            0.0,
            "disabled auto-scroll leaves the viewport alone"
        );
        invoke(&mut app, "arrange.auto_scroll_toggle");
        assert!(app.arrange_auto_scroll.get());
        assert_eq!(app.status.get(), "AUTO-SCROLL ON");
        invoke(&mut app, "arrange.auto_scroll_toggle");
        assert!(!app.arrange_auto_scroll.get());
        assert_eq!(app.status.get(), "AUTO-SCROLL OFF");
    }

    #[test]
    fn snap_cycle_shortcut_wraps_divisions() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.arrange_snap_division.set(16.0);
        let shift = KeyModifiers {
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "s", shift));
        assert_eq!(app.arrange_snap_division.get(), 1.0);
        assert_eq!(app.status.get(), "SNAP 1/1");
        assert!(press(&mut app, "s", shift));
        assert_eq!(app.arrange_snap_division.get(), 2.0);
        assert_eq!(app.status.get(), "SNAP 1/2");
        assert!(press(&mut app, "s", shift));
        assert_eq!(app.arrange_snap_division.get(), 4.0);
        app.workspace_screen.set("MIDI".to_owned());
        assert!(press(&mut app, "s", shift));
        assert_eq!(app.arrange_snap_division.get(), 8.0);
    }

    #[test]
    fn about_modal_esc_closes_and_blocks_shortcuts() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.about_open.set(true);
        let tool = app.arrange_tool.get();
        assert!(press(&mut app, "2", KeyModifiers::default()));
        assert_eq!(
            app.arrange_tool.get(),
            tool,
            "About modal must swallow global shortcuts"
        );
        assert!(press(&mut app, "Named(Escape)", KeyModifiers::default()));
        assert!(!app.about_open.get(), "Escape closes the About modal");
    }

    #[test]
    fn browser_and_library_empty_search_states_explain() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.library_query.set("zzzz".to_owned());
        let viewport = ame_ui::app::Viewport {
            width: 1440,
            height: 900,
        };
        let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();
        let texts = harness.texts();
        assert!(
            texts
                .iter()
                .any(|text| text == "No categories match \"zzzz\""),
            "the browser must explain an empty search: {texts:?}"
        );
        invoke(harness.app_mut(), "browser.search.clear");
        assert!(harness.app().library_query.get().is_empty());

        harness.app_mut().library_query.set("zzzz".to_owned());
        harness.app_mut().workspace_screen.set("AUDIO".to_owned());
        harness.refresh().unwrap();
        let texts = harness.texts();
        assert!(
            texts
                .iter()
                .any(|text| text == "No sounds match \"zzzz\" — CLEAR to reset"),
            "the library must explain an empty search: {texts:?}"
        );
        assert!(
            harness.find_button_by_action("library.clear").is_some(),
            "the library empty state keeps CLEAR reachable"
        );
        invoke(harness.app_mut(), "library.clear");
        harness.refresh().unwrap();
        assert!(harness.app().library_query.get().is_empty());
        let texts = harness.texts();
        assert!(
            texts
                .iter()
                .any(|text| text == "No sounds yet — SCAN a folder to fill the library"),
            "an empty library must point at SCAN: {texts:?}"
        );
        assert!(
            harness.layout_overflows().is_empty(),
            "the empty library state must fit: {:?}",
            harness.layout_overflows()
        );
    }

    #[test]
    fn focus_shortcut_and_search_clear_are_wired() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let before = app.focus_mode.get();
        let alt_ctrl = KeyModifiers {
            control: true,
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "f", alt_ctrl));
        assert_eq!(app.focus_mode.get(), !before);
        assert!(press(&mut app, "f", alt_ctrl));
        assert_eq!(
            app.focus_mode.get(),
            before,
            "Ctrl+Alt+F toggles Focus Mode"
        );

        app.workspace_screen.set("ARRANGE".to_owned());
        app.library_query.set("Drums".to_owned());
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1440,
                height: 900,
            },
        )
        .unwrap();
        assert!(
            harness
                .find_button_by_action("browser.search.clear")
                .is_some(),
            "a non-empty browser query paints the clear button"
        );
        assert!(press(
            harness.app_mut(),
            "Named(Escape)",
            KeyModifiers::default()
        ));
        assert!(
            harness.app().library_query.get().is_empty(),
            "Escape clears the browser search"
        );
        harness.app_mut().library_query.set("Synths".to_owned());
        harness.refresh().unwrap();
        assert!(harness
            .find_button_by_action("browser.search.clear")
            .is_some());
        invoke(harness.app_mut(), "browser.search.clear");
        assert!(
            harness.app().library_query.get().is_empty(),
            "the clear button clears the browser search"
        );
    }
}

#[cfg(test)]
mod screen_transition_tests {
    use super::*;

    #[test]
    fn workspace_switch_starts_a_fade_that_finishes_over_subsequent_frames() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let _ = app.describe();
        assert_eq!(app.screen_fade.get(), 1.0);
        app.workspace_screen.set("MIDI".to_owned());
        let _ = app.describe();
        let first = app.screen_fade.get();
        assert!(
            first > 0.0 && first < 1.0,
            "the new page starts partially faded in, not blank: {first}"
        );
        for _ in 0..11 {
            let _ = app.describe();
        }
        assert!(
            app.screen_fade.get() >= 0.999,
            "twelve described frames complete the fade: {}",
            app.screen_fade.get()
        );
        let _ = app.describe();
        assert_eq!(app.screen_fade.get(), 1.0);
    }
}
