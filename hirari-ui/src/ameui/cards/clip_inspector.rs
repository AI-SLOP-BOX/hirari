//! View cards for the AmeUI shell.
use crate::ameui::*;
fn recording_input_id(channels: &[u16]) -> String {
    channels
        .iter()
        .map(u16::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

/// The monitor mode the inspector shows for `track_id`: the engine
/// runtime's stored tri-state (0=Auto, 1=In, 2=Off) whenever a core is
/// attached, so switching tracks shows each track's real mode instead
/// of resetting the display to Auto. The session tuple in `mod.rs` is
/// only a mirror written by successful inspector writes; it is read
/// solely as the no-core fallback (an offline preview has no engine
/// mode to show).
fn inspector_monitor_mode(core: Option<&HirariCore>, stored: (u32, u32), track_id: u32) -> u32 {
    match core {
        Some(core) => core.track_input_monitor_mode(track_id).unwrap_or(0),
        None if stored.0 == track_id => stored.1,
        None => 0,
    }
}

/// Formats one track's plugin-delay-compensation readout. Non-finite or
/// negative engine values render as zero rather than nonsense.
fn pdc_readout(latency_ms: f32, compensation_ms: f32) -> String {
    let sanitized = |value: f32| {
        if value.is_finite() {
            value.max(0.0)
        } else {
            0.0
        }
    };
    format!(
        "LAT {:.1}ms · COMP +{:.1}ms",
        sanitized(latency_ms),
        sanitized(compensation_ms)
    )
}

/// Label for the inspector Output field, read from the same route
/// snapshot the Direct chips below consume (`audio_routes_json`):
/// the first live direct edge (`send == false`) from `source_id`
/// names its destination track. With no explicit edge the track
/// still reaches the master through the engine's implicit Main leg,
/// so "Main" is shown only in that case (or when the first edge
/// actually targets the master track, whose mirror name is used).
fn output_field_label(
    routes: &[serde_json::Value],
    tracks: &[crate::ui_shared::arrange_model::ArrangeTrack],
    source_id: u32,
) -> String {
    let first_destination = routes
        .iter()
        .find(|route| {
            route.get("send").and_then(serde_json::Value::as_bool) == Some(false)
                && route.get("source_id").and_then(serde_json::Value::as_u64)
                    == Some(u64::from(source_id))
        })
        .and_then(|route| route.get("destination_id"))
        .and_then(serde_json::Value::as_u64)
        .and_then(|id| u32::try_from(id).ok());
    match first_destination {
        None => "Main".to_owned(),
        Some(destination) => tracks
            .iter()
            .find(|track| track.id == destination)
            .map(|track| track.name.clone())
            .unwrap_or_else(|| format!("Track {destination}")),
    }
}

/// Display name for a per-edge fade shape code (0=Linear, 1=SCurve,
/// 2=Exponential, 3=EqualPower). Unknown codes fall back to Linear,
/// mirroring the core's `FadeType::from_code(...).unwrap_or_default()`.
pub(in crate::ameui) fn fade_shape_name(code: u8) -> &'static str {
    match code {
        1 => "S-CURVE",
        2 => "EXPONENTIAL",
        3 => "EQUAL POWER",
        _ => "LINEAR",
    }
}

/// The next shape in cycler order (Linear→SCurve→Exponential→EqualPower→Linear).
pub(in crate::ameui) fn next_fade_shape(code: u8) -> u8 {
    match code {
        0..=2 => code + 1,
        _ => 0,
    }
}

/// Whether a bridge diagnostic response (`{"ok":true,...}`) accepted
/// the call, mirroring the synth card's helper.
fn diagnostic_ok(response: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(response)
        .ok()
        .and_then(|value| value.get("ok").and_then(serde_json::Value::as_bool))
        .unwrap_or(false)
}

thread_local! {
    /// In-progress inspector track-name text keyed by (track id,
    /// committed name it was typed against). The header view rebuilds
    /// on poll/state changes, so a buffer recreated per describe (the
    /// lyric field's Rc pattern) loses typed text between the last
    /// keystroke and Enter; this side table — the shell's scene-seen
    /// precedent — survives rebuilds. Keying by the committed name
    /// (not the app's address, which moves between rebuilds in the
    /// test harness) discards the edit automatically whenever the
    /// committed name moves; a successful commit clears the entry.
    static TRACK_NAME_TEXT: std::cell::RefCell<
        std::collections::HashMap<(u32, String), String>,
    > = std::cell::RefCell::new(std::collections::HashMap::new());
}

/// The header name field's current text: the in-progress edit typed
/// against `committed_name`, else the committed name itself.
fn track_name_field_text(track_id: u32, committed_name: &str) -> String {
    TRACK_NAME_TEXT.with(|cell| {
        cell.borrow()
            .get(&(track_id, committed_name.to_owned()))
            .cloned()
            .unwrap_or_else(|| committed_name.to_owned())
    })
}

fn set_track_name_field_text(track_id: u32, committed_name: &str, text: String) {
    TRACK_NAME_TEXT.with(|cell| {
        cell.borrow_mut()
            .insert((track_id, committed_name.to_owned()), text);
    });
}

fn clear_track_name_field_text(track_id: u32, committed_name: &str) {
    TRACK_NAME_TEXT.with(|cell| {
        cell.borrow_mut()
            .remove(&(track_id, committed_name.to_owned()));
    });
}

/// Commits a track rename from the inspector header name field (the
/// lyric field's shared change/submit pattern: Enter submits).
/// Empty or whitespace-only names are rejected with feedback and the
/// mirror is left untouched; a core refusal likewise never republishes.
/// On success the tracks mirror refreshes through
/// `read_arrange_tracks`, like the neighboring inspector edits.
pub(super) fn commit_track_rename(
    core: &Option<std::rc::Rc<HirariCore>>,
    tracks: &State<Vec<crate::ui_shared::arrange_model::ArrangeTrack>>,
    feedback: &State<Option<String>>,
    track_id: u32,
    raw_name: &str,
) -> bool {
    let name = raw_name.trim();
    if name.is_empty() {
        feedback.set(Some("Track name rejected: name is empty".to_owned()));
        return false;
    }
    let Some(core) = core.as_ref() else {
        feedback.set(Some("Rename track FAILED".to_owned()));
        return false;
    };
    let report = feedback.clone();
    if !engine_checked(
        diagnostic_ok(&core.set_track_name_diagnostic_json(track_id, name)),
        "Rename track",
        move |msg| report.set(Some(msg)),
    ) {
        return false;
    }
    tracks.set(HirariAmeApp::read_arrange_tracks(core));
    feedback.set(Some(format!("TRACK RENAMED: {name}")));
    true
}

/// Applies one track's hidden-in-arrange state from the inspector
/// header toggle through the checked diagnostic twin, refreshing the
/// tracks mirror only on success (the mirror keeps the track for the
/// mixer; arrange lanes filter it via `visible_arrange_tracks`).
pub(super) fn commit_track_hidden(
    core: &Option<std::rc::Rc<HirariCore>>,
    tracks: &State<Vec<crate::ui_shared::arrange_model::ArrangeTrack>>,
    feedback: &State<Option<String>>,
    track_id: u32,
    hidden: bool,
) -> bool {
    let Some(core) = core.as_ref() else {
        feedback.set(Some("Hide track FAILED".to_owned()));
        return false;
    };
    let report = feedback.clone();
    if !engine_checked(
        diagnostic_ok(&core.set_track_hidden_diagnostic_json(track_id, hidden)),
        if hidden { "Hide track" } else { "Show track" },
        move |msg| report.set(Some(msg)),
    ) {
        return false;
    }
    tracks.set(HirariAmeApp::read_arrange_tracks(core));
    feedback.set(Some(
        if hidden {
            "TRACK HIDDEN"
        } else {
            "TRACK SHOWN"
        }
        .to_owned(),
    ));
    true
}

fn recording_input_label(channels: &[u16], channel_names: &[String]) -> String {
    let name = |channel: u16| {
        channel_names
            .get(channel as usize)
            .cloned()
            .unwrap_or_else(|| format!("In {}", channel + 1))
    };
    match channels {
        [mono] => name(*mono),
        [left, right] => format!("{}–{}", name(*left), name(*right)),
        _ => format!("{}-channel input", channels.len()),
    }
}

impl HirariAmeApp {
    fn recording_input_selector(&self, track_id: u32, recordable: bool, width: u32) -> View {
        let core = self.core.clone();
        let assignments = self.recording_inputs.clone();
        let feedback = self.transport_feedback.clone();
        let recording = self.recording_active.clone();
        let current = assignments
            .get()
            .into_iter()
            .find(|input| input.track_id == track_id);
        let (uid, channel_count) = core.as_ref().map_or((String::new(), 0), |core| {
            (
                core.audio_input_device_uid(),
                core.get_audio_input_channel_count().min(32),
            )
        });
        let channel_names = match &core {
            Some(core) => core.audio_device_input_channel_names(&uid),
            None => Vec::new(),
        };
        // With no device attached the project can still be prepared offline.
        let available_choices = if channel_count == 0 {
            32
        } else {
            channel_count
        };
        let default_label = if channel_count == 0 {
            "Default".to_owned()
        } else if channel_count == 1 {
            format!("Default · {}", recording_input_label(&[0], &channel_names))
        } else {
            format!(
                "Default · {}",
                recording_input_label(&[0, 1], &channel_names)
            )
        };
        let mut choices = vec![SelectOption::new("default", default_label)];
        let mut routes = Vec::new();
        for channel in 0..available_choices {
            routes.push(vec![channel]);
        }
        for channel in 0..available_choices.saturating_sub(1) {
            routes.push(vec![channel, channel + 1]);
        }
        if !recordable {
            choices = vec![SelectOption::new("none", "—")];
            routes.clear();
        }
        choices.extend(routes.iter().map(|channels| {
            SelectOption::new(
                recording_input_id(channels),
                recording_input_label(channels, &channel_names),
            )
        }));
        let selected = match current.filter(|_| recordable) {
            Some(input) => {
                let mismatched_device = input
                    .device_uid
                    .as_deref()
                    .is_some_and(|saved| saved != uid);
                let missing_channels =
                    channel_count > 0 && !input.is_available(&uid, channel_count);
                if !mismatched_device && !missing_channels && routes.contains(&input.channels) {
                    recording_input_id(&input.channels)
                } else {
                    let label = recording_input_label(&input.channels, &channel_names);
                    let label = if mismatched_device || missing_channels {
                        format!("{label} · Missing")
                    } else {
                        label
                    };
                    choices.push(SelectOption::new("saved", label));
                    "saved".to_owned()
                }
            }
            None if recordable => "default".to_owned(),
            None => "none".to_owned(),
        };
        let select = SelectView::new(selected, choices)
            .action_id(format!("inspector.recording_input.{track_id}"))
            .searchable(true)
            .disabled(recording.get() || !recordable || core.is_none())
            .on_change(move |value| {
                let Some(core) = core.as_ref() else { return };
                if recording.get() || core.recording_preview_active() || value == "saved" {
                    return;
                }
                let route = routes
                    .iter()
                    .find(|route| recording_input_id(route) == value);
                let changed = if value == "default" {
                    core.clear_track_audio_input_assignment(track_id)
                } else if let Some(route) = route {
                    let uid = core.audio_input_device_uid();
                    let channels = core.get_audio_input_channel_count();
                    if channels != 0 && route.iter().any(|channel| *channel >= channels) {
                        feedback.set(Some("The selected audio input is unavailable".to_owned()));
                        return;
                    }
                    let name = core.audio_input_device_name();
                    core.set_track_audio_input_assignment(
                        track_id,
                        (!uid.is_empty()).then_some(uid.as_str()),
                        (!name.is_empty()).then_some(name.as_str()),
                        route,
                    )
                } else {
                    false
                };
                if !changed {
                    feedback.set(Some("Audio input change FAILED".to_owned()));
                    return;
                }
                assignments.set(core.audio_input_assignments());
                // Re-point the monitor focus at the new pair under the
                // track's stored mode (read live from the engine, not
                // the session tuple): Auto/In keep the new pair staged
                // so the gate hears the chosen input; Off stays silent.
                if let Some(mode) = core
                    .track_input_monitor_mode(track_id)
                    .filter(|mode| *mode != 2)
                {
                    let count = core.get_audio_input_channel_count();
                    let left = route.map_or(0, |route| route[0]);
                    let right = route.map_or(u16::from(count > 1), |route| {
                        *route.get(1).unwrap_or(&route[0])
                    });
                    engine_checked(
                        core.set_track_input_monitor_mode_channels(
                            track_id,
                            mode,
                            u32::from(left),
                            u32::from(right),
                        ),
                        "Audio input monitor",
                        |msg| feedback.set(Some(msg)),
                    );
                }
            });
        View::from(select).frame(Some(width), Some(28))
    }

    pub(crate) fn arrange_track_inspector_view(&self, height: u32) -> View {
        let width = self.arrange_desk_widths().2.saturating_sub(14);
        let value_width = 56;
        let field_width = width.saturating_sub(48);
        let mutating_slider_width = width.saturating_sub(value_width + 56);
        let row = |children| View::Stack {
            axis: ame_ui::view::StackAxis::Horizontal,
            spacing: 5,
            children,
        };
        let tracks = self.tracks.get();
        let track = tracks
            .iter()
            .find(|track| track.id == self.piano_track.get())
            .or_else(|| tracks.first());
        let Some(track) = track else {
            return View::Caption("Select a track to inspect it.".to_owned());
        };
        let track_glyph = match track.name.as_str() {
            "Drums" => "drum",
            "Sub" => "synth_filter",
            "Chords" => "chord",
            "Lead" => "synth",
            "Vocals" | "BGV" => "vocal",
            "FX" => "effects",
            _ => "audio",
        };
        let core = self.core.clone();
        let volume_track = track.id;
        let volume_core = core.clone();
        let volume_db = if track.volume <= 0.000_001 {
            "−∞ dB".to_owned()
        } else {
            format!("{:.1} dB", 20.0 * track.volume.log10())
        };
        let volume = SliderView::new(track.volume, 0.0, 2.0)
            .action_id(format!("inspector.volume.{}", track.id))
            .on_change(move |value| {
                if let Some(core) = &volume_core {
                    core.set_track_fader(volume_track, value.clamp(0.0, 2.0));
                }
            });
        let pan_track = track.id;
        let pdc_text = core.as_ref().map_or_else(
            || pdc_readout(0.0, 0.0),
            |core| {
                pdc_readout(
                    core.get_track_latency_ms(track.id),
                    core.get_track_pdc_compensation_ms(track.id),
                )
            },
        );
        let pan_core = core;
        let pan_value = track.pan.clamp(-1.0, 1.0);
        let pan_label = if pan_value.abs() < 0.005 {
            "C".to_owned()
        } else if pan_value < 0.0 {
            format!("L {:02}", (pan_value.abs() * 100.0).round() as u32)
        } else {
            format!("R {:02}", (pan_value * 100.0).round() as u32)
        };
        let pan = SliderView::new(track.pan, -1.0, 1.0)
            .action_id(format!("inspector.pan.{}", track.id))
            .on_change(move |value| {
                if let Some(core) = &pan_core {
                    core.set_track_pan(pan_track, value.clamp(-1.0, 1.0));
                }
            });
        let section = |children: Vec<View>| View::Stack {
            axis: ame_ui::view::StackAxis::Vertical,
            spacing: 4,
            children,
        };
        let route_field = |value: &str| {
            View::CardStyled {
                children: vec![View::HStack(vec![
                    View::Text(value.to_owned()).font_size(12),
                    View::Spacer,
                ])],
                padding: Some(6),
                spacing: Some(4),
                hover_color: None,
                hover_border_color: None,
                hover_duration_ms: None,
                hover_easing: None,
                hover_elevation: Some(0.0),
                hover_strength: Some(0.0),
                hover_scale: None,
                background_color: Some("#171624".to_owned()),
                border_color: Some("#3A354C".to_owned()),
                radius: Some(8.0),
                border: Some(true),
                border_width: None,
                corner_smoothing: Some(0.35),
                shadows: None,
            }
            .frame(Some(field_width), Some(28))
        };
        let value_field = |value: String| {
            View::CardStyled {
                children: vec![View::Text(value).font_size(11)],
                padding: Some(4),
                spacing: Some(0),
                hover_color: None,
                hover_border_color: None,
                hover_duration_ms: None,
                hover_easing: None,
                hover_elevation: Some(0.0),
                hover_strength: Some(0.0),
                hover_scale: None,
                background_color: Some("#171624".to_owned()),
                border_color: Some("#3A354C".to_owned()),
                radius: Some(7.0),
                border: Some(true),
                border_width: None,
                corner_smoothing: Some(0.35),
                shadows: None,
            }
            .frame(Some(value_width), Some(26))
        };
        let arrange_page = self.workspace_screen.clone();
        let track_tab_page = arrange_page.clone();
        let fx_tab_page = arrange_page.clone();
        // Tab mode follows `selected_clip`, exactly as the inspector
        // body below does (the host swaps in the clip inspector when a
        // clip is selected): no clip → Track highlighted; a clip
        // selected → Clip highlighted. The Track tab mirrors the clip
        // inspector's `inspector.track` action and clears the clip
        // selection; the Clip tab stays enabled like the sibling
        // segmented controls (Monitor/FX) and explains the missing
        // prerequisite through transport feedback instead of silently
        // doing nothing.
        let clip_selected = self.selected_clip.get().is_some();
        let track_tab_selected_clip = self.selected_clip.clone();
        let track_tab = ButtonView::new("Track")
            .content(ame_kit::button_glyph(View::Text("Track".to_owned())))
            .small()
            .action_id("inspector.tab.track")
            .on_press(move |_| {
                track_tab_selected_clip.set(None);
                track_tab_page.set("ARRANGE".to_owned());
            });
        let track_tab = if clip_selected {
            track_tab.ghost()
        } else {
            track_tab.primary()
        };
        let clip_tab_feedback = self.transport_feedback.clone();
        let clip_tab = ButtonView::new("Clip")
            .content(ame_kit::button_glyph(View::Text("Clip".to_owned())))
            .tooltip(if clip_selected {
                "Clip inspector · editing the selected clip"
            } else {
                "Select an audio clip to edit its fades and gain"
            })
            .small()
            .action_id("inspector.tab.clip")
            .on_press(move |_| {
                if !clip_selected {
                    clip_tab_feedback
                        .set(Some("Select a clip to edit its fades and gain".to_owned()));
                }
            });
        let clip_tab = if clip_selected {
            clip_tab.primary()
        } else {
            clip_tab.ghost()
        };
        let tabs = View::CardStyled {
            children: vec![row(vec![
                View::from(track_tab).frame(Some((width - 14) / 3), Some(28)),
                View::from(clip_tab).frame(Some((width - 14) / 3), Some(28)),
                View::from(
                    ButtonView::new("FX")
                        .content(ame_kit::button_glyph(View::Text("FX".to_owned())))
                        .small()
                        .action_id("inspector.tab.fx")
                        .ghost()
                        .on_press(move |_| fx_tab_page.set("PLUGINS".to_owned())),
                )
                .frame(Some((width - 14) / 3), Some(28)),
            ])],
            padding: Some(2),
            spacing: Some(0),
            hover_color: None,
            hover_border_color: None,
            hover_duration_ms: None,
            hover_easing: None,
            hover_elevation: Some(0.0),
            hover_strength: Some(0.0),
            hover_scale: None,
            background_color: Some("#211F31".to_owned()),
            border_color: Some("#3B374D".to_owned()),
            radius: Some(11.0),
            border: Some(true),
            border_width: None,
            corner_smoothing: Some(0.35),
            shadows: None,
        }
        .frame(Some(width), Some(32));
        let output_routes = self
            .core
            .as_ref()
            .and_then(|core| {
                serde_json::from_str::<serde_json::Value>(&core.audio_routes_json()).ok()
            })
            .and_then(|routes| routes.as_array().cloned())
            .unwrap_or_default();
        let output_label = output_field_label(&output_routes, &tracks, track.id);
        let input_output = section(vec![
            row(vec![
                View::Text("Input".to_owned())
                    .font_size(11)
                    .frame(Some(40), None),
                self.recording_input_selector(
                    track.id,
                    matches!(track.kind.as_str(), "Audio" | "Vocal"),
                    field_width,
                ),
            ]),
            row(vec![
                View::Text("Output".to_owned())
                    .font_size(11)
                    .frame(Some(40), None),
                route_field(&output_label),
            ]),
            row(vec![
                View::Text("Direct".to_owned())
                    .font_size(11)
                    .frame(Some(40), None),
                View::HorizontalScrollView {
                    width: field_width,
                    scroll_to: None,
                    children: vec![direct_routing_row(
                        &self.core,
                        &tracks,
                        track.id,
                        &self.transport_feedback,
                    )],
                }
                .frame(Some(field_width), Some(24)),
            ]),
        ]);
        let monitor_state = self.monitor_mode.clone();
        let monitor_core = self.core.clone();
        let monitor_track = track.id;
        let monitor_inputs = self.recording_inputs.clone();
        let monitor_feedback = self.transport_feedback.clone();
        // Display reads the engine's stored mode for this track on
        // every build (see `inspector_monitor_mode`); the session tuple
        // is only the no-core fallback and the write mirror below.
        let mode =
            inspector_monitor_mode(monitor_core.as_deref(), monitor_state.get(), monitor_track);
        let monitor_button = |label: &'static str, next_mode: u32| {
            let state = monitor_state.clone();
            let core = monitor_core.clone();
            let inputs = monitor_inputs.clone();
            let feedback = monitor_feedback.clone();
            let selected = mode == next_mode;
            let button = ButtonView::new(label)
                .content(View::Text(label.to_owned()))
                .small()
                .action_id(format!("inspector.monitor.{monitor_track}.{next_mode}"))
                .on_press(move |_| {
                    let Some(core) = &core else { return };
                    let count = core.get_audio_input_channel_count();
                    let assignment = inputs
                        .get()
                        .into_iter()
                        .find(|input| input.track_id == monitor_track);
                    let pair = assignment.as_ref().map(|input| input.channels.as_slice());
                    let left = pair.map_or(0, |channels| channels[0]);
                    let right = pair.map_or(u16::from(count > 1), |channels| {
                        *channels.get(1).unwrap_or(&channels[0])
                    });
                    // In promises an audible input now, so it still needs
                    // an available, distinct channel pair; Auto is a
                    // stored preference that takes effect when the track
                    // arms, and Off needs no input at all.
                    if next_mode == 1
                        && (count == 0
                            || left == right
                            || assignment.as_ref().is_some_and(|input| {
                                !input.is_available(&core.audio_input_device_uid(), count)
                            }))
                    {
                        feedback.set(Some("Monitoring needs an available audio input".to_owned()));
                        return;
                    }
                    let report = feedback.clone();
                    if engine_checked(
                        diagnostic_ok(&core.set_track_input_monitor_mode_diagnostic_json(
                            monitor_track,
                            next_mode,
                            u32::from(left),
                            u32::from(right),
                        )),
                        "Monitor mode",
                        move |msg| report.set(Some(msg)),
                    ) {
                        state.set((monitor_track, next_mode));
                    }
                });
            if selected {
                button.primary()
            } else {
                button.ghost()
            }
        };
        let monitor = row(vec![
            View::Text("Monitor".to_owned())
                .font_size(11)
                .frame(Some(46), None),
            View::from(monitor_button("Auto", 0)).frame(Some(33), Some(28)),
            View::from(monitor_button("In", 1)).frame(Some(28), Some(28)),
            View::from(monitor_button("Off", 2)).frame(Some(32), Some(28)),
        ]);
        // Chord-track follow (v1, apply-on-demand): ArrangeTrack carries
        // no follow field, so the checked state is read live from the
        // core at view build. The toggle only records the opt-in; APPLY
        // snaps this track's written notes onto the active chord in one
        // undo step (no live playback harmonization).
        let follow_on = self
            .core
            .as_ref()
            .is_some_and(|core| core.track_chord_follow(track.id));
        let follow_core = self.core.clone();
        let follow_feedback = self.transport_feedback.clone();
        let follow_track = track.id;
        let follow_button = ButtonView::new("FOLLOW CHORDS")
            .content(
                View::Center(vec![View::Text("FOLLOW".to_owned())])
                    .frame(Some(92), Some(20)),
            )
            .small()
            .action_id(format!("inspector.chord_follow.{follow_track}"))
            .tooltip(
                "Opt this track into chord-track follow · APPLY CHORD FOLLOW snaps written notes onto the active chord",
            )
            .disabled(self.core.is_none())
            .on_press(move |_| {
                let Some(core) = &follow_core else { return };
                let report = follow_feedback.clone();
                let next = !follow_on;
                if engine_checked(
                    core.set_track_chord_follow(follow_track, next),
                    "Follow chord track",
                    |msg| report.set(Some(msg)),
                ) {
                    report.set(Some(
                        if next {
                            "CHORD FOLLOW ON"
                        } else {
                            "CHORD FOLLOW OFF"
                        }
                        .to_owned(),
                    ));
                }
            });
        let follow_button = if follow_on {
            follow_button.primary()
        } else {
            follow_button.ghost()
        };
        let apply_core = self.core.clone();
        let apply_feedback = self.transport_feedback.clone();
        let apply_track = track.id;
        let apply_button = ButtonView::new("APPLY CHORD FOLLOW")
            .content(View::Center(vec![View::Text("APPLY".to_owned())]).frame(Some(92), Some(20)))
            .small()
            .secondary()
            .action_id(format!("inspector.chord_follow_apply.{apply_track}"))
            .tooltip(if follow_on {
                "Snap this track's written notes onto the active chord (one undo step)"
            } else {
                "Enable FOLLOW CHORDS first, then apply"
            })
            .disabled(self.core.is_none() || !follow_on)
            .on_press(move |_| {
                let Some(core) = &apply_core else { return };
                let report = apply_feedback.clone();
                if engine_checked(
                    core.apply_chord_follow_to_track(apply_track),
                    "Apply chord follow",
                    |msg| report.set(Some(msg)),
                ) {
                    report.set(Some("CHORD FOLLOW APPLIED".to_owned()));
                }
            });
        // Side-by-side stack of two equal-width buttons under the
        // label: the old 46 + 118 + 132 row was 60px wider than the
        // 214px inspector body, so APPLY was clipped off-window.
        let chord_half = width.saturating_sub(5) / 2;
        let chord_follow = section(vec![
            View::Text("Chords".to_owned()).font_size(11),
            row(vec![
                View::from(follow_button).frame(Some(chord_half), Some(28)),
                View::from(apply_button).frame(Some(chord_half), Some(28)),
            ]),
        ]);
        let faders = section(vec![
            row(vec![
                View::Text("Volume".to_owned())
                    .font_size(11)
                    .frame(Some(43), None),
                View::from(volume)
                    .with_accessibility_name("Track volume")
                    .frame(Some(mutating_slider_width), Some(32)),
                value_field(volume_db),
            ]),
            row(vec![
                View::Text("Pan".to_owned())
                    .font_size(11)
                    .frame(Some(43), None),
                View::from(pan)
                    .with_accessibility_name("Track pan")
                    .frame(Some(mutating_slider_width), Some(32)),
                value_field(pan_label),
            ]),
            row(vec![
                View::Text("PDC".to_owned())
                    .font_size(11)
                    .frame(Some(43), None),
                View::Caption(pdc_text),
            ]),
        ]);
        let sends_page = self.workspace_screen.clone();
        let sends_visible = self.show_sends.clone();
        let add_send = ButtonView::new("+")
            .small()
            .secondary()
            .tooltip("Open mixer sends")
            .action_id("inspector.sends.open")
            .on_press(move |_| {
                sends_visible.set(true);
                sends_page.set("MIXER".to_owned());
            });
        let mut sends_rows = vec![View::HStack(vec![
            View::Spacer.frame(Some(6), None),
            View::Text("Sends".to_owned()).font_size(12),
            View::Spacer,
            add_send.into(),
        ])];
        let audio_routes = self
            .core
            .as_ref()
            .and_then(|core| {
                serde_json::from_str::<serde_json::Value>(&core.audio_routes_json()).ok()
            })
            .and_then(|routes| routes.as_array().cloned())
            .unwrap_or_default();
        for route in audio_routes {
            if route.get("send").and_then(serde_json::Value::as_bool) != Some(true)
                || route.get("source_id").and_then(serde_json::Value::as_u64)
                    != Some(u64::from(track.id))
            {
                continue;
            }
            let Some(destination) = route
                .get("destination_id")
                .and_then(serde_json::Value::as_u64)
                .and_then(|id| u32::try_from(id).ok())
            else {
                continue;
            };
            let Some(bus) = tracks.iter().find(|candidate| {
                candidate.id == destination && (candidate.kind == "Bus" || candidate.kind == "Aux")
            }) else {
                continue;
            };
            let gain = route
                .get("gain")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0)
                .clamp(0.0, 1.0) as f32;
            let pre_fader = route
                .get("pre_fader")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let send_core = self.core.clone();
            let send_feedback = self.transport_feedback.clone();
            let source = track.id;
            let send_name = bus.name.clone();
            let send_pre_fader = pre_fader;
            let slider = SliderView::new(gain, 0.0, 1.0)
                .action_id(format!("inspector.send.{source}.{destination}"))
                .on_release(move |value| {
                    if let Some(core) = &send_core {
                        let gain = value.clamp(0.0, 1.0);
                        let report = send_feedback.clone();
                        engine_checked(
                            core.set_send_route(
                                source,
                                destination,
                                gain,
                                send_pre_fader,
                                gain > 0.0,
                            ),
                            "Set send route",
                            move |msg| report.set(Some(msg)),
                        );
                    }
                });
            let db = if gain <= 0.000_001 {
                "−∞ dB".to_owned()
            } else {
                format!("{:.1} dB", 20.0 * gain.log10())
            };
            let (send_letter, send_color) = match bus.name.as_str() {
                "Room Verb" => ("A", "#B27BE9"),
                "Delay 1/4" => ("B", "#42C9D7"),
                _ => ("•", "#6C68A5"),
            };
            let send_badge = View::CardStyled {
                children: vec![View::Text(send_letter.to_owned()).font_size(11)],
                padding: Some(0),
                spacing: Some(0),
                hover_color: None,
                hover_border_color: None,
                hover_duration_ms: None,
                hover_easing: None,
                hover_elevation: Some(0.0),
                hover_strength: Some(0.0),
                hover_scale: None,
                background_color: Some(send_color.to_owned()),
                border_color: Some(send_color.to_owned()),
                radius: Some(6.0),
                border: Some(true),
                border_width: None,
                corner_smoothing: Some(0.35),
                shadows: None,
            }
            .frame(Some(20), Some(20));
            sends_rows.push(row(vec![
                send_badge,
                View::Stack {
                    axis: ame_ui::view::StackAxis::Vertical,
                    spacing: 0,
                    children: vec![
                        View::Text(send_name).font_size(11),
                        row(vec![
                            View::from(slider).frame(Some(width.saturating_sub(88)), Some(20)),
                            View::Caption(db).frame(Some(56), None),
                        ]),
                    ],
                },
            ]));
        }
        if sends_rows.len() == 1 {
            sends_rows.push(View::Caption("No sends assigned".to_owned()));
        }
        let sends = View::Stack {
            axis: ame_ui::view::StackAxis::Vertical,
            spacing: 8,
            children: sends_rows,
        };
        let fx_page = self.workspace_screen.clone();
        let add_fx = ButtonView::new("+")
            .small()
            .secondary()
            .tooltip("Browse instruments and effects")
            .action_id("inspector.fx.open")
            .on_press(move |_| fx_page.set("PLUGINS".to_owned()));
        let mut fx_rows = vec![View::HStack(vec![
            View::Spacer.frame(Some(6), None),
            View::Text("Track FX".to_owned()).font_size(12),
            View::Spacer,
            add_fx.into(),
        ])];
        if track.plugin_types.is_empty() {
            fx_rows.push(View::Caption("No effects inserted".to_owned()));
        } else {
            for (index, plugin_type) in track.plugin_types.iter().enumerate() {
                let track_id = track.id;
                let bypassed = track.plugin_bypass.get(index).copied().unwrap_or(false);
                let bypass_core = self.core.clone();
                let bypass_tracks = self.tracks.clone();
                let bypass_button = ButtonView::new("Power")
                    .content(icon("power"))
                    .small()
                    .tooltip(if bypassed {
                        "Enable effect"
                    } else {
                        "Bypass effect"
                    })
                    .action_id(format!("inspector.fx.bypass.{index}"))
                    .on_press(move |_| {
                        if let Some(core) = &bypass_core {
                            if core.set_plugin_bypass(track_id, index as u32, !bypassed) {
                                bypass_tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                            }
                        }
                    });
                // Filled = effect enabled (the shell's active-toggle
                // convention); bypassed effects stay ghosted so the
                // row reads correctly at a glance.
                let bypass_button = if bypassed {
                    bypass_button.ghost()
                } else {
                    bypass_button.secondary()
                };
                let label = match *plugin_type {
                    hirari_core_bridge::internal_plugin_catalog::PARAMETRIC_EQ_PLUGIN_TYPE => {
                        "EQ".to_owned()
                    }
                    1 => "Compressor".to_owned(),
                    5 => "De-Esser".to_owned(),
                    3 => "Saturation".to_owned(),
                    _ => plugin_name(*plugin_type, index),
                };
                let fx_row = row(vec![
                    View::from(bypass_button).frame(Some(24), Some(28)),
                    View::Text(label)
                        .font_size(11)
                        .frame(Some(width.saturating_sub(80)), Some(24)),
                    effect_sparkline(*plugin_type),
                ]);
                fx_rows.push(View::HStack(vec![View::CardStyled {
                    children: vec![fx_row],
                    padding: Some(5),
                    spacing: Some(3),
                    hover_color: Some("#2B293A".to_owned()),
                    hover_border_color: Some("#5A526F".to_owned()),
                    hover_duration_ms: Some(120),
                    hover_easing: None,
                    hover_elevation: Some(0.0),
                    hover_strength: Some(0.0),
                    hover_scale: None,
                    background_color: Some("#211F30".to_owned()),
                    border_color: Some("#393548".to_owned()),
                    radius: Some(8.0),
                    border: Some(true),
                    border_width: None,
                    corner_smoothing: Some(0.35),
                    shadows: None,
                }
                .frame(Some(width), Some(30))]));
            }
        }
        let effects = section(fx_rows);
        let rendering_here = self.render_in_place.borrow().is_some();
        let render_button = if rendering_here {
            ButtonView::new("Cancel Render in Place")
                .content(ame_kit::button_glyph(icon("close")))
                .action_id("export.cancel")
                .tooltip("Cancel Render in Place")
                .disabled(self.audio_export_cancelling.get())
        } else {
            ButtonView::new("RENDER IN PLACE")
                .action_id(format!("inspector.render.{}", track.id))
                .tooltip("Bounce this track with its effects to a new audio track")
                .disabled(
                    self.audio_export_busy()
                        || self.recording_active.get()
                        || self.recording_processing.get(),
                )
        }
        .small()
        .secondary();
        // Round-13 F12 integrator wiring: RIP dry/wet + tail cyclers beside
        // the render button (options view lives in render_in_place.rs).
        // The freeze-tail cycler joins the same row (only while the track
        // is live/unfrozen): the inspector heading is already full, and
        // crowding it breaks the track-name field's hit area.
        let mut render_children = vec![
            View::from(render_button).frame(None, Some(30)),
            self.render_in_place_options_view(),
        ];
        if matches!(
            track.kind.as_str(),
            "Audio" | "Vocal" | "Midi" | "Instrument"
        ) && !self
            .core
            .as_ref()
            .is_some_and(|core| core.is_track_frozen(track.id))
        {
            render_children.push(self.freeze_tail_view());
        }
        let render_row = section(render_children);
        let freeze_control = if matches!(
            track.kind.as_str(),
            "Audio" | "Vocal" | "Midi" | "Instrument"
        ) {
            let frozen = self
                .core
                .as_ref()
                .is_some_and(|core| core.is_track_frozen(track.id));
            let label = if frozen {
                "Unfreeze track"
            } else {
                "Freeze track"
            };
            let button = ButtonView::new(label)
                .content(icons::centered_button_icon("freeze", 28, 26))
                .action_id(format!("inspector.freeze.{}", track.id))
                .tooltip(if self.playing.get() {
                    "Stop playback to change track freeze"
                } else if frozen {
                    "Unfreeze track · return to live processing"
                } else {
                    "Freeze track · cache audio and keep clips editable"
                })
                .disabled(
                    self.core.is_none()
                        || self.playing.get()
                        || self.audio_export_busy()
                        || self.recording_active.get()
                        || self.recording_processing.get(),
                )
                .small();
            let button = if frozen {
                button.primary()
            } else {
                button.ghost()
            };
            // 52px: a small ButtonView's min-content (padding + glyph)
            // exceeds a 28px frame; the heading row then overflows
            // the inspector width and pushes this button partially
            // off-window (harness click at its center misses).
            Some(View::from(button).frame(Some(52), Some(28)))
        } else {
            None
        };
        // Deactivation toggle beside Freeze (round-14 P3): the checked
        // state is read live from the core at view build (like Freeze
        // and FOLLOW CHORDS above), so switching tracks shows each
        // track's real engine flag. Deactivated = the engine renders
        // silence and runs no DSP/plugins for this track (frozen
        // playback included) while keeping all data and settings;
        // reactivating restores processing exactly. The label names
        // the action the press performs; the tone marks the checked
        // (deactivated) state, mirroring Freeze's filled-when-state.
        let deactivated = self
            .core
            .as_ref()
            .is_some_and(|core| core.track_deactivated(track.id).unwrap_or(false));
        let deactivate_label = if deactivated {
            "Activate track"
        } else {
            "Deactivate track"
        };
        let deactivate_core = self.core.clone();
        let deactivate_feedback = self.transport_feedback.clone();
        let deactivate_track = track.id;
        let deactivate_button = ButtonView::new(deactivate_label)
            .content(icons::centered_button_icon("power", 28, 26))
            .action_id(format!("inspector.deactivate.{deactivate_track}"))
            .tooltip(if deactivated {
                "Activate track · resume live processing (data and settings kept)"
            } else {
                "Deactivate track · silence it and stop its DSP/plugins, keep data and settings"
            })
            .disabled(self.core.is_none())
            .small()
            .on_press(move |_| {
                let Some(core) = &deactivate_core else { return };
                let report = deactivate_feedback.clone();
                // Read the live flag at press time so a second press
                // without an intervening rebuild still toggles back.
                let next = !core
                    .track_deactivated(deactivate_track)
                    .unwrap_or(deactivated);
                let report_failure = report.clone();
                if engine_checked(
                    diagnostic_ok(
                        &core.set_track_deactivated_diagnostic_json(deactivate_track, next),
                    ),
                    "Track deactivation",
                    move |msg| report_failure.set(Some(msg)),
                ) {
                    report.set(Some(
                        if next {
                            "TRACK DEACTIVATED"
                        } else {
                            "TRACK ACTIVATED"
                        }
                        .to_owned(),
                    ));
                }
            });
        let deactivate_button = if deactivated {
            deactivate_button.primary()
        } else {
            deactivate_button.ghost()
        };
        // 52px wide beside the 52px Freeze button, for the same
        // min-content reason Freeze documents at its own frame.
        let deactivate_control = View::from(deactivate_button).frame(Some(52), Some(28));
        // Track-name field in the header, prefilled with the selected
        // track's name. Like the piano lyric field, change + submit
        // share the text buffer so Enter commits the typed value —
        // here the rebuild-surviving side table above instead of a
        // per-describe Rc, since poll rebuilds land between
        // keystrokes and Enter. The arrange header's Rename menu item
        // selects this track (there is no per-field focus API
        // in-tree to grab it with).
        let rename_locked = self.arrange_locked.get();
        let rename_core = self.core.clone();
        let rename_tracks = self.tracks.clone();
        let rename_feedback = self.transport_feedback.clone();
        let rename_track = track.id;
        let rename_committed = track.name.clone();
        let rename_initial = track_name_field_text(rename_track, &rename_committed);
        let change_track = rename_track;
        let change_committed = rename_committed.clone();
        let submit_track = rename_track;
        let submit_committed = rename_committed.clone();
        let name_field = TextFieldView::new(rename_initial, "track name (Enter to apply)")
            .change_action_id(format!("inspector.track_name.{rename_track}"))
            .submit_action_id(format!("inspector.track_name.{rename_track}"))
            .disabled(self.core.is_none() || rename_locked)
            .on_change(move |value| {
                set_track_name_field_text(change_track, &change_committed, value);
            })
            .on_submit(move || {
                let text = track_name_field_text(submit_track, &submit_committed);
                if commit_track_rename(
                    &rename_core,
                    &rename_tracks,
                    &rename_feedback,
                    submit_track,
                    &text,
                ) {
                    clear_track_name_field_text(submit_track, &submit_committed);
                }
            });
        // Hide/show toggle beside the name: the reachable unhide path
        // once the track's arrange lane is filtered out (the mixer
        // keeps the strip, and this header follows the selection).
        let hide_core = self.core.clone();
        let hide_tracks = self.tracks.clone();
        let hide_feedback = self.transport_feedback.clone();
        let hide_track = track.id;
        let hide_next = !track.hidden;
        let hide_button = ButtonView::new(if track.hidden {
            "Show track"
        } else {
            "Hide track"
        })
        .small()
        .action_id(format!("inspector.track_hide.{hide_track}"))
        .tooltip(if track.hidden {
            "Show this track in the arrangement lanes"
        } else {
            "Hide this track from the arrangement lanes and the mixer (SHOW HIDDEN brings it back)"
        })
        .disabled(self.core.is_none() || rename_locked)
        .on_press(move |_| {
            commit_track_hidden(
                &hide_core,
                &hide_tracks,
                &hide_feedback,
                hide_track,
                hide_next,
            );
        });
        let hide_button = if track.hidden {
            hide_button.primary()
        } else {
            hide_button.ghost()
        };
        let mut heading = vec![
            tinted_icon(track_glyph, track.color),
            View::from(name_field).grow(1),
            View::from(hide_button),
        ];
        heading.extend(freeze_control);
        heading.push(deactivate_control);
        let content = View::Stack {
            axis: ame_ui::view::StackAxis::Vertical,
            spacing: 4,
            children: vec![
                row(heading).frame(Some(width), Some(36)),
                tabs,
                input_output,
                monitor,
                chord_follow,
                faders,
                sends,
                effects,
                render_row,
            ],
        };
        View::ScrollView {
            height: height.saturating_sub(14).max(220),
            follow_bottom: false,
            scroll_to: None,
            children: vec![content],
        }
        .scrollbar(ame_ui::view::ScrollbarVisibility::Always)
    }

    pub(crate) fn clip_inspector_view(&self) -> Option<View> {
        let tracks = self.tracks.get();
        // Clip inspector for the selected audio clip: fade in/out and
        // gain sliders, committing through the engine undo transactions
        // like the clip editor. MIDI clips have no region to edit.
        let inspector = self
            .selected_clip
            .get()
            .and_then(|(selected_track, selected_id)| {
                let clip = tracks
                    .iter()
                    .find(|track| track.id == selected_track)
                    .and_then(|track| track.clips.iter().find(|clip| clip.id == selected_id))?;
                if clip.midi || clip.id <= 0 {
                    return None;
                }
                let clip = clip.clone();
                let clip_fade_in = clip.fade_in;
                let clip_fade_out = clip.fade_out;
                let fade_core = self.core.clone();
                let fade_tracks = self.tracks.clone();
                // Arrange lock or a locked clip disables the clip's
                // scalar editors (fade durations, fade shapes, gain):
                // the core scalar policy refuses ClipGain/Fades/
                // FadeShapes on a locked region, and the fade-shape
                // buttons below already gated on `clip.locked` — the
                // duration/gain sliders now share that gate instead of
                // engaging a drag the core silently refuses.
                let scalar_edit_locked = self.arrange_locked.get() || clip.locked;
                let fade_in = SliderView::new(clip.fade_in, 0.0, 1.0)
                    .action_id(format!("clip.fade_in.{}", clip.id))
                    .disabled(scalar_edit_locked)
                    .on_release(move |value| {
                        if scalar_edit_locked {
                            return;
                        }
                        let Some(core) = &fade_core else { return };
                        core.begin_undo_transaction("Set Selected Clip Fades");
                        let accepted = core.set_region_fades(
                            selected_track,
                            clip.id as u32,
                            value,
                            clip_fade_out,
                        );
                        if accepted {
                            let _ = core.end_undo_transaction();
                            fade_tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                        } else {
                            let _ = core.abort_undo_transaction();
                        }
                    });
                let fade_out_core = self.core.clone();
                let fade_out_tracks = self.tracks.clone();
                let fade_out = SliderView::new(clip.fade_out, 0.0, 1.0)
                    .action_id(format!("clip.fade_out.{}", clip.id))
                    .disabled(scalar_edit_locked)
                    .on_release(move |value| {
                        if scalar_edit_locked {
                            return;
                        }
                        let Some(core) = &fade_out_core else { return };
                        core.begin_undo_transaction("Set Selected Clip Fades");
                        let accepted = core.set_region_fades(
                            selected_track,
                            clip.id as u32,
                            clip_fade_in,
                            value,
                        );
                        if accepted {
                            let _ = core.end_undo_transaction();
                            fade_out_tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                        } else {
                            let _ = core.abort_undo_transaction();
                        }
                    });
                // Fade-shape cyclers: one press advances one edge's shape
                // (preserving the other edge) in a single undo transaction,
                // like the duration sliders above. A core refusal aborts the
                // transaction and reports through transport feedback — never
                // silently. Locked arrange/clip or a missing engine disables.
                let clip_id = clip.id as u32;
                let fade_shape_disabled = scalar_edit_locked || self.core.is_none();
                let fade_shape_button = |is_in: bool| {
                    let core = self.core.clone();
                    let tracks = self.tracks.clone();
                    let feedback = self.transport_feedback.clone();
                    let current = if is_in {
                        clip.fade_in_shape
                    } else {
                        clip.fade_out_shape
                    };
                    let other = if is_in {
                        clip.fade_out_shape
                    } else {
                        clip.fade_in_shape
                    };
                    let edge = if is_in { "in" } else { "out" };
                    ButtonView::new(format!(
                        "{}: {}",
                        edge.to_uppercase(),
                        fade_shape_name(current)
                    ))
                    .small()
                    .secondary()
                    .tooltip(format!(
                        "FADE {edge} SHAPE · click to cycle (Linear, S-Curve, Exponential, Equal Power)"
                    ))
                    .action_id(format!("clip.fade_{edge}_shape.{clip_id}"))
                    .disabled(fade_shape_disabled)
                    .on_press(move |_| {
                        let Some(core) = &core else {
                            feedback.set(Some(
                                "Fade shape unavailable: no engine".to_owned(),
                            ));
                            return;
                        };
                        let next = next_fade_shape(current);
                        let (in_shape, out_shape) = if is_in {
                            (next, other)
                        } else {
                            (other, next)
                        };
                        core.begin_undo_transaction("Set Selected Clip Fade Shapes");
                        if core.set_region_fade_shapes(selected_track, clip_id, in_shape, out_shape)
                        {
                            let ended = end_undo_checked(&core, "Fade shape", |msg| {
                                feedback.set(Some(msg))
                            });
                            tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                            if ended {
                                feedback.set(Some(format!(
                                    "Fade {edge} shape: {}",
                                    fade_shape_name(next)
                                )));
                            }
                        } else {
                            let _ = abort_undo_checked(&core, "Fade shape", |msg| {
                                feedback.set(Some(format!(
                                    "Fade {edge} shape change rejected · {msg}"
                                )));
                            });
                        }
                    })
                };
                let fade_in_shape = fade_shape_button(true);
                let fade_out_shape = fade_shape_button(false);
                let gain_core = self.core.clone();
                let gain_tracks = self.tracks.clone();
                let gain = SliderView::new(clip.gain, 0.0, 2.0)
                    .action_id(format!("clip.gain.{}", clip.id))
                    .disabled(scalar_edit_locked)
                    .on_release(move |value| {
                        if scalar_edit_locked {
                            return;
                        }
                        let Some(core) = &gain_core else { return };
                        core.begin_undo_transaction("Set Selected Clip Gain");
                        let accepted = core.set_region_gain(
                            selected_track,
                            clip.id as u32,
                            value.clamp(0.0, 2.0),
                        );
                        if accepted {
                            let _ = core.end_undo_transaction();
                            gain_tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                        } else {
                            let _ = core.abort_undo_transaction();
                        }
                    });
                let selected = self.selected_clip.clone();
                let track_view = ButtonView::new("Track")
                    .content(View::Text("Track".to_owned()))
                    .small()
                    .secondary()
                    .action_id("inspector.track")
                    .on_press(move |_| selected.set(None));
                let field = |caption: &str, control: View| {
                    View::VStack(vec![View::Caption(caption.to_owned()), control])
                };
                Some(View::VStack(vec![
                    View::HStack(vec![icon("waveform"), track_view.into()]),
                    View::Text(clip.name.clone()).font_size(13),
                    field("Fade In", fade_in.into()),
                    field("Fade Out", fade_out.into()),
                    field("Fade In Shape", fade_in_shape.into()),
                    field("Fade Out Shape", fade_out_shape.into()),
                    field("Gain", gain.into()),
                ]))
            });

        inspector
    }
}

fn effect_sparkline(plugin_type: u32) -> View {
    let (path, color) = match plugin_type {
        hirari_core_bridge::internal_plugin_catalog::PARAMETRIC_EQ_PLUGIN_TYPE => {
            ("M1 14 C8 13 10 3 17 5 S27 20 35 15 S47 3 63 8", "#68D9CD")
        }
        1 => ("M1 17 C18 17 24 15 31 12 S42 4 63 2", "#EFC75D"),
        5 => (
            "M1 13 C8 8 10 18 17 12 S25 8 31 13 S40 18 47 10 S56 6 63 12",
            "#90A8FF",
        ),
        3 => (
            "M1 16 C14 16 18 14 23 10 S31 3 35 5 S42 13 48 15 S57 16 63 16",
            "#C17AF0",
        ),
        _ => ("M1 13 C18 13 22 13 28 10 S42 7 63 8", "#A993F5"),
    };
    let source = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"64\" height=\"20\" viewBox=\"0 0 64 20\"><path d=\"{path}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"1.8\" stroke-linecap=\"round\"/><path d=\"M1 18 H63\" stroke=\"#39364D\" stroke-width=\".7\"/></svg>"
    );
    View::Svg {
        source,
        width: 32,
        height: 20,
        fit: ame_ui::view::ImageFit::Contain,
        primary: None,
        secondary: None,
    }
}

/// One toggle chip per bus/aux destination: lit when a route edge from this
/// track exists, click flips the edge via the engine route editor.
fn direct_routing_row(
    core: &Option<std::rc::Rc<HirariCore>>,
    tracks: &[crate::ui_shared::arrange_model::ArrangeTrack],
    source_id: u32,
    feedback: &State<Option<String>>,
) -> View {
    let enabled: Vec<u32> = core
        .as_ref()
        .and_then(|core| serde_json::from_str::<serde_json::Value>(&core.audio_routes_json()).ok())
        .and_then(|routes| routes.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter(|route| {
            route.get("send").and_then(serde_json::Value::as_bool) == Some(false)
                && route.get("source_id").and_then(serde_json::Value::as_u64)
                    == Some(u64::from(source_id))
        })
        .filter_map(|route| {
            route
                .get("destination_id")
                .and_then(serde_json::Value::as_u64)
                .and_then(|id| u32::try_from(id).ok())
        })
        .collect();
    let mut chips: Vec<View> = Vec::new();
    for bus in tracks
        .iter()
        .filter(|track| track.kind.trim() == "Bus" || track.kind.trim() == "Aux")
    {
        let active = enabled.contains(&bus.id);
        let bus_id = bus.id;
        let bus_label = bus.name.clone();
        let toggle_core = core.clone();
        let toggle_feedback = feedback.clone();
        let tracks_state_bus = std::rc::Rc::new(bus.name.clone());
        let _ = tracks_state_bus;
        let chip = ButtonView::new(bus_label.clone())
            .small()
            .action_id(format!("inspector.route.{source_id}.{bus_id}"))
            .tooltip(if active {
                format!("Remove the output assignment into {bus_label}")
            } else {
                format!("Assign an output into {bus_label} (parallel edges sum into Main; the implicit Main leg is replaced while an edge is live)")
            })
            .on_press(move |_| {
                if let Some(core) = &toggle_core {
                    let report = toggle_feedback.clone();
                    engine_checked(
                        core.set_route(source_id, bus_id, !active),
                        "Output route",
                        move |msg| report.set(Some(msg)),
                    );
                }
            });
        let chip = if active { chip.primary() } else { chip.ghost() };
        chips.push(View::from(chip).frame(None, Some(22)));
    }
    if chips.is_empty() {
        View::Caption("no buses".to_owned()).grow(1)
    } else {
        View::Stack {
            axis: ame_ui::view::StackAxis::Horizontal,
            spacing: 4,
            children: chips,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recording_input_labels_prefer_device_channel_names() {
        let names = vec!["Mic 1".to_owned(), "Mic 2".to_owned(), "Line 3".to_owned()];
        assert_eq!(recording_input_label(&[0], &names), "Mic 1");
        assert_eq!(recording_input_label(&[0, 1], &names), "Mic 1–Mic 2");
        assert_eq!(recording_input_label(&[2], &names), "Line 3");
        // Unnamed channels fall back to the numbered form.
        assert_eq!(recording_input_label(&[3], &names), "In 4");
        assert_eq!(recording_input_label(&[1, 3], &names), "Mic 2–In 4");
        assert_eq!(recording_input_label(&[0, 1, 2], &names), "3-channel input");
        assert_eq!(recording_input_label(&[0], &[]), "In 1");
    }

    #[test]
    fn pdc_readout_sanitizes_engine_values() {
        assert_eq!(pdc_readout(2.34, 4.68), "LAT 2.3ms · COMP +4.7ms");
        assert_eq!(pdc_readout(0.0, 0.0), "LAT 0.0ms · COMP +0.0ms");
        assert_eq!(pdc_readout(-1.0, f32::NAN), "LAT 0.0ms · COMP +0.0ms");
        assert_eq!(pdc_readout(f32::INFINITY, -3.0), "LAT 0.0ms · COMP +0.0ms");
    }

    #[test]
    fn fade_shape_cycler_names_and_order() {
        assert_eq!(fade_shape_name(0), "LINEAR");
        assert_eq!(fade_shape_name(1), "S-CURVE");
        assert_eq!(fade_shape_name(2), "EXPONENTIAL");
        assert_eq!(fade_shape_name(3), "EQUAL POWER");
        // Unknown codes display (and cycle from) Linear, like the core.
        assert_eq!(fade_shape_name(4), "LINEAR");
        assert_eq!(fade_shape_name(u8::MAX), "LINEAR");
        assert_eq!(next_fade_shape(0), 1);
        assert_eq!(next_fade_shape(1), 2);
        assert_eq!(next_fade_shape(2), 3);
        assert_eq!(next_fade_shape(3), 0);
        assert_eq!(next_fade_shape(4), 0);
        assert_eq!(next_fade_shape(u8::MAX), 0);
    }

    #[test]
    fn track_rename_helper_rejects_empty_and_commits_valid_names() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        let mirror_name = |app: &HirariAmeApp| {
            app.tracks
                .get()
                .iter()
                .find(|item| item.id == track)
                .map(|item| item.name.clone())
                .expect("seeded track in mirror")
        };
        let original = mirror_name(&app);

        // Whitespace-only: rejected with feedback, name unchanged in
        // both the mirror and the engine layout.
        assert!(!commit_track_rename(
            &app.core,
            &app.tracks,
            &app.transport_feedback,
            track,
            "   ",
        ));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Track name rejected: name is empty")
        );
        assert_eq!(mirror_name(&app), original);
        assert_eq!(
            HirariAmeApp::read_arrange_tracks(&core)
                .iter()
                .find(|item| item.id == track)
                .map(|item| item.name.as_str()),
            Some(original.as_str())
        );

        // Valid name: commits through the diagnostic twin and the
        // mirror refreshes to the new name.
        assert!(commit_track_rename(
            &app.core,
            &app.tracks,
            &app.transport_feedback,
            track,
            "Renamed Lead",
        ));
        assert_eq!(mirror_name(&app), "Renamed Lead");
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("TRACK RENAMED: Renamed Lead")
        );
    }

    #[test]
    fn track_name_field_paints_in_header_and_enter_submits() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.set_track_name(track, "Original"));
        app.piano_track.set(track);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        for _ in 0..12 {
            app.poll_engine();
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1586,
                height: 984,
            },
        )
        .unwrap();
        assert!(
            harness
                .find_text_field("track name (Enter to apply)")
                .is_some(),
            "track name field must paint in the inspector header"
        );
        assert!(harness
            .type_text_in_field("track name (Enter to apply)", "X")
            .unwrap());
        harness.press_enter().unwrap();
        let renamed = harness
            .app()
            .tracks
            .get()
            .iter()
            .find(|item| item.id == track)
            .map(|item| item.name.clone())
            .expect("track still in mirror");
        assert_ne!(renamed, "Original");
        assert!(
            renamed.contains('X'),
            "typed text reached the field: {renamed}"
        );
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some(format!("TRACK RENAMED: {renamed}").as_str())
        );
    }

    #[test]
    fn inspector_monitor_mode_reads_the_engine_not_the_session_tuple() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let first = core.add_audio_track();
        let second = core.add_audio_track();
        assert_ne!(first, 0);
        assert_ne!(second, 0);
        assert!(core.set_track_input_monitor_mode_channels(first, 2, 0, 1));
        assert!(core.set_track_input_monitor_mode_channels(second, 1, 0, 1));

        // A stale session tuple claiming Auto for `first` must not win:
        // switching to `second` shows its stored In, switching back
        // shows `first`'s stored Off — neither resets to Auto.
        let stale = (first, 0);
        assert_eq!(inspector_monitor_mode(app.core.as_deref(), stale, first), 2);
        assert_eq!(
            inspector_monitor_mode(app.core.as_deref(), stale, second),
            1
        );
        // Without a core the tuple is the only store left to show.
        assert_eq!(inspector_monitor_mode(None, (first, 2), first), 2);
        assert_eq!(inspector_monitor_mode(None, (first, 2), second), 0);
    }

    #[test]
    fn monitor_buttons_write_real_engine_modes_across_track_switches() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let first = core.add_audio_track();
        let second = core.add_audio_track();
        assert_ne!(first, 0);
        assert_ne!(second, 0);
        app.piano_track.set(first);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        for _ in 0..12 {
            app.poll_engine();
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1586,
                height: 2000,
            },
        )
        .unwrap();

        macro_rules! click_mode {
            ($track:expr, $mode:expr) => {{
                let action = format!("inspector.monitor.{}.{}", $track, $mode);
                let button = harness
                    .find_button_by_action(&action)
                    .unwrap_or_else(|| panic!("monitor button {action} must paint"));
                let _ = harness.click_button(button);
            }};
        }

        // Off writes mode 2 into the engine (and the session mirror).
        click_mode!(first, 2);
        assert_eq!(core.track_input_monitor_mode(first), Some(2));
        assert_eq!(harness.app().monitor_mode.get(), (first, 2));

        // Switching tracks writes the other track's own mode button and
        // leaves the first track's stored mode untouched.
        harness.app().piano_track.set(second);
        let _ = harness.refresh();
        click_mode!(second, 2);
        assert_eq!(core.track_input_monitor_mode(second), Some(2));
        assert_eq!(core.track_input_monitor_mode(first), Some(2));

        // Back on the first track, Auto writes mode 0 — a real engine
        // write, distinguishable from the old display-only reset.
        harness.app().piano_track.set(first);
        let _ = harness.refresh();
        click_mode!(first, 0);
        assert_eq!(core.track_input_monitor_mode(first), Some(0));
        assert_eq!(core.track_input_monitor_mode(second), Some(2));
        assert_eq!(harness.app().monitor_mode.get(), (first, 0));
    }

    #[test]
    fn deactivate_toggle_writes_the_engine_flag_and_flips_its_label() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let first = core.add_audio_track();
        let second = core.add_audio_track();
        assert_ne!(first, 0);
        assert_ne!(second, 0);
        app.piano_track.set(first);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        for _ in 0..12 {
            app.poll_engine();
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1586,
                height: 2000,
            },
        )
        .unwrap();

        // Upstream `texts()` (#132) replaces the local tree walk.
        let paint_texts = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| harness.texts();
        let click_deactivate = |harness: &mut ame_ui::testing::UiTestHarness<HirariAmeApp>,
                                track: u32| {
            let action = format!("inspector.deactivate.{track}");
            let button = harness
                .find_button_by_action(&action)
                .unwrap_or_else(|| panic!("deactivate button {action} must paint"));
            let _ = harness.click_button(button);
        };

        // Fresh track: active, ghost tone, the label offers deactivation.
        let action = format!("inspector.deactivate.{first}");
        let (tone, disabled) =
            button_state(&harness, &action).expect("deactivate toggle must paint beside Freeze");
        assert_eq!(tone, "Ghost", "an active track is not checked");
        assert!(!disabled, "the toggle is enabled with a core attached");
        assert!(
            paint_texts(&harness)
                .iter()
                .any(|text| text == "Deactivate track"),
            "an active track's toggle must offer deactivation"
        );
        assert_eq!(core.track_deactivated(first), Some(false));

        // Press: the checked diagnostic writes the real engine flag.
        click_deactivate(&mut harness, first);
        assert_eq!(core.track_deactivated(first), Some(true));
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("TRACK DEACTIVATED")
        );
        let _ = harness.refresh();
        let (tone, _) = button_state(&harness, &action).expect("toggle must repaint");
        assert_eq!(tone, "Primary", "a deactivated track is checked");
        let texts = paint_texts(&harness);
        assert!(
            texts.iter().any(|text| text == "Activate track"),
            "a deactivated track's toggle must offer activation"
        );
        assert!(
            !texts.iter().any(|text| text == "Deactivate track"),
            "the label must reflect the checked state, not the action just taken"
        );

        // Press again: reactivation restores the engine flag.
        click_deactivate(&mut harness, first);
        assert_eq!(core.track_deactivated(first), Some(false));
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("TRACK ACTIVATED")
        );

        // Per-track state: the second track was never touched, and its
        // own toggle reads active when selected.
        assert_eq!(core.track_deactivated(second), Some(false));
        harness.app().piano_track.set(second);
        let _ = harness.refresh();
        let second_action = format!("inspector.deactivate.{second}");
        let (tone, _) = button_state(&harness, &second_action).expect("second toggle must paint");
        assert_eq!(tone, "Ghost", "the second track stayed active");
    }

    #[test]
    fn previews_track_inspector_input_selector() {
        let Ok(output) = std::env::var("HIRARI_INPUT_NAMES_SHOT") else {
            return;
        };
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let latency = core.get_track_latency_ms(track);
        let compensation = core.get_track_pdc_compensation_ms(track);
        assert!(latency.is_finite() && latency >= 0.0, "latency: {latency}");
        assert!(
            compensation.is_finite() && compensation >= 0.0,
            "compensation: {compensation}"
        );
        app.piano_track.set(track);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        for _ in 0..12 {
            app.poll_engine();
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1586,
                height: 984,
            },
        )
        .unwrap();
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
    }

    fn button_state(
        harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>,
        action_id: &str,
    ) -> Option<(String, bool)> {
        fn walk(
            node: &ame_ui::view::ViewNode,
            action_id: &str,
            found: &mut Option<(String, bool)>,
        ) {
            if let ame_ui::view::ViewKind::Button {
                action_id: Some(id),
                tone,
                disabled,
                ..
            } = &node.kind
            {
                if id == action_id {
                    *found = Some((format!("{tone:?}"), *disabled));
                }
            }
            for child in &node.children {
                walk(child, action_id, found);
            }
        }
        let mut found = None;
        walk(&harness.tree().root, action_id, &mut found);
        found
    }

    #[test]
    fn output_field_label_names_first_direct_edge_or_implicit_main() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let source = core.add_audio_track();
        let bus = core.add_bus_track();
        let bus_b = core.add_bus_track();
        assert_ne!(source, 0);
        assert_ne!(bus, 0);
        assert_ne!(bus_b, 0);
        app.piano_track.set(source);
        app.refresh_arrange_state(&core);
        let mirror = app.tracks.get();
        let name_of = |mirror: &[crate::ui_shared::arrange_model::ArrangeTrack], id: u32| {
            mirror
                .iter()
                .find(|track| track.id == id)
                .map(|track| track.name.clone())
                .expect("track must be mirrored")
        };
        let (bus_name, bus_b_name) = (name_of(&mirror, bus), name_of(&mirror, bus_b));
        let routes_of = |core: &HirariCore| -> Vec<serde_json::Value> {
            serde_json::from_str::<serde_json::Value>(&core.audio_routes_json())
                .ok()
                .and_then(|routes| routes.as_array().cloned())
                .unwrap_or_default()
        };

        // No explicit edge yet: the implicit Main leg carries the track.
        assert_eq!(
            output_field_label(&routes_of(&core), &mirror, source),
            "Main",
            "no direct edge must read as the implicit Main output"
        );
        // A send edge is not the direct output and must not rename it.
        let send_only = vec![serde_json::json!({
            "send": true, "source_id": source, "destination_id": bus,
        })];
        assert_eq!(output_field_label(&send_only, &mirror, source), "Main");
        // The first live direct edge names the field; later edges wait
        // for the Direct chips below.
        let multi = vec![
            serde_json::json!({"send": false, "source_id": source, "destination_id": bus_b}),
            serde_json::json!({"send": false, "source_id": source, "destination_id": bus}),
        ];
        assert_eq!(output_field_label(&multi, &mirror, source), bus_b_name);
        // Seeded through the real engine the chips toggle: the field
        // follows the live snapshot, not a static "Main".
        assert!(core.set_route(source, bus, true));
        app.refresh_arrange_state(&core);
        let mirror = app.tracks.get();
        assert_eq!(
            output_field_label(&routes_of(&core), &mirror, source),
            bus_name,
            "seeded direct edge must name its destination bus"
        );
    }

    #[test]
    fn inspector_tabs_follow_clip_selection_honestly() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        app.piano_track.set(track);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        for _ in 0..12 {
            app.poll_engine();
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1586,
                height: 1400,
            },
        )
        .unwrap();

        // No clip selected: Track is the highlighted tab; Clip stays
        // enabled (the sibling segmented-control idiom) and explains
        // itself through transport feedback instead of being dead.
        assert_eq!(harness.app().selected_clip.get(), None);
        let (tone, disabled) = button_state(&harness, "inspector.tab.track")
            .expect("Track tab must paint in the track inspector");
        assert_eq!(
            tone, "Primary",
            "Track tab highlights with no clip selected"
        );
        assert!(!disabled);
        let (tone, disabled) = button_state(&harness, "inspector.tab.clip")
            .expect("Clip tab must paint in the track inspector");
        assert_eq!(
            tone, "Ghost",
            "Clip tab must not highlight with no clip selected"
        );
        assert!(
            !disabled,
            "Clip tab gives feedback when pressed with no clip, so it is not disabled-dead"
        );
        let clip_tab = harness
            .find_button_by_action("inspector.tab.clip")
            .expect("Clip tab must paint in the track inspector");
        let _ = harness.click_button(clip_tab);
        let _ = harness.refresh();
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("Select a clip to edit its fades and gain"),
            "pressing Clip with no selection must explain the prerequisite"
        );

        // A clip is selected (a selection the clip inspector does not
        // claim, so the tabbed track inspector stays mounted): Clip
        // highlights, Track un-highlights, and pressing Track clears
        // the selection — mirroring the clip inspector's
        // `inspector.track` action — returning highlight to Track.
        harness.app_mut().selected_clip.set(Some((track, 999)));
        let _ = harness.refresh();
        let (tone, disabled) = button_state(&harness, "inspector.tab.clip")
            .expect("Clip tab must paint while a clip is selected");
        assert_eq!(
            tone, "Primary",
            "Clip tab highlights when a clip is selected"
        );
        assert!(!disabled);
        let (tone, _) = button_state(&harness, "inspector.tab.track")
            .expect("Track tab must paint while a clip is selected");
        assert_eq!(tone, "Ghost");
        let track_tab = harness
            .find_button_by_action("inspector.tab.track")
            .expect("Track tab must paint while a clip is selected");
        let _ = harness.click_button(track_tab);
        let _ = harness.refresh();
        assert_eq!(
            harness.app().selected_clip.get(),
            None,
            "Track tab must clear the clip selection like inspector.track"
        );
        let (tone, _) = button_state(&harness, "inspector.tab.track")
            .expect("Track tab must repaint after clearing");
        assert_eq!(tone, "Primary");
    }

    #[test]
    fn clip_body_paints_when_audio_clip_selected() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let wav = std::env::temp_dir().join(format!(
            "hirari-clip-inspector-body-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let frames: u32 = 48_000;
        let mut bytes = Vec::new();
        bytes.extend(b"RIFF");
        bytes.extend((36 + frames * 2).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(48_000u32.to_le_bytes());
        bytes.extend(96_000u32.to_le_bytes());
        bytes.extend(2u16.to_le_bytes());
        bytes.extend(16u16.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend((frames * 2).to_le_bytes());
        for frame in 0..frames {
            bytes.extend(((frame % 64) as i16 * 256).to_le_bytes());
        }
        std::fs::write(&wav, &bytes).unwrap();
        assert!(core.add_region(track, &wav.to_string_lossy(), 0.0));
        app.piano_track.set(track);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        for _ in 0..12 {
            app.poll_engine();
        }
        let clip_id = {
            let tracks = app.tracks.get();
            tracks
                .iter()
                .find(|item| item.id == track)
                .and_then(|item| item.clips.first())
                .map(|clip| clip.id)
                .expect("audio clip must exist")
        };
        assert!(clip_id > 0);
        app.selected_clip.set(Some((track, clip_id)));
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1586,
                height: 1400,
            },
        )
        .unwrap();
        // The host swaps the tabbed track inspector for the clip body
        // while an audio clip is selected: its fade/gain fields paint
        // and its Track return button (inspector.track) is present.
        assert!(
            harness.find_button_by_action("inspector.track").is_some(),
            "clip inspector must paint its Track return button for a selected audio clip"
        );
        let texts = harness.texts();
        assert!(
            texts.iter().any(|text| text == "Fade In"),
            "clip body must show clip fields for a selected audio clip: {texts:?}"
        );
        let _ = std::fs::remove_file(&wav);
    }

    #[test]
    fn clip_scalar_sliders_disable_on_a_locked_clip() {
        fn slider_disabled(tree: &ame_ui::view::ViewTree, action: &str) -> Option<bool> {
            let mut nodes = vec![&tree.root];
            while let Some(node) = nodes.pop() {
                if let ame_ui::view::ViewKind::Slider {
                    action_id,
                    disabled,
                    ..
                } = &node.kind
                {
                    if action_id.as_deref() == Some(action) {
                        return Some(*disabled);
                    }
                }
                nodes.extend(&node.children);
            }
            None
        }

        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let wav = std::env::temp_dir().join(format!(
            "hirari-clip-inspector-locked-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let frames: u32 = 48_000;
        let mut bytes = Vec::new();
        bytes.extend(b"RIFF");
        bytes.extend((36 + frames * 2).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(48_000u32.to_le_bytes());
        bytes.extend(96_000u32.to_le_bytes());
        bytes.extend(2u16.to_le_bytes());
        bytes.extend(16u16.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend((frames * 2).to_le_bytes());
        for frame in 0..frames {
            bytes.extend(((frame % 64) as i16 * 256).to_le_bytes());
        }
        std::fs::write(&wav, &bytes).unwrap();
        assert!(core.add_region(track, &wav.to_string_lossy(), 0.0));
        app.piano_track.set(track);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        for _ in 0..12 {
            app.poll_engine();
        }
        let clip_id = {
            let tracks = app.tracks.get();
            tracks
                .iter()
                .find(|item| item.id == track)
                .and_then(|item| item.clips.first())
                .map(|clip| clip.id)
                .expect("audio clip must exist")
        };
        assert!(clip_id > 0);
        app.selected_clip.set(Some((track, clip_id)));
        let actions = [
            format!("clip.fade_in.{clip_id}"),
            format!("clip.fade_out.{clip_id}"),
            format!("clip.gain.{clip_id}"),
        ];
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1586,
                height: 1400,
            },
        )
        .unwrap();
        for action in &actions {
            assert_eq!(
                slider_disabled(harness.tree(), action),
                Some(false),
                "unlocked clip's {action} slider must paint enabled"
            );
        }

        // Lock the clip: the core scalar policy refuses every scalar
        // edit, and the inspector's fade/gain sliders must disable on
        // the same gate the fade-shape buttons already used instead of
        // engaging a drag that silently aborts.
        assert!(core.set_region_locked(track, clip_id as u32, true));
        assert!(!core.set_region_fades(track, clip_id as u32, 0.5, 0.0));
        assert!(!core.set_region_gain(track, clip_id as u32, 1.5));
        assert!(!core.set_region_fade_shapes(track, clip_id as u32, 1, 0));
        harness.app_mut().refresh_arrange_state(&core);
        harness.refresh().unwrap();
        for action in &actions {
            assert_eq!(
                slider_disabled(harness.tree(), action),
                Some(true),
                "locked clip's {action} slider must paint disabled"
            );
        }

        // Unlocking re-enables the same sliders.
        assert!(core.set_region_locked(track, clip_id as u32, false));
        harness.app_mut().refresh_arrange_state(&core);
        harness.refresh().unwrap();
        for action in &actions {
            assert_eq!(
                slider_disabled(harness.tree(), action),
                Some(false),
                "unlocked clip's {action} slider must paint enabled again"
            );
        }
        let _ = std::fs::remove_file(&wav);
    }

    #[test]
    fn notation_panel_labels_itself_editable() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("MIDI".to_owned());
        app.show_notation.set(true);
        let harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1586,
                height: 1400,
            },
        )
        .unwrap();
        let texts = harness.texts();
        assert!(
            texts.iter().any(|text| text == "MIDI NOTATION"),
            "notation panel title must paint: {texts:?}"
        );
        assert!(
            texts.iter().any(|text| text == "EDITABLE"),
            "notation panel must label itself EDITABLE beside its title: {texts:?}"
        );
        assert!(
            !texts.iter().any(|text| text == "READ-ONLY"),
            "editable notation must not keep the stale READ-ONLY label: {texts:?}"
        );
    }

    #[test]
    fn chord_follow_buttons_fit_inside_the_inspector_column() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1440,
                height: 900,
            },
        )
        .unwrap();
        for action in [
            format!("inspector.chord_follow.{track}"),
            format!("inspector.chord_follow_apply.{track}"),
        ] {
            let button = harness
                .find_button_by_action(&action)
                .unwrap_or_else(|| panic!("{action} must paint"));
            let metrics = harness
                .layout_metrics(button)
                .unwrap_or_else(|| panic!("{action} must have layout metrics"));
            let [x, _y, width, _height] = metrics.bounds;
            assert!(
                x >= 0.0 && x + width <= 1441.0,
                "{action} must fit inside the 1440px window: {:?}",
                metrics.bounds
            );
        }
    }
}
