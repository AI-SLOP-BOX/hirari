//! Unsaved-changes close guard.
//!
//! Before this module the window's close button and the native close
//! request both ended the event loop immediately, silently discarding every
//! unsaved edit. A commercial DAW must treat unsaved user work as the
//! precious thing it is: the guard compares the engine's project generation
//! against the generation captured at the last durable save (manual save,
//! autosave, open, new project) and, when they differ, shows a confirm
//! overlay with explicit save / discard / cancel choices instead of exiting.

use crate::ameui::*;

impl HirariAmeApp {
    /// Captures the engine's project generation as "everything the user can
    /// currently see is durably stored". Called after every save (manual or
    /// autosave), open, and new-project reset.
    pub(in crate::ameui) fn mark_project_clean(&self) {
        if let Some(core) = self.core.as_ref() {
            self.dirty_baseline.set(core.project_generation());
        }
    }

    /// True when the visible project state differs from the last durable
    /// save. Layout-generation based: piano-roll authoring state that lives
    /// only in the UI sidecar is covered by the 5-minute autosave, whose
    /// success also marks the project clean.
    pub(in crate::ameui) fn project_dirty(&self) -> bool {
        self.core
            .as_ref()
            .is_some_and(|core| core.project_generation() != self.dirty_baseline.get())
    }

    /// Central close request from the title bar button or the native window
    /// close. Clean projects exit immediately; dirty projects raise the
    /// confirm overlay instead.
    pub(in crate::ameui) fn request_close(&self) {
        if self.project_dirty() {
            if !self.close_confirm.get() {
                self.close_confirm.set(true);
                self.status
                    .set("UNSAVED CHANGES — SAVE / DISCARD / CANCEL".to_owned());
                log::warn!("close requested with unsaved changes; confirm overlay raised");
            }
            return;
        }
        self.exit_requested.set(true);
    }

    /// Confirm overlay: save then exit. With a known project path this is a
    /// plain manual save; without one the data lands in the session autosave
    /// slot, which recovery can restore — no work is silently lost either way.
    pub(in crate::ameui) fn confirm_close_save(&self) {
        let Some(core) = self.core.as_ref() else {
            self.exit_requested.set(true);
            return;
        };
        let saved = match self.project_path.borrow().clone() {
            Some(path) => core.save_project(&path),
            None => core.save_project(&crate::diagnostics::autosave_path().to_string_lossy()),
        };
        if saved {
            self.mark_project_clean();
            self.exit_requested.set(true);
        } else {
            self.close_confirm.set(false);
            self.status
                .set("SAVE FAILED — CLOSE CANCELLED, WORK KEPT".to_owned());
            log::error!("close-with-save failed; the project was kept open");
        }
    }

    pub(in crate::ameui) fn confirm_close_discard(&self) {
        self.close_confirm.set(false);
        self.exit_requested.set(true);
        log::warn!("user discarded unsaved changes at close");
    }

    pub(in crate::ameui) fn confirm_close_cancel(&self) {
        self.close_confirm.set(false);
        self.status.set("CLOSE CANCELLED".to_owned());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_app() -> HirariAmeApp {
        let context = ame_ui::app::StateContext::default();
        create_app(&context, None, None)
    }

    #[test]
    fn a_mutated_project_guards_close_until_saved() {
        let app = test_app();
        let Some(core) = app.core.as_ref() else {
            panic!("headless core must initialize for this test");
        };
        assert!(!app.project_dirty(), "a fresh project starts clean");
        // Any layout mutation diverges the generation from the baseline.
        core.add_track(0);
        assert!(app.project_dirty(), "a layout mutation must count as dirty");

        // A durable save re-syncs the baseline and the close exits directly.
        let path = std::env::temp_dir()
            .join(format!("hirari-close-guard-{}.hirari", std::process::id()));
        assert!(core.save_project(path.to_str().unwrap()), "offline save must succeed");
        app.mark_project_clean();
        assert!(!app.project_dirty());
        app.request_close();
        assert!(
            !app.close_confirm.get() && app.exit_requested.get(),
            "a clean project must exit without the confirm overlay"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_dirty_project_raises_the_confirm_overlay_and_cancel_keeps_the_app() {
        let app = test_app();
        let Some(core) = app.core.as_ref() else {
            panic!("headless core must initialize for this test");
        };
        core.add_track(0);
        app.request_close();
        assert!(
            app.close_confirm.get() && !app.exit_requested.get(),
            "a dirty close must veto and raise the overlay"
        );
        app.confirm_close_cancel();
        assert!(!app.close_confirm.get() && !app.exit_requested.get());
    }

    #[test]
    fn discard_confirms_the_exit_without_saving() {
        let app = test_app();
        let Some(core) = app.core.as_ref() else {
            panic!("headless core must initialize for this test");
        };
        core.add_track(0);
        app.request_close();
        app.confirm_close_discard();
        assert!(app.exit_requested.get() && !app.close_confirm.get());
    }

    #[test]
    fn overlay_buttons_route_through_action_invoked_events() {
        let mut app = test_app();
        let Some(core) = app.core.as_ref() else {
            panic!("headless core must initialize for this test");
        };
        // The overlay buttons carry only action ids; the single close-guard
        // implementations must fire through on_event — not view-layer
        // closures — so this pins the exact event contract the runtime uses.
        let invoked = |action_id: &str| ame_ui::event::AmeEvent::ActionInvoked {
            target: ame_ui::view::ViewId(0),
            action_id: action_id.to_owned(),
            value: None,
        };

        // CANCEL keeps the app open and clears the overlay.
        core.add_track(0);
        app.request_close();
        app.on_event(&invoked("close.cancel"));
        assert!(!app.close_confirm.get() && !app.exit_requested.get());

        // DISCARD exits without saving.
        app.request_close();
        app.on_event(&invoked("close.discard"));
        assert!(app.exit_requested.get() && !app.close_confirm.get());
    }
}
