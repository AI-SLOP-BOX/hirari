use crate::ameui::*;

#[derive(Clone, Debug, PartialEq, Eq)]
struct AudioTrackVersionRow {
    id: u32,
    name: String,
    region_count: usize,
    active: bool,
}

fn parse_audio_track_versions(json: &str) -> Option<(Option<u32>, Vec<AudioTrackVersionRow>)> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    if value.get("ok")?.as_bool()? != true {
        return None;
    }
    let active = value
        .get("active")
        .and_then(serde_json::Value::as_u64)
        .and_then(|id| u32::try_from(id).ok());
    let rows = value
        .get("versions")?
        .as_array()?
        .iter()
        .filter_map(|row| {
            Some(AudioTrackVersionRow {
                id: u32::try_from(row.get("id")?.as_u64()?).ok()?,
                name: row
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                region_count: usize::try_from(row.get("region_count")?.as_u64()?).ok()?,
                active: row
                    .get("active")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
            })
        })
        .collect();
    Some((active, rows))
}

impl HirariAmeApp {
    pub(crate) fn audio_track_versions_card_view(&self) -> View {
        let track_id = self
            .selected_clip
            .get()
            .map(|(track, _)| track)
            .unwrap_or_else(|| self.piano_track.get());
        let response = self
            .core
            .as_ref()
            .map(|core| core.audio_track_versions_json(track_id))
            .unwrap_or_default();
        let Some((active_id, rows)) = parse_audio_track_versions(&response) else {
            return View::Card(vec![View::VStack(vec![
                View::HStack(vec![
                    icon("audio"),
                    View::Text("AUDIO TRACK VERSIONS".to_owned())
                        .font_size(13)
                        .weight(ame_ui::view::TextWeight::Bold),
                ]),
                View::Caption(
                    "Select an audio clip to manage that track's versions.".to_owned(),
                ),
            ])]);
        };
        let active_name = rows
            .iter()
            .find(|row| Some(row.id) == active_id)
            .map(|row| row.name.clone())
            .unwrap_or_default();
        let mut children: Vec<View> = vec![View::HStack(vec![
            icon("audio"),
            View::Text("AUDIO TRACK VERSIONS".to_owned())
                .font_size(13)
                .weight(ame_ui::view::TextWeight::Bold),
            View::Caption(format!("TRACK {track_id} · {} VERSION(S)", rows.len())),
            View::Spacer,
            View::Caption(format!("ACTIVE: {active_name}")),
        ])];
        let capture_core = self.core.clone();
        let capture_status = self.status.clone();
        let capture_name_state = self.audio_track_version_name.clone();
        let capture = ButtonView::new("NEW VERSION")
            .content(View::Text("NEW VERSION".to_owned()).font_size(11))
            .action_id("audio_track_version.capture")
            .secondary()
            .tooltip("Save the current audio regions as a new track version")
            .on_press(move |_| {
                let Some(core) = &capture_core else {
                    capture_status.set("AUDIO TRACK VERSION CAPTURE FAILED".to_owned());
                    return;
                };
                match core.capture_audio_track_version(track_id, "") {
                    Some(id) => {
                        capture_name_state.set(String::new());
                        capture_status.set(format!("AUDIO TRACK VERSION {id} CAPTURED"));
                    }
                    None => {
                        capture_status.set("AUDIO TRACK VERSION CAPTURE FAILED".to_owned())
                    }
                }
            });
        let mut controls: Vec<View> = vec![capture.into()];
        if let Some(active) = active_id {
            let rename_core = self.core.clone();
            let rename_status = self.status.clone();
            let rename_state_change = self.audio_track_version_name.clone();
            let rename_state_submit = self.audio_track_version_name.clone();
            let rename_draft = self.audio_track_version_name.get();
            let rename_initial = if rename_draft.is_empty() {
                active_name.clone()
            } else {
                rename_draft
            };
            let rename_field = TextFieldView::new(
                rename_initial,
                "rename active audio version (Enter)",
            )
            .change_action_id("audio_track_version.rename")
            .submit_action_id("audio_track_version.rename")
            .on_change(move |value| rename_state_change.set(value))
            .on_submit_value(move |value| {
                let Some(core) = &rename_core else {
                    rename_status.set("AUDIO TRACK VERSION RENAME FAILED".to_owned());
                    return;
                };
                if value.trim().is_empty() {
                    rename_status.set("AUDIO TRACK VERSION NAME REQUIRED".to_owned());
                    return;
                }
                if core.rename_audio_track_version(track_id, active, &value) {
                    rename_state_submit.set(value.trim().to_owned());
                    rename_status.set(format!("AUDIO TRACK VERSION {active} RENAMED"));
                } else {
                    rename_status.set("AUDIO TRACK VERSION RENAME FAILED".to_owned());
                }
            });
            controls.push(View::from(rename_field).frame(Some(250), Some(36)));
        }
        children.push(View::wrap(8, 6, controls));
        let mut version_views: Vec<View> = Vec::new();
        let version_count = rows.len();
        for row in rows {
            let row_id = row.id;
            let row_name = row.name.clone();
            let recall_core = self.core.clone();
            let recall_status = self.status.clone();
            let recall_tracks = self.tracks.clone();
            let recall_selected = self.selected_clip.clone();
            let recall_label = format!(
                "{}{} · {} CLIP{}",
                if row.active { "● " } else { "" },
                row.name,
                row.region_count,
                if row.region_count == 1 { "" } else { "S" }
            );
            let recall = ButtonView::new(recall_label.clone())
                .content(View::Text(recall_label).font_size(11))
                .action_id(format!("audio_track_version.recall.{row_id}"))
                .secondary()
                .tooltip("Recall this version's audio regions into the track (one undo step)")
                .on_press(move |_| {
                    let Some(core) = &recall_core else {
                        recall_status.set("AUDIO TRACK VERSION RECALL FAILED".to_owned());
                        return;
                    };
                    if core.recall_audio_track_version(track_id, row_id) {
                        recall_tracks.set(HirariAmeApp::read_arrange_tracks(core));
                        let still_present = recall_selected.get().filter(|(selected_track, clip)| {
                            recall_tracks
                                .get()
                                .iter()
                                .find(|track| track.id == *selected_track)
                                .is_some_and(|track| {
                                    track.clips.iter().any(|candidate| candidate.id == *clip)
                                })
                        });
                        recall_selected.set(still_present);
                        recall_status.set(format!(
                            "AUDIO TRACK VERSION {row_id} RECALLED · {row_name}"
                        ));
                    } else {
                        recall_status.set("AUDIO TRACK VERSION RECALL FAILED".to_owned());
                    }
                });
            let delete_core = self.core.clone();
            let delete_status = self.status.clone();
            let delete_tracks = self.tracks.clone();
            let delete = ButtonView::new("DEL")
                .content(View::Text("DEL".to_owned()).font_size(10))
                .action_id(format!("audio_track_version.delete.{row_id}"))
                .secondary()
                .disabled(version_count <= 1)
                .tooltip("Delete this saved audio track version")
                .on_press(move |_| {
                    let Some(core) = &delete_core else {
                        delete_status.set("AUDIO TRACK VERSION DELETE FAILED".to_owned());
                        return;
                    };
                    if core.delete_audio_track_version(track_id, row_id) {
                        delete_tracks.set(HirariAmeApp::read_arrange_tracks(core));
                        delete_status.set(format!("AUDIO TRACK VERSION {row_id} DELETED"));
                    } else {
                        delete_status.set("AUDIO TRACK VERSION DELETE FAILED".to_owned());
                    }
                });
            version_views.push(View::HStack(vec![recall.into(), delete.into()]));
        }
        if !version_views.is_empty() {
            children.push(View::wrap(8, 6, version_views));
        }
        View::Card(vec![View::VStack(children)])
    }
}

#[cfg(test)]
mod tests {
    include!("audio_track_versions_card_tests.rs");
}
