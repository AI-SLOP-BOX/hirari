//! View cards for the AmeUI shell.
use crate::ameui::*;
impl HirariAmeApp {
    pub(crate) fn project_bar_view(&self) -> View {
        let status = self.status.get();
        let project_name = self
            .project_path
            .borrow()
            .as_deref()
            .and_then(|path| std::path::Path::new(path).file_stem())
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| {
                if status.contains("ELECTRONIC") {
                    "Mesa Bloom*".to_owned()
                } else {
                    "UNTITLED SESSION".to_owned()
                }
            });
        // Project bar: open/save/new. The file dialog blocks the UI thread
        // while it is open, same as the project actions.
        let open_path = self.project_path.clone();
        let open_pending = self.pending_open.clone();
        let open_button = ButtonView::new("Open")
            .content(icon("open"))
            .tooltip("Open project")
            .action_id("project.open")
            .small()
            .ghost()
            .on_press(move |_| {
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
                let pending = open_pending.clone();
                dialog.pick_file_async(move |path| {
                    if let Some(path) = path {
                        if let Ok(mut slot) = pending.lock() {
                            *slot = Some(path);
                        }
                    }
                });
            });
        let save_core = self.core.clone();
        let save_path = self.project_path.clone();
        let save_pending = self.pending_save.clone();
        let save_status = self.status.clone();
        let save_baseline = self.dirty_baseline.clone();
        let save_button = ButtonView::new("Save")
            .content(icon("save"))
            .tooltip("Save project")
            .action_id("project.save")
            .small()
            .ghost()
            .on_press(move |_| {
                let Some(core) = &save_core else { return };
                match save_path.borrow().clone() {
                    Some(path) => {
                        if core.save_project(&path) {
                            *save_path.borrow_mut() = Some(path.clone());
                            save_baseline.set(core.project_generation());
                            save_status.set(format!(
                                "SAVED {}",
                                std::path::Path::new(&path)
                                    .file_name()
                                    .map(|name| name.to_string_lossy().into_owned())
                                    .unwrap_or(path)
                            ));
                        } else {
                            save_status.set("SAVE FAILED".to_owned());
                        }
                    }
                    None => {
                        let dialog = ame_ui::platform::NativeFileDialog::new()
                            .set_file_name("Untitled.hirari")
                            .add_filter("Hirari project", &["hirari"]);
                        let pending = save_pending.clone();
                        dialog.save_file_async(move |path| {
                            if let Some(path) = path {
                                if let Ok(mut slot) = pending.lock() {
                                    *slot = Some(path);
                                }
                            }
                        });
                    }
                }
            });
        let new_core = self.core.clone();
        let new_path = self.project_path.clone();
        let new_baseline = self.dirty_baseline.clone();
        let new_selected = self.selected_clip.clone();
        let new_status = self.status.clone();
        let new_show_genesis = self.show_genesis.clone();
        let new_button = ButtonView::new("New")
            .content(icon("new"))
            .tooltip("New project")
            .action_id("project.new")
            .small()
            .ghost()
            .on_press(move |_| {
                if let Some(core) = &new_core {
                    core.new_project();
                    new_baseline.set(core.project_generation());
                    *new_path.borrow_mut() = None;
                    new_selected.set(None);
                    new_show_genesis.set(true);
                    new_status.set("NEW PROJECT".to_owned());
                }
            });
        // A previous session left an autosave: offer the one-click recovery
        // path through the normal open pipeline (dialog results are processed
        // by the poll, so the engine is never touched on this thread).
        let recover_pending = self.pending_open.clone();
        let recover_path = self.recovery_notice.clone();
        let recover_status = self.status.clone();
        let recover_button = ButtonView::new("Recover")
            .content(icon("new"))
            .tooltip("Open the autosaved project from the last session")
            .action_id("project.recover")
            .small()
            .ghost()
            .on_press(move |_| {
                if let Some(path) = recover_path.clone() {
                    if let Ok(mut slot) = recover_pending.lock() {
                        *slot = Some(path);
                    }
                    recover_status.set("OPENING AUTOSAVE…".to_owned());
                }
            });
        let spotlight_state = self.show_spotlight.clone();
        let spotlight_button = ButtonView::new("CMD+K")
            .content(icon("command"))
            .tooltip("Quick actions · Command K")
            .action_id("spotlight.toggle")
            .small()
            .ghost()
            .on_press(move |_| {
                spotlight_state.set(!spotlight_state.get());
            });
        // Close routes through the unsaved-changes guard: dirty projects
        // raise the confirm overlay instead of exiting immediately.
        let close_core = self.core.clone();
        let close_baseline = self.dirty_baseline.clone();
        let close_confirm_state = self.close_confirm.clone();
        let close_exit_state = self.exit_requested.clone();
        let close_status = self.status.clone();
        let close_button = ButtonView::new("Close")
            .content(icon("close"))
            .tooltip("Close Hirari")
            .action_id("window.close")
            .small()
            .ghost()
            .on_press(move |_| {
                let dirty = close_core
                    .as_ref()
                    .is_some_and(|core| core.project_generation() != close_baseline.get());
                if dirty {
                    close_confirm_state.set(true);
                    close_status
                        .set("UNSAVED CHANGES — SAVE / DISCARD / CANCEL".to_owned());
                    log::warn!("close requested with unsaved changes; confirm overlay raised");
                } else {
                    close_exit_state.set(true);
                }
            });
        let undo_core = self.core.clone();
        let undo_status = self.status.clone();
        let undo_button = ButtonView::new("Undo")
            .content(icon("undo"))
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
            .content(icon("redo"))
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
        let focus_button = ButtonView::new(if self.focus_mode.get() {
            "FOCUS ON"
        } else {
            "FOCUS"
        })
        .content(icon("focus"))
        .tooltip("Toggle focus mode")
        .action_id("focus.toggle")
        .small()
        .ghost()
        .on_press(move |_| {
            let next = !focus_state.get();
            focus_state.set(next);
            let _ = crate::ui_shared::preferences::store_focus_mode(next);
        });
        let mut menu_items = Vec::new();
        for (index, label) in [
            "File", "Edit", "Track", "Arrange", "Mix", "Modulate", "View", "Help",
        ]
        .into_iter()
        .enumerate()
        {
            if index > 0 {
                menu_items.push(View::Spacer.frame(Some(14), None));
            }
            menu_items.push(View::Text(label.to_owned()).font_size(13));
        }
        let menu = View::HStack(menu_items);
        let project_menu_page = self.workspace_screen.clone();
        let project_menu = ButtonView::new(project_name.clone())
            .content(View::HStack(vec![
                View::Text(project_name).font_size(12),
                icon("chevron_down").frame(Some(10), Some(10)),
            ]))
            .small()
            .ghost()
            .tooltip("Open project details")
            .action_id("project.name.menu")
            .on_press(move |_| project_menu_page.set("PROJECT".to_owned()));
        let mut header_items = vec![
            brand_mark(),
            View::HStack(vec![
                View::Text("HIRARI".to_owned()).font_size(18),
                View::Caption("DAW".to_owned()),
            ]),
            // Flexible spacers on both sides: fixed ones squeezed the brand
            // when the project name joined the flow.
            View::Spacer,
            menu,
            // The project name sits in the header flow right after the menus.
            // The old absolute placement (left = 55% of the viewport) collides
            // with the Help label at every realistic window width.
            View::Spacer.frame(Some(14), None),
            project_menu.into(),
            View::Spacer,
        ];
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
        for (index, button) in action_buttons.into_iter().enumerate() {
            if index > 0 {
                header_items.push(View::Spacer.frame(Some(6), None));
            }
            header_items.push(button);
        }
        View::HStack(header_items)
    }
}
