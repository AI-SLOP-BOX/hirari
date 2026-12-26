

#[cfg(test)]
mod tests {
    use super::*;

    fn commit_row(id: &str, message: &str, created: u64) -> VersionCommitRow {
        VersionCommitRow {
            commit_id: id.to_owned(),
            parent: None,
            branch: "main".to_owned(),
            message: message.to_owned(),
            created_unix_seconds: created,
        }
    }

    #[test]
    fn parse_versions_reads_stored_fields_and_rejects_unavailable() {
        let parsed = parse_project_versions(
            "{\"ok\":true,\"branch\":\"main\",\"head\":\"bbb\",\
             \"commits\":[{\"commit_id\":\"bbb\",\"parent\":\"aaa\",\"branch\":\"main\",\
             \"message\":\"beta-state\",\"created_unix_seconds\":1700000100,\
             \"snapshot_hash\":\"deadbeef\"},\
             {\"commit_id\":\"aaa\",\"parent\":null,\"branch\":\"main\",\
             \"message\":\"alpha\",\"created_unix_seconds\":1700000000}]}",
        )
        .expect("ok document parses");
        assert_eq!(parsed.branch, "main");
        assert_eq!(parsed.head.as_deref(), Some("bbb"));
        assert_eq!(parsed.commits.len(), 2);
        assert_eq!(parsed.commits[0].parent.as_deref(), Some("aaa"));
        assert_eq!(parsed.commits[0].created_unix_seconds, 1_700_000_100);
        assert_eq!(parsed.commits[1].parent, None);

        assert_eq!(
            parse_project_versions("{\"ok\":false,\"code\":\"engine_unavailable\"}"),
            None
        );
        assert_eq!(parse_project_versions("not json"), None);
    }

    #[test]
    fn parse_diff_and_format_summary_use_section_names_as_stored() {
        let diff = parse_project_version_diff(
            "{\"ok\":true,\"from\":\"aaa\",\"to\":\"bbb\",\
             \"changed_sections\":[\"metadata\",\"tracks\"],\"change_count\":3,\
             \"changes\":[{\"section\":\"metadata\",\"operation\":\"changed\",\"entity_id\":null}]}",
        )
        .expect("ok diff parses");
        assert_eq!(diff.changed_sections, vec!["metadata", "tracks"]);
        assert_eq!(diff.change_count, 3);
        let text = format_version_diff(&diff);
        assert!(
            text.contains("metadata") && text.contains("tracks"),
            "{text}"
        );
        assert!(text.contains("3 change(s)"), "{text}");

        let empty = VersionDiffSnapshot {
            from: "bbb".to_owned(),
            to: "bbb".to_owned(),
            changed_sections: Vec::new(),
            change_count: 0,
        };
        assert!(
            format_version_diff(&empty).contains("No sections differ"),
            "a HEAD self-diff must say so plainly"
        );
    }

    #[test]
    fn effective_selection_prefers_stored_then_head_then_first() {
        let commits = vec![
            commit_row("head-id", "newest", 30),
            commit_row("older-id", "older", 20),
        ];
        assert_eq!(
            effective_version_selection(&commits, Some("head-id"), Some("older-id")),
            Some("older-id"),
            "a stored selection still in the listing wins"
        );
        assert_eq!(
            effective_version_selection(&commits, Some("head-id"), Some("gone-id")),
            Some("head-id"),
            "a stale stored selection falls back to HEAD"
        );
        assert_eq!(
            effective_version_selection(&commits, Some("head-id"), None),
            Some("head-id")
        );
        assert_eq!(
            effective_version_selection(&commits, None, None),
            Some("head-id"),
            "without HEAD the newest commit is the selection"
        );
        assert_eq!(effective_version_selection(&[], None, None), None);
    }

    #[test]
    fn versions_page_navigation_matrix() {
        let total = 2 * VERSION_VISIBLE_ROWS + 3;
        // First page by default: OLDER reaches page two, NEWER stays
        // disabled.
        assert_eq!(versions_page_range(0, total), (0, VERSION_VISIBLE_ROWS));
        assert_eq!(
            versions_older_page_start(0, total),
            Some(VERSION_VISIBLE_ROWS)
        );
        assert_eq!(versions_newer_page_start(0, total), None);
        // An unaligned stored start aligns down to its page.
        assert_eq!(
            versions_page_range(VERSION_VISIBLE_ROWS + 2, total),
            (VERSION_VISIBLE_ROWS, 2 * VERSION_VISIBLE_ROWS)
        );
        // The last page clamps its end to the total and re-enables
        // NEWER back to the previous page start.
        let last = 2 * VERSION_VISIBLE_ROWS;
        assert_eq!(versions_page_range(last, total), (last, total));
        assert_eq!(versions_older_page_start(last, total), None);
        assert_eq!(
            versions_newer_page_start(last, total),
            Some(VERSION_VISIBLE_ROWS)
        );
        // A stale start past the end falls back to the last page
        // instead of paging into the void.
        assert_eq!(versions_page_range(usize::MAX, total), (last, total));
        assert_eq!(versions_page_range(total, total), (last, total));
        // Empty listing: empty range and no navigation either way.
        assert_eq!(versions_page_range(0, 0), (0, 0));
        assert_eq!(versions_older_page_start(0, 0), None);
        assert_eq!(versions_newer_page_start(0, 0), None);
        // A single page holds everything: navigation stays disabled.
        assert_eq!(versions_page_range(0, 3), (0, 3));
        assert_eq!(versions_older_page_start(0, 3), None);
        assert_eq!(versions_newer_page_start(0, 3), None);
        // The footer caption names the painted page only when the
        // listing actually overflows the slots.
        assert_eq!(
            versions_page_caption(VERSION_VISIBLE_ROWS, total, total),
            format!(
                "Showing versions {}–{} of {total} · ",
                VERSION_VISIBLE_ROWS + 1,
                total
            )
        );
        assert_eq!(versions_page_caption(0, 3, 3), "3 version(s) · ");
    }

    #[test]
    fn row_label_and_short_id_show_stored_fields_raw() {
        let row = commit_row(
            "0123456789abcdef0123456789abcdef",
            "beta-state",
            1_700_000_100,
        );
        let label = version_row_label(&row);
        assert!(label.starts_with("0123456789ab…"), "elided id: {label}");
        assert!(label.contains("beta-state"), "{label}");
        assert!(
            label.contains("@1700000100"),
            "the stored unix seconds show raw, not as a made-up clock time: {label}"
        );
        assert_eq!(short_commit_id("short"), "short");
    }

    /// Unique temp project file (pid + nanos, the media-pool fixture
    /// idiom) so each harness test owns its history store and its
    /// thread-local card state.
    fn versions_fixture() -> (std::path::PathBuf, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "hirari-versions-card-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        ));
        std::fs::create_dir_all(&dir).expect("versions fixture dir");
        let path = dir.join("Song.hirari");
        (dir, path)
    }

    #[test]
    fn versions_list_select_diff_and_restore_behind_confirm() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let (dir, path) = versions_fixture();
                let path_text = path.to_string_lossy().into_owned();

                // Seed two store commits through the engine's own save
                // path + the store's CLI entry point: Alpha at bpm 91
                // with one named track, then Beta (bpm 111, renamed).
                let track = core.add_audio_track();
                assert_ne!(track, 0);
                assert!(core.set_track_name(track, "Versions Alpha Track"));
                assert!(core.set_tempo(91.0));
                assert!(core.save_project(&path_text), "alpha save must succeed");
                let store =
                    hirari_core_bridge::project_history::ProjectHistoryStore::open_project_file(
                        &path,
                    )
                    .expect("history store must open");
                let alpha = store
                    .commit_file(&path, "alpha-state")
                    .expect("alpha commit");
                assert!(core.set_track_name(track, "Versions Beta Track"));
                assert!(core.set_tempo(111.0));
                assert!(core.save_project(&path_text), "beta save must succeed");
                let beta = store.commit_file(&path, "beta-state").expect("beta commit");
                drop(store);
                assert_ne!(alpha.commit_id, beta.commit_id);
                assert_eq!(core.get_tempo(), 111.0);

                *app.project_path.borrow_mut() = Some(path_text.clone());
                app.workspace_screen.set("PROJECT".to_owned());
                app.show_genesis.set(false);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        // The PROJECT page stacks several cards above
                        // this one; tall enough that its rows paint.
                        height: 5000,
                    },
                )
                .unwrap();

                // List paints newest-first: slot 0 is HEAD (Beta),
                // slot 1 is Alpha.
                assert!(
                    harness.find_button_by_action("versions.select.0").is_some(),
                    "HEAD row must paint"
                );
                let alpha_button = harness
                    .find_button_by_action("versions.select.1")
                    .expect("older version row must paint as a select button");
                let _ = harness.click_button(alpha_button);

                // Selecting Alpha reports the store diff on the status
                // line (the painted caption carries the same text).
                let status = harness.app().status.get();
                assert!(
                    status.contains("VERSION DIFF") && status.contains("metadata"),
                    "select must surface the diff summary, got status {status:?}"
                );

                // Cancel path: arm restore, then cancel — nothing moves.
                let _ = harness.refresh();
                let arm_button = harness
                    .find_button_by_action("versions.restore")
                    .expect("restore arm button must paint");
                let _ = harness.click_button(arm_button);
                let _ = harness.refresh();
                assert!(
                    harness.find_button("Confirm restore").is_some(),
                    "arming must paint the confirm button"
                );
                let cancel_button = harness
                    .find_button_by_action("versions.restore_cancel")
                    .expect("cancel button must paint while armed");
                let _ = harness.click_button(cancel_button);
                assert_eq!(
                    core.get_tempo(),
                    111.0,
                    "cancelling the restore must leave the project untouched"
                );
                let layout = core.get_project_layout_json();
                assert!(layout.contains("Versions Beta Track"), "{layout}");

                // Confirm path: re-arm and confirm — the marker values
                // swap back to Alpha and a revert commit lands on HEAD.
                let _ = harness.refresh();
                let arm_button = harness
                    .find_button_by_action("versions.restore")
                    .expect("restore arm button must repaint");
                let _ = harness.click_button(arm_button);
                let _ = harness.refresh();
                let confirm_button = harness
                    .find_button_by_action("versions.restore_confirm")
                    .expect("confirm button must paint while armed");
                let _ = harness.click_button(confirm_button);
                assert_eq!(
                    harness.app().status.get(),
                    format!("VERSION RESTORED · {}", short_commit_id(&alpha.commit_id))
                );
                assert_eq!(
                    core.get_tempo(),
                    91.0,
                    "confirming must restore the Alpha tempo marker"
                );
                let layout = core.get_project_layout_json();
                assert!(
                    layout.contains("Versions Alpha Track")
                        && !layout.contains("Versions Beta Track"),
                    "confirming must restore the Alpha track marker: {layout}"
                );

                let listing =
                    parse_project_versions(&core.project_versions_diagnostic_json(&path_text))
                        .expect("listing must parse after restore");
                assert_eq!(listing.commits.len(), 3, "revert adds one commit");
                assert_eq!(
                    listing.commits[0].message,
                    format!("revert {}", alpha.commit_id)
                );
                assert_eq!(
                    listing.commits[0].parent.as_deref(),
                    Some(beta.commit_id.as_str()),
                    "the previous HEAD stays reachable as the revert parent"
                );

                let _ = std::fs::remove_dir_all(&dir);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// Seeds one more commit than the fixed slots paint, then pages
    /// the slot window: OLDER puts the overflow commit in slot 0 and
    /// selecting it names that commit, NEWER returns to the first
    /// page. Paging alone never changes the selection.
    #[test]
    fn versions_paging_reaches_commits_beyond_the_first_page() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let (dir, path) = versions_fixture();
                let path_text = path.to_string_lossy().into_owned();

                // Seed VERSION_VISIBLE_ROWS + 1 commits through the
                // engine's own save path + the store's CLI entry
                // point, oldest first, so the first page holds the
                // newest VERSION_VISIBLE_ROWS and the overflow commit
                // sits alone on page two.
                let track = core.add_audio_track();
                assert_ne!(track, 0);
                let mut ids_oldest_first = Vec::new();
                for index in 0..=VERSION_VISIBLE_ROWS {
                    assert!(core.set_tempo(90.0 + index as f32));
                    assert!(core.save_project(&path_text), "save {index} must succeed");
                    let store =
                        hirari_core_bridge::project_history::ProjectHistoryStore::open_project_file(
                            &path,
                        )
                        .expect("history store must open");
                    let committed = store
                        .commit_file(&path, &format!("state-{index}"))
                        .expect("commit must land");
                    drop(store);
                    ids_oldest_first.push(committed.commit_id);
                }
                let listing =
                    parse_project_versions(&core.project_versions_diagnostic_json(&path_text))
                        .expect("seeded listing must parse");
                assert_eq!(
                    listing.commits.len(),
                    VERSION_VISIBLE_ROWS + 1,
                    "the seeded listing must overflow the first page"
                );
                let overflow_id = ids_oldest_first[0].clone();
                let head_id = ids_oldest_first[VERSION_VISIBLE_ROWS].clone();
                assert_eq!(listing.commits[0].commit_id, head_id);
                assert_eq!(listing.commits[VERSION_VISIBLE_ROWS].commit_id, overflow_id);

                *app.project_path.borrow_mut() = Some(path_text.clone());
                app.workspace_screen.set("PROJECT".to_owned());
                app.show_genesis.set(false);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 5000,
                    },
                )
                .unwrap();
                assert_eq!(
                    versions_ui_state(&path_text).page_start,
                    0,
                    "paging starts on the newest page"
                );

                // OLDER moves the slot window to page two: slot 0 now
                // paints the overflow commit, and selecting it stores
                // exactly that commit.
                let older = harness
                    .find_button_by_action("versions.older")
                    .expect("older paging button must paint");
                assert!(harness.click_button(older).unwrap());
                assert_eq!(
                    versions_ui_state(&path_text).page_start,
                    VERSION_VISIBLE_ROWS,
                    "OLDER must move the slot window to the second page"
                );
                harness.refresh().unwrap();
                let overflow_button = harness
                    .find_button_by_action("versions.select.0")
                    .expect("page-two slot 0 must paint as a select button");
                assert!(harness.click_button(overflow_button).unwrap());
                assert_eq!(
                    versions_ui_state(&path_text).selected.as_deref(),
                    Some(overflow_id.as_str()),
                    "selecting page-two slot 0 must name the overflow commit"
                );

                // NEWER returns to the first page without touching
                // the selection; slot 0 is HEAD again.
                let newer = harness
                    .find_button_by_action("versions.newer")
                    .expect("newer paging button must paint");
                assert!(harness.click_button(newer).unwrap());
                assert_eq!(
                    versions_ui_state(&path_text).page_start,
                    0,
                    "NEWER must move the slot window back to the first page"
                );
                assert_eq!(
                    versions_ui_state(&path_text).selected.as_deref(),
                    Some(overflow_id.as_str()),
                    "paging alone must not change the selection"
                );
                harness.refresh().unwrap();
                let head_button = harness
                    .find_button_by_action("versions.select.0")
                    .expect("first-page slot 0 must paint as a select button");
                assert!(harness.click_button(head_button).unwrap());
                assert_eq!(
                    versions_ui_state(&path_text).selected.as_deref(),
                    Some(head_id.as_str()),
                    "selecting first-page slot 0 must name HEAD again"
                );

                let _ = std::fs::remove_dir_all(&dir);
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
