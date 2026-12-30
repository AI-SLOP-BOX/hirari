use super::*;

#[test]
fn workspace_layout_card_saves_recalls_and_deletes_layouts() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let _config =
                crate::ui_shared::preferences::IsolatedConfigEnv::enter("workspace-layout-geometry");
            assert!(write_detached_window_geometry(
                DETACHED_MIDI_EDITOR,
                333,
                222,
                1040,
                720
            ));
            let context = ame_ui::app::StateContext::default();
            let mut app = create_app(&context, None, None);
            let core = app.core.clone().expect("headless core must exist");
            app.show_genesis.set(false);
            app.workspace_screen.set("PROJECT".to_owned());
            app.screen_fade_from.set("PROJECT".to_owned());
            app.screen_fade.set(1.0);
            app.viewport_width.set(1440);
            app.viewport_height.set(900);
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1600,
                    height: 6000,
                },
            )
            .unwrap();
            assert!(
                harness.find_text_field("workspace layout name").is_some(),
                "layout name field must paint"
            );
            assert!(harness
                .type_text_in_field("workspace layout name", "Edit Desk")
                .unwrap());
            harness.press_enter().unwrap();
            harness.refresh().unwrap();
            assert_eq!(
                harness.app().status.get(),
                "WORKSPACE LAYOUT SAVED: Edit Desk"
            );
            let listed: serde_json::Value =
                serde_json::from_str(&core.workspace_layouts_json()).expect("layouts JSON");
            assert_eq!(listed["layouts"][0]["name"], "Edit Desk");
            assert_eq!(listed["layouts"][0]["screen"], "PROJECT");
            let windows = listed["layouts"][0]["windows"]
                .as_array()
                .expect("windows");
            let primary = windows
                .iter()
                .find(|window| window["id"] == "primary")
                .expect("primary window entry");
            assert_eq!(primary["width"], 1600);
            assert_eq!(primary["height"], 6000);
            assert_eq!(primary["visible"], true);
            let midi = windows
                .iter()
                .find(|window| window["id"] == DETACHED_MIDI_EDITOR)
                .expect("midi detached entry");
            assert_eq!(midi["visible"], false);
            assert_eq!(midi["x"], 333);
            assert_eq!(midi["y"], 222);
            assert_eq!(midi["width"], 1040);
            assert_eq!(midi["height"], 720);

            harness
                .app()
                .workspace_layout_name
                .set("Button Layout".to_owned());
            harness.refresh().unwrap();
            let save = harness
                .find_button_by_action("workspace_layout.save")
                .expect("SAVE LAYOUT button must paint");
            assert!(harness.click_button(save).unwrap());
            harness.refresh().unwrap();
            assert_eq!(
                harness.app().status.get(),
                "WORKSPACE LAYOUT SAVED: Button Layout"
            );
            let listed: serde_json::Value =
                serde_json::from_str(&core.workspace_layouts_json()).expect("layouts JSON");
            assert_eq!(listed["layouts"].as_array().expect("layouts").len(), 2);

            let big_midi = serde_json::json!({
                "name": "Big MIDI",
                "screen": "MIDI",
                "scale": 1.0,
                "windows": [
                    {"id": "primary", "x": 0, "y": 0, "width": 1600, "height": 1000, "visible": true},
                    {"id": DETACHED_MIDI_EDITOR, "x": 120, "y": 90, "width": 1000, "height": 760, "visible": true}
                ]
            })
            .to_string();
            assert!(core.save_workspace_layout_json(&big_midi));
            harness.refresh().unwrap();
            harness.app().workspace_screen.set("ARRANGE".to_owned());
            let recall = harness
                .find_button_by_action("workspace_layout.recall.Big MIDI")
                .expect("RECALL button must paint for Big MIDI");
            assert!(harness.click_button(recall).unwrap());
            harness.refresh().unwrap();
            assert_eq!(
                harness.app().status.get(),
                "WORKSPACE LAYOUT RECALLED: Big MIDI"
            );
            assert_eq!(harness.app().workspace_screen.get(), "MIDI");
            let active: serde_json::Value =
                serde_json::from_str(&core.active_workspace_layout_json()).expect("active JSON");
            assert_eq!(active["layout"]["name"], "Big MIDI");
            let config = harness.app().__app_window_config_for(DETACHED_MIDI_EDITOR);
            assert_eq!(config.width, 1000.0);
            assert_eq!(config.height, 760.0);
            assert!(config.restore_geometry.is_some());
            let restored = ame_ui::app::WindowGeometry::load_from_path(
                &detached_window_geometry_path(DETACHED_MIDI_EDITOR),
            )
            .expect("recall must write the persisted window geometry");
            assert_eq!(restored.x, Some(120));
            assert_eq!(restored.y, Some(90));
            assert_eq!(restored.width, 1000.0);
            assert_eq!(restored.height, 760.0);

            harness.app().workspace_screen.set("PROJECT".to_owned());
            harness.refresh().unwrap();
            let delete = harness
                .find_button_by_action("workspace_layout.delete.Big MIDI")
                .expect("DEL button must paint for Big MIDI");
            assert!(harness.click_button(delete).unwrap());
            harness.refresh().unwrap();
            assert_eq!(
                harness.app().status.get(),
                "WORKSPACE LAYOUT DELETED: Big MIDI"
            );
            let listed: serde_json::Value =
                serde_json::from_str(&core.workspace_layouts_json()).expect("layouts JSON");
            assert_eq!(listed["layouts"].as_array().expect("layouts").len(), 2);
            assert!(listed["layouts"]
                .as_array()
                .expect("layouts")
                .iter()
                .all(|layout| layout["name"] != "Big MIDI"));
        })
        .unwrap()
        .join()
        .unwrap();
}
