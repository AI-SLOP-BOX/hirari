
impl HirariAmeApp {
    /// Exports one multi-page raster PDF per MIDI/instrument track with notes
    /// into `<project folder>/score-parts`, naming files by track id and name.
    /// The selection and note mirror are restored afterwards.
    pub(in crate::ameui) fn export_score_pdf_parts(&self) -> Result<(usize, usize), String> {
        let Some(core) = &self.core else {
            return Err("engine unavailable".to_owned());
        };
        let project = self.project_path.borrow().clone();
        let Some(project) = project.filter(|path| !path.trim().is_empty()) else {
            return Err("save the project first".to_owned());
        };
        let directory = std::path::Path::new(&project)
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."))
            .join("score-parts");
        std::fs::create_dir_all(&directory)
            .map_err(|error| format!("score-parts folder failed: {error}"))?;
        let layout: serde_json::Value =
            serde_json::from_str(&core.get_project_layout_json())
                .map_err(|error| format!("layout JSON: {error}"))?;
        let tracks: Vec<(u32, String)> = layout
            .as_array()
            .map(|tracks| {
                tracks
                    .iter()
                    .filter_map(|track| {
                        let kind = track.get("type").and_then(serde_json::Value::as_str)?;
                        if !matches!(kind, "Midi" | "Instrument") {
                            return None;
                        }
                        let id = u32::try_from(track.get("id")?.as_u64()?).ok()?;
                        let name = track
                            .get("name")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or_default()
                            .trim()
                            .to_owned();
                        Some((id, name))
                    })
                    .collect()
            })
            .unwrap_or_default();
        if tracks.is_empty() {
            return Err("no MIDI tracks".to_owned());
        }
        let all_notes = parse_midi_notes(&core.midi_notes_json(), |samples| {
            core.samples_to_beats(samples)
        });
        let saved_track = self.piano_track.get();
        let saved_notes = self.piano_notes.get();
        let mut exported = 0usize;
        let mut skipped = 0usize;
        let mut first_error: Option<String> = None;
        for (track_id, name) in &tracks {
            let notes: Vec<PianoNote> = all_notes
                .iter()
                .filter(|note| note.track_id == *track_id)
                .cloned()
                .collect();
            if notes.is_empty() {
                skipped += 1;
                continue;
            }
            let safe: String = name
                .chars()
                .map(|ch| {
                    if ch.is_ascii_alphanumeric() || ch == '-' {
                        ch
                    } else {
                        '_'
                    }
                })
                .collect();
            let safe = safe.trim_matches('_');
            let safe = if safe.is_empty() {
                "track".to_owned()
            } else {
                safe.chars().take(40).collect()
            };
            let path = directory.join(format!("part-{track_id:02}-{safe}.pdf"));
            self.piano_track.set(*track_id);
            self.piano_notes.set(notes);
            match self.export_score_pdf_all(&path) {
                Ok(()) => exported += 1,
                Err(error) => {
                    if first_error.is_none() {
                        first_error = Some(error);
                    }
                }
            }
        }
        self.piano_track.set(saved_track);
        self.piano_notes.set(saved_notes);
        if let Some(error) = first_error {
            return Err(error);
        }
        if exported == 0 {
            return Err("no track had notes".to_owned());
        }
        Ok((exported, skipped))
    }
}
