// Piano workspace card assembly: the roll card stays focused on the
// primary toolbar, while the expanded advanced tools dock as a
// separate right-hand MIDI TOOLS panel beside it.

/// Entering the MIDI workspace should not land on an empty piano roll
/// just because the last touched track was audio: pick the first MIDI
/// or Instrument track when the current editor track cannot hold notes.
pub(in crate::ameui) fn pick_midi_track_on_workspace_enter(
    screen: &str,
    tracks: &State<Vec<crate::ui_shared::arrange_model::ArrangeTrack>>,
    piano_track: &State<u32>,
) {
    if screen != "MIDI" {
        return;
    }
    let list = tracks.get();
    let current = piano_track.get();
    let editable = list
        .iter()
        .find(|track| track.id == current)
        .is_some_and(|track| matches!(track.kind.trim(), "Midi" | "Instrument"));
    if editable {
        return;
    }
    if let Some(track) = list
        .iter()
        .find(|track| matches!(track.kind.trim(), "Midi" | "Instrument"))
    {
        piano_track.set(track.id);
    }
}

impl HirariAmeApp {
    pub(in crate::ameui) fn select_midi_track_for_midi_workspace(&self) {
        pick_midi_track_on_workspace_enter(
            &self.workspace_screen.get(),
            &self.tracks,
            &self.piano_track,
        );
    }

    pub(in crate::ameui) fn piano_workspace_card(
        &self,
        piano_selector: View,
        piano_window_header: View,
        advanced_panel: Option<View>,
    ) -> View {
        let canvas_height = if self.compact_layout.get() { 260 } else { 420 };
        let piano_body = View::Card(vec![View::VStack(vec![
            piano_selector,
            piano_window_header,
            View::canvas("piano").frame(None, Some(canvas_height)),
        ])]);
        match advanced_panel {
            Some(tools_panel) => View::HStack(vec![
                piano_body.grow(1),
                tools_panel.frame(
                    Some(if self.compact_layout.get() { 300 } else { 420 }),
                    None,
                ),
            ]),
            None => piano_body,
        }
    }
}

#[cfg(test)]
mod piano_workspace_entry_tests {
    use super::*;

    #[test]
    fn entering_midi_workspace_picks_a_note_track_only_when_needed() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let audio = core.add_audio_track();
        let midi = core.add_midi_track();
        app.refresh_arrange_state(&core);
        app.piano_track.set(audio);
        app.workspace_screen.set("MIDI".to_owned());
        app.select_midi_track_for_midi_workspace();
        assert_eq!(app.piano_track.get(), midi, "audio track hands over to MIDI track");

        // Already on a MIDI track: keep the user's explicit choice.
        let second = core.add_midi_track();
        app.refresh_arrange_state(&core);
        app.piano_track.set(second);
        app.select_midi_track_for_midi_workspace();
        assert_eq!(app.piano_track.get(), second);

        // Other workspaces are left untouched.
        app.piano_track.set(audio);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.select_midi_track_for_midi_workspace();
        assert_eq!(app.piano_track.get(), audio);
    }
}
