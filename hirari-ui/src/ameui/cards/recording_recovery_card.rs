use crate::ameui::*;

/// AmeUI pickers reject a select with more than 256 options, and a machine
/// with weeks of crash spools can exceed that. Keep the picker usable by
/// listing only the newest candidates first.
const MAX_RECOVERY_OPTIONS: usize = 200;

/// Orders candidates from newest to oldest so the picker keeps the most
/// recent spools when the list must be truncated.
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
    paths.truncate(MAX_RECOVERY_OPTIONS);
    paths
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
            let candidates = HirariCore::find_recording_recovery_candidates();
            let _ = sender.send(RecordingRecoveryResult::Candidates(candidates));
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
        let take_options = std::iter::once(SelectOption::new("none", "Choose a recording"))
            .chain(candidates.iter().enumerate().map(|(index, source)| {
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
                SelectOption::new(index.to_string(), format!("{status} · {label}"))
            }))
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
        View::Card(vec![View::VStack(vec![
            View::HStack(vec![
                icon("import"),
                View::Text("Recording recovery".to_owned()),
                View::Spacer,
                scan.into(),
                add_track.into(),
            ]),
            View::HStack(vec![
                source_selector.into(),
                track_selector.into(),
                recover.into(),
            ]),
            View::Caption(self.recovery_caption.get()).frame(Some(460), None),
        ])])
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
        while let Ok(message) = self.recovery_results.try_recv() {
            match message {
                RecordingRecoveryResult::Candidates(paths) => {
                    self.recovery_busy.set(false);
                    let total = paths.len();
                    let newest = prioritize_recovery_candidates(paths);
                    self.recovery_caption.set(if total == 0 {
                        "No recordings to recover".to_owned()
                    } else if newest.len() < total {
                        format!(
                            "Showing {} newest of {total} recordings to recover",
                            newest.len()
                        )
                    } else if newest.len() == 1 {
                        "1 recording to recover".to_owned()
                    } else {
                        format!("{} recordings to recover", newest.len())
                    });
                    self.recovery_source.set(None);
                    self.recovery_candidates.set(newest);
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
                        Ok(PendingRecordingRecovery { source, layout_revision, ticket, prepared })
                    });
                    match started {
                        Ok(import) => *queued = Some(import),
                        Err(error) => {
                            self.recovery_busy.set(false);
                            self.recovery_caption.set(error);
                        }
                    }
                }
            }
        }

        let Some(import) = queued.as_mut() else {
            return;
        };
        let commit = core.project_layout_revision() == import.layout_revision;
        let Some(result) =
            core.finish_prepared_recording(&mut import.prepared, import.ticket, commit)
        else {
            return;
        };
        let source = queued
            .take()
            .expect("only an active import can complete")
            .source;
        self.recovery_busy.set(false);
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
    fn recovery_picker_prefers_recent_and_stays_under_the_option_limit() {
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
        let many = (0..MAX_RECOVERY_OPTIONS + 50).map(|index| {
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
        assert_eq!(newest.len(), MAX_RECOVERY_OPTIONS);
        assert_eq!(newest[0], new, "newest file must surface first");
        assert!(!newest.contains(&old), "oldest file must be dropped first");
        let _ = std::fs::remove_file(old);
        let _ = std::fs::remove_file(new);
        for index in 0..MAX_RECOVERY_OPTIONS + 50 {
            let _ = std::fs::remove_file(
                std::env::temp_dir().join(format!("hirari-recovery-bulk-{index}")),
            );
        }
    }

    use std::time::{Duration, Instant};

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
        harness.app().poll_recording_recovery(&core);
        let wait = |app: &HirariAmeApp| {
            let deadline = Instant::now() + Duration::from_secs(5);
            while app.recovery_busy.get() && Instant::now() < deadline {
                app.poll_recording_recovery(&core);
                std::thread::sleep(Duration::from_millis(2));
            }
            assert!(!app.recovery_busy.get(), "worker did not report its result");
        };
        wait(harness.app());
        assert!(harness.app().recovery_candidates.get().contains(&source));
        // Keep the fixture deterministic even if a developer has other
        // unfinished takes in their system temporary directory.
        harness.app().recovery_candidates.set(vec![source.clone()]);
        harness
            .app()
            .recovery_caption
            .set("1 recording to recover".to_owned());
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
