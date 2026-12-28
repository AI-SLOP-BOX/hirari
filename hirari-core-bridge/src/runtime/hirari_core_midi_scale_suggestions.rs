/// Scale Assistant suggestions (Cubase-style): ranks the factory scales
/// against the selected track's scheduled notes using the pure
/// `ScaleAssistantEngine::suggest_scales` scorer and exposes the scales
/// the project key accepts.
impl HirariCore {
    pub fn suggest_scales_from_track_json(&self, track_id: u32, limit: u32) -> String {
        const ROOT_NAMES: [&str; 12] = [
            "C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B",
        ];
        if track_id == 0 {
            return serde_json::json!({
                "ok": false,
                "code": "invalid_track_id",
                "retryable": false,
            })
            .to_string();
        }
        let Ok(notes) = self.scheduled_midi_notes.lock() else {
            return serde_json::json!({
                "ok": false,
                "code": "midi_state_unavailable",
                "retryable": true,
            })
            .to_string();
        };
        let pitches: Vec<u8> = notes
            .iter()
            .filter(|note| note.track_id == track_id)
            .map(|note| note.pitch)
            .collect();
        drop(notes);
        if pitches.is_empty() {
            return serde_json::json!({
                "ok": false,
                "code": "midi_notes_not_found",
                "retryable": false,
                "track_id": track_id,
            })
            .to_string();
        }
        let limit = (limit as usize).clamp(1, 8);
        let mut suggestions: Vec<serde_json::Value> = Vec::new();
        for suggestion in
            crate::scale_assistant::ScaleAssistantEngine::suggest_scales(&pitches, 12 * 12)
        {
            let Some((scale_index, scale_name)) = scale_assistant_project_scale(suggestion.scale)
            else {
                continue;
            };
            suggestions.push(serde_json::json!({
                "root": suggestion.root,
                "root_name": ROOT_NAMES[(suggestion.root % 12) as usize],
                "scale_index": scale_index,
                "scale_name": scale_name,
                "outside_notes": suggestion.outside_notes,
            }));
            if suggestions.len() >= limit {
                break;
            }
        }
        serde_json::json!({
            "ok": true,
            "track_id": track_id,
            "notes": pitches.len(),
            "suggestions": suggestions,
        })
        .to_string()
    }
}

/// Maps a Scale Assistant scale onto the project tonal scale index and
/// its UI name; modes without a matching project scale are skipped.
fn scale_assistant_project_scale(scale: crate::scale_assistant::Scale) -> Option<(u32, &'static str)> {
    use crate::scale_assistant::Scale as S;
    match scale {
        S::Major => Some((0, "Major")),
        S::Minor => Some((1, "Minor")),
        S::HarmonicMinor => Some((2, "Harmonic Min")),
        S::MelodicMinor => Some((3, "Melodic Min")),
        S::Dorian => Some((4, "Dorian")),
        S::Phrygian => Some((5, "Phrygian")),
        S::Lydian => Some((6, "Lydian")),
        S::Mixolydian => Some((7, "Mixolydian")),
        S::Locrian => Some((9, "Locrian")),
        S::Pentatonic => Some((10, "Pentatonic Maj")),
        S::Chromatic | S::MinorPentatonic => None,
    }
}
