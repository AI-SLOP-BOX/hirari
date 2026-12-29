impl HirariAmeApp {
    /// Logical-editor style selection presets for the MIDI page: pick
    /// notes on the edited track by rule without editing anything.
    pub(in crate::ameui) fn piano_select_tool_buttons(&self) -> Vec<View> {
        const RULES: [(&str, &str, &str, &str); 11] = [
            (
                "ALL",
                "piano.select_tool.all",
                "Select every note on this track",
                "all",
            ),
            (
                "SAME PITCH",
                "piano.select_tool.same_pitch",
                "Select every note on this track with the primary note's pitch",
                "same",
            ),
            (
                "HIGHER",
                "piano.select_tool.higher",
                "Select notes on this track above the primary note's pitch",
                "higher",
            ),
            (
                "LOWER",
                "piano.select_tool.lower",
                "Select notes on this track below the primary note's pitch",
                "lower",
            ),
            (
                "SHORT",
                "piano.select_tool.short",
                "Select notes shorter than one snap step",
                "short",
            ),
            (
                "IN CYCLE",
                "piano.select_tool.cycle",
                "Select notes overlapping the cycle range",
                "cycle",
            ),
            (
                "IN SCALE",
                "piano.select_tool.in_scale",
                "Select notes on this track that belong to the project scale",
                "in_scale",
            ),
            (
                "OUT SCALE",
                "piano.select_tool.out_scale",
                "Select notes on this track outside the project scale",
                "out_scale",
            ),
            (
                "MUTED",
                "piano.select_tool.muted",
                "Select every muted note on this track",
                "muted",
            ),
            (
                "LONG",
                "piano.select_tool.long",
                "Select notes longer than one snap step on this track",
                "long",
            ),
            (
                "INVERT",
                "piano.select_tool.invert",
                "Invert the current note selection on this track",
                "invert",
            ),
        ];
        let notes_state = self.piano_notes.clone();
        let selected_state = self.selected_note.clone();
        let multi_state = self.selected_notes.clone();
        let track_state = self.piano_track.clone();
        let snap_state = self.arrange_snap_division.clone();
        let cycle_start = self.cycle_start_beats.clone();
        let cycle_end = self.cycle_end_beats.clone();
        let status = self.status.clone();
        let core = self.core.clone();
        RULES
            .into_iter()
            .map(|(label, action, tooltip, rule)| {
                let notes_state = notes_state.clone();
                let selected_state = selected_state.clone();
                let multi_state = multi_state.clone();
                let track_state = track_state.clone();
                let snap_state = snap_state.clone();
                let cycle_start = cycle_start.clone();
                let cycle_end = cycle_end.clone();
                let status = status.clone();
                let core = core.clone();
                ButtonView::new(label)
                    .content(View::Text(label.to_owned()).font_size(11))
                    .action_id(action)
                    .secondary()
                    .tooltip(tooltip)
                    .on_press(move |_| {
                        let notes = notes_state.get();
                        let track_id = track_state.get();
                        let on_track: Vec<usize> = notes
                            .iter()
                            .enumerate()
                            .filter(|(_, note)| note.track_id == track_id)
                            .map(|(index, _)| index)
                            .collect();
                        if on_track.is_empty() {
                            status.set("NO NOTES ON THIS TRACK".to_owned());
                            return;
                        }
                        let primary = selected_state.get().filter(|index| {
                            notes
                                .get(*index)
                                .is_some_and(|note| note.track_id == track_id)
                        });
                        let grid = 4.0 / f64::from(snap_state.get().max(1.0));
                        let current_primary = selected_state.get();
                        let current_multi = multi_state.get();
                        let mut chosen: Vec<usize> = match rule {
                            "all" => on_track.clone(),
                            "same" => {
                                let Some(index) = primary else {
                                    status.set("SELECT A NOTE FIRST".to_owned());
                                    return;
                                };
                                let pitch = notes[index].pitch;
                                on_track
                                    .iter()
                                    .copied()
                                    .filter(|i| notes[*i].pitch == pitch)
                                    .collect()
                            }
                            "higher" | "lower" => {
                                let Some(index) = primary else {
                                    status.set("SELECT A NOTE FIRST".to_owned());
                                    return;
                                };
                                let pitch = notes[index].pitch;
                                on_track
                                    .iter()
                                    .copied()
                                    .filter(|i| {
                                        if rule == "higher" {
                                            notes[*i].pitch > pitch
                                        } else {
                                            notes[*i].pitch < pitch
                                        }
                                    })
                                    .collect()
                            }
                            "short" => on_track
                                .iter()
                                .copied()
                                .filter(|i| f64::from(notes[*i].length_beats) < grid - 1.0e-4)
                                .collect(),
                            "muted" => on_track
                                .iter()
                                .copied()
                                .filter(|i| notes[*i].muted)
                                .collect(),
                            "long" => on_track
                                .iter()
                                .copied()
                                .filter(|i| f64::from(notes[*i].length_beats) > grid + 1.0e-4)
                                .collect(),
                            "invert" => on_track
                                .iter()
                                .copied()
                                .filter(|i| {
                                    current_primary != Some(*i) && !current_multi.contains(i)
                                })
                                .collect(),
                            "in_scale" | "out_scale" => {
                                let Some(core) = &core else {
                                    status.set("NO SCALE".to_owned());
                                    return;
                                };
                                let want_in = rule == "in_scale";
                                on_track
                                    .iter()
                                    .copied()
                                    .filter(|i| {
                                        core.is_note_in_tonal_scale(i32::from(notes[*i].pitch))
                                            == want_in
                                    })
                                    .collect()
                            }
                            _ => {
                                let start = f64::from(cycle_start.get());
                                let end = f64::from(cycle_end.get());
                                if end <= start {
                                    status.set("NO CYCLE RANGE".to_owned());
                                    return;
                                }
                                on_track
                                    .iter()
                                    .copied()
                                    .filter(|i| {
                                        let note = &notes[*i];
                                        let note_start = f64::from(note.start_beat);
                                        let note_end = note_start + f64::from(note.length_beats);
                                        note_start < end && note_end > start
                                    })
                                    .collect()
                            }
                        };
                        if chosen.is_empty() {
                            status.set(match rule {
                                "in_scale" => "NO NOTES IN SCALE".to_owned(),
                                "out_scale" => "ALL NOTES IN SCALE".to_owned(),
                                "invert" => "ALL NOTES SELECTED".to_owned(),
                                _ => format!("NO NOTES MATCH {label}"),
                            });
                            return;
                        }
                        let chosen_primary = primary
                            .filter(|index| chosen.contains(index))
                            .unwrap_or(chosen[0]);
                        let mut extras: Vec<usize> = chosen
                            .iter()
                            .copied()
                            .filter(|index| *index != chosen_primary)
                            .collect();
                        chosen.sort_unstable();
                        extras.retain(|index| *index != chosen_primary);
                        status.set(format!("SELECTED {} NOTES · {label}", chosen.len()));
                        selected_state.set(Some(chosen_primary));
                        multi_state.set(extras);
                    })
                    .into()
            })
            .collect()
    }
}
