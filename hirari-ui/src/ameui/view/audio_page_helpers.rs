// Helpers for the AUDIO workspace page assembly.

impl HirariAmeApp {
    /// True when the selected clip is an audio region (not MIDI): the
    /// AUDIO page stacks the full edit and flex cards only then, and
    /// keeps their empty hints side by side otherwise.
    pub(in crate::ameui) fn has_selected_audio_clip(&self) -> bool {
        self.selected_clip.get().is_some_and(|(track_id, clip_id)| {
            self.tracks.get().iter().any(|track| {
                track.id == track_id
                    && track
                        .clips
                        .iter()
                        .any(|clip| clip.id == clip_id && !clip.midi)
            })
        })
    }
}
