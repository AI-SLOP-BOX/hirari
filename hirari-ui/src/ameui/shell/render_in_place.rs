//! Single-track bounce and asynchronous import for Render in Place.
use crate::ameui::*;
use hirari_core_bridge::PreparedRenderedTrack;
use std::path::PathBuf;
use std::sync::mpsc;

pub(in crate::ameui) struct RenderInPlaceJob {
    source_name: String,
    directory: PathBuf,
    pub(in crate::ameui) decoding: Option<mpsc::Receiver<anyhow::Result<PreparedRenderedTrack>>>,
}

impl HirariAmeApp {
    pub(in crate::ameui) fn toggle_track_freeze(&self, track_id: u32) {
        if self.project_transition_active() {
            return;
        }
        let Some(core) = &self.core else { return };
        if core.is_playing()
            || self.audio_export_busy()
            || self.close_confirm.get()
            || self.save_dialog_open.get()
            || self.recording_active.get()
            || self.recording_processing.get()
        {
            self.set_transport_feedback(
                "Stop playback, recording or export before changing track freeze".to_owned(),
            );
            return;
        }
        let Some(name) = self.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|track| {
                    track.id == track_id
                        && matches!(
                            track.kind.as_str(),
                            "Audio" | "Vocal" | "Midi" | "Instrument"
                        )
                })
                .map(|track| track.name.clone())
        }) else {
            return;
        };
        if core.is_track_frozen(track_id) {
            if core.unfreeze_track(track_id) {
                self.refresh_arrange_state(core);
                self.set_transport_feedback(format!("Unfroze {name}"));
            } else {
                self.set_transport_feedback(format!("Could not unfreeze {name}"));
            }
            return;
        }
        match core.start_track_freeze(track_id, self.project_path.borrow().clone()) {
            Ok(()) => {
                self.freeze_progress.set(0);
                self.freeze_cancelling.set(false);
                self.freeze_track_name.set(Some(name));
            }
            Err(error) => self.set_transport_feedback(error.to_string()),
        }
    }

    pub(in crate::ameui) fn poll_freeze(&self, core: &HirariCore) -> bool {
        let Some(name) = self.freeze_track_name.get() else {
            return false;
        };
        if let Some(result) = core.poll_track_freeze() {
            self.refresh_arrange_state(core);
            self.set_transport_feedback(match result {
                Ok(()) => format!("Froze {name}"),
                Err(error) => error.to_string(),
            });
            self.freeze_track_name.set(None);
        } else if let Some(progress) = core.track_freeze_progress() {
            self.freeze_progress.set(progress);
        }
        true
    }

    pub(in crate::ameui) fn cancel_freeze(&self) {
        if self.freeze_track_name.get().is_none() {
            return;
        }
        if self
            .core
            .as_ref()
            .is_some_and(|core| core.cancel_track_freeze())
        {
            self.freeze_cancelling.set(true);
        } else {
            self.set_transport_feedback("Freeze cancel FAILED".to_owned());
        }
    }

    pub(in crate::ameui) fn freeze_progress_view(&self, name: String) -> View {
        let cancelling = self.freeze_cancelling.get();
        View::Card(vec![
            View::Text(if cancelling {
                format!("Cancelling freeze for {name}…")
            } else {
                format!("Freezing {name}…")
            })
            .font_size(15),
            View::ProgressBar(self.freeze_progress.get()),
            View::HStack(vec![
                View::Spacer,
                ButtonView::new("Cancel")
                    .content(
                        View::Center(vec![View::Text("Cancel".to_owned())])
                            .frame(Some(64), Some(20)),
                    )
                    .action_id("freeze.cancel")
                    .secondary()
                    .disabled(cancelling)
                    .into(),
            ]),
        ])
        .frame(Some(400), None)
    }

    pub(in crate::ameui) fn start_render_in_place(&self, track_id: u32) {
        if self.project_transition_active()
            || self.audio_export_busy()
            || self.close_confirm.get()
            || self.save_dialog_open.get()
            || self.recording_active.get()
            || self.recording_processing.get()
        {
            return;
        }
        let Some(core) = &self.core else { return };
        let Some(source_name) = self.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|track| track.id == track_id)
                .map(|track| track.name.clone())
        }) else {
            return;
        };
        let directory = match HirariCore::create_render_in_place_directory(
            self.project_path.borrow().as_deref(),
        ) {
            Ok(path) => path,
            Err(error) => {
                self.set_transport_feedback(format!(
                    "Could not prepare rendered audio storage ({error})"
                ));
                return;
            }
        };
        let prepared = core.stem_batch_prepare(
            &directory.to_string_lossy(),
            2,
            &[track_id],
            0.5,
            false,
            true,
        );
        if let Some(reason) = prepare_rejected(&prepared) {
            let _ = std::fs::remove_dir(&directory);
            self.set_transport_feedback(reason);
            return;
        }
        self.audio_export_cancelling.set(false);
        self.queue_next_stem(core, format!("Rendering {source_name} in place…"));
        if !self.stem_export_active.get() {
            let _ = std::fs::remove_dir(&directory);
            self.set_transport_feedback(self.render_caption.get());
            return;
        }
        self.set_transport_feedback(format!("Rendering {source_name} in place…"));
        self.render_in_place.replace(Some(RenderInPlaceJob {
            source_name,
            directory,
            decoding: None,
        }));
    }

    pub(in crate::ameui) fn finish_render_in_place_bounce(
        &self,
        core: &HirariCore,
        rendered: bool,
    ) {
        let Some(mut job) = self.render_in_place.take() else {
            return;
        };
        self.stem_export_active.set(false);
        let cancelled = self.audio_export_cancelling.get()
            || core
                .get_bounce_status()
                .is_some_and(|(state, _)| state == 5);
        let result = stem_step(&core.stem_batch_settle(rendered));
        let output = match result {
            StemStep::Complete { ref outputs, .. } if outputs.len() == 1 => outputs
                .first()
                .map(PathBuf::from)
                .filter(|path| path.parent() == Some(job.directory.as_path())),
            _ => None,
        };
        if let Some(path) = output.filter(|_| !cancelled) {
            let (sender, receiver) = mpsc::channel();
            let handle = std::thread::Builder::new()
                .name("hirari-render-import".to_owned())
                .spawn(move || {
                    let _ = sender.send(PreparedRenderedTrack::decode(path));
                });
            if handle.is_ok() {
                job.decoding = Some(receiver);
                self.render_in_place.replace(Some(job));
                self.render_caption
                    .set("Preparing the rendered clip…".to_owned());
                self.set_transport_feedback("Preparing the rendered clip…".to_owned());
                return;
            }
        }
        core.stem_batch_abort();
        let reason = if cancelled {
            "Render in place cancelled".to_owned()
        } else {
            match result {
                StemStep::Failed(reason) => format!("Render in place failed ({reason})"),
                _ => "Could not prepare the rendered clip".to_owned(),
            }
        };
        self.discard_render_in_place(job, reason);
    }

    pub(in crate::ameui) fn poll_render_in_place_import(&self) {
        let result = {
            let job = self.render_in_place.borrow();
            let Some(receiver) = job.as_ref().and_then(|job| job.decoding.as_ref()) else {
                return;
            };
            match receiver.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Err(anyhow::anyhow!("Render decoder stopped"))
                }
            }
        };
        let Some(job) = self.render_in_place.take() else {
            return;
        };
        if self.audio_export_cancelling.get() {
            drop(result);
            self.discard_render_in_place(job, "Render in place cancelled".to_owned());
            return;
        }
        let name = format!("{} RIP", job.source_name);
        let imported = result.and_then(|audio| {
            self.core
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("Audio engine is unavailable"))?
                .import_rendered_track(audio, &name)
        });
        match (imported, &self.core) {
            (Ok((track, region)), Some(core)) => {
                self.selected_clip.set(Some((track, region as i32)));
                self.piano_track.set(track);
                self.refresh_arrange_state(core);
                self.set_transport_feedback(format!("Rendered to {name}"));
                self.render_caption.set(format!("Rendered to {name}"));
            }
            (Err(error), _) => self.discard_render_in_place(job, error.to_string()),
            (Ok(_), None) => unreachable!("the import requires an engine"),
        }
    }

    fn discard_render_in_place(&self, job: RenderInPlaceJob, reason: String) {
        // This directory was exclusively allocated for this one render.
        let _ = std::fs::remove_dir_all(&job.directory);
        self.audio_export_cancelling.set(false);
        self.render_caption.set(reason.clone());
        self.set_transport_feedback(reason);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finish(app: &mut HirariAmeApp) {
        let deadline = std::time::Instant::now() + Duration::from_secs(12);
        while app.audio_export_busy() {
            if let Some(core) = app.core.clone() {
                app.poll_freeze(&core);
            }
            app.poll_render();
            assert!(
                std::time::Instant::now() < deadline,
                "render did not finish: {}",
                app.render_caption.get()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn inspector_freeze_survives_save_and_reload_and_can_be_released() {
        let context = StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let track = core.add_midi_track();
        core.set_midi_note(track, 69, 100, 0, 4096);
        app.show_genesis.set(false);
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        let directory =
            std::env::temp_dir().join(format!("hirari-ui-freeze-{}", std::process::id()));
        std::fs::create_dir(&directory).unwrap();
        let project = directory.join("Session.hirari");
        let path = project.to_str().unwrap();
        app.project_path.replace(Some(path.to_owned()));
        let viewport = ame_ui::app::Viewport {
            width: 1586,
            height: 984,
        };
        let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();

        // This harness cannot reuse full-bleed layout when an action replaces
        // the root with the freeze progress overlay.
        harness.set_full_bleed(false).unwrap();
        // Rebuild retained layout after the bleed toggle: without it
        // the freeze button's bounds stay at the (0,0) origin and the
        // harness click misses.
        harness.resize(viewport).unwrap();
        harness.refresh().expect("harness must rebuild");
        let freeze = harness.find_button("Freeze track").expect("freeze control");
        // Coordinate click misses when the retained layout reports
        // this ScrollView-child button at the panel edge; the
        // accessibility action activates the same button by node.
        let clicked = harness.click_button(freeze).unwrap()
            || harness
                .invoke_accessibility_action(freeze, ame_ui::testing::AccessibilityAction::Click)
                .unwrap();
        assert!(clicked);
        // The progress overlay with Cancel shows while the freeze
        // worker runs; a one-note track can finish inside the click
        // dispatch itself, in which case there is nothing to cancel.
        assert!(harness.find_button("Cancel").is_some() || core.is_track_frozen(track));
        finish(harness.app_mut());
        assert!(core.is_track_frozen(track));
        harness.resize(viewport).unwrap();
        assert!(harness.find_button("Unfreeze track").is_some());
        let undo = KeyModifiers {
            control: true,
            ..Default::default()
        };
        assert!(harness.press_key("z", undo).unwrap());
        assert!(!core.is_track_frozen(track));
        assert!(harness
            .press_key(
                "z",
                KeyModifiers {
                    shift: true,
                    ..undo
                }
            )
            .unwrap());
        assert!(core.is_track_frozen(track));
        core.save_project_v2(path, "Session", 120.0).unwrap();
        core.load_project_v2(path).unwrap();
        let app = harness.app_mut();
        app.refresh_arrange_state(&core);
        let reloaded = app
            .tracks
            .get()
            .iter()
            .find(|track| track.is_midi_track())
            .unwrap()
            .id;
        assert!(core.is_track_frozen(reloaded));
        app.piano_track.set(reloaded);
        harness.resize(viewport).unwrap();
        harness.refresh().expect("harness must rebuild");
        let unfreeze = harness
            .find_button("Unfreeze track")
            .expect("unfreeze control");
        let clicked = harness.click_button(unfreeze).unwrap()
            || harness
                .invoke_accessibility_action(unfreeze, ame_ui::testing::AccessibilityAction::Click)
                .unwrap();
        assert!(clicked);
        assert!(!core.is_track_frozen(reloaded));
        assert!(harness.find_button("Freeze track").is_some());
        assert!(harness.press_key("z", undo).unwrap());
        assert!(core.is_track_frozen(reloaded));
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn render_in_place_is_cancellable_and_commits_one_reloadable_track() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_audio_track();
        assert!(core.set_track_name(track, "Render Source"));
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/demo_audio/drums_short.wav");
        assert!(core.add_region_at_beat(track, source.to_str().unwrap(), 0.0));
        app.refresh_arrange_state(&core);
        let before = app.tracks.get().len();
        let directory = std::env::temp_dir().join(format!(
            "hirari-render-in-place-test-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let project = directory.join("session.hirari");
        let project_path = project.to_str().unwrap();
        app.project_path.replace(Some(project_path.to_owned()));

        let start = |app: &mut HirariAmeApp| {
            app.on_event(&AmeEvent::ActionInvoked {
                target: ame_ui::view::ViewId(0),
                action_id: format!("inspector.render.{track}"),
                value: None,
            });
            assert!(
                app.render_in_place.borrow().is_some(),
                "could not queue render: {}",
                app.render_caption.get()
            );
            assert_eq!(app.tracks.get().len(), before);
        };
        start(&mut app);
        app.cancel_audio_export();
        finish(&mut app);
        assert_eq!(app.tracks.get().len(), before);
        assert_eq!(
            std::fs::read_dir(directory.join("Rendered Audio"))
                .unwrap()
                .count(),
            0
        );

        start(&mut app);
        finish(&mut app);
        assert_eq!(app.tracks.get().len(), before + 1);
        let selected = app.selected_clip.get().expect("rendered clip selected");
        let output = app
            .tracks
            .get()
            .into_iter()
            .find(|track| track.id == selected.0)
            .unwrap();
        assert_eq!(output.name, "Render Source RIP");
        assert_eq!(output.clips.len(), 1);
        assert_eq!(output.clips[0].start_beat, 0.0);
        let render_dir = directory.join("Rendered Audio");
        let output_dir = std::fs::read_dir(&render_dir)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let asset = std::fs::read_dir(output_dir)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert!(core.validate_render_output(asset.to_str().unwrap(), true));
        core.undo();
        assert_eq!(HirariAmeApp::read_arrange_tracks(&core).len(), before);
        assert!(asset.is_file(), "redo still needs the rendered audio");
        core.redo();
        assert_eq!(HirariAmeApp::read_arrange_tracks(&core).len(), before + 1);
        assert!(core.save_project(project_path));
        let reopened = HirariCore::new_offline().unwrap();
        assert!(reopened.load_project(project_path));
        let tracks = HirariAmeApp::read_arrange_tracks(&reopened);
        assert!(tracks
            .iter()
            .any(|track| track.name == "Render Source RIP" && track.clips.len() == 1));
        std::fs::remove_dir_all(directory).unwrap();
    }
}
