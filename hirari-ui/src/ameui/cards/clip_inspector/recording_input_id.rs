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
}include!("recording_input_selector.rs");
include!("arrange_track_inspector_view.rs");
include!("clip_inspector_view.rs");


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
    include!("recording_input_labels_prefer_device_channel_names.rs");
    include!("chord_follow_buttons_fit_inside_the_inspector_column.rs");
}
