(|| {

        let prog_button = ButtonView::new("PROG")
            .action_id("piano.progression_insert")
            .secondary()
            .on_press(move |_| {
                if prog_locked.get() {
                    return;
                }
                let Some(core) = &prog_core else { return };
                let root = prog_root.get() as i32;
                let length = prog_length.get();
                let inversion = prog_inversion.get();
                let preset = prog_preset.get();
                if !(0..=127).contains(&root)
                    || !(0.0625..=64.0).contains(&length)
                    || preset > 2
                    || inversion > 2
                {
                    return;
                }
                let progressions: [[i32; 4]; 3] = [[0, 7, 9, 5], [9, 5, 0, 7], [0, 9, 5, 7]];
                let qualities: [[i32; 4]; 3] = [[0, 0, 1, 0], [1, 0, 0, 0], [0, 1, 0, 0]];
                let track_id = prog_track.get();
                let beat = prog_playhead.get().max(0.0) as f32;
                let mut notes = prog_notes.get();
                for chord_index in 0..4 {
                    let chord_root = root + progressions[preset as usize][chord_index];
                    let chord_quality = qualities[preset as usize][chord_index];
                    let base_intervals: &[i32] = if chord_quality == 0 {
                        &[0, 4, 7]
                    } else {
                        &[0, 3, 7]
                    };
                    let mut intervals = base_intervals.to_vec();
                    let rotation = (inversion as usize).min(intervals.len().saturating_sub(1));
                    for _ in 0..rotation {
                        let first = intervals.remove(0) + 12;
                        intervals.push(first);
                    }
                    let chord_beat = beat + chord_index as f32 * length;
                    for interval in &intervals {
                        let pitch = chord_root + *interval;
                        if !(0..=127).contains(&pitch) {
                            continue;
                        }
                        let pitch = pitch as u8;
                        if notes.iter().any(|note| {
                            note.track_id == track_id
                                && note.pitch == pitch
                                && (note.start_beat - chord_beat).abs() < 0.01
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
                            start_beat: chord_beat,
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
                        });
                    }
                    if (0..=127).contains(&chord_root) {
                        let _ = core.add_chord_event(
                            (f64::from(chord_beat.max(0.0)) * 480.0).round() as u64,
                            chord_root as u8,
                            intervals
                                .iter()
                                .map(|interval| (*interval).clamp(0, 127) as u8)
                                .collect(),
                            if chord_quality == 0 { "major" } else { "minor" },
                        );
                    }
                }
                replace_notes(core, &prog_notes, notes, None);
            });
        piano_tool_buttons.push(preset_button.into());
        piano_tool_buttons.push(prog_button.into());
        // Articulation map: MAP cycles the
        // articulation id; KS steps the keyswitch pitch (off, 60, down).
        let map_state = self.map_articulation_id.clone();
        let map_button = ButtonView::new(format!("MAP{}", self.map_articulation_id.get()))
            .action_id("piano.map_cycle")
            .secondary()
            .on_press(move |_| {
                let next = map_state.get() + 1;
                map_state.set(if next > 255 { 1 } else { next });
            });
        piano_tool_buttons.push(map_button.into());
        let ks_core = self.core.clone();
        let ks_tracks = self.tracks.clone();
        let ks_track = self.piano_track.clone();
        let ks_map_id = self.map_articulation_id.clone();
        let ks_locked = self.arrange_locked.clone();
        let ks_current = tracks
            .iter()
            .find(|track| track.id == piano_track)
            .and_then(|track| {
                track
                    .expression_map
                    .iter()
                    .find(|entry| entry.articulation_id as u32 == self.map_articulation_id.get())
                    .and_then(|entry| entry.keyswitch_pitch)
            });
        let ks_label = match ks_current {
            Some(pitch) => format!("KS{pitch}"),
            None => "KS OFF".to_owned(),
        };
        let ks_button = ButtonView::new(ks_label)
            .action_id("piano.map_keyswitch")
            .secondary()
            .on_press(move |_| {
                if ks_locked.get() {
                    return;
                }
                let Some(core) = &ks_core else { return };
                let track_id = ks_track.get();
                let articulation_id = ks_map_id.get();
                if !(1..=255).contains(&articulation_id) {
                    return;
                }
                let tracks = ks_tracks.get();
                let Some(track) = tracks.iter().find(|track| track.id == track_id) else {
                    return;
                };
                let mut entries = track.expression_map.clone();
                let current = entries
                    .iter()
                    .find(|entry| entry.articulation_id as u32 == articulation_id)
                    .and_then(|entry| entry.keyswitch_pitch);
                let pitch: Option<u8> = match current {
                    None => Some(60),
                    Some(0) => None,
                    Some(pitch) => Some(pitch - 1),
                };
                let id = articulation_id as u8;
                if let Some(entry) = entries.iter_mut().find(|entry| entry.articulation_id == id) {
                    entry.outputs.retain(|output| {
                        !matches!(
                            output,
                            hirari_core_bridge::project_contracts::ExpressionMapOutput::KeySwitch {
                                ..
                            }
                        )
                    });
                    if let Some(pitch) = pitch {
                        entry.outputs.insert(
                            0,
                            hirari_core_bridge::project_contracts::ExpressionMapOutput::KeySwitch {
                                note: pitch,
                                velocity: 127,
                                length_ticks: 0,
                            },
                        );
                        entry.keyswitch_pitch = Some(pitch);
                    } else {
                        entry.keyswitch_pitch = None;
                    }
                } else if let Some(pitch) = pitch {
                    entries.push(hirari_core_bridge::project_contracts::ExpressionMapEntry {
                        articulation_id: id,
                        name: format!("Articulation {id}"),
                        keyswitch_pitch: Some(pitch),
                        channel: 0,
                        group: 0,
                        outputs: vec![
                            hirari_core_bridge::project_contracts::ExpressionMapOutput::KeySwitch {
                                note: pitch,
                                velocity: 127,
                                length_ticks: 0,
                            },
                        ],
                        off_outputs: Vec::new(),
                        transition_off_outputs: Vec::new(),
                    });
                }
                entries.sort_by_key(|entry| entry.articulation_id);
                let accepted =
                    core.set_midi_expression_map(track_id, entries, articulation_id as u8);
                if accepted {
                    ks_tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                }
            });
        piano_tool_buttons.push(ks_button.into());
        // Articulation name field for the MAP id.
        let name_core = self.core.clone();
        let name_tracks = self.tracks.clone();
        let name_track = self.piano_track.clone();
        let name_map_id = self.map_articulation_id.clone();
        let name_locked = self.arrange_locked.clone();
        let current_name = tracks
            .iter()
            .find(|track| track.id == piano_track)
            .and_then(|track| {
                track
                    .expression_map
                    .iter()
                    .find(|entry| entry.articulation_id as u32 == self.map_articulation_id.get())
                    .map(|entry| entry.name.clone())
            })
            .unwrap_or_default();
        let name_text = Rc::new(RefCell::new(current_name.clone()));
        let name_change_text = name_text.clone();
        let name_submit_text = name_text.clone();
        let name_field = TextFieldView::new(current_name, "Articulation name")
            .change_action_id("piano.map_name")
            .submit_action_id("piano.map_name")
            .on_change(move |value| {
                *name_change_text.borrow_mut() = value;
            })
            .on_submit(move || {
                if name_locked.get() {
                    return;
                }
                let Some(core) = &name_core else { return };
                let track_id = name_track.get();
                let articulation_id = name_map_id.get();
                if !(1..=255).contains(&articulation_id) {
                    return;
                }
                let name = name_submit_text.borrow().clone();
                if name.len() > 128 || name.contains('\0') {
                    return;
                }
                let tracks = name_tracks.get();
                let Some(track) = tracks.iter().find(|track| track.id == track_id) else {
                    return;
                };
                let mut entries = track.expression_map.clone();
                let id = articulation_id as u8;
                if let Some(entry) = entries.iter_mut().find(|entry| entry.articulation_id == id) {
                    entry.name = name;
                } else {
                    entries.push(hirari_core_bridge::project_contracts::ExpressionMapEntry {
                        articulation_id: id,
                        name,
                        keyswitch_pitch: None,
                        channel: 0,
                        group: 0,
                        outputs: Vec::new(),
                        off_outputs: Vec::new(),
                        transition_off_outputs: Vec::new(),
                    });
                }
                entries.sort_by_key(|entry| entry.articulation_id);
                if core.set_midi_expression_map(track_id, entries, articulation_id as u8) {
                    name_tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                }
            });
        if self.viewport_width.get() < 1315 {
            text_field_buttons.push(View::from(name_field).frame(Some(200), Some(28)));
        } else {
            piano_tool_buttons.push(name_field.into());
        }
        // Lyric editor for the selected note; commits on submit, like the
        // Lyric field. The text buffer is shared between the change
        // and submit closures so Enter commits the typed value.
        let lyric_notes = self.piano_notes.clone();
        let lyric_selected = self.selected_note.clone();
        let lyric_core = self.core.clone();
        let lyric_locked = self.arrange_locked.clone();
        let lyric_text = Rc::new(RefCell::new(
            self.selected_note
                .get()
                .and_then(|index| {
                    self.piano_notes
                        .get()
                        .get(index)
                        .map(|note| note.lyric.clone())
                })
                .unwrap_or_default(),
        ));
        let lyric_change_text = lyric_text.clone();
        let lyric_submit_text = lyric_text.clone();
        let lyric_field = TextFieldView::new(lyric_text.borrow().clone(), "lyric (Enter to apply)")
            .change_action_id("piano.lyric")
            .submit_action_id("piano.lyric")
            .on_change(move |value| {
                *lyric_change_text.borrow_mut() = value;
            })
            .on_submit(move || {
                if lyric_locked.get() {
                    return;
                }
                let Some(core) = &lyric_core else { return };
                let Some(index) = lyric_selected.get() else {
                    return;
                };
                let mut notes = lyric_notes.get();
                let Some(note) = notes.get_mut(index) else {
                    return;
                };
                let lyric = lyric_submit_text.borrow().clone();
                if lyric.len() > 1_024 || lyric.contains('\0') {
                    return;
                }
                note.lyric = lyric;
                replace_notes(core, &lyric_notes, notes, None);
            });
        if self.viewport_width.get() < 1315 {
            text_field_buttons.push(View::from(lyric_field).frame(Some(240), Some(28)));
        } else {
            piano_tool_buttons.push(lyric_field.into());
        }
        // Batch 603: drum-lane name editor (drum mode only):
        // submits the selected note's pitch lane to the core
        // override table (empty text clears back to the GM name).
        if drum_on {
            let lane_core = self.core.clone();
            let lane_notes = self.piano_notes.clone();
            let lane_selected = self.selected_note.clone();
            let lane_locked = self.arrange_locked.clone();
            let lane_status = self.status.clone();
            let lane_names = self.drum_lane_names.clone();
            let lane_initial = self
                .selected_note
                .get()
                .and_then(|index| self.piano_notes.get().get(index).map(|note| note.pitch))
                .map(|pitch| {
                    self.drum_lane_names
                        .get()
                        .iter()
                        .find(|lane| lane.pitch == pitch)
                        .map(|lane| lane.name.clone())
                        .unwrap_or_else(|| {
                            hirari_core_bridge::piano_roll_editor::drum_lane_label(pitch).to_owned()
                        })
                })
                .unwrap_or_default();
            let lane_text = Rc::new(RefCell::new(lane_initial));
            let lane_change_text = lane_text.clone();
            let lane_submit_text = lane_text.clone();
            let lane_field = TextFieldView::new(
                lane_text.borrow().clone(),
                "drum lane name (Enter to apply)",
            )
            .change_action_id("piano.drum_lane_name")
            .submit_action_id("piano.drum_lane_name")
            .on_change(move |value| {
                *lane_change_text.borrow_mut() = value;
            })
            .on_submit(move || {
                if lane_locked.get() {
                    return;
                }
                let Some(core) = &lane_core else { return };
                let Some(index) = lane_selected.get() else {
                    return;
                };
                let Some(note) = lane_notes.get().get(index).cloned() else {
                    return;
                };
                let text = lane_submit_text.borrow().clone();
                let pitch = note.pitch;
                if core.set_drum_lane_name(pitch, &text) {
                    lane_status.set(if text.trim().is_empty() {
                        format!("DRUM LANE {pitch} RESTORED")
                    } else {
                        format!("DRUM LANE {pitch} RENAMED")
                    });
                    if let Some(names) = crate::ui_shared::arrange_model::try_parse_drum_lane_names(
                        &core.drum_lane_names_json(),
                    ) {
                        lane_names.set(names);
                    }
                }
            });
            if self.viewport_width.get() < 1315 {
                text_field_buttons.push(View::from(lane_field).frame(Some(220), Some(28)));
            } else {
                piano_tool_buttons.push(lane_field.into());
            }
        }
        // Articulation stepper for the selected note.
        for (label, delta) in [("ART-", -1), ("ART+", 1)] {
            let art_core = self.core.clone();
            let art_notes = self.piano_notes.clone();
            let art_selected = self.selected_note.clone();
            let art_locked = self.arrange_locked.clone();
            let button = ButtonView::new(label)
                .action_id(format!("piano.articulation.{label}"))
                .secondary()
                .on_press(move |_| {
                    if art_locked.get() {
                        return;
                    }
                    let Some(core) = &art_core else { return };
                    let Some(index) = art_selected.get() else {
                        return;
                    };
                    let mut notes = art_notes.get();
                    let Some(note) = notes.get_mut(index) else {
                        return;
                    };
                    note.articulation = (i32::from(note.articulation) + delta).clamp(0, 127) as u8;
                    replace_notes(core, &art_notes, notes, None);
                });
            piano_tool_buttons.push(button.into());
        }
        let picker_width = self.viewport_width.get().saturating_sub(48).max(480);
        // The tool row outgrows even a 1600px viewport, and a
        // HorizontalScrollView clips it with no visible affordance
        // (the last buttons were simply cut off), so tools wrap onto
        // balanced rows instead and every button stays reachable.
        // Selection-scoped MIDI transforms (retrograde time mirror and
        // pitch-contour inversion) run in Core on canonical selection
        // indexes through the same one-undo authoring path as LEGATO.
        #[derive(Clone, Copy)]
        enum SelectionTransform {
            Retrograde,
            InvertPitch,
            DoubleLength,
            HalveLength,
            FixedLength,
            VelocityUp,
            VelocityDown,
            Crescendo,
            Diminuendo,
            TransposeDown,
            TransposeUp,
            DeleteDoubles,
            ResetVelocity,
            HumanizeSelection,
            QuantizeStarts,
            QuantizeEnds,
        }
        for (label, action_id, tooltip, kind) in [
            (
                "RETRO",
                "piano.retrograde_selection",
                "Reverse the selected notes in time within their combined span (one undo entry)",
                SelectionTransform::Retrograde,
            ),
            (
                "INVERT",
                "piano.invert_selection_pitch",
                "Invert the selected notes' pitch contour around their center (one undo entry)",
                SelectionTransform::InvertPitch,
            ),
            (
                "LEN x2",
                "piano.double_selection_length",
                "Double the length of every selected note (one undo entry)",
                SelectionTransform::DoubleLength,
            ),
            (
                "LEN /2",
                "piano.halve_selection_length",
                "Halve the length of every selected note, never below one sample (one undo entry)",
                SelectionTransform::HalveLength,
            ),
            (
                "FIXED",
                "piano.fixed_selection_length",
                "Set every selected note to one step at the current snap division (one undo entry)",
                SelectionTransform::FixedLength,
            ),
            (
                "VEL +10",
                "piano.raise_selection_velocity",
                "Raise the velocity of every selected note by 10 (clamped to 127, one undo entry)",
                SelectionTransform::VelocityUp,
            ),
            (
                "VEL -10",
                "piano.lower_selection_velocity",
                "Lower the velocity of every selected note by 10 (clamped to 1, one undo entry)",
                SelectionTransform::VelocityDown,
            ),
            (
                "CRESC",
                "piano.crescendo_selection",
                "Ramp the selected notes' velocities from 40 to 120 in time order (one undo entry)",
                SelectionTransform::Crescendo,
            ),
            (
                "DIMIN",
                "piano.diminuendo_selection",
                "Ramp the selected notes' velocities from 120 down to 40 in time order (one undo entry)",
                SelectionTransform::Diminuendo,
            ),
            (
                "OCT-",
                "piano.transpose_octave_down",
                "Transpose every selected note down an octave (clamped to 0, one undo entry)",
                SelectionTransform::TransposeDown,
            ),
            (
                "OCT+",
                "piano.transpose_octave_up",
                "Transpose every selected note up an octave (clamped to 127, one undo entry)",
                SelectionTransform::TransposeUp,
            ),
            (
                "DEDUPE",
                "piano.delete_selection_doubles",
                "Delete selected duplicate notes sharing pitch and start, keeping the longest then loudest (one undo entry)",
                SelectionTransform::DeleteDoubles,
            ),
            (
                "VEL=100",
                "piano.reset_selection_velocity",
                "Set every selected note's velocity to the default 100 (one undo entry)",
                SelectionTransform::ResetVelocity,
            ),
            (
                "H-SEL",
                "piano.humanize_selection",
                "Apply deterministic timing and velocity humanization to selected notes (one undo entry)",
                SelectionTransform::HumanizeSelection,
            ),
            (
                "Q-ALL",
                "piano.quantize_selection_starts",
                "Snap every selected note's start to the current grid (one undo entry)",
                SelectionTransform::QuantizeStarts,
            ),
            (
                "Q-END",
                "piano.quantize_selection_ends",
                "Snap every selected note's end to the current grid (one undo entry)",
                SelectionTransform::QuantizeEnds,
            ),
        ] {
            let transform_core = self.core.clone();
            let transform_notes = self.piano_notes.clone();
            let transform_selected = self.selected_note.clone();
            let transform_multi = self.selected_notes.clone();
            let transform_track = self.piano_track.clone();
            let transform_locked = self.arrange_locked.clone();
            let transform_snap = self.arrange_snap_division.clone();
            let transform_status = self.status.clone();
            let transform_feedback = self.transport_feedback.clone();
            let transform_button = ButtonView::new(label)
                .action_id(action_id)
                .secondary()
                .tooltip(tooltip)
                .on_press(move |_| {
                    if transform_locked.get() {
                        transform_feedback.set(Some("Arrange is locked".to_owned()));
                        return;
                    }
                    let Some(core) = &transform_core else { return };
                    let track_id = transform_track.get();
                    if track_id == 0 {
                        transform_feedback.set(Some("No track selected".to_owned()));
                        return;
                    }
                    let mut indexes = transform_multi.get();
                    if let Some(primary) = transform_selected.get() {
                        if !indexes.contains(&primary) {
                            indexes.push(primary);
                        }
                    }
                    indexes.sort_unstable();
                    indexes.dedup();
                    if indexes.is_empty() {
                        transform_feedback.set(Some("No note selected".to_owned()));
                        return;
                    }
                    let mut dedupe_removed = 0usize;
                    let mut humanized_notes = 0usize;
                    let mut quantized_notes = 0usize;
                    let applied = match kind {
                        SelectionTransform::Retrograde => {
                            core.retrograde_selected_notes(track_id, &indexes)
                        }
                        SelectionTransform::InvertPitch => {
                            core.invert_selected_notes_pitch(track_id, &indexes)
                        }
                        SelectionTransform::DoubleLength => {
                            core.scale_selected_notes_length(track_id, &indexes, 2, 1)
                        }
                        SelectionTransform::HalveLength => {
                            core.scale_selected_notes_length(track_id, &indexes, 1, 2)
                        }
                        SelectionTransform::FixedLength => {
                            let step_beats = 4.0 / f64::from(transform_snap.get().max(1.0));
                            let length_samples = core.beats_to_samples(step_beats).max(1);
                            core.set_selected_notes_length(track_id, &indexes, length_samples)
                        }
                        SelectionTransform::VelocityUp => {
                            core.nudge_selected_notes_velocity(track_id, &indexes, 10)
                        }
                        SelectionTransform::VelocityDown => {
                            core.nudge_selected_notes_velocity(track_id, &indexes, -10)
                        }
                        SelectionTransform::Crescendo => {
                            core.ramp_selected_notes_velocity(track_id, &indexes, 40, 120)
                        }
                        SelectionTransform::Diminuendo => {
                            core.ramp_selected_notes_velocity(track_id, &indexes, 120, 40)
                        }
                        SelectionTransform::TransposeDown => {
                            core.transpose_selected_notes(track_id, &indexes, -12)
                        }
                        SelectionTransform::TransposeUp => {
                            core.transpose_selected_notes(track_id, &indexes, 12)
                        }
                        SelectionTransform::DeleteDoubles => {
                            dedupe_removed = core.delete_selected_double_notes(track_id, &indexes);
                            dedupe_removed > 0
                        }
                        SelectionTransform::ResetVelocity => {
                            core.set_selected_notes_velocity(track_id, &indexes, 100)
                        }
                        SelectionTransform::HumanizeSelection => {
                            let timing = core.beats_to_samples(0.01).max(1);
                            let seed = u64::from(track_id) * 131 + indexes.len() as u64;
                            humanized_notes = core.humanize_selected_notes(
                                track_id,
                                &indexes,
                                timing,
                                3,
                                seed,
                            );
                            humanized_notes > 0
                        }
                        SelectionTransform::QuantizeStarts => {
                            let step_beats = 4.0 / f64::from(transform_snap.get().max(1.0));
                            let grid = core.beats_to_samples(step_beats).max(1);
                            quantized_notes =
                                core.quantize_selected_notes_starts(track_id, &indexes, grid);
                            quantized_notes > 0
                        }
                        SelectionTransform::QuantizeEnds => {
                            let step_beats = 4.0 / f64::from(transform_snap.get().max(1.0));
                            let grid = core.beats_to_samples(step_beats).max(1);
                            let min_length = core
                                .beats_to_samples(f64::from(
                                    crate::ameui::shell::draw_piano::PIANO_SPLIT_MIN_BEATS,
                                ))
                                .max(1);
                            quantized_notes = core.quantize_selected_notes_ends(
                                track_id,
                                &indexes,
                                grid,
                                min_length,
                            );
                            quantized_notes > 0
                        }
                    };
                    if applied {
                        republish_notes_from_engine(core, &transform_notes);
                        if matches!(kind, SelectionTransform::DeleteDoubles) {
                            transform_selected.set(None);
                            transform_multi.set(Vec::new());
                        }
                        transform_status.set(match kind {
                            SelectionTransform::Retrograde => "RETROGRADE APPLIED".to_owned(),
                            SelectionTransform::InvertPitch => "PITCH INVERTED".to_owned(),
                            SelectionTransform::DoubleLength => "LENGTH DOUBLED".to_owned(),
                            SelectionTransform::HalveLength => "LENGTH HALVED".to_owned(),
                            SelectionTransform::FixedLength => "FIXED LENGTH APPLIED".to_owned(),
                            SelectionTransform::VelocityUp => "VELOCITY +10".to_owned(),
                            SelectionTransform::VelocityDown => "VELOCITY -10".to_owned(),
                            SelectionTransform::Crescendo => "CRESCENDO APPLIED".to_owned(),
                            SelectionTransform::Diminuendo => "DIMINUENDO APPLIED".to_owned(),
                            SelectionTransform::TransposeDown => "TRANSPOSED -12".to_owned(),
                            SelectionTransform::TransposeUp => "TRANSPOSED +12".to_owned(),
                            SelectionTransform::DeleteDoubles => {
                                format!("DUPLICATE NOTES DELETED: {dedupe_removed}")
                            }
                            SelectionTransform::ResetVelocity => {
                                "VELOCITY RESET TO 100".to_owned()
                            }
                            SelectionTransform::HumanizeSelection => {
                                format!("{humanized_notes} NOTES HUMANIZED")
                            }
                            SelectionTransform::QuantizeStarts => {
                                format!("{quantized_notes} NOTE STARTS QUANTIZED")
                            }
                            SelectionTransform::QuantizeEnds => {
                                format!("{quantized_notes} NOTE ENDS QUANTIZED")
                            }
                        });
                    } else {
                        transform_feedback.set(Some(
                            match kind {
                                SelectionTransform::Retrograde => {
                                    "Retrograde needs 2+ selected notes on this track with a non-symmetric span"
                                }
                                SelectionTransform::InvertPitch => {
                                    "Invert needs 2+ selected notes with different pitches on this track"
                                }
                                SelectionTransform::DoubleLength
                                | SelectionTransform::HalveLength
                                | SelectionTransform::FixedLength => {
                                    "No selected note on this track would change length"
                                }
                                SelectionTransform::VelocityUp
                                | SelectionTransform::VelocityDown
                                | SelectionTransform::ResetVelocity => {
                                    "No selected note on this track would change velocity"
                                }
                                SelectionTransform::Crescendo
                                | SelectionTransform::Diminuendo => {
                                    "Crescendo/Diminuendo needs 2+ selected notes on this track whose velocities would change"
                                }
                                SelectionTransform::TransposeDown
                                | SelectionTransform::TransposeUp => {
                                    "No selected note on this track would change pitch"
                                }
                                SelectionTransform::DeleteDoubles => {
                                    "No duplicate selected notes on this track"
                                }
                                SelectionTransform::HumanizeSelection => {
                                    "No selected note on this track would change timing or velocity"
                                }
                                SelectionTransform::QuantizeStarts
                                | SelectionTransform::QuantizeEnds => {
                                    "No selected note on this track would change"
                                }
                            }
                            .to_owned(),
                        ));
                    }
                });
            piano_tool_buttons.push(transform_button.into());
        }
        // Below 1315px the groove group ellipsizes in row one (the
        // cycler reads "GROO…" and APPLY/DEL go blank at 900px), so it
        // gets its own row; the two-row split still overflows row one
        // at 900px (HUMANIZE/SWING/TR- ellipsize), so compact widths
        // use three tool rows, then the text-fields row, then the
        // groove row. At or above 1315px everything stays inline at
        // its original position on two rows, pixel-identical to before.
        let compact = self.viewport_width.get() < 1315;
        let mut tool_rows: Vec<View> = Vec::new();
        if compact {
            // Natural-width flow instead of fixed equal chunks: every
            // tool keeps its full label and wraps onto the next line
            // when the window narrows, instead of ellipsizing to
            // "E…"/"CC T…"/"GROO…". Text fields and the groove group
            // stay on their own wrapped rows as before.
            tool_rows.push(View::wrap(6, 6, piano_tool_buttons));
            if !text_field_buttons.is_empty() {
                tool_rows.push(View::wrap(6, 6, text_field_buttons));
            }
            if !groove_tool_buttons.is_empty() {
                tool_rows.push(View::wrap(6, 6, groove_tool_buttons));
            }
        } else {
            for (offset, button) in groove_tool_buttons.into_iter().enumerate() {
                piano_tool_buttons.insert(groove_insert_at + offset, button);
            }
            tool_rows.push(View::wrap(6, 6, piano_tool_buttons));
        }
        let mut piano_rows = vec![View::HorizontalScrollView {
            width: picker_width,
            scroll_to: None,
            children: vec![View::HStack(track_buttons)],
        }
        .scrollbar(ame_ui::view::ScrollbarVisibility::Always)];
        piano_rows.extend(tool_rows);
        let piano_selector = View::Card(vec![View::VStack(piano_rows)]);

        piano_selector
    
})()
