

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_candidates_order_newest_first_and_keep_every_candidate() {
        let old = {
            let path = std::env::temp_dir().join("hirari-recovery-old");
            std::fs::write(&path, b"x").unwrap();
            let file = std::fs::File::options().write(true).open(&path).unwrap();
            file.set_times(
                std::fs::FileTimes::new()
                    .set_modified(std::time::SystemTime::now() - Duration::from_secs(10_000)),
            )
            .unwrap();
            drop(file);
            path
        };
        let new = {
            let path = std::env::temp_dir().join("hirari-recovery-new");
            std::fs::write(&path, b"x").unwrap();
            path
        };
        // Give the bulk files strictly older timestamps than `new` so the
        // expected order is independent of creation pace or filesystem clock
        // granularity.
        let set_mtime = |path: &std::path::Path, seconds_ago: u64| {
            let file = std::fs::File::options().write(true).open(path).unwrap();
            file.set_times(
                std::fs::FileTimes::new()
                    .set_modified(std::time::SystemTime::now() - Duration::from_secs(seconds_ago)),
            )
            .unwrap();
        };
        let many = (0..RECOVERY_PAGE_SIZE + 50).map(|index| {
            let path = std::env::temp_dir().join(format!("hirari-recovery-bulk-{index}"));
            std::fs::write(&path, b"x").unwrap();
            set_mtime(&path, 2_000 + u64::try_from(index).unwrap());
            path
        });
        let paths = std::iter::once(old.clone())
            .chain(std::iter::once(new.clone()))
            .chain(many)
            .collect::<Vec<_>>();
        let newest = prioritize_recovery_candidates(paths);
        assert_eq!(
            newest.len(),
            RECOVERY_PAGE_SIZE + 52,
            "every candidate survives ordering; the picker pages instead"
        );
        assert_eq!(newest[0], new, "newest file must surface first");
        assert_eq!(
            newest[newest.len() - 1],
            old,
            "oldest file sorts last instead of being dropped"
        );
        let _ = std::fs::remove_file(old);
        let _ = std::fs::remove_file(new);
        for index in 0..RECOVERY_PAGE_SIZE + 50 {
            let _ = std::fs::remove_file(
                std::env::temp_dir().join(format!("hirari-recovery-bulk-{index}")),
            );
        }
    }

    #[test]
    fn recovery_page_navigation_matrix() {
        let total = RECOVERY_PAGE_SIZE + 50;
        // No selection: the first page shows, OLDER reaches page two and
        // NEWER has nowhere to go (its button stays disabled).
        assert_eq!(recovery_page_range(None, total), (0, RECOVERY_PAGE_SIZE));
        assert_eq!(
            recovery_older_page_selection(None, total),
            Some(RECOVERY_PAGE_SIZE)
        );
        assert_eq!(recovery_newer_page_selection(None, total), None);
        // A selection at the end of page one keeps page one in view.
        assert_eq!(
            recovery_page_range(Some(RECOVERY_PAGE_SIZE - 1), total),
            (0, RECOVERY_PAGE_SIZE)
        );
        assert_eq!(
            recovery_newer_page_selection(Some(RECOVERY_PAGE_SIZE - 1), total),
            None
        );
        // The first selection of page two clamps the page end to the
        // total and re-enables NEWER back to the first page start.
        assert_eq!(
            recovery_page_range(Some(RECOVERY_PAGE_SIZE), total),
            (RECOVERY_PAGE_SIZE, total)
        );
        assert_eq!(
            recovery_older_page_selection(Some(RECOVERY_PAGE_SIZE), total),
            None
        );
        assert_eq!(
            recovery_newer_page_selection(Some(RECOVERY_PAGE_SIZE), total),
            Some(0)
        );
        assert_eq!(
            recovery_page_range(Some(total - 1), total),
            (RECOVERY_PAGE_SIZE, total)
        );
        // A stale index past the end (the picker's unparseable sentinel)
        // falls back to the first page instead of paging into the void.
        assert_eq!(
            recovery_page_range(Some(usize::MAX), total),
            (0, RECOVERY_PAGE_SIZE)
        );
        // Empty list: empty range and no navigation either way.
        assert_eq!(recovery_page_range(None, 0), (0, 0));
        assert_eq!(recovery_older_page_selection(None, 0), None);
        assert_eq!(recovery_newer_page_selection(None, 0), None);
        // A single page holds everything: navigation stays disabled.
        assert_eq!(recovery_page_range(Some(3), 4), (0, 4));
        assert_eq!(recovery_older_page_selection(Some(3), 4), None);
        assert_eq!(recovery_newer_page_selection(Some(3), 4), None);
    }

    #[test]
    fn recording_recovery_paging_buttons_move_the_picker_selection() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(check_recovery_paging)
            .unwrap()
            .join()
            .unwrap();
    }

    fn check_recovery_paging() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let total = RECOVERY_PAGE_SIZE + 50;
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 806,
            },
        )
        .unwrap();
        harness.set_full_bleed(true).unwrap();
        harness
            .resize(ame_ui::app::Viewport {
                width: 1240,
                height: 806,
            })
            .unwrap();
        harness.app().show_genesis.set(false);
        harness.app().workspace_screen.set("PROJECT".to_owned());
        harness.app().recovery_initial_scan.set(true);
        harness.app().recovery_candidates.set(
            (0..total)
                .map(|index| {
                    std::path::PathBuf::from(format!("/tmp/hirari-recovery-page-{index}.wav.part"))
                })
                .collect(),
        );
        harness
            .app()
            .recovery_caption
            .set(format!("{total} recordings to recover"));
        harness.refresh().unwrap();

        // OLDER selects the first candidate of the second page (its
        // global index), which is what the next paint pages in.
        let older = harness
            .find_button_by_action("recording.recovery.older")
            .expect("older paging button must paint");
        assert!(harness.click_button(older).unwrap());
        assert_eq!(
            harness.app().recovery_source.get(),
            Some(RECOVERY_PAGE_SIZE),
            "OLDER must select the second page's first recording"
        );
        harness.refresh().unwrap();

        // NEWER from page two returns the selection to the first page.
        let newer = harness
            .find_button_by_action("recording.recovery.newer")
            .expect("newer paging button must paint");
        assert!(harness.click_button(newer).unwrap());
        assert_eq!(
            harness.app().recovery_source.get(),
            Some(0),
            "NEWER must select the first page's first recording"
        );
    }

    use std::time::{Duration, Instant};

    #[test]
    fn recovery_card_collapse_predicate_matrix() {
        // Collapsed: idle, initial scan done, nothing found, and the
        // caption is either untouched-empty or the no-recordings result.
        assert!(recovery_card_collapsed(false, 0, false, true, ""));
        assert!(recovery_card_collapsed(
            false,
            0,
            false,
            true,
            "No recordings to recover"
        ));
        // Busy (scan or copy in flight) stays expanded.
        assert!(!recovery_card_collapsed(
            true,
            0,
            false,
            true,
            "No recordings to recover"
        ));
        assert!(!recovery_card_collapsed(true, 0, false, true, ""));
        // Candidates waiting to be picked stay expanded.
        assert!(!recovery_card_collapsed(
            false,
            1,
            false,
            true,
            "1 recording to recover"
        ));
        assert!(!recovery_card_collapsed(
            false,
            3,
            false,
            true,
            "3 recordings to recover"
        ));
        // A prepared import still running stays expanded.
        assert!(!recovery_card_collapsed(
            false,
            0,
            true,
            true,
            "No recordings to recover"
        ));
        // Before the initial scan has run the card must stay expanded so
        // its start-up caption remains visible.
        assert!(!recovery_card_collapsed(false, 0, false, false, ""));
        assert!(!recovery_card_collapsed(
            false,
            0,
            false,
            false,
            "No recordings to recover"
        ));
        // Informational captions stay expanded even with no candidates:
        // progress, errors and a completed recovery must not vanish.
        for caption in [
            "Looking for recordings to recover…",
            "Recovering recording…",
            "Could not search for recordings: permission denied",
            "Could not start recovery: resource busy",
            "Could not create an audio track",
            "The arrangement changed during recovery. Choose a track and retry.",
            "Recovered 256 frames at the selected position",
            "240 recordings to recover",
        ] {
            assert!(
                !recovery_card_collapsed(false, 0, false, true, caption),
                "caption {caption:?} must keep the card expanded"
            );
        }
    }

    #[test]
    fn recovery_import_timeout_predicate_matrix() {
        let started = Instant::now();
        assert!(!recovery_import_timed_out(started, started));
        assert!(!recovery_import_timed_out(
            started,
            started + Duration::from_secs(29)
        ));
        assert!(!recovery_import_timed_out(
            started,
            started + Duration::from_secs(30)
        ));
        assert!(recovery_import_timed_out(
            started,
            started + Duration::from_secs(30) + Duration::from_millis(1)
        ));
        assert!(recovery_import_timed_out(
            started,
            started + Duration::from_secs(31)
        ));
        // A `now` behind `started` saturates to zero elapsed, not a panic
        // or a spurious timeout.
        assert!(!recovery_import_timed_out(
            started + Duration::from_secs(5),
            started
        ));
    }

    #[test]
    fn recovery_poll_surfaces_scan_error_dropped_suffix_and_worker_disconnect() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(check_recovery_scan_diagnostics_and_disconnect)
            .unwrap()
            .join()
            .unwrap();
    }

    fn check_recovery_scan_diagnostics_and_disconnect() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        // Keep the first poll from auto-starting a real scan thread; the
        // messages below drive the channel directly.
        app.recovery_initial_scan.set(true);

        // Scan error: caption carries the error (plus the dropped suffix),
        // busy clears, and any partial candidates still land in the picker.
        let partial = std::env::temp_dir().join("hirari-recovery-partial.wav.part");
        app.recovery_busy.set(true);
        app.recovery_sender
            .send(RecordingRecoveryResult::ScanError {
                paths: vec![partial.clone()],
                error: "permission denied".to_owned(),
                dropped_count: 2,
            })
            .unwrap();
        app.poll_recording_recovery(&core);
        assert!(!app.recovery_busy.get());
        assert_eq!(
            app.recovery_caption.get(),
            "Could not search for recordings: permission denied \
             (2 unreadable candidate(s) skipped)"
        );
        assert_eq!(app.recovery_candidates.get(), vec![partial]);
        assert!(!recovery_card_collapsed(
            false,
            0,
            false,
            true,
            &app.recovery_caption.get()
        ));

        // Normal scan with dropped candidates: suffix on the normal caption.
        app.recovery_busy.set(true);
        app.recovery_sender
            .send(RecordingRecoveryResult::Candidates {
                paths: Vec::new(),
                dropped_count: 1,
            })
            .unwrap();
        app.poll_recording_recovery(&core);
        assert!(!app.recovery_busy.get());
        assert_eq!(
            app.recovery_caption.get(),
            "No recordings to recover (1 unreadable candidate(s) skipped)"
        );

        // Worker disconnect while busy: busy clears and the caption warns
        // instead of latching every control disabled forever.
        app.recovery_busy.set(true);
        app.recovery_caption
            .set("Looking for recordings to recover…".to_owned());
        let (sender, receiver) = std::sync::mpsc::channel();
        drop(receiver);
        app.recovery_sender = sender;
        app.poll_recording_recovery(&core);
        assert!(!app.recovery_busy.get(), "busy must clear on disconnect");
        assert_eq!(
            app.recovery_caption.get(),
            "Recovery worker stopped unexpectedly — try again"
        );
        assert!(!recovery_card_collapsed(
            false,
            0,
            false,
            true,
            &app.recovery_caption.get()
        ));

        // Idle disconnect (normal teardown) stays silent: the caption is
        // left exactly as it was.
        app.recovery_caption.set("idle caption".to_owned());
        app.poll_recording_recovery(&core);
        assert!(!app.recovery_busy.get());
        assert_eq!(app.recovery_caption.get(), "idle caption");
    }

    #[test]
    fn recording_recovery_ui_scans_and_imports_a_take() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(check_recovery)
            .unwrap()
            .join()
            .unwrap();
    }

    fn check_recovery() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        core.start_recording_capture(48_000.0, 1, 128, 0).unwrap();
        core.append_recording_preview(&[0.25; 256]).unwrap();
        core.stop_recording_preview().unwrap();
        let source = std::path::PathBuf::from(core.recording_capture_spool_path().unwrap());
        app.refresh_arrange_state(&core);

        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 806,
            },
        )
        .unwrap();
        harness.set_full_bleed(true).unwrap();
        harness
            .resize(ame_ui::app::Viewport {
                width: 1240,
                height: 806,
            })
            .unwrap();
        // The recovery scan walks machine-global directories (the system
        // temp dir and the shared Capture Spools storage root), so its
        // cost and result depend on every spool previous runs left
        // behind, not on this fixture. Measured on the shared Linux
        // builder: 55k accumulated files / 18.6k candidates, scan worker
        // 0.3s idle but 1-5s under full-suite load, which intermittently
        // exceeded the old fixed 5s wait ("worker did not report its
        // result", hirari#13) — even though this test immediately
        // replaced the scanned candidates with its own fixture anyway.
        // Cover the real filesystem scan synchronously (no deadline to
        // blow, like the core recording-workflow tests), then drive the
        // UI poll through its channel — the same injection idiom as
        // `check_recovery_scan_diagnostics_and_disconnect` — so the rest
        // of the flow (pickers, copy worker, import, undo/redo) stays
        // end-to-end without inheriting machine state.
        assert!(
            HirariCore::find_recording_recovery_candidates().contains(&source),
            "finalized take must be visible to the recovery scan"
        );
        harness.app().recovery_initial_scan.set(true);
        harness
            .app()
            .recovery_sender
            .send(RecordingRecoveryResult::Candidates {
                paths: vec![source.clone()],
                dropped_count: 0,
            })
            .unwrap();
        harness.app().poll_recording_recovery(&core);
        assert!(harness.app().recovery_candidates.get().contains(&source));
        harness.refresh().unwrap();
        if let Some(path) = std::env::var_os("HIRARI_RECOVERY_STARTUP_SHOT") {
            harness
                .render_frame_png(std::path::Path::new(&path))
                .unwrap();
        }
        let add = harness.find_button("Add audio track").unwrap();
        assert!(harness.click_button(add).unwrap());
        let target = harness.app().recovery_target.get().unwrap();
        harness.app().refresh_arrange_state(&core);
        harness.refresh().unwrap();
        if let Some(path) = std::env::var_os("HIRARI_RECOVERY_SHOT") {
            harness
                .render_frame_png(std::path::Path::new(&path))
                .unwrap();
        }
        core.set_playhead(core.beats_to_samples(4.0));
        let recover = harness
            .find_button("Recover at playhead")
            .expect("recover button");
        assert!(harness.click_button(recover).unwrap());
        core.set_playhead(core.beats_to_samples(12.0));
        // Recovery is a two-stage asynchronous operation: the copy worker
        // produces a prepared take, then `poll_recording_recovery` queues and
        // finishes that take. Waiting only for `recovery_busy` to clear can
        // observe the idle state before the caption is published, so wait for
        // the observable result and report the actual caption on timeout.
        let started = Instant::now();
        let deadline = started + Duration::from_secs(15);
        loop {
            harness.app().poll_recording_recovery(&core);
            let caption = harness.app().recovery_caption.get();
            if caption.contains("Recovered 256 frames") {
                break;
            }
            // A terminal import failure will never turn into the
            // success caption; fail fast with the evidence instead of
            // burning the whole deadline (hirari#13 diagnostics).
            assert!(
                !caption.contains("could not be imported"),
                "recovery import failed after {:?}, caption was {caption:?}",
                started.elapsed()
            );
            assert!(
                Instant::now() < deadline,
                "recovery did not report 256 frames after {:?}, caption was {caption:?}",
                started.elapsed()
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(!harness.app().show_genesis.get());
        assert_eq!(harness.app().workspace_screen.get(), "ARRANGE");
        let tracks = harness.app().tracks.get();
        let track = tracks.iter().find(|track| track.id == target).unwrap();
        assert_eq!(track.clips.len(), 1);
        assert_eq!(track.clips[0].start_beat, 4.0);
        core.undo();
        harness.app().refresh_arrange_state(&core);
        assert!(harness
            .app()
            .tracks
            .get()
            .iter()
            .find(|track| track.id == target)
            .unwrap()
            .clips
            .is_empty());
        core.redo();
        harness.app().refresh_arrange_state(&core);
        assert_eq!(
            harness
                .app()
                .tracks
                .get()
                .iter()
                .find(|track| track.id == target)
                .unwrap()
                .clips[0]
                .start_beat,
            4.0
        );
        assert!(source.exists());
        let _ = std::fs::remove_file(source.with_extension("wav.lease"));
        let _ = std::fs::remove_file(source);
    }
}
