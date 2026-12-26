
impl HirariAmeApp {


    fn __app_window_config(&self) -> WindowConfig {
        WindowConfig {
            title: "Hirari (AmeUI)".to_owned(),
            width: 1600.0,
            height: 1000.0,
            min_width: 900.0,
            min_height: 600.0,
            titlebar_hidden: cfg!(target_os = "linux"),
            ..WindowConfig::default()
        }
    }


    fn __app_exit_requested(&self) -> bool {
        self.exit_requested.get()
    }


    /// The native window close routes through the same guard as the shell
    /// Close button: dirty projects veto the close and raise the confirm
    /// overlay instead of discarding work.
    fn __app_on_close_requested(&mut self) -> bool {
        self.request_close();
        self.exit_requested.get()
    }


    fn __app_full_bleed_layout(&self) -> bool {
        true
    }


    fn __app_content_max_width(&self) -> Option<f32> {
        None
    }


    fn __app_theme(&self) -> Theme {
        // Professional neutral dark palette (graphite surfaces, steel-blue
        // accent, tight radii) in the commercial-DAW register; replaces
        // the earlier violet sampled reference.
        let mut theme = Theme::dark().with_accent(Color::from_rgb8(77, 141, 217));
        theme.background = Color::from_rgb8(24, 25, 27);
        theme.surface = Color::from_rgb8(33, 34, 38);
        theme.surface_border = Color::from_rgb8(52, 54, 60);
        theme.text = Color::from_rgb8(232, 233, 235);
        theme.secondary_text = Color::from_rgb8(158, 161, 168);
        theme.placeholder_text = Color::from_rgb8(105, 108, 115);
        // Match the compact reference labels and keep browser search text
        // from crowding its leading SVG icon.
        theme.body_font_size = 12.0;
        theme.secondary_button = Color::from_rgb8(44, 45, 50);
        theme.secondary_button_hover = Color::from_rgb8(56, 58, 64);
        theme.secondary_button_pressed = Color::from_rgb8(70, 72, 80);
        theme.secondary_button_text = Color::from_rgb8(230, 231, 234);
        theme.input_background = Color::from_rgb8(20, 21, 24);
        theme.input_border = Color::from_rgb8(52, 54, 60);
        theme.panel_radius = 8.0;
        theme.control_radius = 6.0;
        theme.input_radius = 6.0;
        theme.panel_padding_x = 20.0;
        theme.panel_padding_y = 15.0;
        theme
    }


    fn __app_tick_interval(&self) -> Option<Duration> {
        Some(Duration::from_millis(33))
    }


    fn __app_on_tick(&mut self) {
        self.poll_engine();
    }


    /// Canvas texture/draw failures (#105) surface in the status line
    /// once per distinct error per canvas; repeats of the same error
    /// on the same canvas are deduped (`canvas_draw_error_status`)
    /// until a successful upload of that canvas clears its entry.
    fn __app_on_canvas_draw_error(&mut self, canvas_id: &str, error: &str) {
        if let Some(message) =
            canvas_draw_error_status(&mut self.canvas_draw_errors, canvas_id, error)
        {
            self.status.set(message);
        }
    }


    fn __app_native_menus(&self) -> Vec<ame_ui::app::NativeMenu> {
        // Linux (batch 436): AmeUI #151 (PR #201) wraps the root view
        // in an in-window menu bar built from this table. Hirari
        // already ships its in-app menu bar in the view tree, so
        // returning the table here would paint a second bar above it
        // on Linux windows — return empty and let the in-app bar be
        // the only Linux menu (the pre-#151 Linux behavior).
        // macOS/Windows keep the real native table.
        if cfg!(target_os = "linux") {
            return Vec::new();
        }
        // AmeUI #120 degrades unsupported native menus at the call
        // site (Linux winit reports NativeMenu unsupported without
        // aborting startup), so the real table is returned on every
        // platform and unsupported backends simply show no menu.
        let snapshot = self.menu_snapshot();
        HirariAmeApp::build_menu_table(&snapshot)
            .into_iter()
            .map(|(title, items)| ame_ui::app::NativeMenu::new(title, native_menu_items(&items)))
            .collect()
    }


    fn __app_on_native_menu_action(&mut self, id: &str) {
        // The framework delivers native selections only here (never also
        // as `AmeEvent::ActionInvoked`), so forward exactly once into
        // the shared dispatch the in-app menus use.
        self.on_event(&AmeEvent::ActionInvoked {
            target: ame_ui::view::ViewId(0),
            action_id: id.to_owned(),
            value: None,
        });
    }


    fn __app_on_window_manager_ready(&mut self, _manager: ame_ui::app::WindowManager) {
        // The native window is registered by now: capture its handle
        // for ARA/VST3 editor-view attach (diagnostics card).
        self.refresh_ara_editor_parent();
    }


    /// #128: stash the primary window's content scale for the
    /// editor-scale publisher (diagnostics_card). Secondary-window
    /// keys are ignored — Hirari has one window, and a secondary
    /// scale would corrupt the editor mailbox value. Returning
    /// false keeps the default: the handler already requests a
    /// redraw for the scale change itself. The hook is called
    /// separately from `on_event`, so the stash still lands while
    /// a project transition is gating events (the AmeEvent form
    /// is dropped there; see the ScaleFactorChanged arm below).
    fn __app_on_scale_factor_changed(&mut self, window_key: Option<&str>, scale_factor: f64) -> bool {
        if window_key.is_none() && scale_factor.is_finite() && scale_factor > 0.0 {
            self.editor_content_scale = scale_factor;
        }
        false
    }


    fn __app_on_event(&mut self, event: &AmeEvent) {
        if self.project_transition_active() {
            match event {
                AmeEvent::ActionInvoked { action_id, .. } if action_id == "project_load.cancel" => {
                    self.cancel_project_load();
                    return;
                }
                AmeEvent::ActionInvoked { action_id, .. }
                    if action_id == "backup_restore.cancel" =>
                {
                    self.cancel_backup_restore();
                    return;
                }
                AmeEvent::AppMessage(_) | AmeEvent::Resized { .. } => {}
                _ => return,
            }
        }
        if self.freeze_track_name.get().is_some() {
            match event {
                AmeEvent::ActionInvoked { action_id, .. } if action_id == "freeze.cancel" => {
                    self.cancel_freeze();
                    return;
                }
                AmeEvent::AppMessage(_) | AmeEvent::Resized { .. } => {}
                _ => return,
            }
        }
        match event {
            AmeEvent::ActionInvoked {
                action_id, value, ..
            } => self.handle_action_invoked(action_id, value),
            AmeEvent::FileDropped { path, x, y } => {
                self.on_file_dropped(path, *x, *y);
            }
            AmeEvent::Resized { width, height } => {
                let compact = *height <= 640;
                let narrow = *width <= 1024;
                self.viewport_height.set((*height).max(480));
                self.viewport_width.set((*width).max(900));
                if compact != self.compact_layout.get() || narrow != self.narrow_layout.get() {
                    self.compact_layout.set(compact);
                    self.narrow_layout.set(narrow);
                }
            }
            // #128: same stash as the on_scale_factor_changed hook
            // (the handler delivers both); primary window only.
            AmeEvent::ScaleFactorChanged {
                window_key: None,
                scale_factor,
            } => {
                if scale_factor.is_finite() && *scale_factor > 0.0 {
                    self.editor_content_scale = *scale_factor;
                }
            }
            _ => {}
        }
    }


    fn __app_has_global_shortcuts(&self) -> bool {
        true
    }
}
