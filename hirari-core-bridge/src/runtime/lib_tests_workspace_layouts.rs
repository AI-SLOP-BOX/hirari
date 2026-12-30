#[test]
fn workspace_layouts_save_activate_remove_and_persist() {
    let _guard = crate::tests::native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    let layout = crate::workspace::WorkspaceLayout {
        name: "Mix Desk".to_owned(),
        screen: "MIXER".to_owned(),
        windows: vec![
            crate::workspace::WorkspaceWindow {
                id: "primary".to_owned(),
                x: 0,
                y: 0,
                width: 1600,
                height: 1000,
                visible: true,
            },
            crate::workspace::WorkspaceWindow {
                id: "midi-editor".to_owned(),
                x: 80,
                y: 80,
                width: 1200,
                height: 820,
                visible: true,
            },
        ],
        scale: 1.0,
    };
    let layout_json = layout.to_json().expect("layout JSON");
    assert!(core.save_workspace_layout_json(&layout_json));
    assert!(!core.save_workspace_layout_json("{\"name\":\"\",\"windows\":[],\"scale\":1.0}"));
    assert!(core.activate_workspace_layout("mix desk"));
    assert!(!core.activate_workspace_layout("missing"));
    let listed: serde_json::Value =
        serde_json::from_str(&core.workspace_layouts_json()).expect("layouts JSON");
    assert_eq!(listed["active"], "mix desk");
    assert_eq!(listed["layouts"][0]["name"], "Mix Desk");
    assert_eq!(listed["layouts"][0]["screen"], "MIXER");
    assert!(listed["layouts"][0]["windows"]
        .as_array()
        .expect("windows")
        .iter()
        .any(|window| window["id"] == "midi-editor"));
    let active: serde_json::Value =
        serde_json::from_str(&core.active_workspace_layout_json()).expect("active JSON");
    assert_eq!(active["ok"], true);
    assert_eq!(active["layout"]["screen"], "MIXER");

    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let path = std::env::temp_dir().join(format!(
        "hirari-workspace-layouts-{}-{unique}.hirari",
        std::process::id()
    ));
    let path_text = path.to_str().expect("temp path");
    assert!(core.save_project(path_text));
    let reloaded = crate::HirariCore::new().expect("core must initialize");
    assert!(reloaded.load_project(path_text));
    let listed: serde_json::Value =
        serde_json::from_str(&reloaded.workspace_layouts_json()).expect("reloaded JSON");
    assert_eq!(listed["active"], "mix desk");
    assert_eq!(listed["layouts"][0]["windows"].as_array().expect("windows").len(), 2);
    let active: serde_json::Value =
        serde_json::from_str(&reloaded.active_workspace_layout_json()).expect("active JSON");
    assert_eq!(active["layout"]["name"], "Mix Desk");
    assert!(reloaded.remove_workspace_layout("Mix Desk"));
    assert!(!reloaded.remove_workspace_layout("Mix Desk"));
    let active: serde_json::Value =
        serde_json::from_str(&reloaded.active_workspace_layout_json()).expect("active JSON");
    assert_eq!(active["ok"], false);
    reloaded.new_project();
    let listed: serde_json::Value =
        serde_json::from_str(&reloaded.workspace_layouts_json()).expect("cleared JSON");
    assert!(listed["layouts"].as_array().expect("layouts").is_empty());
    let _ = std::fs::remove_file(path);
}

#[test]
fn legacy_workspace_layout_json_without_screen_parses() {
    let layout = crate::workspace::WorkspaceLayout::from_json(
        "{\"name\":\"Old\",\"windows\":[],\"scale\":1.0}",
    )
    .expect("legacy layout parses");
    assert_eq!(layout.screen, "");
    assert!(layout.validate());
}
