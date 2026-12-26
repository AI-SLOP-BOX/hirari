

#[cfg(test)]
mod tests {
    use super::*;

    fn clip_ref(
        path: &str,
        track_id: u32,
        track_name: &str,
        clip_id: i32,
        exists: bool,
    ) -> PoolClipRef {
        PoolClipRef {
            path: path.to_owned(),
            track_id,
            track_name: track_name.to_owned(),
            clip_id,
            exists,
        }
    }

    fn write_constant_wav(path: &std::path::Path, frames: u32) {
        let mut wav = Vec::with_capacity(44 + frames as usize * 2);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + frames * 2).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&48_000u32.to_le_bytes());
        wav.extend_from_slice(&96_000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(frames * 2).to_le_bytes());
        for _ in 0..frames {
            wav.extend_from_slice(&256i16.to_le_bytes());
        }
        std::fs::write(path, &wav).expect("fixture wav must be writable");
    }

    fn fixture_dir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hirari-media-pool-card-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        ));
        std::fs::create_dir_all(&dir).expect("pool fixture dir");
        dir
    }

    #[test]
    fn aggregation_groups_uses_tracks_missing_and_orphans() {
        let dir = fixture_dir();
        let shared = dir.join("shared.wav");
        let orphan = dir.join("orphan.wav");
        write_constant_wav(&shared, 4800);
        std::fs::write(&orphan, b"unused").expect("orphan fixture");
        let shared_text = shared.to_string_lossy().into_owned();
        let orphan_text = orphan.to_string_lossy().into_owned();
        let missing_text = dir.join("gone.wav").to_string_lossy().into_owned();

        // Fabricated clips: the shared file backs two clips on two
        // tracks; the missing file's existence comes from the real
        // filesystem (temp files above).
        let clips = vec![
            clip_ref(&shared_text, 1, "Drums", 10, shared.exists()),
            clip_ref(&shared_text, 2, "Bass", 20, shared.exists()),
            clip_ref(&shared_text, 1, "Drums", 11, shared.exists()),
            clip_ref(&missing_text, 1, "Drums", 12, false),
        ];
        let project_files = vec![shared_text.clone(), orphan_text.clone()];
        let (rows, orphans) = aggregate_media_pool(&clips, &project_files, &dir.to_string_lossy());

        assert_eq!(rows.len(), 2, "two distinct source paths: {rows:?}");
        let shared_row = rows
            .iter()
            .find(|row| row.path == shared_text)
            .expect("shared row");
        assert_eq!(shared_row.uses, 3);
        assert_eq!(
            shared_row.track_names,
            vec!["Drums".to_owned(), "Bass".to_owned()]
        );
        assert!(!shared_row.missing);
        assert_eq!(
            (shared_row.first_track_id, shared_row.first_clip_id),
            (1, 10)
        );
        let missing_row = rows
            .iter()
            .find(|row| row.path == missing_text)
            .expect("missing row");
        assert_eq!(missing_row.uses, 1);
        assert!(missing_row.missing, "deleted source must badge MISSING");
        assert_eq!(
            orphans,
            vec![orphan_text],
            "only the unreferenced file is an orphan"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn aggregation_resolves_relative_clip_paths_against_project_dir() {
        let clips = vec![clip_ref("audio/take.wav", 1, "Keys", 3, true)];
        let project_files = vec![
            "/proj/audio/take.wav".to_owned(),
            "/proj/audio/unused.wav".to_owned(),
            "/proj/audio/../audio/take.wav".to_owned(),
        ];
        let (_rows, orphans) = aggregate_media_pool(&clips, &project_files, "/proj");
        assert_eq!(
            orphans,
            vec!["/proj/audio/unused.wav".to_owned()],
            "relative clip paths and .. segments must resolve to the used file"
        );
    }

    #[test]
    fn parse_media_pool_rejects_unavailable_documents() {
        assert_eq!(
            parse_media_pool("{\"ok\":false,\"code\":\"engine_unavailable\"}"),
            None
        );
        assert_eq!(parse_media_pool("not json"), None);
        let parsed = parse_media_pool(
            "{\"ok\":true,\"project_dir\":\"/p\",\"clips\":[{\"path\":\"a.wav\",\"track_id\":1,\"track_name\":\"T\",\"clip_id\":2,\"exists\":true}],\"project_files\":[\"/p/a.wav\"]}",
        )
        .expect("ok document parses");
        assert_eq!(parsed.clips.len(), 1);
        assert_eq!(parsed.clips[0].track_name, "T");
        assert_eq!(parsed.project_files, vec!["/p/a.wav".to_owned()]);
    }

    #[test]
    fn pool_rows_select_first_clip_and_orphan_click_reveals_path() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let dir = fixture_dir();
                let shared = dir.join("shared.wav");
                let missing = dir.join("gone.wav");
                let orphan = dir.join("orphan.wav");
                write_constant_wav(&shared, 4800);
                write_constant_wav(&missing, 4800);
                std::fs::write(&orphan, b"unused").expect("orphan fixture");

                let track_a = core.add_audio_track();
                let track_b = core.add_audio_track();
                assert_ne!(track_a, 0);
                assert_ne!(track_b, 0);
                assert!(core.add_region(track_a, &shared.to_string_lossy(), 0.0));
                assert!(core.add_region(track_b, &shared.to_string_lossy(), 0.0));
                assert!(core.add_region(track_a, &missing.to_string_lossy(), 4.0));
                std::fs::remove_file(&missing).expect("missing fixture removal");
                *app.project_path.borrow_mut() =
                    Some(dir.join("session.hirari").to_string_lossy().into_owned());

                // Expectations come from the same core snapshot the card
                // paints, so the assertions pin the card's wiring rather
                // than re-deriving the aggregation here (the pure tests
                // above pin the aggregation itself).
                let snapshot =
                    parse_media_pool(&core.media_pool_diagnostic_json(&dir.to_string_lossy()))
                        .expect("seeded pool snapshot must parse");
                let (rows, orphans) = aggregate_media_pool(
                    &snapshot.clips,
                    &snapshot.project_files,
                    &snapshot.project_dir,
                );
                let shared_row = rows
                    .iter()
                    .find(|row| row.path.ends_with("shared.wav"))
                    .expect("shared pool row");
                assert_eq!(shared_row.uses, 2);
                assert!(!shared_row.missing);
                let missing_row = rows
                    .iter()
                    .find(|row| row.path.ends_with("gone.wav"))
                    .expect("missing pool row");
                assert!(missing_row.missing);
                assert_eq!(orphans.len(), 1);
                assert!(orphans[0].ends_with("orphan.wav"));

                app.workspace_screen.set("PROJECT".to_owned());
                app.show_genesis.set(false);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        // The PROJECT page stacks several cards above
                        // this one; tall enough that its rows paint.
                        height: 4000,
                    },
                )
                .unwrap();

                // Row click selects the file's first clip and its track.
                let shared_button = harness
                    .find_button_by_action(&format!(
                        "pool.select.{}.{}",
                        shared_row.first_track_id, shared_row.first_clip_id
                    ))
                    .expect("shared pool row must paint as a select button");
                let _ = harness.click_button(shared_button);
                assert_eq!(
                    harness.app().selected_clip.get(),
                    Some((shared_row.first_track_id, shared_row.first_clip_id)),
                    "row click must set selected_clip to the file's first clip"
                );
                assert_eq!(harness.app().piano_track.get(), shared_row.first_track_id);

                // The missing file's row paints too (its MISSING badge
                // is pinned by the aggregation assertions above).
                let _ = harness.refresh();
                let missing_button = harness
                    .find_button_by_action(&format!(
                        "pool.select.{}.{}",
                        missing_row.first_track_id, missing_row.first_clip_id
                    ))
                    .expect("missing pool row must paint as a select button");
                let _ = harness.click_button(missing_button);
                assert_eq!(
                    harness.app().selected_clip.get(),
                    Some((missing_row.first_track_id, missing_row.first_clip_id))
                );

                // Orphan click reveals the path text only.
                let _ = harness.refresh();
                let orphan_button = harness
                    .find_button_by_action("pool.orphan.0")
                    .expect("orphan row must paint as a reveal button");
                let _ = harness.click_button(orphan_button);
                let feedback = harness.app().transport_feedback.get();
                assert!(
                    feedback
                        .as_deref()
                        .is_some_and(|text| text.contains("orphan.wav")),
                    "orphan click must reveal its path, got {feedback:?}"
                );

                let _ = std::fs::remove_dir_all(&dir);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn pool_page_navigation_matrix() {
        let total = 2 * POOL_VISIBLE_ROWS + 3;
        // First page by default: NEXT reaches page two, PREVIOUS
        // stays disabled.
        assert_eq!(
            pool_page_range(0, total, POOL_VISIBLE_ROWS),
            (0, POOL_VISIBLE_ROWS)
        );
        assert_eq!(
            pool_next_page_start(0, total, POOL_VISIBLE_ROWS),
            Some(POOL_VISIBLE_ROWS)
        );
        assert_eq!(pool_previous_page_start(0, total, POOL_VISIBLE_ROWS), None);
        // An unaligned stored start aligns down to its page.
        assert_eq!(
            pool_page_range(POOL_VISIBLE_ROWS + 2, total, POOL_VISIBLE_ROWS),
            (POOL_VISIBLE_ROWS, 2 * POOL_VISIBLE_ROWS)
        );
        // The last page clamps its end to the total and PREVIOUS
        // re-enables back to the previous page start.
        let last = 2 * POOL_VISIBLE_ROWS;
        assert_eq!(
            pool_page_range(last, total, POOL_VISIBLE_ROWS),
            (last, total)
        );
        assert_eq!(pool_next_page_start(last, total, POOL_VISIBLE_ROWS), None);
        assert_eq!(
            pool_previous_page_start(last, total, POOL_VISIBLE_ROWS),
            Some(POOL_VISIBLE_ROWS)
        );
        // A stale start past the end falls back to the last page
        // instead of paging into the void.
        assert_eq!(
            pool_page_range(usize::MAX, total, POOL_VISIBLE_ROWS),
            (last, total)
        );
        assert_eq!(
            pool_page_range(total, total, POOL_VISIBLE_ROWS),
            (last, total)
        );
        // Empty listing: empty range and no navigation either way.
        assert_eq!(pool_page_range(0, 0, POOL_VISIBLE_ROWS), (0, 0));
        assert_eq!(pool_next_page_start(0, 0, POOL_VISIBLE_ROWS), None);
        assert_eq!(pool_previous_page_start(0, 0, POOL_VISIBLE_ROWS), None);
        // A single page holds everything: navigation stays disabled.
        assert_eq!(pool_page_range(0, 3, POOL_VISIBLE_ROWS), (0, 3));
        assert_eq!(pool_next_page_start(0, 3, POOL_VISIBLE_ROWS), None);
        assert_eq!(pool_previous_page_start(0, 3, POOL_VISIBLE_ROWS), None);
        // The orphan listing pages at its own (smaller) slot count
        // through the same helpers.
        let orphan_total = 2 * ORPHAN_VISIBLE_ROWS + 1;
        assert_eq!(
            pool_page_range(0, orphan_total, ORPHAN_VISIBLE_ROWS),
            (0, ORPHAN_VISIBLE_ROWS)
        );
        assert_eq!(
            pool_next_page_start(0, orphan_total, ORPHAN_VISIBLE_ROWS),
            Some(ORPHAN_VISIBLE_ROWS)
        );
        assert_eq!(
            pool_page_range(orphan_total, orphan_total, ORPHAN_VISIBLE_ROWS),
            (2 * ORPHAN_VISIBLE_ROWS, orphan_total)
        );
        assert_eq!(
            pool_previous_page_start(2 * ORPHAN_VISIBLE_ROWS, orphan_total, ORPHAN_VISIBLE_ROWS),
            Some(ORPHAN_VISIBLE_ROWS)
        );
        // A zero page size never divides or navigates.
        assert_eq!(pool_page_range(0, 5, 0), (0, 0));
        assert_eq!(pool_next_page_start(0, 5, 0), None);
        assert_eq!(pool_previous_page_start(0, 5, 0), None);
    }

    #[test]
    fn pool_footer_names_page_ranges_only_when_a_listing_overflows() {
        assert_eq!(
            pool_footer_text(false, false, 0, 0, 0, 0, 0, 0),
            "Media pool unavailable — engine not ready."
        );
        assert_eq!(
            pool_footer_text(true, false, 0, 0, 0, 0, 0, 0),
            "Open a project to scan its folder for orphans."
        );
        // Both listings fit on one page: the footer is the standing
        // hint alone, exactly as before paging.
        assert_eq!(
            pool_footer_text(true, true, 3, 0, 3, 2, 0, 2),
            "Click a file to select its first clip."
        );
        // Files overflow: the footer names the painted range.
        let file_total = POOL_VISIBLE_ROWS + 1;
        let (file_start, file_end) = pool_page_range(0, file_total, POOL_VISIBLE_ROWS);
        let footer = pool_footer_text(true, true, file_total, file_start, file_end, 1, 0, 1);
        assert!(
            footer.contains(&format!("Showing files 1–{file_end} of {file_total} · ")),
            "{footer}"
        );
        assert!(
            footer.ends_with("Click a file to select its first clip."),
            "{footer}"
        );
        // Orphans overflow onto a later page: both segments name
        // their own ranges.
        let orphan_total = 2 * ORPHAN_VISIBLE_ROWS + 1;
        let (orphan_start, orphan_end) =
            pool_page_range(ORPHAN_VISIBLE_ROWS, orphan_total, ORPHAN_VISIBLE_ROWS);
        let footer = pool_footer_text(
            true,
            true,
            file_total,
            file_start,
            file_end,
            orphan_total,
            orphan_start,
            orphan_end,
        );
        assert!(
            footer.contains(&format!(
                "Showing orphans {}–{orphan_end} of {orphan_total} · ",
                orphan_start + 1
            )),
            "{footer}"
        );
    }

    #[test]
    fn collect_outcome_parses_counts_and_names_missing() {
        let outcome = parse_collect_media(
            "{\"ok\":true,\"referenced\":3,\"copied\":1,\"already_collected\":1,\"missing_count\":1,\"missing\":[\"/elsewhere/gone.wav\"],\"saved\":true}",
        )
        .expect("ok collect document parses");
        assert_eq!(outcome.copied, 1);
        assert_eq!(outcome.already_collected, 1);
        assert_eq!(outcome.missing_count, 1);
        assert_eq!(outcome.referenced, 3);
        assert!(outcome.saved);
        let feedback = collect_media_feedback(&outcome);
        assert!(
            feedback.contains("1 copied"),
            "feedback names copied count: {feedback}"
        );
        assert!(
            feedback.contains("gone.wav"),
            "feedback names the missing file: {feedback}"
        );
        assert_eq!(
            collect_media_status_line(&outcome),
            "COLLECT MEDIA · 1 COPIED · 1 MISSING"
        );
        assert_eq!(
            parse_collect_media("{\"ok\":false,\"code\":\"project_not_found\"}"),
            None
        );
        assert!(collect_media_error("{\"ok\":false,\"message\":\"nope\"}").contains("nope"));
    }

    #[test]
    fn collect_media_button_copies_external_media_and_reloads() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let root = fixture_dir();
                let project_dir = root.join("proj");
                std::fs::create_dir_all(&project_dir).expect("project fixture dir");
                let external = root.join("external.wav");
                write_constant_wav(&external, 4800);
                let project_path = project_dir.join("session.hirari");

                let track = core.add_audio_track();
                assert_ne!(track, 0);
                assert!(core.add_region(track, &external.to_string_lossy(), 0.0));
                assert!(
                    core.save_project(&project_path.to_string_lossy()),
                    "seed project must save"
                );
                *app.project_path.borrow_mut() = Some(project_path.to_string_lossy().into_owned());
                app.mark_project_clean();

                app.workspace_screen.set("PROJECT".to_owned());
                app.show_genesis.set(false);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 4000,
                    },
                )
                .unwrap();

                let collect_button = harness
                    .find_button_by_action("pool.collect_media")
                    .expect("collect media button must paint on the PROJECT page");
                let _ = harness.click_button(collect_button);

                // Feedback reports the copy; the file landed in Media/
                // byte-identical and the saved document references it
                // relatively.
                let feedback = harness.app().transport_feedback.get();
                assert!(
                    feedback
                        .as_deref()
                        .is_some_and(|text| text.contains("1 copied")),
                    "collect click must report one copied file, got {feedback:?}"
                );
                assert_eq!(
                    harness.app().status.get(),
                    "COLLECT MEDIA · 1 COPIED · 0 MISSING"
                );
                let collected = project_dir.join("Media").join("external.wav");
                assert_eq!(
                    std::fs::read(&collected).expect("collected media must exist"),
                    std::fs::read(&external).expect("source media"),
                );
                let saved_text =
                    std::fs::read_to_string(&project_path).expect("saved project must read");
                assert!(
                    saved_text.contains("\"Media/external.wav\""),
                    "saved document must reference Media/ relatively: {saved_text}"
                );

                // The clean session was reloaded from the collected
                // file, so the pool now resolves the Media/ copy.
                let snapshot = parse_media_pool(
                    &core.media_pool_diagnostic_json(&project_dir.to_string_lossy()),
                )
                .expect("pool snapshot after collect must parse");
                assert_eq!(snapshot.clips.len(), 1, "{snapshot:?}");
                assert!(
                    snapshot.clips[0].exists,
                    "collected clip must exist: {snapshot:?}"
                );
                assert!(
                    snapshot.clips[0].path.ends_with("Media/external.wav"),
                    "pool must resolve the collected path: {snapshot:?}"
                );

                let _ = std::fs::remove_dir_all(&root);
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
