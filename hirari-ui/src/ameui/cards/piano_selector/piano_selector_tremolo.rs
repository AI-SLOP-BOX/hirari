(|| {

        // Tremolo cycler (batch 516): none -> 1 -> 2 -> 3 slashes.
        {
            let tremolo_core = self.core.clone();
            let tremolo_notes = self.piano_notes.clone();
            let tremolo_selected = self.selected_note.clone();
            let tremolo_multi = self.selected_notes.clone();
            let tremolo_track = self.piano_track.clone();
            let tremolo_locked = self.arrange_locked.clone();
            let tremolo_feedback = self.transport_feedback.clone();
            let tremolo_status = self.status.clone();
            let tremolo_button = ButtonView::new("TREMOLO")
                .action_id("piano.cycle_tremolo")
                .secondary()
                .tooltip("Cycle the tremolo slashes on the selected note(s) on this track: none, 1, 2, 3 (one undo entry)")
                .on_press(move |_| {
                    let Some(core) = &tremolo_core else { return };
                    crate::ameui::shell::draw_piano::cycle_tremolo_on_selected_notes(
                        core,
                        &tremolo_notes,
                        &tremolo_selected,
                        &tremolo_multi,
                        &tremolo_track,
                        &tremolo_locked,
                        &tremolo_feedback,
                        &tremolo_status,
                    );
                });
            piano_ornament_buttons.push(tremolo_button.into());
        }
        // Glissando toggle (batch 517): pairs the selection's
        // first and last notes (press again to clear both flags).
        {
            let gliss_core = self.core.clone();
            let gliss_notes = self.piano_notes.clone();
            let gliss_selected = self.selected_note.clone();
            let gliss_multi = self.selected_notes.clone();
            let gliss_track = self.piano_track.clone();
            let gliss_locked = self.arrange_locked.clone();
            let gliss_feedback = self.transport_feedback.clone();
            let gliss_status = self.status.clone();
            let gliss_button = ButtonView::new("GLISS")
                .action_id("piano.toggle_gliss")
                .secondary()
                .tooltip("Toggle a glissando from the first to the last selected note on this track (one undo entry)")
                .on_press(move |_| {
                    let Some(core) = &gliss_core else { return };
                    crate::ameui::shell::draw_piano::toggle_gliss_on_selected_notes(
                        core,
                        &gliss_notes,
                        &gliss_selected,
                        &gliss_multi,
                        &gliss_track,
                        &gliss_locked,
                        &gliss_feedback,
                        &gliss_status,
                    );
                });
            piano_ornament_buttons.push(gliss_button.into());
        }
        // Cue toggle (batch 518): smaller heads on the
        // effective selection (press again to clear).
        {
            let cue_core = self.core.clone();
            let cue_notes = self.piano_notes.clone();
            let cue_selected = self.selected_note.clone();
            let cue_multi = self.selected_notes.clone();
            let cue_track = self.piano_track.clone();
            let cue_locked = self.arrange_locked.clone();
            let cue_feedback = self.transport_feedback.clone();
            let cue_status = self.status.clone();
            let cue_button = ButtonView::new("CUE")
                .action_id("piano.toggle_cue")
                .secondary()
                .tooltip("Mark the selected note(s) on this track as cue notes (smaller heads; press again to clear; one undo entry)")
                .on_press(move |_| {
                    let Some(core) = &cue_core else { return };
                    crate::ameui::shell::draw_piano::toggle_cue_on_selected_notes(
                        core,
                        &cue_notes,
                        &cue_selected,
                        &cue_multi,
                        &cue_track,
                        &cue_locked,
                        &cue_feedback,
                        &cue_status,
                    );
                });
            piano_ornament_buttons.push(cue_button.into());
        }
        // Harmonic toggle (batch 519): diamond heads on the
        // effective selection (press again to clear).
        {
            let harmonic_core = self.core.clone();
            let harmonic_notes = self.piano_notes.clone();
            let harmonic_selected = self.selected_note.clone();
            let harmonic_multi = self.selected_notes.clone();
            let harmonic_track = self.piano_track.clone();
            let harmonic_locked = self.arrange_locked.clone();
            let harmonic_feedback = self.transport_feedback.clone();
            let harmonic_status = self.status.clone();
            let harmonic_button = ButtonView::new("HARMONIC")
                .action_id("piano.toggle_harmonic")
                .secondary()
                .tooltip("Mark the selected note(s) on this track as harmonic (diamond heads; press again to clear; one undo entry)")
                .on_press(move |_| {
                    let Some(core) = &harmonic_core else { return };
                    crate::ameui::shell::draw_piano::toggle_harmonic_on_selected_notes(
                        core,
                        &harmonic_notes,
                        &harmonic_selected,
                        &harmonic_multi,
                        &harmonic_track,
                        &harmonic_locked,
                        &harmonic_feedback,
                        &harmonic_status,
                    );
                });
            piano_ornament_buttons.push(harmonic_button.into());
        }
        // Fingering cycler (batch 522): none -> 1..=5 -> none.
        {
            let fingering_core = self.core.clone();
            let fingering_notes = self.piano_notes.clone();
            let fingering_selected = self.selected_note.clone();
            let fingering_multi = self.selected_notes.clone();
            let fingering_track = self.piano_track.clone();
            let fingering_locked = self.arrange_locked.clone();
            let fingering_feedback = self.transport_feedback.clone();
            let fingering_status = self.status.clone();
            let fingering_button = ButtonView::new("FINGERING")
                .action_id("piano.cycle_fingering")
                .secondary()
                .tooltip("Cycle the fingering digit on the selected note(s) on this track: none, 1, 2, 3, 4, 5 (one undo entry)")
                .on_press(move |_| {
                    let Some(core) = &fingering_core else { return };
                    crate::ameui::shell::draw_piano::cycle_fingering_on_selected_notes(
                        core,
                        &fingering_notes,
                        &fingering_selected,
                        &fingering_multi,
                        &fingering_track,
                        &fingering_locked,
                        &fingering_feedback,
                        &fingering_status,
                    );
                });
            piano_ornament_buttons.push(fingering_button.into());
        }
        // Let-ring toggle (batch 526): marks the effective
        // selection (press again to clear).
        {
            let let_ring_core = self.core.clone();
            let let_ring_notes = self.piano_notes.clone();
            let let_ring_selected = self.selected_note.clone();
            let let_ring_multi = self.selected_notes.clone();
            let let_ring_track = self.piano_track.clone();
            let let_ring_locked = self.arrange_locked.clone();
            let let_ring_feedback = self.transport_feedback.clone();
            let let_ring_status = self.status.clone();
            let let_ring_button = ButtonView::new("LET RING")
                .action_id("piano.toggle_let_ring")
                .secondary()
                .tooltip("Mark the selected note(s) on this track with laissez-vibrer arcs (press again to clear; one undo entry)")
                .on_press(move |_| {
                    let Some(core) = &let_ring_core else { return };
                    crate::ameui::shell::draw_piano::toggle_let_ring_on_selected_notes(
                        core,
                        &let_ring_notes,
                        &let_ring_selected,
                        &let_ring_multi,
                        &let_ring_track,
                        &let_ring_locked,
                        &let_ring_feedback,
                        &let_ring_status,
                    );
                });
            piano_ornament_buttons.push(let_ring_button.into());
        }
        // Slash-head toggle (batch 531): diagonal heads on the
        // effective selection (press again to clear).
        {
            let slash_core = self.core.clone();
            let slash_notes = self.piano_notes.clone();
            let slash_selected = self.selected_note.clone();
            let slash_multi = self.selected_notes.clone();
            let slash_track = self.piano_track.clone();
            let slash_locked = self.arrange_locked.clone();
            let slash_feedback = self.transport_feedback.clone();
            let slash_status = self.status.clone();
            let slash_button = ButtonView::new("SLASH")
                .action_id("piano.toggle_slash_head")
                .secondary()
                .tooltip("Mark the selected note(s) on this track with slash heads (press again to clear; one undo entry)")
                .on_press(move |_| {
                    let Some(core) = &slash_core else { return };
                    crate::ameui::shell::draw_piano::toggle_slash_head_on_selected_notes(
                        core,
                        &slash_notes,
                        &slash_selected,
                        &slash_multi,
                        &slash_track,
                        &slash_locked,
                        &slash_feedback,
                        &slash_status,
                    );
                });
            piano_ornament_buttons.push(slash_button.into());
        }
        // String-number cycler (batch 532): none -> 1..=6.
        {
            let string_core = self.core.clone();
            let string_notes = self.piano_notes.clone();
            let string_selected = self.selected_note.clone();
            let string_multi = self.selected_notes.clone();
            let string_track = self.piano_track.clone();
            let string_locked = self.arrange_locked.clone();
            let string_feedback = self.transport_feedback.clone();
            let string_status = self.status.clone();
            let string_button = ButtonView::new("STRING")
                .action_id("piano.cycle_string_number")
                .secondary()
                .tooltip("Cycle the string number on the selected note(s) on this track: none, 1, 2, 3, 4, 5, 6 (one undo entry)")
                .on_press(move |_| {
                    let Some(core) = &string_core else { return };
                    crate::ameui::shell::draw_piano::cycle_string_number_on_selected_notes(
                        core,
                        &string_notes,
                        &string_selected,
                        &string_multi,
                        &string_track,
                        &string_locked,
                        &string_feedback,
                        &string_status,
                    );
                });
            piano_ornament_buttons.push(string_button.into());
        }
        // Parenthesized toggle (batch 533): parentheses around
        // the heads of the effective selection.
        {
            let paren_core = self.core.clone();
            let paren_notes = self.piano_notes.clone();
            let paren_selected = self.selected_note.clone();
            let paren_multi = self.selected_notes.clone();
            let paren_track = self.piano_track.clone();
            let paren_locked = self.arrange_locked.clone();
            let paren_feedback = self.transport_feedback.clone();
            let paren_status = self.status.clone();
            let paren_button = ButtonView::new("PAREN")
                .action_id("piano.toggle_parenthesized")
                .secondary()
                .tooltip("Mark the selected note(s) on this track as parenthesized (press again to clear; one undo entry)")
                .on_press(move |_| {
                    let Some(core) = &paren_core else { return };
                    crate::ameui::shell::draw_piano::toggle_parenthesized_on_selected_notes(
                        core,
                        &paren_notes,
                        &paren_selected,
                        &paren_multi,
                        &paren_track,
                        &paren_locked,
                        &paren_feedback,
                        &paren_status,
                    );
                });
            piano_ornament_buttons.push(paren_button.into());
        }
        // Ottava toggles (batch 502): display spans from the
        // selection's first to its last note (press again to clear).
        for (label, action, above) in [
            ("8VA", "piano.toggle_8va", true),
            ("8VB", "piano.toggle_8vb", false),
        ] {
            let ottava_core = self.core.clone();
            let ottava_notes = self.piano_notes.clone();
            let ottava_selected = self.selected_note.clone();
            let ottava_multi = self.selected_notes.clone();
            let ottava_track = self.piano_track.clone();
            let ottava_locked = self.arrange_locked.clone();
            let ottava_feedback = self.transport_feedback.clone();
            let ottava_status = self.status.clone();
            let ottava_button = ButtonView::new(label)
                .action_id(action)
                .secondary()
                .tooltip(&format!(
                    "Toggle an {} ottava display span over the selected notes on this track (one undo entry)",
                    label.to_lowercase()
                ))
                .on_press(move |_| {
                    let Some(core) = &ottava_core else { return };
                    crate::ameui::shell::draw_piano::toggle_ottava_on_selected_notes(
                        core,
                        &ottava_notes,
                        &ottava_selected,
                        &ottava_multi,
                        &ottava_track,
                        &ottava_locked,
                        &ottava_feedback,
                        &ottava_status,
                        above,
                    );
                });
            piano_ornament_buttons.push(ottava_button.into());
        }
        // Chord controls (piano roll): root/quality/length/inversion
        // steppers plus the insert action at the playhead.
        let chord_root_state = self.chord_root.clone();
        let root_down_core = self.chord_root.clone();
        let root_down = ButtonView::new("ROOT-")
            .action_id("piano.chord_root_down")
            .secondary()
            .on_press(move |_| {
                root_down_core.set(root_down_core.get().saturating_sub(1));
            });
        let root_up_core = self.chord_root.clone();
        let root_up = ButtonView::new("ROOT+")
            .action_id("piano.chord_root_up")
            .secondary()
            .on_press(move |_| {
                root_up_core.set((root_up_core.get() + 1).min(127));
            });
        let quality_state = self.chord_quality.clone();
        let quality_label = match self.chord_quality.get() {
            1 => "MIN",
            2 => "7TH",
            3 => "SUS",
            _ => "MAJ",
        };
        let quality_button = ButtonView::new(quality_label)
            .action_id("piano.chord_quality")
            .secondary()
            .on_press(move |_| {
                quality_state.set((quality_state.get() + 1) % 4);
            });
        let length_state = self.chord_length.clone();
        let length_label = format!("LEN{}", self.chord_length.get() as u32);
        let length_button = ButtonView::new(length_label)
            .action_id("piano.chord_length")
            .secondary()
            .on_press(move |_| {
                let next = match length_state.get() {
                    1.0 => 2.0,
                    2.0 => 4.0,
                    _ => 1.0,
                };
                length_state.set(next);
            });
        let inversion_state = self.chord_inversion.clone();
        let inversion_button = ButtonView::new(format!("INV{}", self.chord_inversion.get()))
            .action_id("piano.chord_inversion")
            .secondary()
            .on_press(move |_| {
                inversion_state.set((inversion_state.get() + 1) % 3);
            });
        let chord_core = self.core.clone();
        let chord_notes = self.piano_notes.clone();
        let chord_track = self.piano_track.clone();
        let chord_root = self.chord_root.clone();
        let chord_quality_state = self.chord_quality.clone();
        let chord_length_state = self.chord_length.clone();
        let chord_inversion_state = self.chord_inversion.clone();
        let chord_locked = self.arrange_locked.clone();
        let playhead_state = self.playhead_beats.clone();
        let chord_button = ButtonView::new("CHORD")
            .action_id("piano.chord_insert")
            .secondary()
            .content(View::Text("CHORD".to_owned()).font_size(10))
            .on_press(move |_| {
                if chord_locked.get() {
                    return;
                }
                let Some(core) = &chord_core else { return };
                let root = chord_root.get();
                let quality = chord_quality_state.get();
                let length = chord_length_state.get();
                let inversion = chord_inversion_state.get();
                if !(0..=127).contains(&root)
                    || !(0.0625..=64.0).contains(&length)
                    || quality > 3
                    || inversion > 2
                {
                    return;
                }
                let base_intervals: &[i32] = match quality {
                    0 => &[0, 4, 7],
                    1 => &[0, 3, 7],
                    2 => &[0, 4, 7, 10],
                    _ => &[0, 5, 7],
                };
                let mut intervals = base_intervals.to_vec();
                let rotation = (inversion as usize).min(intervals.len().saturating_sub(1));
                for _ in 0..rotation {
                    let first = intervals.remove(0) + 12;
                    intervals.push(first);
                }
                let track_id = chord_track.get();
                let beat = playhead_state.get().max(0.0) as f32;
                let mut notes = chord_notes.get();
                for interval in &intervals {
                    let pitch = root as i32 + *interval;
                    if !(0..=127).contains(&pitch) {
                        continue;
                    }
                    let pitch = pitch as u8;
                    if notes.iter().any(|note| {
                        note.track_id == track_id
                            && note.pitch == pitch
                            && (note.start_beat - beat).abs() < 0.01
                    }) {
                        continue;
                    }
                    notes.push(PianoNote {
                        track_id,
                        region_id: 0,
                        pitch,
                        midi_channel: 0,
                        articulation: 0,
                        velocity: 100,
                        start_beat: beat,
                        length_beats: length,
                        lyric: String::new(),
                        phoneme: String::new(),
                        pitch_curve_cents: Vec::new(),
                        vibrato_depth_cents: 0,
                        vibrato_rate_millihz: 5_000,
                        portamento_samples: 0,
                        probability: 100,
                        repeat_count: 1,
                        take_id: 0,
                        voice: 0,
                        grace: false,
                        stem_up: None,
                        fermata: false,
                        volta: 0,
                        slur_start: false,
                        slur_end: false,
                        hairpin: 0,
                        breath: false,
                        ottava: 0,
                        ornament: 0,
                        arpeggio: false,
                        tremolo: 0,
                        gliss_start: false,
                        gliss_end: false,
                        cue: false,
                        harmonic: false,
                        fingering: 0,
                        let_ring: false,
                        slash_head: false,
                        string_number: 0,
                        parenthesized: false,
                        note_expression: Vec::new(),
                    
                        muted: false,});
                }
                // Also record a chord-track event so progression-aware
                // tooling (harmonic stapler, follow-mode voicing) sees the
                // same harmony as the notes the user just inserted.
                const TICKS_PER_BEAT: u64 = 960;
                const PITCH_NAMES: [&str; 12] = [
                    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
                ];
                let suffix = match quality {
                    0 => "",
                    1 => "m",
                    2 => "7",
                    _ => "sus4",
                };
                let name = format!("{}{}", PITCH_NAMES[(root % 12) as usize], suffix);
                let tick = (f64::from(beat) * TICKS_PER_BEAT as f64) as u64;
                let intervals_u8: Vec<u8> =
                    intervals.iter().map(|i| (*i).clamp(0, 127) as u8).collect();
                let _ = core.add_chord_event(tick, root.clamp(0, 127) as u8, intervals_u8, &name);
                replace_notes(core, &chord_notes, notes, None);
            });
        let clear_core = self.core.clone();
        let clear_notes = self.piano_notes.clone();
        let clear_track = self.piano_track.clone();
        let clear_locked = self.arrange_locked.clone();
        let clear_button = ButtonView::new("DELETE ALL")
            .action_id("piano.delete_all")
            .secondary()
            .content(View::Text("DELETE ALL".to_owned()).font_size(10))
            .on_press(move |_| {
                if clear_locked.get() {
                    return;
                }
                let Some(core) = &clear_core else { return };
                let track_id = clear_track.get();
                let notes: Vec<PianoNote> = clear_notes
                    .get()
                    .into_iter()
                    .filter(|note| note.track_id != track_id)
                    .collect();
                replace_notes(core, &clear_notes, notes, None);
            });
        piano_chord_buttons.extend([
            root_down.into(),
            View::Center(vec![View::Text(format!("ROOT{}", chord_root_state.get()))])
                .frame(Some(64), Some(34)),
            root_up.into(),
            quality_button.into(),
            length_button.into(),
            inversion_button.into(),
            chord_button.into(),
            clear_button.into(),
        ]);
        // Arpeggio placement: pattern/steps/octaves cyclers plus ARP,
        // which places the engine-generated arpeggio of the selected
        // notes at the playhead (one undo entry via the Core mutate).
        let arp_pattern_state = self.arp_pattern.clone();
        let arp_pattern_label =
            ["UP", "DOWN", "UPDOWN", "RAND"][(self.arp_pattern.get().min(3)) as usize];
        let arp_pattern_button = ButtonView::new(format!("PAT:{arp_pattern_label}"))
            .action_id("piano.arp_pattern")
            .secondary()
            .tooltip("Cycle the arpeggio pattern: Up, Down, UpDown, Random")
            .on_press(move |_| {
                arp_pattern_state.set((arp_pattern_state.get() + 1) % 4);
            });
        let arp_steps_state = self.arp_steps.clone();
        let arp_steps_button = ButtonView::new(format!("STP{}", self.arp_steps.get()))
            .action_id("piano.arp_steps")
            .secondary()
            .tooltip("Cycle the arpeggio step count: 4, 8, 12, 16")
            .on_press(move |_| {
                let next = match arp_steps_state.get() {
                    4 => 8,
                    8 => 12,
                    12 => 16,
                    _ => 4,
                };
                arp_steps_state.set(next);
            });
        let arp_octaves_state = self.arp_octaves.clone();
        let arp_octaves_button = ButtonView::new(format!("OCT{}", self.arp_octaves.get()))
            .action_id("piano.arp_octaves")
            .secondary()
            .tooltip("Cycle the arpeggio octave span: 1-4")
            .on_press(move |_| {
                arp_octaves_state.set(arp_octaves_state.get() % 4 + 1);
            });
        let arp_core = self.core.clone();
        let arp_notes = self.piano_notes.clone();
        let arp_track = self.piano_track.clone();
        let arp_selected = self.selected_note.clone();
        let arp_multi = self.selected_notes.clone();
        let arp_pattern = self.arp_pattern.clone();
        let arp_steps = self.arp_steps.clone();
        let arp_octaves = self.arp_octaves.clone();
        let arp_snap = self.arrange_snap_division.clone();
        let arp_playhead = self.playhead_beats.clone();
        let arp_locked = self.arrange_locked.clone();
        let arp_status = self.status.clone();
        let arp_feedback = self.transport_feedback.clone();
        let arp_button = ButtonView::new("ARP")
            .action_id("piano.arpeggio_place")
            .secondary()
            .tooltip("Place an arpeggio of the selected notes at the playhead")
            .on_press(move |_| {
                if arp_locked.get() {
                    return;
                }
                let Some(core) = &arp_core else { return };
                let track_id = arp_track.get();
                if track_id == 0 {
                    return;
                }
                let notes = arp_notes.get();
                let mut indexes = arp_multi.get();
                if let Some(primary) = arp_selected.get() {
                    if !indexes.contains(&primary) {
                        indexes.push(primary);
                    }
                }
                let mut held: Vec<(u8, u8)> = Vec::new();
                let mut selected_notes: Vec<&PianoNote> = indexes
                    .iter()
                    .filter_map(|index| notes.get(*index))
                    .filter(|note| note.track_id == track_id)
                    .collect();
                selected_notes.sort_by(|a, b| {
                    a.start_beat
                        .partial_cmp(&b.start_beat)
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then_with(|| a.pitch.cmp(&b.pitch))
                });
                for note in selected_notes {
                    if !held.iter().any(|(pitch, _)| *pitch == note.pitch) {
                        held.push((note.pitch, note.velocity.max(1)));
                    }
                }
                if held.is_empty() {
                    arp_feedback.set(Some("Select notes to arpeggiate".to_owned()));
                    return;
                }
                let step_beats = 4.0 / f64::from(arp_snap.get().max(1.0));
                let start_beat = (arp_playhead.get().max(0.0) / step_beats).floor() * step_beats;
                let start_sample = core.beats_to_samples(start_beat);
                let step_samples = core
                    .beats_to_samples(start_beat + step_beats)
                    .saturating_sub(start_sample);
                let gate_samples = (step_samples as f64 * 0.8) as u64;
                let (pitches, velocities): (Vec<u8>, Vec<u8>) = held.into_iter().unzip();
                let placed = core.place_arpeggio(
                    track_id,
                    start_sample,
                    step_samples,
                    gate_samples,
                    pitches,
                    velocities,
                    arp_pattern.get().min(3),
                    arp_octaves.get().clamp(1, 4),
                    arp_steps.get(),
                );
                if placed > 0 {
                    republish_notes_from_engine(core, &arp_notes);
                    arp_selected.set(None);
                    arp_multi.set(Vec::new());
                    arp_status.set(format!("ARP PLACED: {placed} NOTES"));
                } else {
                    arp_feedback.set(Some("Arpeggio could not be placed".to_owned()));
                }
            });
        piano_chord_buttons.extend([
            arp_pattern_button.into(),
            arp_steps_button.into(),
            arp_octaves_button.into(),
            arp_button.into(),
        ]);
        // Progression insert: four chords
        // from the preset tables at the playhead, each a chord-length
        // apart, with the engine chord-symbol events.
        let preset_state = self.progression_preset.clone();
        let preset_button = ButtonView::new(format!("P{}", self.progression_preset.get() + 1))
            .action_id("piano.progression_preset")
            .secondary()
            .on_press(move |_| {
                preset_state.set((preset_state.get() + 1) % 3);
            });
        let prog_core = self.core.clone();
        let prog_notes = self.piano_notes.clone();
        let prog_track = self.piano_track.clone();
        let prog_root = self.chord_root.clone();
        let prog_length = self.chord_length.clone();
        let prog_inversion = self.chord_inversion.clone();
        let prog_preset = self.progression_preset.clone();
        let prog_locked = self.arrange_locked.clone();
        let prog_playhead = self.playhead_beats.clone();
    include!("piano_selector_progression.rs")

})()
