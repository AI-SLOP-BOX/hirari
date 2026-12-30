#[cfg(test)]
mod score_parts_export_tests {
    use super::*;

    #[test]
    fn score_parts_button_exports_one_pdf_per_midi_track_with_notes() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                assert!(core.apply_audio_config(48_000, 512));
                let first = core.add_midi_track();
                let second = core.add_midi_track();
                assert!(core.set_track_name(first, "Lead"));
                assert!(core.set_track_name(second, "Bass"));
                for (track, pitch) in [(first, 64u8), (second, 48u8)] {
                    let start = core.beats_to_samples(0.0);
                    let length = core.beats_to_samples(1.0);
                    core.set_midi_note(track, pitch, 100, start, length);
                    core.set_midi_note(track, pitch + 2, 96, core.beats_to_samples(1.0), length);
                }
                let directory = std::env::temp_dir().join(format!(
                    "hirari-score-parts-{}-{}",
                    std::process::id(),
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_nanos()
                ));
                std::fs::create_dir_all(&directory).unwrap();
                *app.project_path.borrow_mut() = Some(
                    directory
                        .join("parts-project.hirari")
                        .to_string_lossy()
                        .into_owned(),
                );
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.show_notation.set(true);
                app.piano_track.set(first);
                app.refresh_arrange_state(&core);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1800,
                        height: 1800,
                    },
                )
                .unwrap();
                let parts = harness
                    .find_button_by_action("notation.export_pdf_parts")
                    .expect("PARTS button must paint");
                assert!(harness.click_button(parts).unwrap());
                harness.refresh().unwrap();
                let status = harness.app().status.get();
                assert!(status.starts_with("SCORE PARTS EXPORTED: 2 PDF"), "status {status}");
                let parts_dir = directory.join("score-parts");
                let mut files: Vec<String> = std::fs::read_dir(&parts_dir)
                    .expect("score-parts folder")
                    .filter_map(|entry| entry.ok())
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .collect();
                files.sort();
                assert_eq!(files.len(), 2, "files {files:?}");
                assert!(files.iter().any(|name| name.ends_with("-Lead.pdf")), "{files:?}");
                assert!(files.iter().any(|name| name.ends_with("-Bass.pdf")), "{files:?}");
                for name in &files {
                    let bytes = std::fs::read(parts_dir.join(name)).unwrap();
                    assert!(bytes.starts_with(b"%PDF-1.4"), "{name} must be a PDF");
                }
                assert_eq!(harness.app().piano_track.get(), first);

                *harness.app().project_path.borrow_mut() = None;
                harness.refresh().unwrap();
                let parts = harness
                    .find_button_by_action("notation.export_pdf_parts")
                    .expect("PARTS button must repaint");
                assert!(harness.click_button(parts).unwrap());
                harness.refresh().unwrap();
                assert_eq!(
                    harness.app().status.get(),
                    "SCORE PARTS EXPORT FAILED: save the project first"
                );
                let _ = std::fs::remove_dir_all(&directory);
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
