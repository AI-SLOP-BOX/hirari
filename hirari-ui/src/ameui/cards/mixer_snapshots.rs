//! Session mixer snapshots for the AmeUI shell.
//!
//! Cubase's MixConsole snapshots: capture the whole mixer state (faders,
//! pans, mutes, solos, sends, VCA groups) under a name and restore it later.
//! These live in the session (not the project archive): the card labels say
//! "session" so nothing pretends to be persisted.
use crate::ameui::*;

#[derive(serde::Serialize, serde::Deserialize)]
struct SnapshotTrack {
    id: u32,
    volume: f32,
    pan: f32,
    muted: bool,
    solo: bool,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Snapshot {
    tracks: Vec<SnapshotTrack>,
    routes: serde_json::Value,
    vca: Vec<hirari_core_bridge::project_contracts::VcaGroupContract>,
}

impl HirariAmeApp {
    pub(crate) fn mixer_snapshots_card_view(&self) -> View {
        let snapshots = self.mixer_snapshots.get();
        let mut rows: Vec<View> = Vec::new();
        for (index, (name, payload)) in snapshots.iter().enumerate() {
            let restore_payload = payload.clone();
            let restore_core = self.core.clone();
            let restore_tracks = self.tracks.clone();
            let restore_vca = self.vca_groups.clone();
            let restore_status = self.status.clone();
            let restore_button = ButtonView::new("RESTORE")
                .small()
                .secondary()
                .action_id(format!("mixer.snapshot.restore.{index}"))
                .tooltip("Restore every fader, pan, mute, solo, send and VCA group")
                .on_press(move |_| {
                    let Some(core) = &restore_core else {
                        restore_status
                            .set("MIXER SNAPSHOT FAILED: ENGINE UNAVAILABLE".to_owned());
                        return;
                    };
                    restore_status.set(restore_snapshot(
                        core,
                        &restore_tracks,
                        &restore_vca,
                        &restore_payload,
                    ));
                });
            let delete_snapshots = self.mixer_snapshots.clone();
            let delete_button = ButtonView::new("")
                .content(icon("close").frame(Some(11), Some(11)))
                .small()
                .ghost()
                .action_id(format!("mixer.snapshot.delete.{index}"))
                .tooltip("Delete this session snapshot")
                .on_press(move |_| {
                    let mut list = delete_snapshots.get();
                    if index < list.len() {
                        list.remove(index);
                        delete_snapshots.set(list);
                    }
                });
            rows.push(View::HStack(vec![
                View::Text(name.clone()).font_size(12),
                View::Caption(format!("{:.0} KB", payload.len() as f64 / 1024.0)),
                View::Spacer,
                View::from(restore_button).frame(Some(74), Some(24)),
                View::from(delete_button).frame(Some(22), Some(24)),
            ]));
        }
        let capture_core = self.core.clone();
        let capture_tracks = self.tracks.clone();
        let capture_snapshots = self.mixer_snapshots.clone();
        let capture_status = self.status.clone();
        let capture_button = ButtonView::new("CAPTURE")
            .small()
            .secondary()
            .action_id("mixer.snapshot.capture")
            .tooltip("Capture the current mixer state as a session snapshot")
            .on_press(move |_| {
                let Some(core) = &capture_core else {
                    capture_status.set("MIXER SNAPSHOT FAILED: ENGINE UNAVAILABLE".to_owned());
                    return;
                };
                let tracks = capture_tracks
                    .get()
                    .iter()
                    .map(|track| SnapshotTrack {
                        id: track.id,
                        volume: track.volume,
                        pan: track.pan,
                        muted: track.muted,
                        solo: track.solo,
                    })
                    .collect::<Vec<_>>();
                let routes = serde_json::from_str::<serde_json::Value>(&core.audio_routes_json())
                    .unwrap_or(serde_json::Value::Null);
                let vca = serde_json::from_str::<
                    Vec<hirari_core_bridge::project_contracts::VcaGroupContract>,
                >(&core.get_vca_snapshot_json())
                .unwrap_or_default();
                let snapshot = match serde_json::to_string(&Snapshot { tracks, routes, vca }) {
                    Ok(snapshot) => snapshot,
                    Err(_) => {
                        capture_status.set("MIXER SNAPSHOT FAILED: SERIALIZE".to_owned());
                        return;
                    }
                };
                let count = capture_snapshots.get().len();
                let name = format!("SNAP {:02}", count + 1);
                let mut list = capture_snapshots.get();
                list.push((name, snapshot));
                capture_snapshots.set(list);
                capture_status.set("MIXER SNAPSHOT CAPTURED".to_owned());
            });
        let mut body = vec![
            View::HStack(vec![
                icon("save"),
                View::Text("MIXER SNAPSHOTS (SESSION)".to_owned()).font_size(14),
                View::Spacer,
                View::from(capture_button).frame(Some(78), Some(24)),
            ]),
        ];
        if snapshots.is_empty() {
            body.push(View::Caption(
                "No session snapshots. Capture the desk before a rough balance so you can return to it."
                    .to_owned(),
            ));
        } else {
            body.extend(rows);
        }
        View::Card(body)
    }
}

fn restore_snapshot(
    core: &HirariCore,
    tracks_state: &State<Vec<crate::ui_shared::arrange_model::ArrangeTrack>>,
    vca_state: &State<Vec<(u32, f32, Vec<u32>)>>,
    payload: &str,
) -> String {
    let snapshot: Snapshot = match serde_json::from_str(payload) {
        Ok(snapshot) => snapshot,
        Err(_) => return "MIXER SNAPSHOT FAILED: CORRUPT PAYLOAD".to_owned(),
    };
    for track in &snapshot.tracks {
        core.set_track_fader(track.id, track.volume.clamp(0.0, 2.0));
        core.set_track_pan(track.id, track.pan.clamp(-1.0, 1.0));
        core.set_mute(track.id, track.muted);
        core.set_solo(track.id, track.solo);
    }
    core.clear_vca_groups();
    for group in &snapshot.vca {
        core.add_vca_group(group.id, group.gain);
        for track_id in &group.track_ids {
            core.assign_track_to_vca(*track_id, group.id);
        }
    }
    if let Some(routes) = snapshot.routes.as_array() {
        for route in routes {
            let (Some(source), Some(destination)) = (
                route
                    .get("source_id")
                    .and_then(serde_json::Value::as_u64)
                    .and_then(|id| u32::try_from(id).ok()),
                route
                    .get("destination_id")
                    .and_then(serde_json::Value::as_u64)
                    .and_then(|id| u32::try_from(id).ok()),
            ) else {
                continue;
            };
            let gain = route
                .get("gain")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0)
                .clamp(0.0, 1.0) as f32;
            let pre = route
                .get("pre_fader")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let send = route
                .get("send")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            core.set_send_route(source, destination, gain, pre, send);
        }
    }
    tracks_state.set(parse_arrange_tracks(
        &core.get_project_layout_json(),
        |samples| core.samples_to_beats(samples),
    ));
    vca_state.set(
        serde_json::from_str::<Vec<hirari_core_bridge::project_contracts::VcaGroupContract>>(
            &core.get_vca_snapshot_json(),
        )
        .unwrap_or_default()
        .into_iter()
        .map(|group| (group.id, group.gain, group.track_ids))
        .collect(),
    );
    "MIXER SNAPSHOT RESTORED".to_owned()
}
