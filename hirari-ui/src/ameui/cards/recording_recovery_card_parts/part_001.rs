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
                icons::sized_icon("search", 14),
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
        let take_options =
            std::iter::once(SelectOption::new("none", "Choose a recording"))
                .chain(candidates[page_start..page_end].iter().enumerate().map(
                    |(offset, source)| {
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
                    },
                ))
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
                    icons::sized_icon("new", 14),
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
                rows.push(View::HStack(vec![older_button.into(), newer_button.into()]));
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
