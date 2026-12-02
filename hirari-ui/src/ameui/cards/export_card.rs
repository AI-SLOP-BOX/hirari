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
        let musicxml_button = ButtonView::new("MUSICXML")
            .content(export_action("MusicXML", "note"))
            .action_id("export.musicxml")
            .secondary()
            .on_press(move |_| {
                let dialog = ame_ui::platform::NativeFileDialog::new()
                    .set_file_name("project.musicxml")
                    .add_filter("MusicXML", &["musicxml", "xml"]);
                let pending = musicxml_pending.clone();
                dialog.save_file_async(move |path| {
                    if let Some(path) = path {
                        if let Ok(mut slot) = pending.lock() {
                            *slot = Some(path);
                        }
                    }
                });
            });
        let midi_pending = self.pending_midi.clone();
        let midi_button = ButtonView::new("MIDI")
            .content(export_action("MIDI", "midi"))
            .action_id("export.midi")
            .secondary()
            .on_press(move |_| {
                let dialog = ame_ui::platform::NativeFileDialog::new()
                    .set_file_name("project.mid")
                    .add_filter("MIDI file", &["mid", "midi"]);
                let pending = midi_pending.clone();
                dialog.save_file_async(move |path| {
                    if let Some(path) = path {
                        if let Ok(mut slot) = pending.lock() {
                            *slot = Some(path);
                        }
                    }
                });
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
        View::Card(vec![View::VStack(vec![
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
                cancel_button.into(),
            ]),
            View::Caption(self.render_caption.get()),
            View::Caption(
                self.audio_export_destination
                    .get()
                    .map(|path| path.display().to_string())
                    .unwrap_or_default(),
            ),
        ])])
    }
}

fn export_action(label: &str, glyph: &str) -> View {
    View::HStack(vec![
        icon(glyph).frame(Some(14), Some(14)),
        View::Text(label.to_owned()),
    ])
    .padding(7)
}
