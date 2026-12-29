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
                        
                            muted: false,});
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
        piano_chord_buttons.push(preset_button.into());
        piano_chord_buttons.push(prog_button.into());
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
        piano_articulation_buttons.push(map_button.into());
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
        piano_articulation_buttons.push(ks_button.into());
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
        text_field_buttons.push(View::from(name_field).frame(Some(200), Some(36)));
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
        text_field_buttons.push(View::from(lyric_field).frame(Some(240), Some(36)));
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
            text_field_buttons.push(View::from(lane_field).frame(Some(220), Some(36)));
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
            piano_articulation_buttons.push(button.into());
        }
        // The tool row outgrows even a 1600px viewport, and a
        // HorizontalScrollView clips it with no visible affordance
        // (the last buttons were simply cut off), so tools wrap onto
        // balanced rows instead and every button stays reachable.
        // Selection-scoped MIDI transforms (retrograde time mirror and
        // pitch-contour inversion) run in Core on canonical selection
        // indexes through the same one-undo authoring path as LEGATO.
        let _ = include!("piano_selection_transform_row.rs");
        // Default toolbar: core edit/lane/quantize/transform essentials
        // only. Specialized groups live behind one MORE TOOLS toggle so
        // the piano roll reads as a DAW toolbar rather than a wall of
        // equal-weight buttons.
        let advanced_open = crate::ameui::shell::draw_piano::piano_advanced_tools_visible();
        let advanced_toggle_label = if advanced_open {
            "FEWER TOOLS"
        } else {
            "MORE TOOLS"
        };
        let advanced_toggle_button = ButtonView::new(advanced_toggle_label)
            .action_id("piano.tools.toggle")
            .secondary()
            .tooltip("Show or hide advanced transform, expression, notation, groove and chord tools")
            .on_press(move |_| {
                crate::ameui::shell::draw_piano::toggle_piano_advanced_tools();
            });
        piano_tool_buttons.push(self.piano_step_input_toggle_button());
        let mut tool_rows: Vec<View> = Vec::new();
        let mut tool_blocks: Vec<View> = Vec::new();
        for (title, buttons) in [
            ("EDIT", piano_tool_buttons),
            ("LANE", piano_lane_buttons),
            ("CC", piano_cc_buttons),
            ("QUANTIZE", piano_quantize_buttons),
            ("FEEL", piano_feel_buttons),
            ("SHAPE", piano_shape_buttons),
            ("NUDGE", piano_nudge_buttons),
        ] {
            if buttons.is_empty() {
                continue;
            }
            let mut children = vec![View::Caption(title.to_owned())];
            children.extend(buttons);
            tool_blocks.push(View::AlignedStack {
                axis: ame_ui::view::StackAxis::Horizontal,
                spacing: 5,
                align_items: ame_ui::view::CrossAlignment::Center,
                children,
            });
        }
        tool_rows.push(View::wrap(14, 6, tool_blocks));
        if let Some(step_row) = self.piano_step_input_toolbar() {
            tool_rows.push(step_row);
        }
        // Advanced tools dock as a separate MIDI TOOLS panel beside the
        // roll instead of inflating the roll card into a button wall.
        // The interactive panel is an accordion (one section at a time,
        // a handful of controls each); tests opt into the flat all-open
        // presentation through `set_piano_advanced_tools(true)`.
        let tools_width: u32 = if advanced_open {
            if self.compact_layout.get() { 300 } else { 420 }
        } else {
            0
        };
        let mut advanced_panel: Option<View> = None;
        if advanced_open {
            let panel_inner_width = tools_width.saturating_sub(48);
            let mut advanced_rows: Vec<View> = vec![View::HStack(vec![
                icons::sized_icon("tuning", 14),
                View::Text("MIDI TOOLS".to_owned())
                    .font_size(13)
                    .weight(ame_ui::view::TextWeight::Bold),
            ])];
            let sections: Vec<(&'static str, Vec<View>)> = vec![
                ("PITCH & TIME", piano_pitch_buttons),
                ("LENGTH & GLUE", piano_transform_buttons),
                ("VELOCITY", piano_velocity_buttons),
                ("CLEAN & GRID", piano_clean_buttons),
                ("SELECT NOTES", self.piano_select_tool_buttons()),
                ("NOTATION", piano_notation_buttons),
                ("ORNAMENTS", piano_ornament_buttons),
                ("ARTICULATION", piano_articulation_buttons),
                ("LABELS & LYRICS", text_field_buttons),
                ("EXPRESSION", piano_expression_buttons),
                ("GROOVE & QUANTIZE", groove_tool_buttons),
                ("CHORD & ARPEGGIO", piano_chord_buttons),
                ("LOGICAL PRESETS", self.piano_logical_preset_buttons()),
                ("EVENT LIST", self.piano_event_list_section()),
            ];
            if crate::ameui::shell::draw_piano::piano_tools_show_all_sections() {
                for (title, buttons) in sections {
                    if !buttons.is_empty() {
                        advanced_rows.push(View::Caption(title.to_owned()));
                        advanced_rows.push(View::wrap(6, 6, buttons));
                    }
                }
            } else {
                let open_section =
                    crate::ameui::shell::draw_piano::piano_tools_open_section();
                for (index, (title, buttons)) in sections.into_iter().enumerate() {
                    if buttons.is_empty() {
                        continue;
                    }
                    let opened = open_section == Some(index);
                    let status = self.status.clone();
                    let header = ButtonView::new(title)
                        .content(
                            View::HStack(vec![
                                View::Text(title.to_owned()).font_size(11),
                                View::Spacer,
                                View::Text(if opened { "−" } else { "+" }.to_owned())
                                    .font_size(12),
                            ])
                            .grow(1),
                        )
                        .small()
                        .action_id(format!("piano.tools.section.{index}"));
                    let header = if opened {
                        header.secondary()
                    } else {
                        header.ghost()
                    };
                    let header = header.on_press(move |_| {
                        crate::ameui::shell::draw_piano::toggle_piano_tools_section(index);
                        status.set(format!("MIDI TOOLS: {title}"));
                    });
                    advanced_rows.push(
                        View::from(header)
                            .frame(Some(panel_inner_width), Some(28))
                            .into(),
                    );
                    if opened {
                        advanced_rows.push(View::wrap(6, 6, buttons));
                    }
                }
            }
            advanced_panel = Some(View::Card(vec![View::VStack(advanced_rows)]));
        }
        let header_reserve =
            48 + 44 + 285 + 12 + if advanced_open { tools_width + 12 } else { 0 };
        let track_scroll_width = self
            .viewport_width
            .get()
            .saturating_sub(header_reserve)
            .max(160);
        let mut piano_rows = vec![View::AlignedStack {
            axis: ame_ui::view::StackAxis::Horizontal,
            spacing: 8,
            align_items: ame_ui::view::CrossAlignment::Center,
            children: vec![
                icon("piano"),
                View::Text("PIANO ROLL".to_owned())
                    .font_size(13)
                    .weight(ame_ui::view::TextWeight::Bold),
                View::Caption("TRACK".to_owned()),
                View::HorizontalScrollView {
                    width: track_scroll_width,
                    scroll_to: None,
                    children: vec![View::HStack(track_buttons)],
                }
                .scrollbar(ame_ui::view::ScrollbarVisibility::Never),
                advanced_toggle_button.into(),
            ],
        }];
        piano_rows.extend(tool_rows);
        let inspector_notes: Vec<(u32, u8, u8, f32, f32)> = self
            .piano_notes
            .get()
            .iter()
            .map(|note| {
                (
                    note.track_id,
                    note.pitch,
                    note.velocity,
                    note.start_beat,
                    note.length_beats,
                )
            })
            .collect();
        let selection_summary = piano_selection_summary(
            &inspector_notes,
            self.piano_track.get(),
            self.selected_note.get(),
            &self.selected_notes.get(),
        );
        let summary_views: Vec<View> = piano_selection_summary_chunks(&selection_summary)
            .into_iter()
            .map(|chunk| View::Text(chunk).font_size(11).into())
            .collect();
        piano_rows.push(View::HStack(summary_views));
        let piano_selector = View::Card(vec![View::VStack(piano_rows)]);

        (piano_selector, advanced_panel)
    
})()
