#[cfg(test)]
mod export_markers_menu_tests {
    use super::*;

    fn invoke(app: &mut HirariAmeApp, action_id: &str) {
        app.on_event(&ame_ui::event::AmeEvent::ActionInvoked {
            target: ame_ui::view::ViewId(0),
            action_id: action_id.to_owned(),
            value: None,
        });
    }

    fn menu_has(
        table: &[(String, Vec<ame_ui::view::ContextMenuItem>)],
        menu: &str,
        id: &str,
    ) -> bool {
        table.iter().any(|(name, items)| {
            name == menu
                && items
                    .iter()
                    .any(|item| item.action_id == id || item.submenu.iter().any(|sub| sub.action_id == id))
        })
    }

    #[test]
    fn file_menu_export_markers_entry_dispatches_and_reports_dialog_conflict() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        assert!(
            menu_has(&table, "File", "export.markers"),
            "File menu must carry export.markers"
        );
        app.save_dialog_open.set(true);
        app.status.set(String::new());
        invoke(&mut app, "export.markers");
        assert_eq!(
            app.status.get(),
            "MARKERS EXPORT: ANOTHER FILE DIALOG IS OPEN"
        );
        assert!(app.pending_marker_export.borrow().is_empty());
        assert!(!app.marker_export_dialog_open.get());
    }
}
