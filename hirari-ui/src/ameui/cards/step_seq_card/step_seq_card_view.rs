

impl HirariAmeApp {
    pub(crate) fn step_seq_card_view(&self) -> View {
        // STEP SEQ card (step sequencer): editing of the selected MIDI/
        // Instrument track's notes is the ground truth; the card stores
        // lane pitches, resolution and feel per track through the bridge's
        // step_sequencer_patterns_json API. Unscoped (region_id == 0)
        // patterns bind to the track itself.
        let step_seq_card = {
            let target = self.tracks.get().into_iter().find(|track| {
                track.id == self.piano_track.get()
                    && matches!(track.kind.as_str(), "Midi" | "MIDI" | "Instrument")
            });
            if let Some(target) = target {
                let track_id = target.id;
                let track_name = target.name.clone();
                let patterns = self.step_seq_patterns.get();
                let pattern = patterns
                    .iter()
                    .find(|pattern| pattern.track_id == track_id && pattern.region_id == 0)
                    .cloned()
                    .unwrap_or_else(
                        || hirari_core_bridge::project::StepSequencerPatternContract {
                            track_id,
                            region_id: 0,
                            lane_pitches: [36, 38, 42, 46, 40, 45],
                            resolution: 16,
                            feel: 0,
                            lane_steps: [128; 6],
                        },
                    );
                let step_beats = {
                    let mult = match pattern.feel {
                        1 => 2.0 / 3.0,
                        2 => 1.5,
                        _ => 1.0,
                    };
                    4.0 / f64::from(pattern.resolution) * mult
                };
                let lane_pitches = pattern.lane_pitches;
                let lane_steps = pattern.lane_steps;
                let resolution = pattern.resolution;
                let feel = pattern.feel;
                let page = self.step_page.get().clamp(1, 8);
                let first_step = ((page - 1) * 16) as usize;
                // Batch 475: bar-boundary separators for this page
                // from the project's meter map (measure starts).
                let bar_boundaries = {
                    let beats: Vec<f32> = self
                        .measure_starts
                        .get()
                        .iter()
                        .map(|measure| measure.beat)
                        .collect();
                    step_bar_boundaries(&beats, step_beats, first_step, 16)
                };
                let mut active = std::collections::HashSet::<(u8, usize)>::new();
                for note in self.piano_notes.get().iter() {
                    if note.track_id != track_id || note.region_id != 0 {
                        continue;
                    }
                    let Ok(step) =
                        usize::try_from(((note.start_beat / step_beats as f32).round()) as i64)
                    else {
                        continue;
                    };
                    if (note.start_beat - step as f32 * step_beats as f32).abs() > 0.01 {
                        continue;
                    }
                    if step >= first_step && step < first_step + 16 {
                        active.insert((note.pitch, step - first_step));
                    }
                }
                // Resolution cycler 4/8/16/32/64.
                let res_state = self.step_seq_patterns.clone();
                let res_core = self.core.clone();
                let res_feedback = self.transport_feedback.clone();
                let resolution_button = ButtonView::new(format!("1/{resolution}"))
                    .action_id("step_seq.resolution_cycle")
                    .primary()
                    .on_press(move |_| {
                        const SET: [u8; 5] = [4, 8, 16, 32, 64];
                        let current = res_state
                            .get()
                            .iter()
                            .find(|p| p.track_id == track_id && p.region_id == 0)
                            .map(|p| p.resolution)
                            .unwrap_or(16);
                        let next = SET
                            .iter()
                            .find(|res| **res > current)
                            .copied()
                            .unwrap_or(SET[0]);
                        let mut patterns = res_state.get();
                        match patterns
                            .iter()
                            .position(|p| p.track_id == track_id && p.region_id == 0)
                        {
                            Some(index) => patterns[index].resolution = next,
                            None => patterns.push(
                                hirari_core_bridge::project::StepSequencerPatternContract {
                                    track_id,
                                    region_id: 0,
                                    lane_pitches: [36, 38, 42, 46, 40, 45],
                                    resolution: next,
                                    feel: 0,
                                    lane_steps: [128; 6],
                                },
                            ),
                        }
                        if let Some(core) = &res_core {
                            let report = res_feedback.clone();
                            if engine_checked(
                                core.set_step_sequencer_patterns_json(
                                    &serde_json::to_string(&patterns).unwrap_or_default(),
                                ),
                                "Set step sequencer resolution",
                                move |msg| report.set(Some(msg)),
                            ) {
                                res_state.set(patterns);
                            }
                        }
                    });
                // Feel cycler straight/triplet/dotted.
                let feel_state = self.step_seq_patterns.clone();
                let feel_core = self.core.clone();
                let feel_feedback = self.transport_feedback.clone();
                let feel_label = match feel {
                    1 => "FEEL TRIPLET",
                    2 => "FEEL DOTTED",
                    _ => "FEEL STRAIGHT",
                };
                let feel_button = ButtonView::new(feel_label)
                    .action_id("step_seq.feel_cycle")
                    .secondary()
                    .on_press(move |_| {
                        let next = (feel + 1) % 3;
                        let mut patterns = feel_state.get();
                        match patterns
                            .iter()
                            .position(|p| p.track_id == track_id && p.region_id == 0)
                        {
                            Some(index) => patterns[index].feel = next,
                            None => patterns.push(
                                hirari_core_bridge::project::StepSequencerPatternContract {
                                    track_id,
                                    region_id: 0,
                                    lane_pitches: [36, 38, 42, 46, 40, 45],
                                    resolution: 16,
                                    feel: next,
                                    lane_steps: [128; 6],
                                },
                            ),
                        }
                        if let Some(core) = &feel_core {
                            let report = feel_feedback.clone();
                            if engine_checked(
                                core.set_step_sequencer_patterns_json(
                                    &serde_json::to_string(&patterns).unwrap_or_default(),
                                ),
                                "Set step sequencer feel",
                                move |msg| report.set(Some(msg)),
                            ) {
                                feel_state.set(patterns);
                            }
                        }
                    });
                // Retrograde (batch 464): mirror every on-grid lane
                // note within the first 128 steps (one undo entry
                // through the shared whole-list replace).
                let reverse_core = self.core.clone();
                let reverse_notes = self.piano_notes.clone();
                let reverse_feedback = self.transport_feedback.clone();
                let reverse_status = self.status.clone();
                let reverse_button = ButtonView::new("REVERSE")
                    .action_id("step_seq.reverse_pattern")
                    .secondary()
                    .tooltip("Mirror the pattern's lane notes within the first 128 steps (one undo entry)")
                    .on_press(move |_| {
                        let Some(core) = &reverse_core else { return };
                        let notes = reverse_notes.get();
                        let Some((reversed, count)) =
                            reverse_step_pattern_notes(
                                &notes,
                                track_id,
                                &lane_pitches,
                                &lane_steps,
                                step_beats,
                            )
                        else {
                            reverse_feedback.set(Some(
                                "No lane notes on the step grid to reverse".to_owned(),
                            ));
                            return;
                        };
                        let applied = replace_notes(core, &reverse_notes, reversed, Some(&reverse_feedback));
                        if applied {
                            reverse_status.set(format!("STEP SEQ REVERSED: {count} NOTES"));
                        }
                    });
                // Preset cycler (batch 473): applies the next
                // built-in preset (pitches + lane windows) to the
                // pattern through the checked commit; an unmatched
                // pattern reads CUSTOM and starts at the first.
                let preset_state = self.step_seq_patterns.clone();
                let preset_core = self.core.clone();
                let preset_feedback = self.transport_feedback.clone();
                let preset_status = self.status.clone();
                let current_preset_name = patterns
                    .iter()
                    .find(|p| p.track_id == track_id && p.region_id == 0)
                    .and_then(step_seq_preset_match)
                    .map(|index| STEP_SEQ_PRESETS[index].name)
                    .unwrap_or("custom");
                let preset_button =
                    ButtonView::new(format!("PRESET {}", current_preset_name.to_uppercase()))
                        .action_id("step_seq.preset_cycle")
                        .secondary()
                        .tooltip("Apply the next step-sequencer preset (lane pitches + lengths)")
                        .on_press(move |_| {
                            let mut patterns = preset_state.get();
                            // Materialize the card's fallback default first
                            // so an unstored pattern advances from the
                            // preset it displays (the default kit).
                            let existing = match patterns
                                .iter()
                                .position(|p| p.track_id == track_id && p.region_id == 0)
                            {
                                Some(index) => index,
                                None => {
                                    patterns.push(
                                        hirari_core_bridge::project::StepSequencerPatternContract {
                                            track_id,
                                            region_id: 0,
                                            lane_pitches: STEP_SEQ_PRESETS[0].lane_pitches,
                                            resolution: 16,
                                            feel: 0,
                                            lane_steps: STEP_SEQ_PRESETS[0].lane_steps,
                                        },
                                    );
                                    patterns.len() - 1
                                }
                            };
                            let index = match step_seq_preset_match(&patterns[existing]) {
                                Some(current) => (current + 1) % STEP_SEQ_PRESETS.len(),
                                None => 0,
                            };
                            apply_step_seq_preset(
                                &mut patterns[existing],
                                &STEP_SEQ_PRESETS[index],
                            );
                            let name = STEP_SEQ_PRESETS[index].name;
                            if let Some(core) = &preset_core {
                                let report = preset_feedback.clone();
                                if engine_checked(
                                    core.set_step_sequencer_patterns_json(
                                        &serde_json::to_string(&patterns).unwrap_or_default(),
                                    ),
                                    "Set step sequencer preset",
                                    move |msg| report.set(Some(msg)),
                                ) {
                                    preset_state.set(patterns);
                                    preset_status
                                        .set(format!("STEP SEQ PRESET {}", name.to_uppercase()));
                                }
                            }
                        });
                // Scale generator (batch 474): cycles OFF -> each
                // scale; choosing a scale snaps the lane pitches
                // into it through the checked commit (OFF only
                // changes the selector + status).
                let scale_state = self.step_seq_scale.clone();
                let scale_patterns_state = self.step_seq_patterns.clone();
                let scale_core = self.core.clone();
                let scale_feedback = self.transport_feedback.clone();
                let scale_status = self.status.clone();
                let scale_index = self.step_seq_scale.get() as usize;
                let scale_label = match STEP_SEQ_SCALES.get(scale_index.wrapping_sub(1)) {
                    _ if scale_index == 0 => "SCALE OFF".to_owned(),
                    Some((name, _)) => format!("SCALE {name}"),
                    None => "SCALE OFF".to_owned(),
                };
                let scale_button = ButtonView::new(scale_label)
                    .action_id("step_seq.scale_cycle")
                    .secondary()
                    .tooltip("Snap lane pitches to a scale (cycles OFF/C major/A harmonic minor/C pentatonic/C blues)")
                    .on_press(move |_| {
                        let next = (scale_state.get() as usize + 1)
                            % (STEP_SEQ_SCALES.len() + 1);
                        if next == 0 {
                            scale_state.set(0);
                            scale_status.set("STEP SEQ SCALE OFF".to_owned());
                            return;
                        }
                        let (name, pcs) = STEP_SEQ_SCALES[next - 1];
                        let mut patterns = scale_patterns_state.get();
                        let existing = match patterns
                            .iter()
                            .position(|p| p.track_id == track_id && p.region_id == 0)
                        {
                            Some(index) => index,
                            None => {
                                patterns.push(
                                    hirari_core_bridge::project::StepSequencerPatternContract {
                                        track_id,
                                        region_id: 0,
                                        lane_pitches: [36, 38, 42, 46, 40, 45],
                                        resolution: 16,
                                        feel: 0,
                                        lane_steps: [128; 6],
                                    },
                                );
                                patterns.len() - 1
                            }
                        };
                        patterns[existing].lane_pitches =
                            snap_lane_pitches_to_scale(&patterns[existing].lane_pitches, pcs);
                        if let Some(core) = &scale_core {
                            let report = scale_feedback.clone();
                            if engine_checked(
                                core.set_step_sequencer_patterns_json(
                                    &serde_json::to_string(&patterns).unwrap_or_default(),
                                ),
                                "Set step sequencer scale",
                                move |msg| report.set(Some(msg)),
                            ) {
                                scale_patterns_state.set(patterns);
                                scale_state.set(next as u32);
                                scale_status.set(format!("STEP SEQ SCALE {name}"));
                            }
                        }
                    });
                // Page cycler.
                let page_back_state = self.step_page.clone();
                let page_back = ButtonView::new("‹")
                    .action_id("step_seq.page_back")
                    .secondary()
                    .on_press(move |_| {
                        page_back_state.set(page_back_state.get().saturating_sub(1).max(1));
                    });
                let page_fwd_state = self.step_page.clone();
                let page_forward = ButtonView::new("›")
                    .action_id("step_seq.page_forward")
                    .secondary()
                    .on_press(move |_| {
                        page_fwd_state.set((page_fwd_state.get() + 1).min(8));
                    });
                // Lane rows with 16 toggle cells each.
                let velocity = self.step_velocity.get() as u8;
                let probability = self.step_probability.get() as u8;
                let gate = self.step_gate.get();
                let mut lane_rows: Vec<View> = Vec::with_capacity(6);
                for lane in 0..6usize {
                    let pitch = lane_pitches[lane];
                    let lane_pitch_state = self.step_seq_patterns.clone();
                    let lane_pitch_core = self.core.clone();
                    let lane_pitch_feedback = self.transport_feedback.clone();
                    let lane_minus = ButtonView::new("−")
                        .action_id(format!("step_seq.lane_minus.{lane}"))
                        .secondary()
                        .on_press(move |_| {
                            let mut patterns = lane_pitch_state.get();
                            match patterns
                                .iter()
                                .position(|p| p.track_id == track_id && p.region_id == 0)
                            {
                                Some(index) => {
                                    if patterns[index].lane_pitches[lane] > 0
                                        && !patterns[index]
                                            .lane_pitches
                                            .contains(&(patterns[index].lane_pitches[lane] - 1))
                                    {
                                        patterns[index].lane_pitches[lane] -= 1;
                                    }
                                }
                                None => {
                                    let mut contract =
                                        hirari_core_bridge::project::StepSequencerPatternContract {
                                            track_id,
                                            region_id: 0,
                                            lane_pitches: [36, 38, 42, 46, 40, 45],
                                            resolution: 16,
                                            feel: 0,
                                            lane_steps: [128; 6],
                                        };
                                    if contract.lane_pitches[lane] > 0
                                        && !contract
                                            .lane_pitches
                                            .contains(&(contract.lane_pitches[lane] - 1))
                                    {
                                        contract.lane_pitches[lane] -= 1;
                                    }
                                    patterns.push(contract);
                                }
                            }
                            if let Some(core) = &lane_pitch_core {
                                let report = lane_pitch_feedback.clone();
                                if engine_checked(
                                    core.set_step_sequencer_patterns_json(
                                        &serde_json::to_string(&patterns).unwrap_or_default(),
                                    ),
                                    "Set step sequencer lane pitch",
                                    move |msg| report.set(Some(msg)),
                                ) {
                                    lane_pitch_state.set(patterns);
                                }
                            }
                        });
                    let lane_pitch_state = self.step_seq_patterns.clone();
                    let lane_pitch_core = self.core.clone();
                    let lane_pitch_feedback = self.transport_feedback.clone();
                    let lane_plus = ButtonView::new("+")
                        .action_id(format!("step_seq.lane_plus.{lane}"))
                        .secondary()
                        .on_press(move |_| {
                            let mut patterns = lane_pitch_state.get();
                            match patterns
                                .iter()
                                .position(|p| p.track_id == track_id && p.region_id == 0)
                            {
                                Some(index) => {
                                    if patterns[index].lane_pitches[lane] < 127
                                        && !patterns[index]
                                            .lane_pitches
                                            .contains(&(patterns[index].lane_pitches[lane] + 1))
                                    {
                                        patterns[index].lane_pitches[lane] += 1;
                                    }
                                }
                                None => {
                                    let mut contract =
                                        hirari_core_bridge::project::StepSequencerPatternContract {
                                            track_id,
                                            region_id: 0,
                                            lane_pitches: [36, 38, 42, 46, 40, 45],
                                            resolution: 16,
                                            feel: 0,
                                            lane_steps: [128; 6],
                                        };
                                    if contract.lane_pitches[lane] < 127
                                        && !contract
                                            .lane_pitches
                                            .contains(&(contract.lane_pitches[lane] + 1))
                                    {
                                        contract.lane_pitches[lane] += 1;
                                    }
                                    patterns.push(contract);
                                }
                            }
                            if let Some(core) = &lane_pitch_core {
                                let report = lane_pitch_feedback.clone();
                                if engine_checked(
                                    core.set_step_sequencer_patterns_json(
                                        &serde_json::to_string(&patterns).unwrap_or_default(),
                                    ),
                                    "Set step sequencer lane pitch",
                                    move |msg| report.set(Some(msg)),
                                ) {
                                    lane_pitch_state.set(patterns);
                                }
                            }
                        });
                    // Per-lane length cycler (batch 472): steps at
                    // or beyond the lane length cannot gain new
                    // notes (removal still works) and REVERSE
                    // mirrors within the lane window.
                    let lane_len_state = self.step_seq_patterns.clone();
                    let lane_len_core = self.core.clone();
                    let lane_len_feedback = self.transport_feedback.clone();
                    let lane_len = lane_steps[lane];
                    let lane_len_button = ButtonView::new(format!("LEN{lane_len}"))
                        .action_id(format!("step_seq.lane_len.{lane}"))
                        .secondary()
                        .tooltip("Cycle this lane's step length (4/8/16/32/64/128)")
                        .on_press(move |_| {
                            let mut patterns = lane_len_state.get();
                            match patterns
                                .iter_mut()
                                .find(|p| p.track_id == track_id && p.region_id == 0)
                            {
                                Some(pattern) => {
                                    pattern.lane_steps[lane] =
                                        next_lane_length(pattern.lane_steps[lane]);
                                }
                                None => patterns.push(
                                    hirari_core_bridge::project::StepSequencerPatternContract {
                                        track_id,
                                        region_id: 0,
                                        lane_pitches: [36, 38, 42, 46, 40, 45],
                                        resolution: 16,
                                        feel: 0,
                                        lane_steps: [128; 6],
                                    },
                                ),
                            }
                            if let Some(core) = &lane_len_core {
                                let report = lane_len_feedback.clone();
                                if engine_checked(
                                    core.set_step_sequencer_patterns_json(
                                        &serde_json::to_string(&patterns).unwrap_or_default(),
                                    ),
                                    "Set step sequencer lane length",
                                    move |msg| report.set(Some(msg)),
                                ) {
                                    lane_len_state.set(patterns);
                                }
                            }
                        });
                    let mut cells: Vec<View> = Vec::with_capacity(16);
                    for step in 0..16usize {
                        let is_active = active.contains(&(pitch, step));
                        let cell_core = self.core.clone();
                        let cell_notes = self.piano_notes.clone();
                        let cell_track_id = track_id;
                        let cell_pitch = pitch;
                        let cell_first = first_step;
                        let ship_step_beats = step_beats;
                        let velocity = velocity;
                        let probability = probability;
                        let gate = gate;
                        let cell_lane_len = lane_len as usize;
                        let cell_button = ButtonView::new(if is_active { "×" } else { "·" })
                            .action_id(format!("step_seq.cell.{lane}.{step}"))
                            .secondary()
                            .on_press(move |_| {
                                let step_abs = cell_first + step;
                                let start_beat = step_abs as f32 * ship_step_beats as f32;
                                let length_beats =
                                    (ship_step_beats as f32 * (gate / 100.0)).max(0.015625);
                                let mut notes: Vec<PianoNote> = cell_notes.get();
                                let mut changed = false;
                                if let Some(index) = notes.iter().position(|note| {
                                    note.track_id == cell_track_id
                                        && note.region_id == 0
                                        && note.pitch == cell_pitch
                                        && (note.start_beat - start_beat).abs() < 0.01
                                }) {
                                    notes.remove(index);
                                    changed = true;
                                } else if step_abs < cell_lane_len {
                                    notes.push(PianoNote {
                                        track_id: cell_track_id,
                                        region_id: 0,
                                        pitch: cell_pitch,
                                        midi_channel: 0,
                                        articulation: 0,
                                        velocity: velocity.clamp(1, 127),
                                        start_beat,
                                        length_beats,
                                        lyric: String::new(),
                                        phoneme: String::new(),
                                        pitch_curve_cents: Vec::new(),
                                        vibrato_depth_cents: 0,
                                        vibrato_rate_millihz: 5_000,
                                        portamento_samples: 0,
                                        probability,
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
                                    changed = true;
                                }
                                if changed {
                                    if let Some(core) = &cell_core {
                                        replace_notes(core, &cell_notes, notes, None);
                                    }
                                }
                            });
                        if bar_boundaries.contains(&step) {
                            cells.push(View::Spacer.frame(Some(3), None));
                        }
                        cells.push(cell_button.into());
                    }
                    let mut lane_row = vec![
                        View::Caption(format!("LANE {} · MIDI {pitch}", lane + 1)),
                        lane_minus.into(),
                        lane_plus.into(),
                        lane_len_button.into(),
                    ];
                    lane_row.extend(cells);
                    lane_rows.push(View::HStack(lane_row));
                }
                // Gate/Velocity/Probability sliders for new notes.
                let gate_state = self.step_gate.clone();
                let gate_slider = SliderView::new(self.step_gate.get(), 5.0, 400.0)
                    .action_id("step_seq.gate")
                    .on_change(move |v| gate_state.set(v.clamp(5.0, 400.0)));
                let velocity_state = self.step_velocity.clone();
                let velocity_slider = SliderView::new(self.step_velocity.get(), 1.0, 127.0)
                    .action_id("step_seq.velocity")
                    .on_change(move |v| velocity_state.set(v.clamp(1.0, 127.0)));
                let prob_state = self.step_probability.clone();
                let prob_slider = SliderView::new(self.step_probability.get(), 0.0, 100.0)
                    .action_id("step_seq.probability")
                    .on_change(move |v| prob_state.set(v.clamp(0.0, 100.0)));
                let velocity_pct = format!("{}", self.step_velocity.get() as u8);
                let probability_pct = format!("{}%", self.step_probability.get() as u8);
                let gate_pct = format!("{}%", self.step_gate.get() as u8);
                let mut rows: Vec<View> = Vec::with_capacity(lane_rows.len() + 5);
                rows.push(View::HStack(vec![
                    icon("midi"),
                    View::Text(format!("STEP SEQ · {track_name}")),
                    resolution_button.into(),
                    feel_button.into(),
                    reverse_button.into(),
                    preset_button.into(),
                    scale_button.into(),
                    page_back.into(),
                    View::Caption(format!("PAGE {page}/8")),
                    page_forward.into(),
                ]));
                rows.extend(lane_rows);
                rows.push(View::HStack(vec![
                    icon("drum"),
                    icon("velocity"),
                    View::Caption("GATE".to_owned()),
                    gate_slider.into(),
                    View::Caption(gate_pct),
                    View::Caption("VELOCITY".to_owned()),
                    velocity_slider.into(),
                    View::Caption(velocity_pct),
                    View::Caption("PROB".to_owned()),
                    prob_slider.into(),
                    View::Caption(probability_pct),
                ]));
                rows.push(View::Caption("Tap a step to toggle its note".to_owned()));
                View::Card(vec![View::VStack(rows)])
            } else {
                View::Card(vec![
                    View::HStack(vec![icon("drum"), View::Text("STEP SEQ".to_owned()).font_size(13).weight(ame_ui::view::TextWeight::Bold)]),
                    readable_caption(
                        "Select a MIDI or Instrument track in the track list to edit its step pattern.",
                    ),
                ])
            }
        };

        step_seq_card
    }
}
