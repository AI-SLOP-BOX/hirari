use crate::ameui::*;
use crate::ameui::view::{
    detached_window_geometry_path, write_detached_window_geometry, DETACHED_CONTROL_ROOM,
    DETACHED_MIDI_EDITOR, DETACHED_SCORE, DETACHED_TEMPO_MAP,
};

type LayoutWindowSpec = (&'static str, u32, u32, i32, i32);

fn workspace_screen_known(screen: &str) -> bool {
    matches!(
        screen,
        "ARRANGE" | "MIXER" | "MIDI" | "AUDIO" | "PLUGINS" | "MASTER" | "PROJECT"
    )
}

fn workspace_layout_json_from_parts(
    name: &str,
    screen: &str,
    primary_width: u32,
    primary_height: u32,
    windows: &[(LayoutWindowSpec, bool)],
) -> String {
    let mut entries = vec![serde_json::json!({
        "id": "primary",
        "x": 0,
        "y": 0,
        "width": primary_width.max(900),
        "height": primary_height.max(600),
        "visible": true,
    })];
    for ((key, width, height, x, y), visible) in windows {
        entries.push(serde_json::json!({
            "id": key,
            "x": x,
            "y": y,
            "width": width,
            "height": height,
            "visible": visible,
        }));
    }
    serde_json::json!({
        "name": name,
        "screen": screen,
        "scale": 1.0,
        "windows": entries,
    })
    .to_string()
}

impl HirariAmeApp {
    pub(crate) fn workspace_layouts_card_view(&self) -> View {
        let response = self
            .core
            .as_ref()
            .map(|core| core.workspace_layouts_json())
            .unwrap_or_default();
        let parsed: serde_json::Value = serde_json::from_str(&response).unwrap_or_default();
        let active = parsed
            .get("active")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let layouts: Vec<serde_json::Value> = parsed
            .get("layouts")
            .and_then(serde_json::Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut children: Vec<View> = vec![View::HStack(vec![
            icon("save"),
            View::Text("WORKSPACE LAYOUTS".to_owned())
                .font_size(13)
                .weight(ame_ui::view::TextWeight::Bold),
            View::Caption(format!("{} LAYOUT(S)", layouts.len())),
            View::Spacer,
            View::Caption(if active.is_empty() {
                "ACTIVE: NONE".to_owned()
            } else {
                format!("ACTIVE: {active}")
            }),
        ])];

        let window_specs: Vec<LayoutWindowSpec> = [
            (DETACHED_MIDI_EDITOR, 1200, 820, 80, 80),
            (DETACHED_SCORE, 1100, 780, 140, 120),
            (DETACHED_CONTROL_ROOM, 920, 700, 200, 160),
            (DETACHED_TEMPO_MAP, 620, 640, 260, 200),
        ]
        .into_iter()
        .map(|(key, width, height, x, y)| {
            let config = self.__app_window_config_for(key);
            (
                key,
                config.width.round().clamp(1.0, 16384.0) as u32,
                config.height.round().clamp(1.0, 16384.0) as u32,
                x,
                y,
            )
        })
        .collect();
        let save_layout: std::rc::Rc<dyn Fn(&str)> = {
            let core = self.core.clone();
            let status = self.status.clone();
            let name_state = self.workspace_layout_name.clone();
            let screen = self.workspace_screen.clone();
            let viewport_width = self.viewport_width.clone();
            let viewport_height = self.viewport_height.clone();
            let manager = self.window_manager.borrow().clone();
            let specs = window_specs.clone();
            std::rc::Rc::new(move |requested: &str| {
                let Some(core) = &core else {
                    status.set("WORKSPACE LAYOUT SAVE FAILED".to_owned());
                    return;
                };
                let mut name = requested.trim().to_owned();
                if name.is_empty() {
                    let count = serde_json::from_str::<serde_json::Value>(
                        &core.workspace_layouts_json(),
                    )
                    .ok()
                    .and_then(|value| value.get("layouts").and_then(|l| l.as_array().map(Vec::len)))
                    .unwrap_or(0);
                    name = format!("Workspace {}", count + 1);
                }
                let visible: Vec<(LayoutWindowSpec, bool)> = specs
                    .clone()
                    .into_iter()
                    .map(|(key, default_width, default_height, default_x, default_y)| {
                        let is_open = manager
                            .as_ref()
                            .is_some_and(|manager| manager.is_open(key));
                        let persisted =
                            ame_ui::app::WindowGeometry::load_from_path(&detached_window_geometry_path(
                                key,
                            ));
                        let (width, height, x, y) = persisted
                            .map(|geometry| {
                                (
                                    geometry.width.round().clamp(1.0, 16384.0) as u32,
                                    geometry.height.round().clamp(1.0, 16384.0) as u32,
                                    geometry.x.unwrap_or(default_x),
                                    geometry.y.unwrap_or(default_y),
                                )
                            })
                            .unwrap_or((default_width, default_height, default_x, default_y));
                        ((key, width, height, x, y), is_open)
                    })
                    .collect();
                let json = workspace_layout_json_from_parts(
                    &name,
                    &screen.get(),
                    viewport_width.get(),
                    viewport_height.get(),
                    &visible,
                );
                if core.save_workspace_layout_json(&json) {
                    name_state.set(name.clone());
                    status.set(format!("WORKSPACE LAYOUT SAVED: {name}"));
                } else {
                    status.set("WORKSPACE LAYOUT SAVE FAILED".to_owned());
                }
            })
        };
        let change_state = self.workspace_layout_name.clone();
        let submit_save = save_layout.clone();
        let name_field = TextFieldView::new(
            self.workspace_layout_name.get(),
            "workspace layout name",
        )
        .change_action_id("workspace_layout.name")
        .submit_action_id("workspace_layout.name")
        .on_change(move |value| change_state.set(value))
        .on_submit_value(move |value| submit_save(&value));
        let button_save = save_layout.clone();
        let button_name = self.workspace_layout_name.clone();
        let save_button = ButtonView::new("SAVE LAYOUT")
            .content(View::Text("SAVE LAYOUT".to_owned()).font_size(11))
            .action_id("workspace_layout.save")
            .secondary()
            .tooltip("Save the current screen and detached window set as a workspace layout")
            .on_press(move |_| {
                let name = button_name.get();
                button_save(&name);
            });
        children.push(View::wrap(
            8,
            6,
            vec![
                View::from(name_field).frame(Some(220), Some(36)),
                save_button.into(),
            ],
        ));

        let mut rows: Vec<View> = Vec::new();
        for layout in layouts {
            let name = layout
                .get("name")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned();
            if name.is_empty() {
                continue;
            }
            let screen = layout
                .get("screen")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let window_count = layout
                .get("windows")
                .and_then(serde_json::Value::as_array)
                .map_or(0, Vec::len);
            let is_active = name.eq_ignore_ascii_case(&active);
            let recall_label = format!("{}RECALL {}", if is_active { "● " } else { "" }, name);
            let recall_core = self.core.clone();
            let recall_status = self.status.clone();
            let recall_screen = self.workspace_screen.clone();
            let recall_fade_from = self.screen_fade_from.clone();
            let recall_fade = self.screen_fade.clone();
            let recall_manager = self.window_manager.borrow().clone();
            let recall_name = name.clone();
            let recall = ButtonView::new(recall_label.clone())
                .content(View::Text(recall_label).font_size(11))
                .action_id(format!("workspace_layout.recall.{name}"))
                .secondary()
                .tooltip("Recall this workspace layout: restore the screen and detached windows")
                .on_press(move |_| {
                    let Some(core) = &recall_core else {
                        recall_status.set("WORKSPACE LAYOUT RECALL FAILED".to_owned());
                        return;
                    };
                    if !core.activate_workspace_layout(&recall_name) {
                        recall_status.set("WORKSPACE LAYOUT RECALL FAILED".to_owned());
                        return;
                    }
                    let active: serde_json::Value = serde_json::from_str(
                        &core.active_workspace_layout_json(),
                    )
                    .unwrap_or_default();
                    let layout = active.get("layout").cloned().unwrap_or_default();
                    let saved_screen = layout
                        .get("screen")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    if workspace_screen_known(&saved_screen) {
                        recall_screen.set(saved_screen.clone());
                        recall_fade_from.set(saved_screen);
                        recall_fade.set(1.0);
                    }
                    let windows = layout
                        .get("windows")
                        .and_then(serde_json::Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    for key in [
                        DETACHED_MIDI_EDITOR,
                        DETACHED_SCORE,
                        DETACHED_CONTROL_ROOM,
                        DETACHED_TEMPO_MAP,
                    ] {
                        let entry = windows.iter().find(|window| {
                            window.get("id").and_then(serde_json::Value::as_str) == Some(key)
                        });
                        let Some(entry) = entry else {
                            if let Some(manager) = &recall_manager {
                                if manager.is_open(key) {
                                    let _ = manager.close(key);
                                }
                            }
                            continue;
                        };
                        let visible = entry
                            .get("visible")
                            .and_then(serde_json::Value::as_bool)
                            .unwrap_or(false);
                        let x = entry
                            .get("x")
                            .and_then(serde_json::Value::as_i64)
                            .unwrap_or(60) as i32;
                        let y = entry
                            .get("y")
                            .and_then(serde_json::Value::as_i64)
                            .unwrap_or(60) as i32;
                        let width = entry
                            .get("width")
                            .and_then(serde_json::Value::as_u64)
                            .and_then(|value| u32::try_from(value).ok())
                            .unwrap_or(1000);
                        let height = entry
                            .get("height")
                            .and_then(serde_json::Value::as_u64)
                            .and_then(|value| u32::try_from(value).ok())
                            .unwrap_or(700);
                        let _ = write_detached_window_geometry(key, x, y, width, height);
                        if let Some(manager) = &recall_manager {
                            if manager.is_open(key) {
                                let _ = manager.close(key);
                            }
                            if visible {
                                let _ = manager.open(key);
                            }
                        }
                    }
                    recall_status.set(format!("WORKSPACE LAYOUT RECALLED: {recall_name}"));
                });
            let delete_core = self.core.clone();
            let delete_status = self.status.clone();
            let delete_name = name.clone();
            let delete = ButtonView::new("DEL")
                .content(View::Text("DEL".to_owned()).font_size(10))
                .action_id(format!("workspace_layout.delete.{name}"))
                .secondary()
                .tooltip("Delete this saved workspace layout")
                .on_press(move |_| {
                    let Some(core) = &delete_core else {
                        delete_status.set("WORKSPACE LAYOUT DELETE FAILED".to_owned());
                        return;
                    };
                    if core.remove_workspace_layout(&delete_name) {
                        delete_status.set(format!("WORKSPACE LAYOUT DELETED: {delete_name}"));
                    } else {
                        delete_status.set("WORKSPACE LAYOUT DELETE FAILED".to_owned());
                    }
                });
            rows.push(View::wrap(
                8,
                6,
                vec![
                    View::Caption(format!(
                        "{} · {} WINDOW(S)",
                        if screen.is_empty() {
                            "NO SCREEN".to_owned()
                        } else {
                            screen
                        },
                        window_count
                    )),
                    recall.into(),
                    delete.into(),
                ],
            ));
        }
        if rows.is_empty() {
            children.push(View::Caption(
                "No saved layouts yet — name one above and press SAVE LAYOUT.".to_owned(),
            ));
        } else {
            children.extend(rows);
        }
        View::Card(vec![View::VStack(children)])
    }
}

#[cfg(test)]
mod tests {
    include!("workspace_layouts_card_tests.rs");
}
