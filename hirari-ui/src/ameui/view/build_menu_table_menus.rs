(|| {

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
            Item::separator(),
            item(
                "mix.snapshot_capture",
                "Capture Mixer Snapshot  Mixer Ctrl+Alt+Shift+S",
            ),
            item(
                "mix.snapshot_prev",
                "Recall Previous Mixer Snapshot  Mixer Ctrl+Alt+Shift+,",
            ),
            item(
                "mix.snapshot_next",
                "Recall Next Mixer Snapshot  Mixer Ctrl+Alt+Shift+.",
            ),
            item(
                "mix.snapshot_delete",
                "Delete Recalled Mixer Snapshot  Mixer Ctrl+Alt+Shift+Del",
            ),
        ];
        let workspace_item = |id: &str, label: &str, screen: &str| {
            item(id, label).checked(snapshot.workspace_screen == screen)
        };
        let view = vec![
            item("focus.toggle", "Focus Mode  Ctrl+Alt+F").checked(snapshot.focus_mode),
            item("view.vertical_rail", "Vertical Workspaces  Ctrl+Alt+B")
                .checked(snapshot.vertical_rail),
            item("view.toggle_grid", "Toggle Arrangement Grid  G"),
            item("view.goto_position", "Go to Position…  Ctrl+G"),
            Item::separator(),
            workspace_item("workspace.arrange", "Arrange  Ctrl+Alt+1", "ARRANGE"),
            workspace_item("workspace.mixer", "Mix  Ctrl+Alt+2", "MIXER"),
            workspace_item("workspace.midi", "Edit  Ctrl+Alt+3", "MIDI"),
            workspace_item("workspace.audio", "Sound  Ctrl+Alt+4", "AUDIO"),
            workspace_item("workspace.plugins", "Browse  Ctrl+Alt+5", "PLUGINS"),
            workspace_item("workspace.master", "Master  Ctrl+Alt+6", "MASTER"),
            workspace_item("workspace.project", "Session  Ctrl+Alt+7", "PROJECT"),
            Item::separator(),
            item("window.detach.midi", "Detached MIDI Editor"),
            item("window.detach.score", "Detached Score"),
            item("window.detach.control_room", "Detached Control Room"),
            item("window.detach.tempo_map", "Detached Tempo & Meter"),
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
    
})()
