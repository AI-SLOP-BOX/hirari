//! View cards for the AmeUI shell.
use crate::ameui::*;
impl HirariAmeApp {
    pub(crate) fn arrange_toolbar_view(&self) -> View {
        let snap_state = self.arrange_snap_division.clone();
        let snap_label = format!("1/{}", self.arrange_snap_division.get() as u32);
        let snap_button = ButtonView::new(snap_label)
            .content(View::HStack(vec![
                View::Text("Snap".to_owned()).font_size(13),
                View::Text(format!("1/{}", self.arrange_snap_division.get() as u32)),
                icon("chevron_down").frame(Some(12), Some(12)),
            ]))
            .tooltip("Change snap division")
            .action_id("arrange.snap_cycle")
            .secondary()
            .on_press(move |_| {
                let current = snap_state.get();
                let next = SNAP_DIVISIONS
                    .iter()
                    .find(|division| **division > current)
                    .copied()
                    .unwrap_or(SNAP_DIVISIONS[0]);
                snap_state.set(next);
            });
        let lock_state = self.arrange_locked.clone();
        let locked = self.arrange_locked.get();
        let lock_button = ButtonView::new(if locked { "UNLOCK" } else { "LOCK" })
            .content(icon("lock"))
            .small()
            .tooltip(if locked {
                "Unlock arrangement"
            } else {
                "Lock arrangement"
            })
            .action_id("arrange.lock_toggle")
            .secondary()
            .on_press(move |_| {
                lock_state.set(!lock_state.get());
            });
        let lock_button = if locked {
            lock_button.primary()
        } else {
            lock_button.secondary()
        };
        // Automation edit mode (auto lanes): AUTO toggles lane
        // editing, the lane button cycles volume/pan, DEL removes the
        // selected automation point.
        let auto_state = self.auto_mode.clone();
        let auto_on = self.auto_mode.get();
        let auto_tool_state = self.arrange_tool.clone();
        let auto_button = ButtonView::new(if auto_on { "AUTO ON" } else { "AUTO" })
            .content(icon("automation"))
            .small()
            .tooltip(if auto_on {
                "Disable automation editing"
            } else {
                "Enable automation editing"
            })
            .action_id("arrange.auto_mode")
            .secondary()
            .on_press(move |_| {
                let enabled = !auto_on;
                auto_state.set(enabled);
                if enabled {
                    auto_tool_state.set(5);
                } else if auto_tool_state.get() == 5 {
                    auto_tool_state.set(0);
                }
            });
        let auto_button = if auto_on {
            auto_button.primary()
        } else {
            auto_button.secondary()
        };
        // Lane cycling covers volume, pan, then every persisted
        // plugin-parameter lane (2+), so the AUTO tool edits what exists.
        let auto_lane_state = self.auto_lane.clone();
        let auto_lane_label = match self.auto_lane.get() {
            0 => "VOL".to_owned(),
            1 => "PAN".to_owned(),
            lane => format!("PL{}", lane - 2),
        };
        let auto_lane_count = self
            .tracks
            .get()
            .iter()
            .map(|track| 2 + track.plugin_automation.len())
            .max()
            .unwrap_or(2) as u32;
        let auto_lane_button = ButtonView::new(auto_lane_label)
            .small()
            .tooltip("Switch automation lane (VOL / PAN / plugin lanes)")
            .action_id("arrange.auto_lane")
            .secondary()
            .on_press(move |_| {
                auto_lane_state.set((auto_lane_state.get() + 1) % auto_lane_count.max(2));
            });
        let auto_del_core = self.core.clone();
        let auto_del_tracks = self.tracks.clone();
        let auto_del_point = self.auto_point.clone();
        let auto_del_track = self.auto_track.clone();
        let auto_del_lane = self.auto_lane.clone();
        let auto_del_locked = self.arrange_locked.clone();
        let auto_del_button = ButtonView::new("DEL PT")
            .content(icon("delete"))
            .small()
            .tooltip("Delete selected automation point")
            .action_id("arrange.auto_delete_point")
            .secondary()
            .on_press(move |_| {
                if auto_del_locked.get() {
                    return;
                }
                let Some(core) = &auto_del_core else { return };
                let Some(index) = auto_del_point.get() else {
                    return;
                };
                let tracks = auto_del_tracks.get();
                let track_id = auto_del_track.get();
                let lane = auto_del_lane.get();
                let Some(track) = tracks.iter().find(|track| track.id == track_id) else {
                    return;
                };
                let mut plugin_lane: Option<(u32, u32)> = None;
                let mut points: Vec<crate::ui_shared::arrange_model::AutomationPoint> = match lane {
                    0 => track.volume_automation.clone(),
                    1 => track.pan_automation.clone(),
                    lane_index => {
                        let Some(plugin_lane_data) =
                            track.plugin_automation.get((lane_index - 2) as usize)
                        else {
                            return;
                        };
                        plugin_lane =
                            Some((plugin_lane_data.plugin_index, plugin_lane_data.parameter_id));
                        plugin_lane_data.points.clone()
                    }
                };
                if index >= points.len() {
                    return;
                }
                points.remove(index);
                let native: Vec<f64> = points
                    .iter()
                    .flat_map(|point| {
                        let time = core.beats_to_samples(f64::from(point.beat.max(0.0))) as f64;
                        [time, f64::from(point.value), 0.0]
                    })
                    .collect();
                core.begin_undo_transaction("Edit Automation");
                let accepted = if let Some((plugin_index, parameter_id)) = plugin_lane {
                    core.set_plugin_automation(track_id, plugin_index, parameter_id, native)
                } else {
                    core.set_automation_data(track_id, lane, native)
                };
                if accepted {
                    let _ = core.end_undo_transaction();
                    auto_del_tracks.set(parse_arrange_tracks(
                        &core.get_project_layout_json(),
                        |samples| core.samples_to_beats(samples),
                    ));
                } else {
                    let _ = core.abort_undo_transaction();
                }
                auto_del_point.set(None);
            });
        let narrow = self.narrow_layout.get();
        let mut toolbar_items = Vec::new();
        let active_tool = self.arrange_tool.get();
        for (tool, label, glyph) in [
            (0, "Select clips", "select"),
            (1, "Draw MIDI notes", "pencil"),
            (5, "Edit automation points", "automation"),
            (2, "Split audio clips", "scissors"),
            (3, "Duplicate clips", "duplicate"),
            (4, "Link clips", "link"),
            (6, "Mute clips", "mute"),
            (7, "Lock clips", "lock"),
            (8, "Warp markers", "pitch"),
        ] {
            let tool_state = self.arrange_tool.clone();
            let auto_state = self.auto_mode.clone();
            let button = ButtonView::new("")
                .content(icon(glyph))
                .small()
                .tooltip(label)
                .action_id(format!("arrange.tool.{tool}"))
                .on_press(move |_| {
                    tool_state.set(tool);
                    auto_state.set(tool == 5);
                });
            let button = if (tool == 5 && auto_on) || (tool != 5 && tool == active_tool) {
                button.primary()
            } else {
                button.ghost()
            };
            toolbar_items.push(View::from(button).frame(Some(36), Some(38)));
        }
        toolbar_items.push(View::from(snap_button).frame(Some(116), Some(38)));
        toolbar_items.push(View::Spacer.frame(Some(4), None));
        let grid_state = self.arrange_grid_visible.clone();
        let grid_visible = self.arrange_grid_visible.get();
        let grid_button = ButtonView::new("Grid")
            .content(View::HStack(vec![
                View::Text("Grid".to_owned()),
                icon("chevron_down").frame(Some(12), Some(12)),
            ]))
            .tooltip(if grid_visible {
                "Hide arrangement grid"
            } else {
                "Show arrangement grid"
            })
            .action_id("arrange.grid_toggle")
            .on_press(move |_| grid_state.set(!grid_visible));
        toolbar_items.push(View::from(grid_button.secondary()).frame(Some(84), Some(38)));
        toolbar_items.push(View::from(lock_button).frame(Some(34), Some(38)));
        toolbar_items.push(View::from(auto_button).frame(Some(34), Some(38)));
        toolbar_items.push(View::from(auto_lane_button).frame(Some(52), Some(38)));
        toolbar_items.push(View::from(auto_del_button).frame(Some(34), Some(38)));
        // Arranger section edits run on the engine's real cycle range: the
        // brace IS the section definition, so the toolbar is three one-shot
        // edits over the atomic engine primitives. Each button owns clones
        // of the shared states.
        macro_rules! section_button {
            ($label:expr, $tooltip:expr, $action:expr, $body:expr) => {{
                let core = self.core.clone();
                let locked = self.arrange_locked.clone();
                let start_state = self.cycle_start_beats.clone();
                let end_state = self.cycle_end_beats.clone();
                let status = self.status.clone();
                ButtonView::new($label)
                    .small()
                    .tooltip($tooltip)
                    .action_id($action)
                    .secondary()
                    .on_press(move |_| {
                        if locked.get() {
                            return;
                        }
                        let Some(core) = &core else { return };
                        let start = f64::from(start_state.get());
                        let end = f64::from(end_state.get());
                        if end <= start {
                            return;
                        }
                        #[allow(clippy::redundant_closure_call)]
                        ($body)(core, start, end, &status, &start_state, &end_state);
                    })
            }};
        }
        let section_shift = section_button!(
            "SEC →",
            "Move the section at the cycle brace right by its own length",
            "arrange.section_shift",
            |core: &hirari_core_bridge::HirariCore,
             start: f64,
             end: f64,
             status: &State<String>,
             start_state: &State<f32>,
             end_state: &State<f32>| {
                if core.arranger_section_move(start, end, end - start) {
                    // The section identity follows the move, so the next
                    // press chains the reorder (A B C → B C A).
                    status.set(format!(
                        "SECTION MOVED {start:.1}..{end:.1} → {end:.1}..{}",
                        end + (end - start)
                    ));
                    start_state.set(end as f32);
                    end_state.set((end + (end - start)) as f32);
                } else {
                    status.set("SECTION REFUSED (crossing region / lock)".to_owned());
                }
            }
        );
        let section_repeat = section_button!(
            "SEC ×2",
            "Repeat the section at the cycle brace once after itself",
            "arrange.section_repeat",
            |core: &hirari_core_bridge::HirariCore, start: f64, end: f64, status: &State<String>, _: &State<f32>, _: &State<f32>| {
                if core.arranger_section_repeat(start, end, 2) > 0 {
                    status.set(format!("SECTION REPEATED {start:.1}..{end:.1}"));
                } else {
                    status.set("SECTION REFUSED (crossing region / lock)".to_owned());
                }
            }
        );
        let section_delete = section_button!(
            "SEC ✕",
            "Delete the section at the cycle brace",
            "arrange.section_delete",
            |core: &hirari_core_bridge::HirariCore, start: f64, end: f64, status: &State<String>, _: &State<f32>, _: &State<f32>| {
                if core.arranger_section_delete(start, end) {
                    status.set(format!("SECTION DELETED {start:.1}..{end:.1}"));
                } else {
                    status.set("SECTION REFUSED (crossing region / lock)".to_owned());
                }
            }
        );
        let section_flatten = section_button!(
            "FLAT",
            "Bake every named section into a linear run appended after the content",
            "arrange.section_flatten",
            |core: &hirari_core_bridge::HirariCore,
             _: f64,
             _: f64,
             status: &State<String>,
             _: &State<f32>,
             _: &State<f32>| {
                let written = core.arranger_flatten();
                if written > 0 {
                    status.set(format!("FLATTENED {written} REGIONS"));
                } else {
                    status.set("FLATTEN REFUSED (no sections / crossing region)".to_owned());
                }
            }
        );
        let section_flatten_replace = section_button!(
            "FLAT✕",
            "Bake every named section into a linear run and remove the source regions",
            "arrange.section_flatten_replace",
            |core: &hirari_core_bridge::HirariCore,
             _: f64,
             _: f64,
             status: &State<String>,
             _: &State<f32>,
             _: &State<f32>| {
                let written = core.arranger_flatten_in_place();
                if written > 0 {
                    status.set(format!("FLATTENED {written} REGIONS (SOURCES REMOVED)"));
                } else {
                    status.set("FLATTEN REFUSED (no sections / crossing region)".to_owned());
                }
            }
        );
        toolbar_items.push(View::from(section_flatten).frame(Some(56), Some(38)));
        toolbar_items.push(View::from(section_flatten_replace).frame(Some(64), Some(38)));
        toolbar_items.push(View::from(section_shift).frame(Some(64), Some(38)));
        toolbar_items.push(View::from(section_repeat).frame(Some(64), Some(38)));
        toolbar_items.push(View::from(section_delete).frame(Some(56), Some(38)));
        if !narrow {
            let tracks = self.tracks.get();
            let timeline_beats = tracks
                .iter()
                .flat_map(|track| track.clips.iter())
                .map(|clip| clip.start_beat + clip.length_beats)
                .fold(224.0_f32, f32::max);
            let overview_width = 272.0_f32;
            let overview_height = 28.0_f32;
            let overview_left = 4.0_f32;
            let overview_top = 4.0_f32;
            let row_height = (overview_height - 8.0) / tracks.len().max(1) as f32;
            let mut overview = String::from(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"280\" height=\"36\" viewBox=\"0 0 280 36\"><defs><linearGradient id=\"g\" x2=\"0\" y2=\"1\"><stop stop-color=\"#282438\"/><stop offset=\"1\" stop-color=\"#171522\"/></linearGradient></defs><rect x=\".5\" y=\".5\" width=\"279\" height=\"35\" rx=\"7\" fill=\"url(#g)\" stroke=\"#3b354e\" stroke-opacity=\".8\"/>",
            );
            for (track_index, track) in tracks.iter().enumerate() {
                let color = format!(
                    "#{:02x}{:02x}{:02x}",
                    track.color[0], track.color[1], track.color[2]
                );
                let y = overview_top + track_index as f32 * row_height;
                for (clip_index, clip) in track.clips.iter().enumerate() {
                    let x = overview_left + clip.start_beat / timeline_beats * overview_width;
                    let width = (clip.length_beats / timeline_beats * overview_width).max(1.0);
                    let mid = y + row_height * 0.5;
                    if clip.midi {
                        overview.push_str(&format!(
                            "<rect x=\"{x:.1}\" y=\"{y:.1}\" width=\"{width:.1}\" height=\"{:.1}\" rx=\"1\" fill=\"{color}\" fill-opacity=\".10\"/>",
                            row_height.max(1.0)
                        ));
                        for note in 0..5 {
                            let phase = (clip_index * 3 + note * 2 + track_index) % 7;
                            let note_x = x + width * (note as f32 * 0.17 + 0.04);
                            let note_width = (width * (0.09 + (phase % 3) as f32 * 0.015))
                                .max(0.8)
                                .min((x + width - note_x).max(0.8));
                            let note_y = y + 1.0 + (phase % 3) as f32 * (row_height / 4.0);
                            overview.push_str(&format!(
                                "<rect x=\"{note_x:.1}\" y=\"{note_y:.1}\" width=\"{note_width:.1}\" height=\"{:.1}\" rx=\".4\" fill=\"{color}\" fill-opacity=\".96\"/>",
                                (row_height * 0.18).max(0.65)
                            ));
                        }
                    } else {
                        let amplitude = (row_height * 0.46).max(0.45);
                        let mut path = format!("M{x:.1} {mid:.1}");
                        for point in 0..=10 {
                            let t = point as f32 / 10.0;
                            let wave = ((t * std::f32::consts::TAU * 2.0
                                + clip_index as f32 * 0.73)
                                .sin()
                                * 0.60
                                + (t * std::f32::consts::TAU * 5.0 + track_index as f32).sin()
                                    * 0.24)
                                * amplitude;
                            path.push_str(&format!(" L{:.1} {:.1}", x + width * t, mid + wave));
                        }
                        overview.push_str(&format!(
                            "<rect x=\"{x:.1}\" y=\"{y:.1}\" width=\"{width:.1}\" height=\"{:.1}\" rx=\"1\" fill=\"{color}\" fill-opacity=\".20\"/><path d=\"{path}\" fill=\"none\" stroke=\"{color}\" stroke-opacity=\".94\" stroke-width=\".75\"/>",
                            row_height.max(1.0)
                        ));
                    }
                }
            }
            let overview_zoom = self.arrange_zoom.get().max(0.05);
            let visible_beats = (timeline_beats / overview_zoom).max(1.0);
            let visible_start = self.arrange_scroll_beats.get().max(0.0);
            let view_x = overview_left + visible_start / timeline_beats * overview_width;
            let view_width = (visible_beats / timeline_beats * overview_width)
                .min(overview_width)
                .max(1.0);
            let view_x = view_x.min(overview_left + overview_width - view_width);
            overview.push_str(&format!(
                "<rect x=\"{view_x:.1}\" y=\"2.5\" width=\"{view_width:.1}\" height=\"31\" rx=\"3\" fill=\"#DCD5FF\" fill-opacity=\".025\" stroke=\"#DCD5FF\" stroke-opacity=\".52\" stroke-width=\".85\"/>",
            ));
            let playhead_x = 4.0_f64
                + (self.playhead_beats.get() / f64::from(timeline_beats)).clamp(0.0, 1.0)
                    * f64::from(overview_width);
            overview.push_str(&format!(
                "<path d=\"M{playhead_x:.1} 3 V33\" stroke=\"#f4f0ff\" stroke-opacity=\".78\" stroke-width=\"1\"/></svg>"
            ));
            toolbar_items.push(View::Spacer);
            toolbar_items.push(View::Offset {
                x: 20,
                y: 0,
                child: Box::new(View::Svg {
                    source: overview,
                    width: 280,
                    height: 36,
                    fit: ame_ui::view::ImageFit::Contain,
                    primary: None,
                    secondary: None,
                }),
            });
            toolbar_items.push(View::Spacer.frame(Some(4), None));
        }
        // Explicit spacing 0: the HStack default 10px gap added ~140px to
        // this row and flex-compressed every button label into ellipses.
        let toolbar_contents = View::Stack {
            axis: ame_ui::view::StackAxis::Horizontal,
            spacing: 0,
            children: {
                let mut spaced = Vec::with_capacity(toolbar_items.len() * 2);
                for (index, item) in toolbar_items.into_iter().enumerate() {
                    if index > 0 {
                        spaced.push(View::Spacer.frame(Some(4), None));
                    }
                    spaced.push(item);
                }
                spaced
            },
        };
        let arrange_toolbar = if narrow {
            toolbar_contents
        } else {
            // Keep the outline tight to this single toolbar row; default card
            // padding made the frame much taller than the reference panel.
            View::card_styled(vec![toolbar_contents], Some(0), Some(8), None, Some(0.0))
        };

        arrange_toolbar
    }
}
