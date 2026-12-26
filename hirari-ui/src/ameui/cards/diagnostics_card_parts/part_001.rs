
    use super::*;

    fn collect_labels(node: &ame_ui::view::ViewNode, out: &mut Vec<String>) {
        match &node.kind {
            ame_ui::view::ViewKind::Text(text) | ame_ui::view::ViewKind::Caption(text) => {
                out.push(text.clone())
            }
            ame_ui::view::ViewKind::Button { label, .. } => out.push(label.clone()),
            _ => {}
        }
        for child in &node.children {
            collect_labels(child, out);
        }
    }

    #[test]
    fn json_result_ok_parses_structured_ok() {
        assert!(json_result_ok(r#"{"ok":true,"restarted":true}"#));
        assert!(json_result_ok(r#"{"restarted":true,"ok":true}"#));
        assert!(!json_result_ok(r#"{"ok":false,"code":"no_slot"}"#));
        assert!(!json_result_ok(r#"{"code":"no_slot"}"#));
        assert!(!json_result_ok("not json"));
        assert!(!json_result_ok(""));
    }

    #[test]
    fn ara_editor_parent_result_published_requires_restarted_or_attached() {
        // Core `ok: true` shape (ara2_methods parent setter): the
        // handle is cached either way; `restarted` is the restart
        // outcome for a running worker.
        let restarted = r#"{"ok":true,"operation":"ara2_set_editor_parent","track_id":3,"plugin_index":0,"parent_handle":1234,"restarted":true}"#;
        let not_restarted = r#"{"ok":true,"operation":"ara2_set_editor_parent","track_id":3,"plugin_index":0,"parent_handle":1234,"restarted":false}"#;
        // A kicked-off restart counts as published-class (attach is
        // async; the loop's unverified tracking verifies it later).
        assert!(ara_editor_parent_result_published(restarted, false));
        assert!(ara_editor_parent_result_published(restarted, true));
        // Restart refused/failed + unattached: NOT published — the
        // running worker never rebinds under the cached parent.
        assert!(!ara_editor_parent_result_published(not_restarted, false));
        // ...unless the view is attached under the cached parent.
        assert!(ara_editor_parent_result_published(not_restarted, true));
        // Missing `restarted` reads as not restarted (conservative).
        assert!(!ara_editor_parent_result_published(r#"{"ok":true}"#, false));
        assert!(ara_editor_parent_result_published(r#"{"ok":true}"#, true));
        // Failures never count as published, attached or not.
        for failed in [
            r#"{"ok":false,"code":"ara2_editor_parent_failed","restarted":false}"#,
            r#"{"ok":false,"code":"ara2_sandbox_slot_unavailable"}"#,
            "not json",
            "",
        ] {
            assert!(!ara_editor_parent_result_published(failed, false));
            assert!(!ara_editor_parent_result_published(failed, true));
        }
    }

    #[test]
    fn ara_editor_failure_backoff_window_counts_attempt_poll() {
        // Stamped at poll 1 (attempt poll = poll #1 of the 30-poll
        // window): in backoff on the same poll and polls 2..=29,
        // retried at poll 30.
        assert!(ara_editor_failure_in_backoff(1, 1));
        for poll in 2..=29 {
            assert!(ara_editor_failure_in_backoff(1, poll), "poll {poll}");
        }
        assert!(!ara_editor_failure_in_backoff(1, 30));
        assert!(!ara_editor_failure_in_backoff(1, 31));
        // Same window at a later stamp.
        assert!(ara_editor_failure_in_backoff(100, 128));
        assert!(!ara_editor_failure_in_backoff(100, 129));
    }

    #[test]
    fn ara_editor_open_publish_loop_backs_off_failing_slot_until_retry_poll() {
        let bad = (3, 0);
        let mut failures = std::collections::HashMap::new();
        let mut unverified = std::collections::HashMap::new();
        let mut attempt_polls = Vec::new();
        for poll in 1..=30u64 {
            let attempts = std::cell::RefCell::new(Vec::new());
            let marks = std::cell::RefCell::new(Vec::new());
            run_ara_editor_open_publish_loop(
                &[bad],
                poll,
                None,
                &mut failures,
                &mut unverified,
                |_| false,
                |slot| {
                    attempts.borrow_mut().push(slot);
                    AraEditorParentOutcome::Failed
                },
                |slot| marks.borrow_mut().push(slot),
            );
            let attempts = attempts.into_inner();
            let marks = marks.into_inner();
            assert!(marks.is_empty(), "failing slot must never publish");
            if !attempts.is_empty() {
                assert_eq!(attempts, vec![bad]);
                attempt_polls.push(poll);
            }
            if (2..=29).contains(&poll) {
                assert!(attempts.is_empty(), "poll {poll} must be backed off");
            }
        }
        // Attempted at poll 1, skipped polls 2..29, retried poll 30.
        assert_eq!(attempt_polls, vec![1, 30]);
        assert_eq!(failures.get(&bad), Some(&30));
        assert!(unverified.is_empty(), "plain failures never unverified");
    }

    #[test]
    fn ara_editor_open_publish_loop_reaches_later_slots_after_failures() {
        let bad1 = (3, 0);
        let bad2 = (4, 0);
        let later = (5, 0);
        let mut failures = std::collections::HashMap::new();
        let mut unverified = std::collections::HashMap::new();

        // Poll 1: both failures are attempted (budget of 2), the
        // later slot is not reached this poll.
        let attempts = std::cell::RefCell::new(Vec::new());
        let marks = std::cell::RefCell::new(Vec::new());
        run_ara_editor_open_publish_loop(
            &[bad1, bad2, later],
            1,
            None,
            &mut failures,
            &mut unverified,
            |_| false,
            |slot| {
                attempts.borrow_mut().push(slot);
                AraEditorParentOutcome::Failed
            },
            |slot| marks.borrow_mut().push(slot),
        );
        assert_eq!(attempts.into_inner(), vec![bad1, bad2]);
        assert!(marks.into_inner().is_empty());

        // Poll 2: bad1/bad2 sit in backoff and consume no budget, so
        // the later slot is attempted (and publishes) in the SAME
        // poll instead of starving behind the two failures forever.
        let attempts = std::cell::RefCell::new(Vec::new());
        let marks = std::cell::RefCell::new(Vec::new());
        run_ara_editor_open_publish_loop(
            &[bad1, bad2, later],
            2,
            None,
            &mut failures,
            &mut unverified,
            |_| false,
            |slot| {
                attempts.borrow_mut().push(slot);
                if slot == later {
                    AraEditorParentOutcome::Published
                } else {
                    AraEditorParentOutcome::Failed
                }
            },
            |slot| marks.borrow_mut().push(slot),
        );
        assert_eq!(attempts.into_inner(), vec![later]);
        assert_eq!(marks.into_inner(), vec![later]);
        assert_eq!(failures.get(&bad1), Some(&1));
        assert_eq!(failures.get(&bad2), Some(&1));
        assert!(!failures.contains_key(&later));

        // Same-poll reach after a single failure: one failed attempt
        // does not stop the pass — the next slot is attempted at once.
        let mut failures = std::collections::HashMap::new();
        let mut unverified = std::collections::HashMap::new();
        let attempts = std::cell::RefCell::new(Vec::new());
        let marks = std::cell::RefCell::new(Vec::new());
        run_ara_editor_open_publish_loop(
            &[bad1, later],
            7,
            None,
            &mut failures,
            &mut unverified,
            |_| false,
            |slot| {
                attempts.borrow_mut().push(slot);
                if slot == later {
                    AraEditorParentOutcome::Published
                } else {
                    AraEditorParentOutcome::Failed
                }
            },
            |slot| marks.borrow_mut().push(slot),
        );
        assert_eq!(attempts.into_inner(), vec![bad1, later]);
        assert_eq!(marks.into_inner(), vec![later]);
        assert_eq!(failures.get(&bad1), Some(&7));
    }

    #[test]
    fn ara_editor_open_publish_loop_attached_and_first_slot_skips_cost_no_budget() {
        // Attached slot: marked published without any parent-set
        // attempt, its failure stamp cleared, and no budget spent —
        // the two failures after it still both get attempted.
        let attached = (3, 0);
        let bad1 = (4, 0);
        let bad2 = (5, 0);
        let bad3 = (6, 0);
        let mut failures = std::collections::HashMap::from([(attached, 9)]);
        let mut unverified = std::collections::HashMap::new();
        let attempts = std::cell::RefCell::new(Vec::new());
        let marks = std::cell::RefCell::new(Vec::new());
        run_ara_editor_open_publish_loop(
            &[attached, bad1, bad2, bad3],
            10,
            None,
            &mut failures,
            &mut unverified,
            |slot| slot == attached,
            |slot| {
                attempts.borrow_mut().push(slot);
                AraEditorParentOutcome::Failed
            },
            |slot| marks.borrow_mut().push(slot),
        );
        assert_eq!(attempts.into_inner(), vec![bad1, bad2]);
        assert_eq!(marks.into_inner(), vec![attached]);
        assert!(!failures.contains_key(&attached));
        assert_eq!(failures.get(&bad1), Some(&10));
        assert_eq!(failures.get(&bad2), Some(&10));
        assert!(!failures.contains_key(&bad3));

        // Verified legacy first-slot token: marked published
        // without an attached check or attempt, stamp cleared,
        // pass continues to the next slot in the same poll. (An
        // unverified legacy restart passes no token — see the
        // P3-2 tests below.)
        let first = (7, 0);
        let other = (8, 0);
        let mut failures = std::collections::HashMap::from([(first, 20)]);
        let mut unverified = std::collections::HashMap::from([(first, 19)]);
        let attached_checks = std::cell::RefCell::new(Vec::new());
        let attempts = std::cell::RefCell::new(Vec::new());
        let marks = std::cell::RefCell::new(Vec::new());
        run_ara_editor_open_publish_loop(
            &[first, other],
            20,
            Some(first),
            &mut failures,
            &mut unverified,
            |slot| {
                attached_checks.borrow_mut().push(slot);
                false
            },
            |slot| {
                attempts.borrow_mut().push(slot);
                AraEditorParentOutcome::Published
            },
            |slot| marks.borrow_mut().push(slot),
        );
        assert_eq!(attached_checks.into_inner(), vec![other]);
        assert_eq!(attempts.into_inner(), vec![other]);
        assert_eq!(marks.into_inner(), vec![first, other]);
        assert!(failures.is_empty());
        assert!(unverified.is_empty(), "verified token clears unverified");
    }

    #[test]
    fn ara_editor_parent_outcome_splits_restarted_unverified_from_published() {
        let restarted = r#"{"ok":true,"restarted":true}"#;
        let not_restarted = r#"{"ok":true,"restarted":false}"#;
        // Restart kicked off but not yet attached: unverified, not
        // published (round-34 P3-2) — the loop tracks and verifies.
        assert_eq!(
            ara_editor_parent_outcome(restarted, false),
            AraEditorParentOutcome::RestartedUnverified
        );
        assert_eq!(
            ara_editor_parent_outcome(restarted, true),
            AraEditorParentOutcome::Published
        );
        assert_eq!(
            ara_editor_parent_outcome(not_restarted, true),
            AraEditorParentOutcome::Published
        );
        assert_eq!(
            ara_editor_parent_outcome(not_restarted, false),
            AraEditorParentOutcome::Failed
        );
        assert_eq!(
            ara_editor_parent_outcome(r#"{"ok":true}"#, false),
            AraEditorParentOutcome::Failed
        );
        for failed in [r#"{"ok":false,"restarted":true}"#, "not json", ""] {
            assert_eq!(
                ara_editor_parent_outcome(failed, true),
                AraEditorParentOutcome::Failed,
                "failures never publish: {failed:?}"
            );
        }
    }

    #[test]
    fn ara_editor_load_generation_parses_envelope_and_sync_survives_layout_edits() {
        // Envelope parse (the mixer-link precedent, round-34 P3-1).
        assert_eq!(
            ara_editor_load_generation(r#"{"ok":true,"slots":[[3,0]],"load_generation":7}"#),
            Some(7)
        );
        assert_eq!(ara_editor_load_generation(r#"{"ok":true}"#), None);
        assert_eq!(ara_editor_load_generation("not json"), None);
        assert_eq!(
            ara_editor_load_generation(r#"{"load_generation":"7"}"#),
            None
        );

        let slot = (3, 0);
        let mut failures = AraEditorPublishFailures {
            core_key: 42,
            generation: Some(7),
            poll: 30,
            last_fail_poll: std::collections::HashMap::from([(slot, 1)]),
            unverified_restart_poll: std::collections::HashMap::from([(slot, 1)]),
        };
        // Ordinary layout edits between polls: only the layout
        // hash changed (no longer consulted), the load generation
        // stays 7 — stamps and unverified entries survive, so the
        // attempt schedule (backed off through poll 29, retry at
        // poll 30 for a poll-1 stamp) is unchanged.
        for _ in 0..5 {
            ara_editor_sync_failure_stamps(&mut failures, 42, Some(7));
            assert_eq!(failures.last_fail_poll.get(&slot), Some(&1));
            assert_eq!(failures.unverified_restart_poll.get(&slot), Some(&1));
        }
        assert!(ara_editor_failure_in_backoff(1, 29));
        assert!(!ara_editor_failure_in_backoff(1, 30));
        // An unparseable envelope (None) syncs nothing.
        ara_editor_sync_failure_stamps(&mut failures, 42, None);
        assert_eq!(failures.last_fail_poll.get(&slot), Some(&1));
        // A load bump clears both maps at once (the monotonic
        // poll counter survives); a core change clears too.
        ara_editor_sync_failure_stamps(&mut failures, 42, Some(8));
        assert!(failures.last_fail_poll.is_empty());
        assert!(failures.unverified_restart_poll.is_empty());
        assert_eq!(failures.generation, Some(8));
        assert_eq!(failures.poll, 30);
        failures.last_fail_poll.insert(slot, 40);
        ara_editor_sync_failure_stamps(&mut failures, 43, Some(8));
        assert!(failures.last_fail_poll.is_empty());
        assert_eq!(failures.core_key, 43);
    }

    #[test]
    fn ara_editor_stamps_and_published_survive_layout_edit_clear_on_load_bump() {
        let slot = (3, 0);
        let healthy = (5, 0);
        let slots = vec![slot, healthy];
        let envelope7 = r#"{"ok":true,"operation":"plugin_editor_open_slots","slots":[[3,0],[5,0]],"load_generation":7}"#;
        let envelope8 = r#"{"ok":true,"operation":"plugin_editor_open_slots","slots":[[3,0],[5,0]],"load_generation":8}"#;
        let generation7 = ara_editor_load_generation(envelope7);
        let generation8 = ara_editor_load_generation(envelope8);
        assert_eq!(generation7, Some(7));
        assert_eq!(generation8, Some(8));

        // Poll 1 attempt failed and stamped the slot; the healthy
        // slot is already published under envelope 7.
        let mut published: AraEditorOpenPublished = (
            42,
            generation7,
            envelope7.to_owned(),
            std::collections::HashSet::from([healthy]),
        );
        let mut failures = AraEditorPublishFailures {
            core_key: 42,
            generation: generation7,
            poll: 1,
            last_fail_poll: std::collections::HashMap::from([(slot, 1)]),
            unverified_restart_poll: std::collections::HashMap::new(),
        };
        // Layout edits on polls 2..=29 (load generation unchanged,
        // envelope byte-identical): neither the stamp nor the
        // published set clears, and the slot is never attempted.
        for poll in 2..=29u64 {
            ara_editor_sync_failure_stamps(&mut failures, 42, generation7);
            let pending =
                ara_editor_pending_open_slots(&mut published, 42, generation7, envelope7, &slots);
            assert_eq!(pending, vec![slot], "poll {poll}: only the slot pends");
            let attempts = std::cell::RefCell::new(Vec::new());
            run_ara_editor_open_publish_loop(
                &pending,
                poll,
                None,
                &mut failures.last_fail_poll,
                &mut failures.unverified_restart_poll,
                |_| false,
                |attempted| {
                    attempts.borrow_mut().push(attempted);
                    AraEditorParentOutcome::Failed
                },
                |marked| {
                    published.3.insert(marked);
                },
            );
            assert!(
                attempts.into_inner().is_empty(),
                "poll {poll}: layout edit must not clear the backoff"
            );
        }
        assert_eq!(failures.last_fail_poll.get(&slot), Some(&1));
        assert_eq!(published.3, std::collections::HashSet::from([healthy]));

        // Poll 30: the unchanged schedule retries the slot.
        ara_editor_sync_failure_stamps(&mut failures, 42, generation7);
        let pending =
            ara_editor_pending_open_slots(&mut published, 42, generation7, envelope7, &slots);
        let attempts = std::cell::RefCell::new(Vec::new());
        run_ara_editor_open_publish_loop(
            &pending,
            30,
            None,
            &mut failures.last_fail_poll,
            &mut failures.unverified_restart_poll,
            |_| false,
            |attempted| {
                attempts.borrow_mut().push(attempted);
                AraEditorParentOutcome::Failed
            },
            |marked| {
                published.3.insert(marked);
            },
        );
        assert_eq!(
            attempts.into_inner(),
            vec![slot],
            "poll 30 retry on schedule"
        );
        assert_eq!(failures.last_fail_poll.get(&slot), Some(&30));

        // Poll 31: a load bump (same slot list, load_generation 8)
        // clears the stamps AND the published set at once — the
        // slot is attempted immediately (not backed off to poll
        // 59) and the healthy slot pends again.
        ara_editor_sync_failure_stamps(&mut failures, 42, generation8);
        assert!(failures.last_fail_poll.is_empty(), "load clears stamps");
        let pending =
            ara_editor_pending_open_slots(&mut published, 42, generation8, envelope8, &slots);
        assert_eq!(pending, vec![slot, healthy], "load clears published set");
        let attempts = std::cell::RefCell::new(Vec::new());
        run_ara_editor_open_publish_loop(
            &pending,
            31,
            None,
            &mut failures.last_fail_poll,
            &mut failures.unverified_restart_poll,
            |_| false,
            |attempted| {
                attempts.borrow_mut().push(attempted);
                AraEditorParentOutcome::Published
            },
            |marked| {
                published.3.insert(marked);
            },
        );
        assert_eq!(attempts.into_inner(), vec![slot]);
        assert_eq!(published.3, std::collections::HashSet::from([slot]));
        let pending =
            ara_editor_pending_open_slots(&mut published, 42, generation8, envelope8, &slots);
        assert_eq!(pending, vec![healthy]);
    }

    #[test]
    fn ara_editor_restarted_never_attached_slot_retries_after_verification_window() {
        // Round-34 P3-2: restart at poll 1, never attaches.
        // Verification window polls 1..=29 (no attempt, no mark);
        // poll 30 converts to a stamped failure (still no attempt
        // that poll); backoff gates polls 31..=58; the retry
        // attempt lands at poll 59. The slot is never marked
        // published in between.
        let slot = (3, 0);
        let mut failures = std::collections::HashMap::new();
        let mut unverified = std::collections::HashMap::new();
        let mut attempt_polls = Vec::new();
        for poll in 1..=59u64 {
            let attempts = std::cell::RefCell::new(Vec::new());
            let marks = std::cell::RefCell::new(Vec::new());
            run_ara_editor_open_publish_loop(
                &[slot],
                poll,
                None,
                &mut failures,
                &mut unverified,
                |_| false,
                |attempted| {
                    attempts.borrow_mut().push(attempted);
                    AraEditorParentOutcome::RestartedUnverified
                },
                |marked| marks.borrow_mut().push(marked),
            );
            assert!(
                marks.into_inner().is_empty(),
                "poll {poll}: never-attached slot must never publish"
            );
            if !attempts.into_inner().is_empty() {
                attempt_polls.push(poll);
            }
            match poll {
                1 => assert_eq!(unverified.get(&slot), Some(&1)),
                29 => assert_eq!(unverified.get(&slot), Some(&1)),
                30 => {
                    assert!(unverified.is_empty(), "poll 30: window expired");
                    assert_eq!(failures.get(&slot), Some(&30), "poll 30: stamped");
                }
                58 => assert_eq!(failures.get(&slot), Some(&30)),
                _ => {}
            }
        }
        assert_eq!(attempt_polls, vec![1, 59]);
        assert_eq!(unverified.get(&slot), Some(&59));
        assert!(failures.is_empty(), "second kickoff clears the stamp");
    }

    #[test]
    fn ara_editor_restarted_slot_attached_later_publishes_once_without_double_restart() {
        let slot = (3, 0);
        let mut failures = std::collections::HashMap::new();
        let mut unverified = std::collections::HashMap::new();
        let mut published = std::collections::HashSet::new();
        let mut attempt_polls = Vec::new();

        // Poll 1: restart kicked off, not attached — unverified.
        run_ara_editor_open_publish_loop(
            &[slot],
            1,
            None,
            &mut failures,
            &mut unverified,
            |_| false,
            |attempted| {
                assert_eq!(attempted, slot);
                attempt_polls.push(1);
                AraEditorParentOutcome::RestartedUnverified
            },
            |marked| {
                published.insert(marked);
            },
        );
        assert!(published.is_empty(), "unverified restart must not publish");
        assert_eq!(unverified.get(&slot), Some(&1));

        // Poll 2: the async attach completed — the attached read
        // publishes the slot with NO second parent-set attempt.
        run_ara_editor_open_publish_loop(
            &[slot],
            2,
            None,
            &mut failures,
            &mut unverified,
            |_| true,
            |_| {
                attempt_polls.push(2);
                AraEditorParentOutcome::Published
            },
            |marked| {
                published.insert(marked);
            },
        );
        assert_eq!(published, std::collections::HashSet::from([slot]));
        assert!(unverified.is_empty());
        assert!(failures.is_empty());
        assert_eq!(attempt_polls, vec![1], "exactly one restart, no double");
    }

    #[test]
    fn ara_editor_unverified_legacy_first_slot_verifies_in_loop_without_token() {
        // Round-34 P3-2: the legacy first-slot restart at poll 1
        // was restarted-but-unverified, so no verified token is
        // handed over (token: None). The loop must not suppress
        // the slot: same poll it waits out the verification
        // window (no attempt/mark for the first slot) while still
        // reaching the next slot; once attached, a later poll
        // publishes it with no re-restart.
        let first = (7, 0);
        let other = (8, 0);
        let mut failures = std::collections::HashMap::new();
        let mut unverified = std::collections::HashMap::from([(first, 1u64)]);
        let attempts = std::cell::RefCell::new(Vec::new());
        let marks = std::cell::RefCell::new(Vec::new());
        run_ara_editor_open_publish_loop(
            &[first, other],
            1,
            None,
            &mut failures,
            &mut unverified,
            |_| false,
            |slot| {
                attempts.borrow_mut().push(slot);
                AraEditorParentOutcome::Published
            },
            |slot| marks.borrow_mut().push(slot),
        );
        assert_eq!(
            attempts.into_inner(),
            vec![other],
            "first slot waits for verification, next slot still reached"
        );
        assert_eq!(marks.into_inner(), vec![other]);
        assert_eq!(unverified.get(&first), Some(&1));

        // Poll 2: the legacy slot's editor attached — verified by
        // the loop's attached read, no second restart.
        let attempts = std::cell::RefCell::new(Vec::new());
        let marks = std::cell::RefCell::new(Vec::new());
        run_ara_editor_open_publish_loop(
            &[first],
            2,
            None,
            &mut failures,
            &mut unverified,
            |slot| slot == first,
            |slot| {
                attempts.borrow_mut().push(slot);
                AraEditorParentOutcome::Published
            },
            |slot| marks.borrow_mut().push(slot),
        );
        assert!(attempts.into_inner().is_empty(), "no double restart");
        assert_eq!(marks.into_inner(), vec![first]);
        assert!(unverified.is_empty());
    }

    #[test]
    fn dsp_cpu_percent_matches_core_load_semantics() {
        // 1.0 is a full audio budget (the health Fault threshold), so
        // it must read 100% — the old x25 scaling showed overload as 25%.
        assert_eq!(dsp_cpu_percent(0.0), 0.0);
        assert_eq!(dsp_cpu_percent(0.5), 50.0);
        assert_eq!(dsp_cpu_percent(0.8), 80.0);
        assert_eq!(dsp_cpu_percent(1.0), 100.0);
        assert_eq!(dsp_cpu_percent(1.25), 125.0, "overload stays audible");
        // Display clamp and garbage guards.
        assert_eq!(dsp_cpu_percent(4.0), 400.0);
        assert_eq!(dsp_cpu_percent(99.0), 400.0);
        assert_eq!(dsp_cpu_percent(-0.5), 0.0);
        assert_eq!(dsp_cpu_percent(f32::NAN), 0.0);
        assert_eq!(dsp_cpu_percent(f32::INFINITY), 0.0);
    }

    #[test]
    fn parse_plugin_editor_open_slots_reads_pairs_and_skips_garbage() {
        assert_eq!(
            parse_plugin_editor_open_slots(r#"{"ok":true,"slots":[[3,0],[7,2]]}"#),
            vec![(3, 0), (7, 2)]
        );
        assert!(parse_plugin_editor_open_slots("not json").is_empty());
        assert!(parse_plugin_editor_open_slots(r#"{"ok":true}"#).is_empty());
        assert_eq!(
            parse_plugin_editor_open_slots(r#"{"slots":[[1],[2,"x"],[4,5],"junk",[6,7,8]]}"#),
            vec![(4, 5), (6, 7)]
        );
    }

    #[test]
    fn ara_editor_close_status_distinguishes_detached_not_attached_and_failed() {
        // Live-attached editor restarted away: the only outcome
        // allowed to claim DETACHED.
        let detached = ara_editor_close_status(
            r#"{"ok":true,"detached":true,"was_attached":true,"stash_removed":true}"#,
        );
        assert!(
            detached.contains("ARA EDITOR CLOSED · DETACHED"),
            "detached close status: {detached}"
        );
        // Slot never attached but its saved open intent was cleared.
        let intent_cleared = ara_editor_close_status(
            r#"{"ok":true,"detached":false,"was_attached":false,"stash_removed":true}"#,
        );
        assert!(
            intent_cleared.contains("NOT ATTACHED · OPEN INTENT CLEARED"),
            "not-attached close status: {intent_cleared}"
        );
        assert!(
            !intent_cleared.contains("DETACHED"),
            "a non-attach must never claim detached: {intent_cleared}"
        );
        // Already closed: nothing attached, nothing stashed.
        let already = ara_editor_close_status(
            r#"{"ok":true,"detached":false,"was_attached":false,"stash_removed":false}"#,
        );
        assert!(
            already.contains("ARA EDITOR ALREADY CLOSED (NOT ATTACHED)"),
            "already-closed status: {already}"
        );
        // Failures never read as a successful close.
        for failed in [
            r#"{"ok":false,"code":"ara2_sandbox_slot_unavailable"}"#,
            r#"{"ok":false,"code":"ara2_editor_close_restart_failed","detached":false}"#,
            "not json",
            "",
        ] {
            let status = ara_editor_close_status(failed);
            assert!(
                status.contains("ARA EDITOR CLOSE FAILED"),
                "failed close must read FAILED for {failed:?}: {status}"
            );
        }
        // Round-31 P2-2: a restart failure rolled back in full kept
        // the editor open (close prevented) — the status must say
        // so, not just dump FAILED + raw JSON.
        let prevented = ara_editor_close_status(
            r#"{"ok":false,"code":"ara2_editor_close_restart_failed","detached":false,"close_preserved":true,"parent_restored":true,"stash_restored":true}"#,
        );
        assert!(
            prevented.contains("CLOSE PREVENTED · EDITOR KEPT OPEN"),
            "preserved close status: {prevented}"
        );
        // Round-36 Trigger B: intent preserved but the failed
        // restart killed the worker — offline, not "kept open".
        let offline = ara_editor_close_status(
            r#"{"ok":false,"code":"ara2_editor_close_restart_failed","detached":false,"close_preserved":true,"parent_restored":true,"stash_restored":true,"editor_live":false}"#,
        );
        assert!(
            offline.contains("CLOSE PREVENTED · EDITOR OFFLINE"),
            "offline rollback status: {offline}"
        );
        assert!(
            !offline.contains("EDITOR KEPT OPEN"),
            "a dead editor must not claim kept-open: {offline}"
        );
        assert!(
            !prevented.contains("DETACHED"),
            "a prevented close must never claim detached: {prevented}"
        );
        // Restart failed and the parent rollback was incomplete:
        // intent kept, but the failure is named, not hidden.
        let partial = ara_editor_close_status(
            r#"{"ok":false,"code":"ara2_editor_close_restart_failed","detached":false,"close_preserved":false,"parent_restored":false}"#,
        );
        assert!(
            partial.contains("RESTART FAILED · ROLLBACK INCOMPLETE"),
            "partial rollback status: {partial}"
        );
        assert!(
            !partial.contains("CLOSE PREVENTED"),
            "an incomplete rollback must not claim prevented: {partial}"
        );
    }
