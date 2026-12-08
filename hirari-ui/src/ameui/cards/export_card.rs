//! View cards for the AmeUI shell.
use crate::ameui::*;
impl HirariAmeApp {
    pub(crate) fn export_card_view(&self) -> View {
        let busy = self.audio_export_busy();
        let render_format = self.export_format.clone();
        let format = SelectView::new(
            render_format.get().to_string(),
            [0, 3, 2, 1]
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
            .disabled(busy);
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
        // Export queue: QUEUE MIX enqueues one WAV mixdown job (format
        // bit depth + project rate, -23 LUFS target); RUN QUEUE picks a
        // folder and the poll executes the queue transactionally.
        let queue_core = self.core.clone();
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
                let bit_depth = match queue_format.get() {
                    3 => 24,
                    2 | 1 => 32,
                    _ => 16,
                };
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
                let job = serde_json::json!({
                    "name": format!("{base}-mix"),
                    "codec": "WAV",
                    "bit_depth": bit_depth,
                    "sample_rate": sample_rate,
                    "normalize": false,
                    "lufs_target": -23.0,
                });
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
        let mut rows = vec![
            View::HStack(vec![icon("export"), View::Text("Export".to_owned())]),
            View::HStack(vec![
                View::Caption("Format".to_owned()),
                View::from(format).frame(Some(188), None),
                View::Caption("Mix / stem tail".to_owned()),
                View::from(tail).frame(Some(88), None),
            ]),
            View::HStack(vec![
                render_button.into(),
                cycle_button.into(),
                stems_button.into(),
                View::Spacer,
                midi_button.into(),
                musicxml_button.into(),
                pause_button.into(),
                resume_button.into(),
                cancel_button.into(),
            ]),
            View::HStack(vec![
                queue_button.into(),
                queue_run_button.into(),
                View::Caption(self.export_queue_readout.get()),
            ]),
        ];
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
