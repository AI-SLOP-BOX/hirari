use crate::ameui::*;

/// AmeUI pickers reject a select with more than 256 options, and a machine
/// with weeks of crash spools can exceed that. Every candidate stays in
/// the list (newest first); the picker shows one page of this size at a
/// time and the OLDER/NEWER buttons move between pages.
const RECOVERY_PAGE_SIZE: usize = 200;

/// Orders candidates from newest to oldest. Nothing is dropped: when the
/// list exceeds the picker's option limit the view pages it (see
/// [`recovery_page_range`]) instead of discarding the oldest spools.
fn prioritize_recovery_candidates(paths: Vec<std::path::PathBuf>) -> Vec<std::path::PathBuf> {
    let mut paths = paths;
    paths.sort_by(|left, right| {
        let age = |path: &std::path::Path| {
            std::fs::metadata(path)
                .and_then(|metadata| metadata.modified())
                .ok()
        };
        match (age(right), age(left)) {
            (Some(a), Some(b)) => a.cmp(&b).then_with(|| left.cmp(right)),
            _ => left.cmp(right),
        }
    });
    paths
}

/// The picker page holding `selected` (the first page when nothing is
/// selected): `[start, end)` global indexes into the newest-first list,
/// at most one page long and clamped to `total`.
fn recovery_page_range(selected: Option<usize>, total: usize) -> (usize, usize) {
    let start = selected
        .filter(|&index| index < total)
        .map_or(0, |index| index / RECOVERY_PAGE_SIZE * RECOVERY_PAGE_SIZE);
    (start, (start + RECOVERY_PAGE_SIZE).min(total))
}

/// Selection for the OLDER page button: the first index of the page after
/// the one holding `selected`, or `None` when already on the last page
/// (the button stays disabled then). With no selection the current page
/// is the first, so OLDER lands on the second page.
fn recovery_older_page_selection(selected: Option<usize>, total: usize) -> Option<usize> {
    let (start, _) = recovery_page_range(selected, total);
    let next = start + RECOVERY_PAGE_SIZE;
    (next < total).then_some(next)
}

/// Selection for the NEWER page button: the first index of the page before
/// the one holding `selected`, or `None` when already on the first page
/// (the button stays disabled then).
fn recovery_newer_page_selection(selected: Option<usize>, total: usize) -> Option<usize> {
    let (start, _) = recovery_page_range(selected, total);
    (start > 0).then(|| start - RECOVERY_PAGE_SIZE)
}

/// Pure collapse predicate for the recovery card: once the initial scan
/// has finished and found nothing, the selectors and caption row are dead
/// space, so only the header (with its scan / add-track actions) remains.
/// Any work in flight (`busy`, a pending import, or candidates waiting),
/// a scan that has not run yet, or a caption carrying real information
/// (progress, errors, a recovered take) keeps the card expanded.
fn recovery_card_collapsed(
    busy: bool,
    candidate_count: usize,
    has_import: bool,
    initial_scan_done: bool,
    caption: &str,
) -> bool {
    !busy
        && candidate_count == 0
        && !has_import
        && initial_scan_done
        && matches!(caption, "" | "No recordings to recover")
}

/// How long a queued prepared import may stay unsettled before the poll
/// discards it instead of re-polling `finish_prepared_recording` forever.
const RECOVERY_IMPORT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// Pure timeout predicate for a pending import: strictly past the deadline
/// (exactly at it the import still has its chance this poll). A `now`
/// before `started` saturates to no elapsed time rather than panicking.
fn recovery_import_timed_out(started: std::time::Instant, now: std::time::Instant) -> bool {
    now.saturating_duration_since(started) > RECOVERY_IMPORT_TIMEOUT
}

/// Appends the dropped-candidate suffix to a scan caption when the scan had
/// to skip entries it could not read.
fn append_dropped_suffix(caption: String, dropped_count: usize) -> String {
    if dropped_count > 0 {
        format!("{caption} ({dropped_count} unreadable candidate(s) skipped)")
    } else {
        caption
    }
}

fn start_scan(
    sender: std::sync::mpsc::Sender<RecordingRecoveryResult>,
    busy: &State<bool>,
    caption: &State<String>,
) {
    if busy.get() {
        return;
    }
    match std::thread::Builder::new()
        .name("recording-recovery-scan".into())
        .spawn(move || {
            let diagnostic = HirariCore::find_recording_recovery_candidates_diagnostic();
            let message = match diagnostic.root_error {
                Some(error) => RecordingRecoveryResult::ScanError {
                    paths: diagnostic.candidates,
                    error,
                    dropped_count: diagnostic.dropped_count,
                },
                None => RecordingRecoveryResult::Candidates {
                    paths: diagnostic.candidates,
                    dropped_count: diagnostic.dropped_count,
                },
            };
            let _ = sender.send(message);
        }) {
        Ok(_) => {
            busy.set(true);
            caption.set("Looking for recordings to recover…".to_owned());
        }
        Err(error) => caption.set(format!("Could not search for recordings: {error}")),
    }
}

impl HirariAmeApp {
    pub(crate) fn recording_recovery_card(&self) -> View {
        let busy = self.recovery_busy.get();
        let candidates = self.recovery_candidates.get();
        let sender = self.recovery_sender.clone();
        let scan_busy = self.recovery_busy.clone();
        let scan_caption = self.recovery_caption.clone();
        let scan = ButtonView::new("Find recordings")
            .content(View::HStack(vec![
                icon("search").frame(Some(14), Some(14)),
                View::Caption("Find recordings".to_owned()),
            ]))
            .action_id("recording.recovery.scan")
            .secondary()
            .disabled(busy)
            .on_press(move |_| {
                start_scan(sender.clone(), &scan_busy, &scan_caption);
            });
        let tracks = self.tracks.get();
        let audio_tracks: Vec<_> = tracks
            .iter()
            .filter(|track| matches!(track.kind.as_str(), "Audio" | "Vocal"))
            .collect();
        let selected = self
            .recovery_target
            .get()
            .unwrap_or_else(|| self.piano_track.get());
        let target = audio_tracks
            .iter()
            .any(|track| track.id == selected)
            .then_some(selected);
        let track_options = std::iter::once(SelectOption::new("none", "Choose an audio track"))
            .chain(
                audio_tracks
                    .iter()
                    .map(|track| SelectOption::new(track.id.to_string(), track.name.clone())),
            )
            .collect::<Vec<_>>();
        let selection = self.recovery_target.clone();
        let track_selector = SelectView::new(
            target.map_or_else(|| "none".to_owned(), |id| id.to_string()),
            track_options,
        )
        .action_id("recording.recovery.track")
        .disabled(busy || audio_tracks.is_empty())
        .on_change(move |value| selection.set(Some(value.parse::<u32>().unwrap_or(0))));

        let source_index = self
            .recovery_source
            .get()
            .or_else(|| (candidates.len() == 1).then_some(0))
            .filter(|&index| index < candidates.len());
        // The picker holds at most one page of candidates (the page the
        // current selection sits on, else the first); option values stay
        // global indexes so a selection survives page changes. OLDER and
        // NEWER move the selection into the neighbouring page.
        let (page_start, page_end) = recovery_page_range(source_index, candidates.len());
        let take_options = std::iter::once(SelectOption::new("none", "Choose a recording"))
            .chain(
                candidates[page_start..page_end]
                    .iter()
                    .enumerate()
                    .map(|(offset, source)| {
                        let label = source
                            .file_name()
                            .unwrap_or(source.as_os_str())
                            .to_string_lossy();
                        let status = if source
                            .extension()
                            .is_some_and(|extension| extension == "part")
                        {
                            "Partial WAV"
                        } else {
                            "Finalized WAV"
                        };
                        SelectOption::new(
                            (page_start + offset).to_string(),
                            format!("{status} · {label}"),
                        )
                    }),
            )
            .collect::<Vec<_>>();
        let selection = self.recovery_source.clone();
        let source_selector = SelectView::new(
            source_index.map_or_else(|| "none".to_owned(), |index| index.to_string()),
            take_options,
        )
        .action_id("recording.recovery.source")
        .disabled(busy || candidates.is_empty())
        .searchable(true)
        .on_change(move |value| selection.set(Some(value.parse::<usize>().unwrap_or(usize::MAX))));

        let page_tooltip = if page_end == 0 {
            "No recordings to recover".to_owned()
        } else {
            format!(
                "Showing recordings {}–{} of {} (newest first)",
                page_start + 1,
                page_end,
                candidates.len()
            )
        };
        let older_target = recovery_older_page_selection(source_index, candidates.len());
        let older_selection = self.recovery_source.clone();
        let older_button = ButtonView::new("OLDER")
            .small()
            .secondary()
            .action_id("recording.recovery.older")
            .tooltip(page_tooltip.clone())
            .disabled(busy || older_target.is_none())
            .on_press(move |_| {
                if let Some(target) = older_target {
                    older_selection.set(Some(target));
                }
            });
        let newer_target = recovery_newer_page_selection(source_index, candidates.len());
        let newer_selection = self.recovery_source.clone();
        let newer_button = ButtonView::new("NEWER")
            .small()
            .secondary()
            .action_id("recording.recovery.newer")
            .tooltip(page_tooltip)
            .disabled(busy || newer_target.is_none())
            .on_press(move |_| {
                if let Some(target) = newer_target {
                    newer_selection.set(Some(target));
                }
            });

        let source = source_index
            .and_then(|index| candidates.get(index))
            .cloned();
        let core = self.core.clone();
        let sender = self.recovery_sender.clone();
        let pending = self.recovery_busy.clone();
        let caption = self.recovery_caption.clone();
        let project_path = self.project_path.clone();
        let recover = ButtonView::new("Recover at playhead")
            .content(View::Text("Recover at playhead".to_owned()).frame(Some(128), None))
            .action_id("recording.recovery.take")
            .primary()
            .disabled(busy || target.is_none() || core.is_none() || source.is_none())
            .on_press(move |_| {
                let (Some(core), Some(target), Some(source)) =
                    (core.as_ref(), target, source.as_ref())
                else {
                    return;
                };
                if pending.get() {
                    return;
                }
                let layout_revision = core.project_layout_revision();
                let start_sample = core.get_playhead();
                let project_path = project_path.borrow().clone();
                let source = source.clone();
                let sender = sender.clone();
                match std::thread::Builder::new()
                    .name("recording-recovery-copy".into())
                    .spawn(move || {
                        let result = HirariCore::prepare_recording_recovery_for_project(
                            &source.to_string_lossy(),
                            project_path.as_deref(),
                        )
                        .map_err(|error| error.to_string());
                        let _ = sender.send(RecordingRecoveryResult::Prepared {
                            source,
                            target,
                            layout_revision,
                            start_sample,
                            result,
                        });
                    }) {
                    Ok(_) => {
                        pending.set(true);
                        caption.set("Recovering recording…".to_owned());
                    }
                    Err(error) => caption.set(format!("Could not start recovery: {error}")),
                }
            });
        let core = self.core.clone();
        let selection = self.recovery_target.clone();
        let caption = self.recovery_caption.clone();
        let add_track = ButtonView::new("Add audio track")
            .content(
                View::HStack(vec![
                    icon("new").frame(Some(14), Some(14)),
                    View::Caption("Add audio track".to_owned()),
                ])
                .frame(Some(136), None),
            )
            .action_id("recording.recovery.add_track")
            .secondary()
            .disabled(busy || core.is_none() || candidates.is_empty())
            .on_press(move |_| {
                if let Some(core) = core.as_ref() {
                    let id = core.add_audio_track();
                    if id == 0 {
                        caption.set("Could not create an audio track".to_owned());
                    } else {
                        selection.set(Some(id));
                    }
                }
            });
        let collapsed = recovery_card_collapsed(
            busy,
            candidates.len(),
            self.recovery_import.borrow().is_some(),
            self.recovery_initial_scan.get(),
            &self.recovery_caption.get(),
        );
        let mut rows = vec![View::HStack(vec![
            icon("import"),
            View::Text("Recording recovery".to_owned()),
            View::Spacer,
            scan.into(),
            add_track.into(),
        ])];
        if !collapsed {
            rows.push(View::HStack(vec![
                source_selector.into(),
                track_selector.into(),
                recover.into(),
            ]));
            if candidates.len() > RECOVERY_PAGE_SIZE {
                rows.push(View::HStack(vec![
                    older_button.into(),
                    newer_button.into(),
                ]));
            }
            rows.push(View::Caption(self.recovery_caption.get()).frame(Some(460), None));
        }
        View::Card(vec![View::VStack(rows)])
    }

    pub(in crate::ameui) fn poll_recording_recovery(&self, core: &HirariCore) {
        if !self.recovery_initial_scan.replace(true) {
            start_scan(
                self.recovery_sender.clone(),
                &self.recovery_busy,
                &self.recovery_caption,
            );
        }
        let mut queued = self.recovery_import.borrow_mut();
        loop {
            match self.recovery_results.try_recv() {
                Ok(message) => match message {
                    RecordingRecoveryResult::Candidates {
                        paths,
                        dropped_count,
                    } => {
                        self.recovery_busy.set(false);
                        let total = paths.len();
                        let newest = prioritize_recovery_candidates(paths);
                        let caption = if total == 0 {
                            "No recordings to recover".to_owned()
                        } else if newest.len() == 1 {
                            "1 recording to recover".to_owned()
                        } else {
                            format!("{} recordings to recover", newest.len())
                        };
                        self.recovery_caption
                            .set(append_dropped_suffix(caption, dropped_count));
                        self.recovery_source.set(None);
                        self.recovery_candidates.set(newest);
                    }
                    RecordingRecoveryResult::ScanError {
                        paths,
                        error,
                        dropped_count,
                    } => {
                        self.recovery_busy.set(false);
                        let caption = append_dropped_suffix(
                            format!("Could not search for recordings: {error}"),
                            dropped_count,
                        );
                        self.recovery_caption.set(caption);
                        self.recovery_source.set(None);
                        self.recovery_candidates
                            .set(prioritize_recovery_candidates(paths));
                    }
                    RecordingRecoveryResult::Prepared {
                        source,
                        target,
                        layout_revision,
                        start_sample,
                        result,
                    } => {
                        let started = result.and_then(|prepared| {
                            if core.project_layout_revision() != layout_revision {
                                return Err("The arrangement changed during recovery. Choose a track and retry.".to_owned());
                            }
                            let ticket = core.queue_prepared_recording(&prepared, target, start_sample);
                            if ticket == 0 {
                                return Err("Could not start importing the repaired recording".to_owned());
                            }
                            Ok(PendingRecordingRecovery {
                                source,
                                layout_revision,
                                ticket,
                                prepared,
                                started: std::time::Instant::now(),
                            })
                        });
                        match started {
                            Ok(import) => *queued = Some(import),
                            Err(error) => {
                                self.recovery_busy.set(false);
                                self.recovery_caption.set(error);
                            }
                        }
                    }
                },
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    // A worker that died before sending would otherwise
                    // leave `recovery_busy` latched forever (with the card
                    // expanded and every control disabled). Only a busy
                    // scan/copy with no import already queued needs the
                    // reset; an idle disconnect is normal teardown, and a
                    // queued import still settles through the path below.
                    if self.recovery_busy.get() && queued.is_none() {
                        self.recovery_busy.set(false);
                        self.recovery_caption
                            .set("Recovery worker stopped unexpectedly — try again".to_owned());
                    }
                    break;
                }
            }
        }

        let Some(import) = queued.as_mut() else {
            return;
        };
        let timed_out = recovery_import_timed_out(import.started, std::time::Instant::now());
        let commit = !timed_out && core.project_layout_revision() == import.layout_revision;
        let Some(result) =
            core.finish_prepared_recording(&mut import.prepared, import.ticket, commit)
        else {
            // Still decoding (or a timeout discard the decoder has not
            // settled yet): keep re-polling; once timed out every retry
            // keeps asking for the discard, never a late commit.
            return;
        };
        let source = queued
            .take()
            .expect("only an active import can complete")
            .source;
        self.recovery_busy.set(false);
        if timed_out {
            self.recovery_caption.set(
                "Recording recovery timed out after 30 seconds; the import was discarded. Try again."
                    .to_owned(),
            );
            return;
        }
        if !commit {
            self.recovery_caption.set(
                "The arrangement changed during recovery. Choose a track and retry.".to_owned(),
            );
            return;
        }
        match result {
            Ok(frames) => {
                let mut candidates = self.recovery_candidates.get();
                candidates.retain(|path| *path != source);
                self.recovery_source.set(None);
                self.recovery_candidates.set(candidates);
                self.refresh_arrange_state(core);
                if self.show_genesis.get() {
                    self.workspace_screen.set("ARRANGE".to_owned());
                    self.show_genesis.set(false);
                }
                self.recovery_caption.set(format!(
                    "Recovered {frames} frames at the selected position"
                ));
            }
            Err(error) => self.recovery_caption.set(error.to_string()),
        }
    }
}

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
                    std::path::PathBuf::from(format!(
                        "/tmp/hirari-recovery-page-{index}.wav.part"
                    ))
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
