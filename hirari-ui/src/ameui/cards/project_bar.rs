//! View cards for the AmeUI shell.
use crate::ameui::*;
impl HirariAmeApp {
    pub(crate) fn project_bar_view(&self) -> View {
        let mut project_name = self
            .project_path
            .borrow()
            .as_deref()
            .and_then(|path| std::path::Path::new(path).file_stem())
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| self.untitled_project_name.get().to_owned());
        if self.project_dirty() {
            project_name.push('*');
        }
        // Project bar: open/save/new. The file dialog blocks the UI thread
        // while it is open, same as the project actions.
        let open_path = self.project_path.clone();
        let open_pending = self.pending_open.clone();
        let open_save_dialog_open = self.save_dialog_open.clone();
        let open_button = ButtonView::new("Open")
            .content(icons::centered_button_icon("open", 32, 28))
            .tooltip("Open project")
            .action_id("project.open")
            .small()
            .ghost()
            .on_press(move |_| {
                // Mirror the transition guards: never launch the
                // open dialog while the save dialog owns the session
                // (the poll also requeues any open outcome that
                // arrives in that state, belt and braces).
                if open_save_dialog_open.get() {
                    return;
                }
                let dialog = ame_ui::platform::NativeFileDialog::new()
                    .add_filter("Hirari project", &["hirari"]);
                let dialog = match open_path.borrow().as_deref() {
                    Some(path) => dialog.set_directory(
                        std::path::Path::new(path)
                            .parent()
                            .map(|parent| parent.to_path_buf())
                            .unwrap_or_default(),
                    ),
                    None => dialog,
                };
                store_dialog_handle(&open_pending, dialog.pick_file_handle());
            });
        let save_button = ButtonView::new("Save")
            .content(icons::centered_button_icon("save", 32, 28))
            .tooltip("Save project")
            .action_id("project.save")
            .small()
            .ghost();
        let new_button = ButtonView::new("New")
            .content(icons::centered_button_icon("new", 32, 28))
            .tooltip("New project")
            .action_id("project.new")
            .small()
            .ghost();
        let recover_button = ButtonView::new("Recover")
            .content(icons::centered_button_icon("import", 32, 28))
            .tooltip("Recover autosaved project")
            .action_id("project.recover")
            .small()
            .ghost();
        let spotlight_state = self.show_spotlight.clone();
        let spotlight_button = ButtonView::new("CMD+K")
            .content(icons::centered_button_icon("command", 32, 28))
            .tooltip("Quick actions · Command K")
            .action_id("spotlight.toggle")
            .small()
            .ghost()
            .on_press(move |_| {
                spotlight_state.set(!spotlight_state.get());
            });
        let close_button = ButtonView::new("Close")
            .content(icons::centered_button_icon("close", 32, 28))
            .tooltip("Close Hirari")
            .action_id("window.close")
            .small()
            .ghost();
        let undo_core = self.core.clone();
        let undo_status = self.status.clone();
        let undo_button = ButtonView::new("Undo")
            .content(icons::centered_button_icon("undo", 32, 28))
            .tooltip("Undo the last edit")
            .action_id("project.undo")
            .small()
            .ghost()
            .on_press(move |_| {
                if let Some(core) = &undo_core {
                    core.undo();
                    undo_status.set("UNDO".to_owned());
                }
            });
        let redo_core = self.core.clone();
        let redo_status = self.status.clone();
        let redo_button = ButtonView::new("Redo")
            .content(icons::centered_button_icon("redo", 32, 28))
            .tooltip("Redo the last undone edit")
            .action_id("project.redo")
            .small()
            .ghost()
            .on_press(move |_| {
                if let Some(core) = &redo_core {
                    core.redo();
                    redo_status.set("REDO".to_owned());
                }
            });
        let focus_state = self.focus_mode.clone();
        let focus_status = self.status.clone();
        let focus_button = ButtonView::new(if self.focus_mode.get() {
            "FOCUS ON"
        } else {
            "FOCUS"
        })
        .content(icons::centered_button_icon("focus", 32, 28))
        .tooltip("Toggle focus mode")
        .action_id("focus.toggle")
        .small()
        .ghost()
        .on_press(move |_| {
            let next = !focus_state.get();
            let report = focus_status.clone();
            if engine_checked(
                crate::ui_shared::preferences::store_focus_mode(next).is_ok(),
                "Store focus mode",
                move |msg| report.set(msg),
            ) {
                focus_state.set(next);
            }
        });
        let mut action_buttons: Vec<View> = vec![open_button.into()];
        if self.recovery_notice.is_some() {
            action_buttons.push(recover_button.into());
        }
        action_buttons.extend([
            save_button.into(),
            new_button.into(),
            focus_button.into(),
            undo_button.into(),
            redo_button.into(),
            spotlight_button.into(),
            close_button.into(),
        ]);
        let action_width = action_buttons.len() as u32 * 32 + (action_buttons.len() as u32 - 1) * 6;
        let menu_items = [
            ("File", 30),
            ("Edit", 30),
            ("Track", 38),
            ("Arrange", 54),
            ("Mix", 26),
            ("Modulate", 63),
            ("View", 36),
            ("Help", 35),
        ];
        let menu_width = menu_items.iter().map(|(_, width)| width).sum::<u32>() + 7 * 12;
        let row = |spacing, children| View::AlignedStack {
            axis: ame_ui::view::StackAxis::Horizontal,
            spacing,
            align_items: ame_ui::view::CrossAlignment::Center,
            children,
        };
        const BRAND_WIDTH: u32 = 156;
        const GROUP_GAP: u32 = 12;
        const MIN_TITLE_WIDTH: u32 = 168;
        // Reserve the full brand, controls, and panel insets before deciding
        // whether there is room for the whole menu. Only the project title is
        // user-provided text and may need more room than its slot.
        let available = self
            .viewport_width
            .get()
            .saturating_sub(BRAND_WIDTH + action_width + 20 + GROUP_GAP * 4);
        let show_menu = available >= menu_width + GROUP_GAP + MIN_TITLE_WIDTH;
        let project_width = available
            .saturating_sub(if show_menu { menu_width + GROUP_GAP } else { 0 })
            .clamp(MIN_TITLE_WIDTH, 270);
        let project_menu_page = self.workspace_screen.clone();
        let project_menu = ButtonView::new(project_name.clone())
            .content(ame_kit::button_glyph(row(
                6,
                vec![
                    View::Text(project_name.clone())
                        .font_size(12)
                        .frame(None, Some(20))
                        .max_width(project_width - 36),
                    icons::sized_icon("chevron_down", 10).frame(Some(10), Some(10)),
                ],
            )))
            .small()
            .ghost()
            .tooltip(format!("{project_name}\nOpen project details"))
            .action_id("project.name.menu")
            .on_press(move |_| project_menu_page.set("PROJECT".to_owned()));
        let mut header_items = vec![row(
            6,
            vec![
                brand_mark(),
                View::Text("HIRARI".to_owned())
                    .font_size(18)
                    .frame(Some(70), None),
                View::Caption("DAW".to_owned()).frame(Some(32), None),
            ],
        )
        .frame(Some(BRAND_WIDTH), None)];
        if show_menu {
            let menu = menu_items
                .into_iter()
                .map(|(label, width)| {
                    View::Text(label.to_owned())
                        .font_size(13)
                        .frame(Some(width), None)
                })
                .collect();
            header_items.push(row(12, menu).frame(Some(menu_width), None));
        }
        header_items.push(View::Spacer);
        header_items.push(View::from(project_menu).frame(Some(project_width), Some(28)));
        header_items.push(View::Spacer);
        let actions = action_buttons
            .into_iter()
            .map(|button| button.frame(Some(32), Some(28)))
            .collect();
        header_items.push(row(6, actions).frame(Some(action_width), None));
        row(GROUP_GAP, header_items)
    }
}
