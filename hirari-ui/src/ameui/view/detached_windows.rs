use crate::ameui::*;

/// Detached editor window keys understood by the multi-window shell.
pub(in crate::ameui) const DETACHED_MIDI_EDITOR: &str = "midi-editor";
pub(in crate::ameui) const DETACHED_SCORE: &str = "score";
pub(in crate::ameui) const DETACHED_CONTROL_ROOM: &str = "control-room";
pub(in crate::ameui) const DETACHED_TEMPO_MAP: &str = "tempo-map";

fn detached_window_key_for_action(action_id: &str) -> Option<&'static str> {
    match action_id {
        "window.detach.midi" => Some(DETACHED_MIDI_EDITOR),
        "window.detach.score" => Some(DETACHED_SCORE),
        "window.detach.control_room" => Some(DETACHED_CONTROL_ROOM),
        "window.detach.tempo_map" => Some(DETACHED_TEMPO_MAP),
        _ => None,
    }
}

fn detached_window_title(key: &str) -> &'static str {
    match key {
        DETACHED_MIDI_EDITOR => "MIDI EDITOR",
        DETACHED_SCORE => "MIDI NOTATION",
        DETACHED_CONTROL_ROOM => "CONTROL ROOM",
        DETACHED_TEMPO_MAP => "TEMPO & METER",
        _ => "WINDOW",
    }
}

/// Queues an open request on the managed-window group, reporting the
/// outcome in the status line (headless/test runs have no manager yet
/// and report the startup-ready state instead of failing silently).
fn request_detached_window(
    manager: &Option<ame_ui::app::WindowManager>,
    status: &ame_ui::app::State<String>,
    key: &str,
) -> bool {
    let title = detached_window_title(key);
    match manager {
        Some(manager) if manager.open(key) => {
            status.set(format!("DETACHED WINDOW OPENED: {title}"));
            true
        }
        Some(_) => {
            status.set(format!("DETACHED WINDOW OPEN FAILED: {title}"));
            false
        }
        None => {
            status.set(format!("DETACHED WINDOW READY AFTER STARTUP: {title}"));
            false
        }
    }
}

impl HirariAmeApp {
    pub(in crate::ameui) fn handle_detached_window_action(&self, action_id: &str) -> bool {
        let Some(key) = detached_window_key_for_action(action_id) else {
            return false;
        };
        let manager = self.window_manager.borrow().clone();
        let _ = request_detached_window(&manager, &self.status, key);
        true
    }

    /// Small button placed in each editor card's header to pop that editor
    /// out into its own OS window (Cubase-style detached editors).
    pub(in crate::ameui) fn window_detach_button(
        &self,
        key: &'static str,
        label: &'static str,
    ) -> View {
        let manager = self.window_manager.borrow().clone();
        let status = self.status.clone();
        let action = match key {
            DETACHED_MIDI_EDITOR => "window.detach.midi",
            DETACHED_SCORE => "window.detach.score",
            DETACHED_CONTROL_ROOM => "window.detach.control_room",
            DETACHED_TEMPO_MAP => "window.detach.tempo_map",
            _ => "window.detach.unknown",
        };
        ButtonView::new(label)
            .content(View::Text(label.to_owned()).font_size(10))
            .small()
            .secondary()
            .action_id(action)
            .tooltip(format!(
                "Open {} in a detached window",
                detached_window_title(key)
            ))
            .on_press(move |_| {
                let _ = request_detached_window(&manager, &status, key);
            })
            .into()
    }

    fn detached_window_shell(&self, title: &str, glyph: &str, body: View) -> View {
        View::VStack(vec![
            View::HStack(vec![
                icons::sized_icon(glyph, 16),
                View::Text(title.to_owned())
                    .font_size(15)
                    .weight(ame_ui::view::TextWeight::Bold),
                View::Spacer,
                View::Caption("DETACHED WINDOW".to_owned()),
            ]),
            body,
        ])
        .padding_insets(ame_ui::view::EdgeInsets {
            top: 10,
            right: 10,
            bottom: 10,
            left: 10,
        })
    }

    fn detached_midi_editor_view(&self) -> View {
        use crate::ameui::shell::draw_piano::{
            piano_view_cycle_zoom, piano_view_snapshot, piano_view_toggle_follow,
        };
        let (piano_selector, advanced_panel) = self.piano_selector_view();
        let piano_view = piano_view_snapshot();
        let follow_status = self.status.clone();
        let follow_button = ButtonView::new(if piano_view.follow {
            "FOLLOW ON"
        } else {
            "FOLLOW OFF"
        })
        .small()
        .secondary()
        .action_id("piano.follow_toggle")
        .on_press(move |_| {
            let follow = piano_view_toggle_follow();
            follow_status.set(if follow {
                "PIANO FOLLOW ON".to_owned()
            } else {
                "PIANO FOLLOW OFF".to_owned()
            });
        });
        let zoom_status = self.status.clone();
        let zoom_button = ButtonView::new(format!("ZOOM {:.0}", piano_view.window_beats))
            .small()
            .secondary()
            .action_id("piano.zoom_cycle")
            .on_press(move |_| {
                let beats = piano_view_cycle_zoom();
                zoom_status.set(format!("PIANO WINDOW {beats:.0} BEATS"));
            });
        let fit_button = self.piano_window_fit_button();
        let window_header = View::HStack(vec![
            View::Text("WINDOW".to_owned()),
            follow_button.into(),
            zoom_button.into(),
            fit_button.into(),
            View::Spacer,
        ]);
        let card = self.piano_workspace_card(piano_selector, window_header, advanced_panel);
        self.detached_window_shell("MIDI EDITOR", "piano", card)
    }

    fn detached_score_view(&self) -> View {
        let card = self.notation_workspace_card();
        self.detached_window_shell("MIDI NOTATION", "note", card)
    }

    fn detached_control_room_view(&self) -> View {
        let card = self.control_room_card_view();
        self.detached_window_shell("CONTROL ROOM", "headphones", card)
    }

    fn detached_tempo_map_view(&self) -> View {
        let card = self.tempo_card_view();
        self.detached_window_shell("TEMPO & METER", "meter", card)
    }

    pub(in crate::ameui) fn detached_window_view(&self, key: &str) -> Option<View> {
        match key {
            DETACHED_MIDI_EDITOR => Some(self.detached_midi_editor_view()),
            DETACHED_SCORE => Some(self.detached_score_view()),
            DETACHED_CONTROL_ROOM => Some(self.detached_control_room_view()),
            DETACHED_TEMPO_MAP => Some(self.detached_tempo_map_view()),
            _ => None,
        }
    }

    pub(in crate::ameui) fn __app_window_config_for(&self, key: &str) -> WindowConfig {
        let (title, width, height, min_width, min_height) = match key {
            DETACHED_MIDI_EDITOR => (
                "Hirari — MIDI Editor",
                1200.0,
                820.0,
                760.0,
                480.0,
            ),
            DETACHED_SCORE => ("Hirari — Score", 1100.0, 780.0, 720.0, 480.0),
            DETACHED_CONTROL_ROOM => ("Hirari — Control Room", 920.0, 700.0, 640.0, 420.0),
            DETACHED_TEMPO_MAP => ("Hirari — Tempo & Meter", 620.0, 640.0, 480.0, 420.0),
            _ => return self.__app_window_config(),
        };
        let (width, height) = self
            .active_workspace_window_size(key)
            .map(|(saved_width, saved_height)| {
                (f64::from(saved_width), f64::from(saved_height))
            })
            .unwrap_or((width, height));
        WindowConfig {
            title: title.to_owned(),
            width: width.max(min_width),
            height: height.max(min_height),
            min_width,
            min_height,
            titlebar_hidden: cfg!(target_os = "linux"),
            restore_geometry: Some(detached_window_geometry_path(key)),
            ..WindowConfig::default()
        }
    }

    /// Saved active-workspace width/height for a detached window key, when
    /// the active layout lists it visible. Invalid/missing data falls back
    /// to the built-in default window size.
    pub(in crate::ameui) fn active_workspace_window_size(&self, key: &str) -> Option<(u32, u32)> {
        let core = self.core.as_ref()?;
        let value: serde_json::Value =
            serde_json::from_str(&core.active_workspace_layout_json()).ok()?;
        if value.get("ok").and_then(serde_json::Value::as_bool) != Some(true) {
            return None;
        }
        let windows = value.get("layout")?.get("windows")?.as_array()?;
        let window = windows
            .iter()
            .find(|window| window.get("id").and_then(serde_json::Value::as_str) == Some(key))?;
        if !window
            .get("visible")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
        {
            return None;
        }
        let width = u32::try_from(window.get("width")?.as_u64()?).ok()?;
        let height = u32::try_from(window.get("height")?.as_u64()?).ok()?;
        (width > 0 && height > 0).then_some((width, height))
    }

    pub(in crate::ameui) fn __app_window_view_with_state(
        &mut self,
        key: &str,
        _state: &mut ame_ui::app::ViewStateStore,
    ) -> View {
        self.detached_window_view(key)
            .unwrap_or_else(|| self.__app_view())
    }
}

#[cfg(test)]
mod detached_window_tests {
    use super::*;

    fn find_action(node: &ame_ui::view::ViewNode, action_id: &str) -> bool {
        let matched = match &node.kind {
            ame_ui::view::ViewKind::Button { action_id: Some(value), .. }
            | ame_ui::view::ViewKind::Slider { action_id: Some(value), .. }
            | ame_ui::view::ViewKind::Checkbox { action_id: Some(value), .. } => {
                value == action_id
            }
            _ => false,
        };
        matched
            || node
                .children
                .iter()
                .any(|child| find_action(child, action_id))
    }

    fn find_canvas(node: &ame_ui::view::ViewNode, canvas_id: &str) -> bool {
        if matches!(
            &node.kind,
            ame_ui::view::ViewKind::Canvas { canvas_id: value } if value == canvas_id
        ) {
            return true;
        }
        node.children
            .iter()
            .any(|child| find_canvas(child, canvas_id))
    }

    fn detached_app() -> HirariAmeApp {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app
    }

    #[test]
    fn detached_window_configs_and_views_build() {
        let mut app = detached_app();
        if let Some(core) = app.core.clone() {
            let track = core.add_midi_track();
            app.piano_track.set(track);
            app.refresh_arrange_state(&core);
        }
        assert_eq!(
            app.__app_window_config_for(DETACHED_MIDI_EDITOR).title,
            "Hirari — MIDI Editor"
        );
        assert_eq!(
            app.__app_window_config_for(DETACHED_SCORE).title,
            "Hirari — Score"
        );
        assert_eq!(
            app.__app_window_config_for(DETACHED_CONTROL_ROOM).title,
            "Hirari — Control Room"
        );
        assert_eq!(
            app.__app_window_config_for(DETACHED_TEMPO_MAP).title,
            "Hirari — Tempo & Meter"
        );
        assert_eq!(
            app.__app_window_config_for("unknown").title,
            app.__app_window_config().title
        );

        let midi = app
            .detached_window_view(DETACHED_MIDI_EDITOR)
            .expect("detached MIDI view")
            .build()
            .expect("detached MIDI view builds");
        assert!(find_canvas(&midi.tree.root, "piano"));
        assert!(find_action(&midi.tree.root, "piano.zoom_cycle"));
        assert!(find_action(&midi.tree.root, "piano.follow_toggle"));

        let score = app
            .detached_window_view(DETACHED_SCORE)
            .expect("detached score view")
            .build()
            .expect("detached score view builds");
        assert!(find_canvas(&score.tree.root, "notation"));
        assert!(find_action(&score.tree.root, "notation.export_pdf"));
        assert!(find_action(&score.tree.root, "notation.pdf_systems_cycle"));

        let control_room = app
            .detached_window_view(DETACHED_CONTROL_ROOM)
            .expect("detached control room view")
            .build()
            .expect("detached control room view builds");
        assert!(find_action(&control_room.tree.root, "control_room.monitor_level"));
        assert!(find_action(&control_room.tree.root, "control_room.talkback"));

        let tempo = app
            .detached_window_view(DETACHED_TEMPO_MAP)
            .expect("detached tempo view")
            .build()
            .expect("detached tempo view builds");
        assert!(find_canvas(&tempo.tree.root, "tempo_graph"));
        assert!(find_action(&tempo.tree.root, "tempo.event_beat_next"));

        // Unknown keys fall back to the primary view.
        let fallback = app
            .__app_view()
            .build()
            .expect("fallback primary view builds");
        assert!(find_action(&fallback.tree.root, "transport.feedback.dismiss"));
    }

    #[test]
    fn detach_buttons_and_menu_actions_request_windows() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                if let Some(core) = app.core.clone() {
                    let track = core.add_midi_track();
                    app.piano_track.set(track);
                    app.refresh_arrange_state(&core);
                }
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.show_notation.set(true);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1400,
                    },
                )
                .unwrap();
                let midi_detach = harness
                    .find_button_by_action("window.detach.midi")
                    .expect("MIDI detach button must paint");
                assert!(harness.click_button(midi_detach).unwrap());
                harness.refresh().unwrap();
                assert_eq!(
                    harness.app().status.get(),
                    "DETACHED WINDOW READY AFTER STARTUP: MIDI EDITOR"
                );
                let score_detach = harness
                    .find_button_by_action("window.detach.score")
                    .expect("score detach button must paint");
                assert!(harness.click_button(score_detach).unwrap());
                harness.refresh().unwrap();
                assert_eq!(
                    harness.app().status.get(),
                    "DETACHED WINDOW READY AFTER STARTUP: MIDI NOTATION"
                );
                // Menu/action dispatch routes through the same request path.
                let app = harness.app_mut();
                assert!(app.handle_detached_window_action("window.detach.tempo_map"));
                assert_eq!(
                    app.status.get(),
                    "DETACHED WINDOW READY AFTER STARTUP: TEMPO & METER"
                );
                assert!(app.handle_detached_window_action("window.detach.control_room"));
                assert_eq!(
                    app.status.get(),
                    "DETACHED WINDOW READY AFTER STARTUP: CONTROL ROOM"
                );
                assert!(!app.handle_detached_window_action("window.detach.unknown"));
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
