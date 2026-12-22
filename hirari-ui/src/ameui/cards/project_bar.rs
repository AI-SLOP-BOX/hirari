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
        // while it is open, same as the project actions. Open/undo/redo/
        // focus carry only their action id (no `on_press`): the framework
        // fires both paths for a button with both, so the single
        // `on_event` arms in view.rs own these actions for the button,
        // the menus, and the native menu bar alike.
        let open_button = ButtonView::new("Open")
            .content(icons::centered_button_icon("open", 32, 28))
            .tooltip("Open project")
            .action_id("project.open")
            .press_scale(0.94)
            .small()
            .ghost();
        let save_button = ButtonView::new("Save")
            .content(icons::centered_button_icon("save", 32, 28))
            .tooltip("Save project")
            .action_id("project.save")
            .press_scale(0.94)
            .small()
            .ghost();
        let new_button = ButtonView::new("New")
            .content(icons::centered_button_icon("new", 32, 28))
            .tooltip("New project")
            .action_id("project.new")
            .press_scale(0.94)
            .small()
            .ghost();
        let recover_button = ButtonView::new("Recover")
            .content(icons::centered_button_icon("import", 32, 28))
            .tooltip("Recover autosaved project")
            .action_id("project.recover")
            .press_scale(0.94)
            .small()
            .ghost();
        let spotlight_state = self.show_spotlight.clone();
        let spotlight_query = self.spotlight_query.clone();
        let spotlight_button = ButtonView::new("CMD+K")
            .content(icons::centered_button_icon("command", 32, 28))
            .tooltip("Quick actions · Command K")
            .action_id("spotlight.toggle")
            .press_scale(0.94)
            .small()
            .ghost()
            .press_handling(ame_ui::view::ButtonPressHandling::LocalOnly)
            .on_press(move |_| {
                let next = !spotlight_state.get();
                spotlight_state.set(next);
                if next {
                    spotlight_query.set(String::new());
                }
            });
        let close_button = ButtonView::new("Close")
            .content(icons::centered_button_icon("close", 32, 28))
            .tooltip("Close Hirari")
            .action_id("window.close")
            .press_scale(0.94)
            .small()
            .ghost();
        let undo_button = ButtonView::new("Undo")
            .content(icons::centered_button_icon("undo", 32, 28))
            .tooltip("Undo the last edit")
            .action_id("project.undo")
            .press_scale(0.94)
            .small()
            .ghost();
        let redo_button = ButtonView::new("Redo")
            .content(icons::centered_button_icon("redo", 32, 28))
            .tooltip("Redo the last undone edit")
            .action_id("project.redo")
            .press_scale(0.94)
            .small()
            .ghost();
        let focus_button = ButtonView::new(if self.focus_mode.get() {
            "FOCUS ON"
        } else {
            "FOCUS"
        })
        .content(icons::centered_button_icon("focus", 32, 28))
        .tooltip("Toggle focus mode")
        .action_id("focus.toggle")
        .press_scale(0.94)
        .small()
        .ghost();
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
        // The menu bar is real buttons now: each top-level label wraps
        // its items in a context menu (the framework's MenuBar-style
        // activation, which requires a button with no action id and no
        // `on_press`). The table itself is built once in view.rs and
        // shared with the overflow menu and the native menu bar. No
        // "Modulate" entry: no modulation-matrix action exists in the
        // UI to hang it on (the piano roll's CC1 lane selector is an
        // editor-local toggle, not a menu action), and a dead label
        // was the bug being fixed.
        let menu_widths: [(&str, u32); 7] = [
            ("File", 44),
            ("Edit", 44),
            ("Track", 52),
            ("Arrange", 68),
            ("Mix", 40),
            ("View", 50),
            ("Help", 49),
        ];
        let menu_table = HirariAmeApp::build_menu_table(&self.menu_snapshot());
        let menu_width = menu_widths.iter().map(|(_, width)| width).sum::<u32>() + 6 * 12;
        const OVERFLOW_WIDTH: u32 = 36;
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
            .saturating_sub(if show_menu {
                menu_width + GROUP_GAP
            } else {
                OVERFLOW_WIDTH + GROUP_GAP
            })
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
            .press_scale(0.94)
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
            let menu = menu_table
                .into_iter()
                .map(|(label, items)| {
                    let width = menu_widths
                        .iter()
                        .find(|(title, _)| *title == label)
                        .map(|(_, width)| *width)
                        .unwrap_or(48);
                    // Explicit text content: the ButtonView wrapper
                    // would otherwise swap some labels ("Edit") for
                    // their glyph icon.
                    let button = ButtonView::new(label.clone())
                        .content(ame_kit::button_glyph(
                            View::Text(label.clone()).font_size(13),
                        ))
                        .small()
                        .secondary()
                        .tooltip(label);
                    View::context_menu(View::from(button), items).frame(Some(width), Some(28))
                })
                .collect();
            header_items.push(row(12, menu).frame(Some(menu_width), None));
        } else {
            // Narrow windows keep one overflow entry point: every
            // top-level menu becomes a submenu of the single menu.
            let submenus = menu_table
                .into_iter()
                .map(|(label, items)| ame_ui::view::ContextMenuItem::submenu(label, items))
                .collect();
            let button = ButtonView::new("•••")
                .press_scale(0.94)
                .small()
                .secondary()
                .tooltip("Menu");
            header_items.push(
                row(
                    12,
                    vec![View::context_menu(View::from(button), submenus)
                        .frame(Some(OVERFLOW_WIDTH), Some(28))],
                )
                .frame(Some(OVERFLOW_WIDTH), None),
            );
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
