use crate::ameui::*;

#[derive(Clone, Debug, PartialEq, Eq)]
struct TrackVersionRow {
    id: u32,
    name: String,
    note_count: usize,
    active: bool,
}

fn parse_track_versions(json: &str) -> Option<(Option<u32>, Vec<TrackVersionRow>)> {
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
            Some(TrackVersionRow {
                id: u32::try_from(row.get("id")?.as_u64()?).ok()?,
                name: row
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                note_count: usize::try_from(row.get("note_count")?.as_u64()?).ok()?,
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
    pub(crate) fn track_versions_card_view(&self) -> View {
        let track_id = self.piano_track.get();
        let response = self
            .core
            .as_ref()
            .map(|core| core.track_versions_json(track_id))
            .unwrap_or_default();
        let Some((active_id, rows)) = parse_track_versions(&response) else {
            return View::Card(vec![View::VStack(vec![
                View::HStack(vec![
                    icon("save"),
                    View::Text("TRACK VERSIONS".to_owned())
                        .font_size(13)
                        .weight(ame_ui::view::TextWeight::Bold),
                ]),
                View::Caption("Select a MIDI track to manage its versions.".to_owned()),
            ])]);
        };
        let active_name = rows
            .iter()
            .find(|row| Some(row.id) == active_id)
            .map(|row| row.name.clone())
            .unwrap_or_default();
        let mut children: Vec<View> = vec![View::HStack(vec![
            icon("save"),
            View::Text("TRACK VERSIONS".to_owned())
                .font_size(13)
                .weight(ame_ui::view::TextWeight::Bold),
            View::Caption(format!("TRACK {track_id} · {} VERSION(S)", rows.len())),
            View::Spacer,
            View::Caption(format!("ACTIVE: {active_name}")),
        ])];
        let capture_core = self.core.clone();
        let capture_status = self.status.clone();
        let capture = ButtonView::new("NEW VERSION")
            .content(View::Text("NEW VERSION".to_owned()).font_size(11))
            .action_id("track_version.capture")
            .secondary()
            .tooltip("Save the current track notes as a new version")
            .on_press(move |_| {
                let Some(core) = &capture_core else {
                    capture_status.set("TRACK VERSION CAPTURE FAILED".to_owned());
                    return;
                };
                match core.capture_track_version(track_id, "") {
                    Some(id) => capture_status.set(format!("TRACK VERSION {id} CAPTURED")),
                    None => capture_status.set("TRACK VERSION CAPTURE FAILED".to_owned()),
                }
            });
        let mut controls: Vec<View> = vec![capture.into()];
        if let Some(active) = active_id {
            let rename_core = self.core.clone();
            let rename_status = self.status.clone();
            let rename_text = Rc::new(RefCell::new(active_name.clone()));
            let rename_change = rename_text.clone();
            let rename_submit = rename_text.clone();
            let rename_field = TextFieldView::new(active_name, "rename active version (Enter)")
                .change_action_id("track_version.rename")
                .submit_action_id("track_version.rename")
                .on_change(move |value| {
                    *rename_change.borrow_mut() = value;
                })
                .on_submit(move || {
                    let Some(core) = &rename_core else {
                        rename_status.set("TRACK VERSION RENAME FAILED".to_owned());
                        return;
                    };
                    let name = rename_submit.borrow().clone();
                    if core.rename_track_version(track_id, active, &name) {
                        rename_status.set(format!("TRACK VERSION {active} RENAMED"));
                    } else {
                        rename_status.set("TRACK VERSION RENAME FAILED".to_owned());
                    }
                });
            controls.push(View::from(rename_field).frame(Some(240), Some(36)));
        }
        children.push(View::wrap(8, 6, controls));
        let mut version_views: Vec<View> = Vec::new();
        let version_count = rows.len();
        for row in rows {
            let row_id = row.id;
            let row_name = row.name.clone();
            let recall_core = self.core.clone();
            let recall_notes = self.piano_notes.clone();
            let recall_status = self.status.clone();
            let recall_label = format!(
                "{}{} · {} NOTE{}",
                if row.active { "● " } else { "" },
                row.name,
                row.note_count,
                if row.note_count == 1 { "" } else { "S" }
            );
            let recall = ButtonView::new(recall_label.clone())
                .content(View::Text(recall_label).font_size(11))
                .action_id(format!("track_version.recall.{row_id}"))
                .secondary()
                .tooltip("Recall this version's notes into the track")
                .on_press(move |_| {
                    let Some(core) = &recall_core else {
                        recall_status.set("TRACK VERSION RECALL FAILED".to_owned());
                        return;
                    };
                    if core.recall_track_version(track_id, row_id) {
                        crate::ameui::republish_notes_from_engine(core, &recall_notes);
                        recall_status.set(format!(
                            "TRACK VERSION {row_id} RECALLED · {row_name}"
                        ));
                    } else {
                        recall_status.set("TRACK VERSION RECALL FAILED".to_owned());
                    }
                });
            let delete_core = self.core.clone();
            let delete_notes = self.piano_notes.clone();
            let delete_status = self.status.clone();
            let delete = ButtonView::new("DEL")
                .content(View::Text("DEL".to_owned()).font_size(10))
                .action_id(format!("track_version.delete.{row_id}"))
                .secondary()
                .disabled(version_count <= 1)
                .tooltip("Delete this saved version")
                .on_press(move |_| {
                    let Some(core) = &delete_core else {
                        delete_status.set("TRACK VERSION DELETE FAILED".to_owned());
                        return;
                    };
                    if core.delete_track_version(track_id, row_id) {
                        crate::ameui::republish_notes_from_engine(core, &delete_notes);
                        delete_status.set(format!("TRACK VERSION {row_id} DELETED"));
                    } else {
                        delete_status.set("TRACK VERSION DELETE FAILED".to_owned());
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
    include!("track_versions_card_tests.rs");
}
