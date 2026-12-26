

    #[test]
    fn ara_editor_close_partial_rollback_reoffers_slot_exactly_once() {
        let slot = (3, 0);
        let healthy = (5, 0);
        let slots = vec![slot, healthy];
        let envelope = r#"{"ok":true,"operation":"plugin_editor_open_slots","slots":[[3,0],[5,0]],"load_generation":7}"#;
        // Synthetic partial-rollback verdict (Core post-376 shape):
        // detach restart failed, stash restored, parent offer left
        // cleared at 0 (`parent_restored: false`).
        let partial = r#"{"ok":false,"code":"ara2_editor_close_restart_failed","operation":"ara2_close_editor","track_id":3,"plugin_index":0,"parent_handle":0,"was_attached":true,"detached":false,"restarted":false,"stash_removed":false,"stash_restored":true,"parent_restored":false,"close_preserved":false}"#;
        assert_eq!(ara_editor_close_partial_rollback_slot(partial), Some(slot));

        // Pre-close: both slots already marked published under this
        // envelope. The rollback restores the stash, so the next
        // poll reads the byte-identical envelope with unchanged
        // (core, generation) keys — without invalidation the slot
        // would never pend again.
        let mut published: AraEditorOpenPublished = (
            42,
            Some(7),
            envelope.to_owned(),
            std::collections::HashSet::from([slot, healthy]),
        );
        assert!(
            ara_editor_pending_open_slots(&mut published, 42, Some(7), envelope, &slots).is_empty(),
            "both slots start published under the pre-close envelope"
        );
        assert_eq!(
            ara_editor_apply_close_partial_rollback(&mut published, partial),
            Some(slot)
        );
        // Only the rolled-back slot drops out; the healthy slot
        // stays published and untouched.
        assert_eq!(
            published.3,
            std::collections::HashSet::from([healthy]),
            "partial rollback must drop only its own slot"
        );

        // Next publish pass: exactly the rolled-back slot pends, and
        // one successful re-offer attempt marks it published again —
        // no second attempt, no attempt for the healthy slot.
        let pending = ara_editor_pending_open_slots(&mut published, 42, Some(7), envelope, &slots);
        assert_eq!(pending, vec![slot]);
        let mut failures = std::collections::HashMap::new();
        let mut unverified = std::collections::HashMap::new();
        let attempts = std::cell::RefCell::new(Vec::new());
        run_ara_editor_open_publish_loop(
            &pending,
            10,
            None,
            &mut failures,
            &mut unverified,
            |_| false,
            |attempted| {
                attempts.borrow_mut().push(attempted);
                AraEditorParentOutcome::Published
            },
            |marked| {
                published.3.insert(marked);
            },
        );
        assert_eq!(attempts.into_inner(), vec![slot], "exactly one re-offer");
        assert!(failures.is_empty(), "successful re-offer stamps nothing");
        assert!(
            ara_editor_pending_open_slots(&mut published, 42, Some(7), envelope, &slots).is_empty(),
            "re-offered slot is published again under the same envelope"
        );
    }

    #[test]
    fn ara_editor_close_partial_rollback_failed_reoffer_respects_backoff() {
        let slot = (3, 0);
        let healthy = (5, 0);
        let slots = vec![slot, healthy];
        let envelope = r#"{"ok":true,"operation":"plugin_editor_open_slots","slots":[[3,0],[5,0]],"load_generation":7}"#;
        let partial = r#"{"ok":false,"code":"ara2_editor_close_restart_failed","operation":"ara2_close_editor","track_id":3,"plugin_index":0,"parent_handle":0,"was_attached":true,"detached":false,"restarted":false,"stash_removed":false,"stash_restored":true,"parent_restored":false,"close_preserved":false}"#;
        let mut published: AraEditorOpenPublished = (
            42,
            Some(7),
            envelope.to_owned(),
            std::collections::HashSet::from([slot, healthy]),
        );
        assert_eq!(
            ara_editor_apply_close_partial_rollback(&mut published, partial),
            Some(slot)
        );
        // A failure stamp from before the close (poll 1: in backoff
        // through poll 29, retry at poll 30) survives the
        // invalidation — drops from the published set never clear
        // stamps, so the re-offer is still backoff-gated.
        let mut failures = std::collections::HashMap::from([(slot, 1u64)]);
        let mut unverified = std::collections::HashMap::new();
        let mut attempt_polls = Vec::new();
        for poll in 5..=59u64 {
            // Each poll re-derives pendency from the (unchanged)
            // envelope, exactly like `publish_ara_editor_parent`.
            let pending =
                ara_editor_pending_open_slots(&mut published, 42, Some(7), envelope, &slots);
            assert_eq!(pending, vec![slot], "poll {poll}: only the slot pends");
            let attempts = std::cell::RefCell::new(Vec::new());
            run_ara_editor_open_publish_loop(
                &pending,
                poll,
                None,
                &mut failures,
                &mut unverified,
                |_| false,
                |attempted| {
                    attempts.borrow_mut().push(attempted);
                    AraEditorParentOutcome::Failed
                },
                |marked| {
                    published.3.insert(marked);
                },
            );
            let attempts = attempts.into_inner();
            if !attempts.is_empty() {
                assert_eq!(
                    attempts,
                    vec![slot],
                    "poll {poll}: only the slot is attempted"
                );
                attempt_polls.push(poll);
            }
        }
        // Pre-close stamp gates polls 5..=29; the retry at poll 30
        // fails and re-stamps, gating polls 31..=58; next retry at
        // poll 59. No retry storm, and the healthy slot (never
        // pending, still published) is never attempted.
        assert_eq!(attempt_polls, vec![30, 59]);
        assert_eq!(failures.get(&slot), Some(&59));
        assert_eq!(published.3, std::collections::HashSet::from([healthy]));
    }

    #[test]
    fn ara_editor_close_other_verdicts_leave_published_set_untouched() {
        let slot = (3, 0);
        let healthy = (5, 0);
        let slots = vec![slot, healthy];
        let envelope = r#"{"ok":true,"operation":"plugin_editor_open_slots","slots":[[3,0],[5,0]],"load_generation":7}"#;
        let untouched = [
            // Full rollback: offer restored to the previous handle —
            // byte-identical behavior (attached-skip covers it).
            r#"{"ok":false,"code":"ara2_editor_close_restart_failed","operation":"ara2_close_editor","track_id":3,"plugin_index":0,"parent_handle":1234,"was_attached":true,"detached":false,"restarted":false,"stash_removed":false,"stash_restored":true,"parent_restored":true,"close_preserved":true}"#,
            // Setter failure before any mutation (no parent_restored).
            r#"{"ok":false,"code":"ara2_editor_parent_failed","operation":"ara2_close_editor","track_id":3,"plugin_index":0,"parent_handle":0,"was_attached":true,"detached":false,"restarted":false,"stash_removed":false,"close_preserved":true}"#,
            // Successful closes (detached and not-attached alike).
            r#"{"ok":true,"operation":"ara2_close_editor","track_id":3,"plugin_index":0,"parent_handle":0,"was_attached":true,"detached":true,"restarted":true,"stash_removed":true,"close_preserved":false}"#,
            r#"{"ok":true,"operation":"ara2_close_editor","track_id":3,"plugin_index":0,"parent_handle":0,"was_attached":false,"detached":false,"restarted":false,"stash_removed":true,"close_preserved":false}"#,
            // Partial shape but the stash was NOT restored: the slot
            // is not in the stash, so there is nothing to re-offer.
            r#"{"ok":false,"code":"ara2_editor_close_restart_failed","track_id":3,"plugin_index":0,"stash_restored":false,"parent_restored":false,"close_preserved":false}"#,
            // Partial shape but `parent_restored` missing.
            r#"{"ok":false,"code":"ara2_editor_close_restart_failed","track_id":3,"plugin_index":0,"stash_restored":true,"close_preserved":false}"#,
            // Partial shape but slot ids missing: never guess a slot.
            r#"{"ok":false,"code":"ara2_editor_close_restart_failed","stash_restored":true,"parent_restored":false,"close_preserved":false}"#,
            "not json",
            "",
        ];
        for result in untouched {
            let mut published: AraEditorOpenPublished = (
                42,
                Some(7),
                envelope.to_owned(),
                std::collections::HashSet::from([slot, healthy]),
            );
            assert_eq!(
                ara_editor_apply_close_partial_rollback(&mut published, result),
                None,
                "verdict must not invalidate: {result}"
            );
            assert_eq!(
                published.3,
                std::collections::HashSet::from([slot, healthy]),
                "published set untouched: {result}"
            );
            assert!(
                ara_editor_pending_open_slots(&mut published, 42, Some(7), envelope, &slots)
                    .is_empty(),
                "nothing pends after a non-partial verdict: {result}"
            );
        }
    }

    #[test]
    fn ara_editor_invalidate_published_after_close_drops_only_partial_slot() {
        // The exact thread-local entry point the ARA CLOSE button
        // calls: partial verdict drops only its slot, a full
        // rollback through the same entry point changes nothing.
        let slot = (3, 0);
        let healthy = (5, 0);
        let partial = r#"{"ok":false,"code":"ara2_editor_close_restart_failed","operation":"ara2_close_editor","track_id":3,"plugin_index":0,"parent_handle":0,"was_attached":true,"detached":false,"restarted":false,"stash_removed":false,"stash_restored":true,"parent_restored":false,"close_preserved":false}"#;
        let full = r#"{"ok":false,"code":"ara2_editor_close_restart_failed","operation":"ara2_close_editor","track_id":3,"plugin_index":0,"parent_handle":1234,"was_attached":true,"detached":false,"restarted":false,"stash_removed":false,"stash_restored":true,"parent_restored":true,"close_preserved":true}"#;
        ARA_EDITOR_OPEN_PUBLISHED.with(|published| {
            *published.borrow_mut() = (
                42,
                Some(7),
                "envelope".to_owned(),
                std::collections::HashSet::from([slot, healthy]),
            );
        });
        assert_eq!(
            ara_editor_invalidate_published_after_close(partial),
            Some(slot)
        );
        ARA_EDITOR_OPEN_PUBLISHED.with(|published| {
            assert_eq!(
                published.borrow().3,
                std::collections::HashSet::from([healthy]),
                "only the partial-rollback slot drops out"
            );
        });
        assert_eq!(ara_editor_invalidate_published_after_close(full), None);
        ARA_EDITOR_OPEN_PUBLISHED.with(|published| {
            assert_eq!(
                published.borrow().3,
                std::collections::HashSet::from([healthy]),
                "full rollback leaves the set untouched"
            );
            // Reset so this thread's set cannot leak into a later
            // test that reuses the thread.
            *published.borrow_mut() = (0, None, String::new(), std::collections::HashSet::new());
        });
    }

    #[test]
    fn diagnostics_card_shows_ara_editor_parent_row() {
        let context = ame_ui::app::StateContext::default();
        let mut app = crate::ameui::create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_diagnostics.set(true);
        let viewport = ame_ui::app::Viewport {
            width: 1240,
            height: 806,
        };
        let harness =
            ame_ui::testing::UiTestHarness::new(app, viewport).expect("harness must build");
        let tree = harness.tree();
        let mut texts = Vec::new();
        collect_labels(&tree.root, &mut texts);
        assert!(
            texts.iter().any(|text| text.contains("ARA EDITOR")),
            "editor lifecycle row missing from diagnostics card: {texts:?}"
        );
        assert!(
            texts.iter().any(|text| text == "ARA PARENT"),
            "editor parent button missing from diagnostics card: {texts:?}"
        );
        assert!(
            texts.iter().any(|text| text == "ARA CLOSE"),
            "editor close button missing from diagnostics card: {texts:?}"
        );
        // The editor row surfaces the resize-dirty flag, and the ACK
        // affordance stays hidden while no resize request is
        // outstanding (headless: no worker, dirty reads false).
        assert!(
            texts
                .iter()
                .any(|text| text.contains("ARA EDITOR") && text.contains("dirty false")),
            "editor row must surface the resize-dirty state: {texts:?}"
        );
        assert!(
            !texts.iter().any(|text| text == "ACK RESIZE"),
            "ACK RESIZE must stay hidden while not dirty: {texts:?}"
        );
    }
