//! View cards for the AmeUI shell.
use crate::ameui::*;
impl HirariAmeApp {
    pub(crate) fn export_card_view(&self) -> View {
        let busy = self.audio_export_busy();
        let render_format = self.export_format.clone();
        let format_code = render_format.get();
        let format = SelectView::new(
            render_format.get().to_string(),
            [0, 3, 2, 1, 4, 5, 6, 7]
                .into_iter()
                .map(|code| SelectOption::new(code.to_string(), render_format_label(code)))
                .collect::<Vec<_>>(),
        )
        .action_id("export.format")
        .disabled(busy)
        .on_change(move |value| {
            if let Ok(code) = value.parse() {
                render_format.set(code);
            }
        });
        let render_tail = self.export_tail_index.clone();
        let tail = SelectView::new(
            render_tail.get().to_string(),
            ["None", "1 s", "2 s", "5 s", "10 s", "30 s"]
                .into_iter()
                .enumerate()
                .map(|(index, label)| SelectOption::new(index.to_string(), label))
                .collect::<Vec<_>>(),
        )
        .action_id("export.tail")
        .disabled(busy)
        .on_change(move |value| {
            if let Ok(index) = value.parse() {
                render_tail.set(index);
            }
        });
        // FLAC/AIFF/MP3/AAC (codes 4-7): Mix/Cycle encode through the
        // bounce-scratch + settle-encode path (polling_render), the
        // queue encodes natively, but Stems still publishes WAV-family
        // files only (engine formats 0-3), so Stems alone disables
        // while an encoder format is selected. The caption below
        // says so instead of silently writing WAV stems.
        let queue_only_format =
            crate::ui_shared::render_ops::is_queue_only_render_format(format_code);
        let lossy_format = crate::ui_shared::render_ops::is_lossy_render_format(format_code);
        let core_ptr = self
            .core
            .as_deref()
            .map(|core| core as *const HirariCore as usize)
            .unwrap_or(0);
        let render_button = ButtonView::new("Export mix…")
            .content(export_action("Mix…", "waveform"))
            .action_id("export.render")
            .primary()
            .disabled(busy);
        let cycle_button = ButtonView::new("Export cycle…")
            .content(export_action("Cycle…", "loop"))
            .action_id("export.bounce_selection")
            .secondary()
            .disabled(busy);
        let stems_button = ButtonView::new("Export stems…")
            .content(export_action("Stems…", "mixer"))
            .action_id("export.stems")
            .secondary()
            .disabled(busy || queue_only_format);
        let musicxml_pending = self.pending_musicxml.clone();
        let musicxml_busy = dialog_slot_pending(&musicxml_pending);
        let musicxml_save_dialog_open = self.save_dialog_open.clone();
        let musicxml_button = ButtonView::new("MUSICXML")
            .content(export_action("MusicXML", "note"))
            .action_id("export.musicxml")
            .secondary()
            .disabled(musicxml_busy)
            .on_press(move |_| {
                if musicxml_save_dialog_open.get() || dialog_slot_pending(&musicxml_pending) {
                    return;
                }
                let dialog = ame_ui::platform::NativeFileDialog::new()
                    .set_file_name("project.musicxml")
                    .add_filter("MusicXML", &["musicxml", "xml"]);
                store_dialog_handle(&musicxml_pending, dialog.save_file_handle());
            });
        let midi_pending = self.pending_midi.clone();
        let midi_busy = dialog_slot_pending(&midi_pending);
        let midi_save_dialog_open = self.save_dialog_open.clone();
        let midi_button = ButtonView::new("MIDI")
            .content(export_action("MIDI", "midi"))
            .action_id("export.midi")
            .secondary()
            .disabled(midi_busy)
            .on_press(move |_| {
                if midi_save_dialog_open.get() || dialog_slot_pending(&midi_pending) {
                    return;
                }
                let dialog = ame_ui::platform::NativeFileDialog::new()
                    .set_file_name("project.mid")
                    .add_filter("MIDI file", &["mid", "midi"]);
                store_dialog_handle(&midi_pending, dialog.save_file_handle());
            });
        // Export queue: QUEUE MIX enqueues one mixdown job in the
        // selected format's codec (WAV variants today, plus FLAC /
        // AIFF / MP3 / AAC; lossy jobs carry the bitrate selector's
        // kbps) at project rate with a -23 LUFS target; RUN QUEUE
        // picks a folder and the poll executes the queue.
        let queue_core = self.core.clone();
        let queue_core_ptr = core_ptr;
        let queue_format = self.export_format.clone();
        let queue_rate = self.sample_rate.clone();
        let queue_count = self.export_queue_count.clone();
        let queue_project = self.untitled_project_name.clone();
        let queue_status = self.status.clone();
        let queue_feedback = self.transport_feedback.clone();
        let queue_button = ButtonView::new("Queue mix")
            .content(export_action("Queue mix", "list"))
            .action_id("export.queue_mix")
            .secondary()
            .disabled(busy)
            .on_press(move |_| {
                let Some(core) = &queue_core else { return };
                let (codec, bit_depth) =
                    crate::ui_shared::render_ops::queue_codec_for_render_format(queue_format.get());
                let sample_rate = match queue_rate.get().round() as u32 {
                    44_100 | 48_000 | 88_200 | 96_000 | 192_000 => queue_rate.get().round() as u32,
                    _ => 48_000,
                };
                let base = queue_project.get();
                let base = if base.trim().is_empty() {
                    "hirari".to_owned()
                } else {
                    base.chars()
                        .map(|c| {
                            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                                c
                            } else {
                                '-'
                            }
                        })
                        .collect()
                };
                let mut job = serde_json::json!({
                    "name": format!("{base}-mix"),
                    "codec": codec,
                    "bit_depth": bit_depth,
                    "sample_rate": sample_rate,
                    "normalize": false,
                    "lufs_target": -23.0,
                });
                // Lossy jobs carry the bitrate selector's choice;
                // WAV/AIFF/FLAC jobs keep today's exact job shape.
                if crate::ui_shared::render_ops::is_lossy_render_format(queue_format.get()) {
                    job["bitrate_kbps"] =
                        serde_json::json!(queue_lossy_bitrate(queue_core_ptr, queue_format.get()));
                }
                let response: serde_json::Value =
                    serde_json::from_str(&core.enqueue_export_job_json(&job.to_string()))
                        .unwrap_or_default();
                if response["ok"].as_bool().unwrap_or(false) {
                    let queued = response["queued"].as_u64().unwrap_or(0);
                    queue_count.set(queued as u32);
                    queue_status.set(format!("QUEUED MIX · {queued} JOB(S)"));
                } else {
                    let detail = response["error"]
                        .as_str()
                        .or_else(|| response["code"].as_str())
                        .unwrap_or("rejected");
                    queue_feedback.set(Some(format!("Export queue rejected: {detail}")));
                }
            });
        let queue_pending = self.pending_export_queue.clone();
        let queue_busy = dialog_slot_pending(&queue_pending);
        let queue_save_dialog_open = self.save_dialog_open.clone();
        let queue_run_button = ButtonView::new("Run export queue")
            .content(export_action("Run queue…", "play"))
            .action_id("export.queue_run")
            .secondary()
            .disabled(busy || self.export_queue_count.get() == 0 || queue_busy)
            .on_press(move |_| {
                if queue_save_dialog_open.get() || dialog_slot_pending(&queue_pending) {
                    return;
                }
                let dialog = ame_ui::platform::NativeFileDialog::new();
                store_dialog_handle(&queue_pending, dialog.pick_folder_handle());
            });
        // Pause/resume the in-flight bounce: the poll already renders
        // state 6 as "Export paused"; these buttons drive the engine
        // bounce pause/resume and enable only in the matching state.
        let bounce_state = self
            .core
            .as_ref()
            .and_then(|core| core.bounce_snapshot())
            .map(|snapshot| snapshot.state);
        let pause_core = self.core.clone();
        let pause_feedback = self.transport_feedback.clone();
        let pause_button = ButtonView::new("Pause export")
            .content(export_action("Pause", "pause"))
            .action_id("export.pause")
            .secondary()
            .disabled(!matches!(bounce_state, Some(1 | 2)))
            .on_press(move |_| {
                let Some(core) = &pause_core else { return };
                if !core.pause_render() {
                    pause_feedback.set(Some("Export could not be paused".to_owned()));
                }
            });
        let resume_core = self.core.clone();
        let resume_feedback = self.transport_feedback.clone();
        let resume_button = ButtonView::new("Resume export")
            .content(export_action("Resume", "play"))
            .action_id("export.resume")
            .secondary()
            .disabled(bounce_state != Some(6))
            .on_press(move |_| {
                let Some(core) = &resume_core else { return };
                if !core.resume_render() {
                    resume_feedback.set(Some("Export could not be resumed".to_owned()));
                }
            });
        let cancel_button = ButtonView::new("Cancel export")
            .content(export_action("Cancel", "close"))
            .action_id("export.cancel")
            .secondary()
            .disabled(
                self.audio_export_cancelling.get()
                    || (!self.audio_export_active.get()
                        && !self.stem_export_active.get()
                        && self.render_in_place.borrow().is_none()),
            );
        // Lossy bitrate selector, painted only for MP3/AAC (the card
        // idiom: a caption + framed select beside its format row).
        let bitrate_row = if lossy_format {
            let kbps = queue_lossy_bitrate(core_ptr, format_code);
            let bitrate_core_ptr = core_ptr;
            let bitrate = SelectView::new(
                kbps.to_string(),
                crate::ui_shared::render_ops::lossy_bitrate_options(format_code)
                    .iter()
                    .map(|value| SelectOption::new(value.to_string(), format!("{value} kbps")))
                    .collect::<Vec<_>>(),
            )
            .action_id("export.queue_bitrate")
            .disabled(busy)
            .on_change(move |value| {
                if let Ok(kbps) = value.parse() {
                    set_queue_lossy_bitrate(bitrate_core_ptr, kbps);
                }
            });
            Some(View::HStack(vec![
                View::Caption("Bitrate".to_owned()),
                View::from(bitrate).frame(Some(96), None),
            ]))
        } else {
            None
        };
        let mut rows = vec![
            View::HStack(vec![icon("export"), View::Text("Export".to_owned())]),
            View::HStack(vec![
                View::Caption("Format".to_owned()),
                View::from(format).frame(Some(188), None),
                View::Caption("Mix / stem tail".to_owned()),
                View::from(tail).frame(Some(88), None),
            ]),
        ];
        if let Some(bitrate_row) = bitrate_row {
            rows.push(bitrate_row);
        }
        rows.push(View::HStack(vec![
            render_button.into(),
            cycle_button.into(),
            stems_button.into(),
            View::Spacer,
            midi_button.into(),
            musicxml_button.into(),
            pause_button.into(),
            resume_button.into(),
            cancel_button.into(),
        ]));
        rows.push(View::HStack(vec![
            queue_button.into(),
            queue_run_button.into(),
            View::Caption(self.export_queue_readout.get()),
        ]));
        if queue_only_format {
            rows.push(View::Caption(
                "Stems export WAV only — FLAC / AIFF / MP3 / AAC via Mix or the queue".to_owned(),
            ));
        }
        // Idle state has neither a render caption nor a destination:
        // omit both rows instead of spending two caption heights (and
        // their stack spacing) on empty text.
        let render_caption = self.render_caption.get();
        if !render_caption.is_empty() {
            rows.push(View::Caption(render_caption));
        }
        let destination = self
            .audio_export_destination
            .get()
            .map(|path| path.display().to_string())
            .unwrap_or_default();
        if !destination.is_empty() {
            rows.push(View::Caption(destination));
        }
        View::Card(vec![View::VStack(rows)])
    }
}

fn export_action(label: &str, glyph: &str) -> View {
    View::HStack(vec![
        icon(glyph).frame(Some(14), Some(14)),
        View::Text(label.to_owned()),
    ])
    .padding(7)
}

/// Lossy bitrate choice for the queue button, keyed by core identity
/// (the app struct has no field for it and cards keep such prefs in
/// thread-locals — see the pool card's snapshot cache). A stale key
/// (new core) falls back to the format's default bitrate.
thread_local! {
    static QUEUE_LOSSY_BITRATE: std::cell::Cell<(usize, u16)> =
        const { std::cell::Cell::new((0, 0)) };
}

pub(crate) fn queue_lossy_bitrate(core_ptr: usize, format: u32) -> u16 {
    let options = crate::ui_shared::render_ops::lossy_bitrate_options(format);
    if options.is_empty() {
        return 0;
    }
    let (stored_ptr, stored) = QUEUE_LOSSY_BITRATE.with(|slot| slot.get());
    if stored_ptr == core_ptr && options.contains(&stored) {
        stored
    } else {
        crate::ui_shared::render_ops::default_lossy_bitrate(format)
    }
}

fn set_queue_lossy_bitrate(core_ptr: usize, kbps: u16) {
    QUEUE_LOSSY_BITRATE.with(|slot| slot.set((core_ptr, kbps)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_bitrate_defaults_and_validates_against_options() {
        // Unknown core pointer: per-format defaults (MP3 320, AAC 256).
        assert_eq!(queue_lossy_bitrate(usize::MAX - 1, 6), 320);
        assert_eq!(queue_lossy_bitrate(usize::MAX - 1, 7), 256);
        // Non-lossy formats carry no bitrate.
        assert_eq!(queue_lossy_bitrate(usize::MAX - 1, 0), 0);
        assert_eq!(queue_lossy_bitrate(usize::MAX - 1, 4), 0);
        // A stored choice serves its own core/format only.
        set_queue_lossy_bitrate(4242, 128);
        assert_eq!(queue_lossy_bitrate(4242, 6), 128);
        assert_eq!(queue_lossy_bitrate(4242, 7), 128);
        assert_eq!(queue_lossy_bitrate(4243, 6), 320);
        // An out-of-options stored value falls back to the default.
        set_queue_lossy_bitrate(4242, 999);
        assert_eq!(queue_lossy_bitrate(4242, 6), 320);
    }

    #[test]
    fn export_card_queue_button_enqueues_selected_codec() {
        // One fresh harness per format: switching formats changes the
        // card's row structure (bitrate row / queue caption), which a
        // single retained-layout harness cannot reconcile mid-test.
        for (format, codec, bitrate) in [
            (0u32, "WAV", None),
            (4, "FLAC", None),
            (6, "MP3", Some(320)),
            (7, "AAC", Some(256)),
        ] {
            let context = ame_ui::app::StateContext::default();
            let mut app = crate::ameui::create_app(&context, None, None);
            let core = app.core.clone().expect("headless core must initialize");
            app.show_genesis.set(false);
            app.workspace_screen.set("PROJECT".to_owned());
            app.export_format.set(format);
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1240,
                    height: 1400,
                },
            )
            .unwrap();
            let button = harness
                .find_button("Queue mix")
                .expect("queue button must paint");
            assert!(
                harness.click_button(button).unwrap(),
                "queue button must engage for {codec}"
            );
            let snapshot: serde_json::Value =
                serde_json::from_str(&core.export_queue_snapshot_json()).unwrap();
            let jobs = snapshot["jobs"].as_array().unwrap();
            assert_eq!(jobs.len(), 1, "codec {codec}: {snapshot}");
            assert_eq!(jobs[0]["codec"], codec, "snapshot: {snapshot}");
            // Snapshot re-serializes the struct, so non-lossy jobs read
            // back bitrate 0 (the UI enqueues no bitrate field for them).
            let expected_bitrate = bitrate.unwrap_or(0);
            assert_eq!(
                jobs[0]["bitrate_kbps"], expected_bitrate,
                "job: {}",
                jobs[0]
            );
        }
    }
}
