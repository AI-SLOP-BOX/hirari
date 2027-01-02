

impl HirariAmeApp {


    fn describe(&mut self) -> View {

        self.drain_spotlight_pending();
        let modal_open = self.about_open.get()
            || self.show_shortcut_help.get()
            || self.show_undo_history_overlay.get()
            || self.track_rename_target.get() != 0
            || self.marker_rename_target.get() != 0
            || self.clip_rename_clip.get() > 0
            || self.goto_position_open.get();
        if modal_open && !self.modal_open_prev.get() {
            self.modal_fade.set(0.2);
        } else if modal_open && self.modal_fade.get() < 1.0 {
            self.modal_fade.set((self.modal_fade.get() + 0.2).min(1.0));
        } else if !modal_open {
            self.modal_fade.set(1.0);
        }
        self.modal_open_prev.set(modal_open);
        const SCREEN_FADE_STEPS: f32 = 12.0;
        let current_screen = self.workspace_screen.get();
        if self.screen_fade_from.get() != current_screen {
            self.screen_fade_from.set(current_screen);
            self.screen_fade.set(1.0 / SCREEN_FADE_STEPS);
        } else if self.screen_fade.get() < 1.0 {
            self.screen_fade
                .set((self.screen_fade.get() + 1.0 / SCREEN_FADE_STEPS).min(1.0));
        }
        let project_bar = self.project_bar_view();
        if self.show_genesis.get() {
            let viewport_height = self.viewport_height.get().max(480);
            let viewport_width = self.viewport_width.get().max(900);
            // Genesis cards stay readable instead of stretching edge to
            // edge on wide windows: cap at 880 (never wider than the
            // clamped viewport) and center on the cross axis.
            let genesis_card_width = viewport_width.min(880);
            let tile_width = (genesis_card_width.saturating_sub(48 + 4 * 10) / 5).clamp(120, 160);
            let templates: [(&str, &str, &str); 5] = [
                ("ELECTRONIC", "synth", "Beats & synths"),
                ("CINEMATIC SCORE", "piano", "Scores & cues"),
                ("ATMOS MASTERING", "meter", "Atmos mastering"),
                ("VOICE-OVER PRO", "vocal", "Dialogue & VO"),
                ("BLANK", "new", "Empty session"),
            ];
            let mut template_tiles: Vec<View> = Vec::new();
            for (label, glyph, blurb) in templates {
                let content = View::Center(vec![View::VStack(vec![
                    icons::sized_icon(glyph, 22),
                    View::Text(label.to_owned())
                        .font_size(12)
                        .weight(ame_ui::view::TextWeight::Bold),
                    View::Caption(blurb.to_owned()),
                ])])
                .frame(Some(tile_width), Some(78));
                let tile = ButtonView::new(label)
                    .content(content)
                    .action_id(format!("genesis.template.{label}"))
                    .secondary()
                    .press_scale(0.96)
                    .tooltip(format!("Start a new {label} project"));
                template_tiles.push(tile.into());
            }
            // User templates saved under the user templates directory
            // ride the same genesis.template dispatch as the built-ins,
            // carrying their file path as the template string (the
            // loader resolves `.hirari` paths). Labelled by file stem,
            // rendered as the same tiles. An empty or missing directory
            // adds no rows at all.
            let mut user_template_rows: Vec<View> = Vec::new();
            let user_templates = crate::ui_shared::template_starter::list_user_templates();
            if !user_templates.is_empty() {
                let user_tiles: Vec<View> = user_templates
                    .iter()
                    .map(|template| {
                        let content = View::Center(vec![View::VStack(vec![
                            icons::sized_icon("folder", 22),
                            View::Text(template.label.clone())
                                .font_size(12)
                                .weight(ame_ui::view::TextWeight::Bold),
                            View::Caption("Saved template".to_owned()),
                        ])])
                        .frame(Some(tile_width), Some(78));
                        ButtonView::new(template.label.clone())
                            .content(content)
                            .action_id(format!("genesis.template.{}", template.path.display()))
                            .secondary()
                            .press_scale(0.96)
                            .tooltip(format!("Start from {}", template.label))
                            .into()
                    })
                    .collect();
                user_template_rows.push(View::Caption("YOUR TEMPLATES".to_owned()));
                user_template_rows.push(View::wrap(10, 10, user_tiles));
            }
            let mut recent_rows: Vec<View> = Vec::new();
            for project in crate::ui_shared::recent_projects::load_recent_projects() {
                let open_pending = self.pending_open.clone();
                let path = project.path.to_string();
                let file_name = std::path::Path::new(&path)
                    .file_stem()
                    .and_then(|value| value.to_str())
                    .unwrap_or("Project")
                    .to_owned();
                let row = View::AlignedStack {
                    axis: ame_ui::view::StackAxis::Horizontal,
                    spacing: 10,
                    align_items: ame_ui::view::CrossAlignment::Center,
                    children: vec![
                        icons::sized_icon("recent", 16),
                        View::Text(file_name.clone()).font_size(13),
                        View::Spacer,
                        View::Caption(elide_browser_label(&path, 48)),
                    ],
                }
                .frame(Some(genesis_card_width.saturating_sub(96)), Some(32));
                let button = ButtonView::new(file_name)
                    .content(row)
                    .action_id("genesis.recent")
                    .ghost()
                    .press_scale(0.99)
                    .tooltip(path.clone())
                    .on_press(move |_| {
                        push_dialog_outcome(
                            &open_pending,
                            DialogOutcome::Picked(std::path::PathBuf::from(path.clone())),
                        );
                    });
                recent_rows.push(button.into());
            }
            let genesis_spotlight = self.show_spotlight.clone();
            let genesis_query = self.spotlight_query.clone();
            let command_button = ButtonView::new("Search commands")
                .content(
                    View::AlignedStack {
                        axis: ame_ui::view::StackAxis::Horizontal,
                        spacing: 6,
                        align_items: ame_ui::view::CrossAlignment::Center,
                        children: vec![
                            icons::sized_icon("command", 14),
                            View::Text("Search commands".to_owned()).font_size(12),
                            View::Spacer,
                            View::Caption("CTRL+K".to_owned()),
                        ],
                    }
                    .frame(Some(210), Some(28)),
                )
                .action_id("genesis.command_palette")
                .secondary()
                .press_scale(0.97)
                .press_handling(ame_ui::view::ButtonPressHandling::LocalOnly)
                .tooltip("Open the command palette (Ctrl+K)")
                .on_press(move |_| {
                    genesis_spotlight.set(true);
                    genesis_query.set(String::new());
                });
            let mut genesis_rows = vec![
                View::HStack(vec![
                    brand_mark(),
                    View::VStack(vec![
                        View::Text("HIRARI".to_owned())
                            .font_size(24)
                            .weight(ame_ui::view::TextWeight::Bold),
                        View::Caption("AUDIO · MIDI · VIDEO · PRODUCTION".to_owned()),
                    ]),
                    View::Spacer,
                    command_button.into(),
                ]),
                View::Caption("Pick a starting point or open a recent project".to_owned()),
                View::Caption("TEMPLATES".to_owned()),
                View::wrap(10, 10, template_tiles),
            ];
            genesis_rows.extend(user_template_rows);
            genesis_rows.push(View::Caption("RECENT PROJECTS".to_owned()));
            if recent_rows.is_empty() {
                genesis_rows.push(View::Caption(
                    "No recent projects yet — pick a template above to begin.".to_owned(),
                ));
            } else {
                genesis_rows.push(View::VStack(recent_rows));
            }
            genesis_rows.push(View::Caption("MIGRATING FROM ANOTHER DAW?".to_owned()));
            genesis_rows.push(View::HStack(vec![
                ButtonView::new("Import REAPER Project…")
                    .action_id("project.import_reaper")
                    .secondary()
                    .press_scale(0.97)
                    .tooltip("Import a REAPER .RPP project")
                    .into(),
                View::Caption("Drop .RPP / .als / .mid / .musicxml / audio anywhere".to_owned()),
            ]));
            let genesis = frosted_frame(genesis_rows, "#161322F0", "#5C517A", 18.0, 24, 14, 24)
                // Exact frame (not just a cap) so both cards share one
                // width and flush-align instead of intrinsic 604/500px.
                .frame(Some(genesis_card_width), None)
                .pointer_lighting(true)
                .align(ame_ui::view::CrossAlignment::Center);
            let recovery = self
                .recording_recovery_card()
                .frame(Some(genesis_card_width), None)
                .align(ame_ui::view::CrossAlignment::Center);
            // The spacers absorb the leftover height so the cards sit in
            // the middle of the window instead of hugging the project bar.
            return self.with_about_overlay(
                self.with_project_confirmation(
                    self.with_spotlight_overlay(
                        self.with_migration_overlay(
                            View::VStack(vec![
                                project_bar,
                                View::Spacer,
                                genesis,
                                recovery,
                                View::Spacer,
                            ])
                            .frame(None, Some(viewport_height.saturating_sub(28))),
                        ),
                    ),
                ),
            );
        }
        let export_card = self.export_card_view();
        let diagnostics_card = self.diagnostics_card_view();
        let moufu_card = self.moufu_card_view();
        let video_card = self.video_card_view();
        let tempo_card = self.tempo_card_view();
        let openutau_card = self.openutau_card_view();
        let synth_card = self.synth_card_view();
        let sends_card = self.sends_card_view();
        let step_seq_card = self.step_seq_card_view();
        let control_room_card = self.control_room_card_view();
        let chord_lane_card = self.chord_lane_card_view();
        let midi_learn_card = self.midi_learn_card_view();
        let mpe_card = self.mpe_card_view();
        let chord_pads_card = self.chord_pads_card_view();
        let arpeggiator_card = self.arpeggiator_card_view();
        let sampler_card = self.sampler_card_view();
        let midi_modifiers_card = self.midi_modifiers_card_view();
        let note_expression_card = self.note_expression_card_view();
        let audio_edit_card = self.audio_edit_card_view();
        let flex_card = self.flex_card_view();
        let spatial_card = self.spatial_card_view();
        let stacks_card = self.stacks_card_view();
        let comping_card = self.comping_card_view();
        let master_card = self.master_card_view();
        let audio_card = self.audio_settings_view();
        let mut inspector = self.clip_inspector_view();
        let plugin_strip = self.plugin_strip_view();
        let plugin_manager_card = self.plugin_manager_card_view();
        let track_presets_card = self.track_presets_card_view();
        let (piano_selector, piano_advanced_panel) = self.piano_selector_view();
        let arrange_timeline = self.timeline_view();
        let markers_card = self.markers_card_view();
        let history_card = self.history_card_view();
        let pool_card = self.media_pool_card_view();
        let versions_card = self.versions_card_view();

        // Each major DAW area gets its own page so secondary tools do not
        // stretch the arrangement into one endless dashboard.
        let active_screen = self.workspace_screen.get();
        let transport_feedback = self.transport_feedback.get();
        let viewport_height = self.viewport_height.get().max(480);
        let notice_height = 28;
        // Actual top chrome above the page scroller, from the frames
        // the layout itself uses below: project bar 40 + spacer 7 +
        // transport controls 58 + notice strip (always laid out,
        // transparent while hidden) `notice_height`.
        let top_chrome_height = 40 + 7 + 58 + notice_height;
        let arrange_page_height = viewport_height.saturating_sub(top_chrome_height);
        let mixer_dock_height = (arrange_page_height * 29 / 100).clamp(188, 294);
        let upper_height = arrange_page_height.saturating_sub(mixer_dock_height + 8);
        let mixer_card_height = mixer_dock_height.saturating_sub(12);
        let viewport_width = self.viewport_width.get();
        let vertical_rail = self.vertical_rail.get();
        // The vertical rail takes 56px plus the 8px page gap out of the
        // page area; the top transport gets the tab width back instead.
        let content_width = if vertical_rail {
            viewport_width.saturating_sub(64)
        } else {
            viewport_width
        };
        // Keep the labeled workspace tabs only once the transport has enough
        // room for its full set of controls and readouts.
        let compact_header = viewport_width < 1_315;
        let mut tabs = Vec::new();
        for (screen, label, glyph) in [
            ("ARRANGE", "Arrange", "arrangement"),
            ("MIXER", "Mix", "mixer"),
            ("MIDI", "Edit", "piano"),
            ("AUDIO", "Sound", "waveform"),
            ("PLUGINS", "Browse", "library"),
        ] {
            let is_active = active_screen == screen;
            // Keep the narrow workspace bar icon-only. In the wide bar the
            // icon and label share one centered group within each tab.
            let content = if !compact_header {
                View::AlignedStack {
                    axis: ame_ui::view::StackAxis::Horizontal,
                    spacing: 4,
                    align_items: ame_ui::view::CrossAlignment::Center,
                    children: vec![
                        icons::sized_icon(glyph, 16),
                        View::Text(label.to_owned()).font_size(13),
                    ],
                }
            } else {
                icons::sized_icon(glyph, 18)
            };
            let button = ButtonView::new(label)
                .content(ame_kit::button_glyph(content))
                .small()
                .press_scale(0.97)
                .tooltip(label)
                .action_id(format!("workspace.{}", screen.to_ascii_lowercase()));
            let button = if is_active {
                button.primary()
            } else {
                let page = self.workspace_screen.clone();
                let tracks_pick = self.tracks.clone();
                let midi_track_pick = self.piano_track.clone();
                let screen = screen.to_owned();
                button.secondary().on_press(move |_| {
                    crate::ameui::view::pick_midi_track_on_workspace_enter(
                        &screen,
                        &tracks_pick,
                        &midi_track_pick,
                    );
                    page.set(screen.clone())
                })
            };
            let button: View = button.into();
            tabs.push(button.frame(None, Some(38)).grow(1));
        }
        let (screen_title, screen_summary, screen_icon) = match active_screen.as_str() {
            "MIXER" => (
                "MIXER",
                "Balance tracks, routing and monitor levels",
                "mixer",
            ),
            "MIDI" => (
                "MIDI EDITOR",
                "Shape notes, rhythm and performance",
                "piano",
            ),
            "AUDIO" => (
                "AUDIO EDITOR",
                "Inspect waveforms, edit clips and browse sounds",
                "waveform",
            ),
            "PLUGINS" => (
                "INSTRUMENTS & EFFECTS",
                "Build the sound at the source",
                "effects",
            ),
            "MASTER" => (
                "MASTER & MONITORING",
                "Check loudness, peaks and listening paths",
                "meter",
            ),
            "PROJECT" => (
                "SESSION",
                "Manage tempo, media, exports and system state",
                "project",
            ),
            _ => (
                "ARRANGEMENT",
                "Compose and edit the complete timeline",
                "arrangement",
            ),
        };
        let nav_width = if vertical_rail {
            0
        } else if compact_header {
            160
        } else {
            (viewport_width * 26 / 100).clamp(344, 416)
        };
        let output_width = if compact_header {
            112
        } else {
            (viewport_width * 16 / 100).clamp(158, 234)
        };
        // Reserve the transport accessories strip (250px) plus the
        // 16px horizontal padding and four 8px gaps explicitly: the
        // old 112px reserve left the 230px output meter 130px past
        // the right edge at 1440px (the master knob was clipped).
        let transport_width = viewport_width
            .saturating_sub(nav_width + output_width + 250 + 16 + 32)
            .min(680);
        let (transport, transport_accessories) = self.transport_view(transport_width);
        let transport_surface = View::Svg {
            source: include_str!("../../../resources/transport/transport_surface.svg").to_owned(),
            width: transport_width,
            height: 56,
            fit: ame_ui::view::ImageFit::Fill,
            primary: None,
            secondary: None,
        }
        .frame(Some(transport_width), Some(56));
        let transport_content = View::Padding {
            insets: ame_ui::view::EdgeInsets {
                top: 3,
                right: 10,
                bottom: 3,
                left: 10,
            },
            child: Box::new(transport),
        };
        let transport_frame = View::ZStack(vec![transport_surface, transport_content])
            .frame(Some(transport_width), Some(56));
        let workspace_frame = frosted_frame(
            vec![View::Stack {
                axis: ame_ui::view::StackAxis::Horizontal,
                spacing: 4,
                children: tabs,
            }],
            "#121828EE",
            "#3B4A6B",
            14.0,
            0,
            0,
            14,
        )
        .frame(Some(nav_width), Some(40));
        let master_page = self.workspace_screen.clone();
        let master_button = ButtonView::new("MASTER")
            .content(View::Svg {
                source: include_str!("../../../resources/icons/master_knob.svg").to_owned(),
                width: 42,
                height: 42,
                fit: ame_ui::view::ImageFit::Contain,
                primary: None,
                secondary: None,
            })
            .tooltip("Open master and monitoring")
            .secondary()
            .on_press(move |_| master_page.set("MASTER".to_owned()));
        let output_meter = View::Stack {
            axis: ame_ui::view::StackAxis::Horizontal,
            spacing: 5,
            children: vec![
                stereo_output_meter(
                    output_width.saturating_sub(47),
                    self.true_peak_l.get(),
                    self.true_peak_r.get(),
                ),
                View::from(master_button).frame(Some(42), Some(42)),
            ],
        }
        .frame(Some(output_width), Some(44));
        let mut top_children = Vec::new();
        if !vertical_rail {
            top_children.push(workspace_frame);
        }
        top_children.extend([
            transport_frame,
            transport_accessories,
            View::Spacer,
            output_meter,
        ]);
        let top_controls = View::Stack {
            axis: ame_ui::view::StackAxis::Horizontal,
            spacing: 8,
            children: top_children,
        }
        .padding_insets(ame_ui::view::EdgeInsets {
            top: 0,
            right: 8,
            bottom: 0,
            left: 8,
        })
        .frame(None, Some(58));
        let project_frame =
            frosted_frame(vec![project_bar], "#111726EE", "#344464", 14.0, 2, 8, 18)
                .frame(None, Some(40));
        let mut shell_views = vec![
            project_frame,
            View::Spacer.frame(None, Some(7)),
            top_controls,
        ];
        let notice_visible = transport_feedback.is_some();
        let feedback = self.transport_feedback.clone();
        let dismiss = ButtonView::new("Dismiss")
            .action_id("transport.feedback.dismiss")
            .small()
            .ghost()
            .disabled(
                !notice_visible || self.recording_active.get() || self.recording_processing.get(),
            )
            .on_press(move |_| feedback.set(None));
        let notice = View::HStack(vec![
            icons::sized_icon("waveform", 16),
            View::Caption(transport_feedback.unwrap_or_default()).font_size(12),
            View::Spacer,
            View::from(dismiss)
                .opacity(
                    if self.recording_active.get() || self.recording_processing.get() {
                        0.0
                    } else {
                        1.0
                    },
                )
                .into(),
        ]);
        // Keep the same layout nodes while recording feedback changes;
        // animate the notice strip in/out so status feedback feels alive
        // instead of snapping on and off.
        let notice_card = frosted_frame(vec![notice], "#2B2236F5", "#594866", 8.0, 0, 12, 8)
            .frame(None, Some(notice_height));
        shell_views.push(View::Opacity {
            opacity: if notice_visible { 1.0 } else { 0.0 },
            animation: Some(ame_ui::view::AnimationSpec::new(
                160,
                ame_ui::view::Easing::EaseOutCubic,
            )),
            child: Box::new(notice_card),
        });
        let page_heading = View::Card(vec![View::HStack(vec![
            icon(screen_icon),
            // Title and summary on one baseline row: the stacked layout spent
            // a second row on a summary nobody re-reads and left the card
            // mostly dead space.
            View::Text(screen_title.to_owned())
                .font_size(20)
                .weight(ame_ui::view::TextWeight::Bold),
            View::Caption(screen_summary.to_owned())
                .font_size(12)
                .grow(1),
            View::Caption(format!(
                "{} TRACK{}",
                self.tracks.get().len(),
                if self.tracks.get().len() == 1 {
                    ""
                } else {
                    "S"
                }
            )),
        ])]);
        let mut page_views = vec![page_heading];

        // Add-track footer: a kind cycler plus the add button cover every
        // engine track type (audio/MIDI/instrument/vocal/bus/aux/video)
        // within the narrow header column. kind: 0 Audio, 1 MIDI,
        // 2 Instrument, 3 Vocal, 4 Bus, 5 Aux, 6 Video.
        const ADD_TRACK_KINDS: [(&str, &str); 7] = [
            ("AUDIO", "AUDIO TRACK ADDED"),
            ("MIDI", "MIDI TRACK ADDED"),
            ("INST", "INSTRUMENT TRACK ADDED"),
            ("VOCAL", "VOCAL TRACK ADDED"),
            ("BUS", "BUS TRACK ADDED"),
            ("AUX", "AUX TRACK ADDED"),
            ("VIDEO", "VIDEO TRACK ADDED"),
        ];
        let add_kind_state = self.add_track_kind.clone();
        let add_kind_locked = self.arrange_locked.clone();
        let add_kind_index = (self.add_track_kind.get() as usize).min(6);
        const ADD_TRACK_ICONS: [&str; 7] =
            ["audio", "midi", "piano", "vocal", "link", "send", "video"];
        let add_kind_button =
            ButtonView::new(format!("KIND:{}", ADD_TRACK_KINDS[add_kind_index].0))
                .content(ame_kit::button_glyph(icons::centered_button_icon(
                    ADD_TRACK_ICONS[add_kind_index],
                    28,
                    23,
                )))
                .small()
                .ghost()
                .disabled(add_kind_locked.get())
                .tooltip(format!(
                    "Add-track kind: {} (click to cycle)",
                    ADD_TRACK_KINDS[add_kind_index].0
                ))
                .action_id("arrange.add_track_kind")
                .on_press(move |_| {
                    if add_kind_locked.get() {
                        return;
                    }
                    add_kind_state.set((add_kind_state.get() + 1) % 7);
                });
        let add_track = {
            let core = self.core.clone();
            let tracks = self.tracks.clone();
            let selection = self.piano_track.clone();
            let clip = self.selected_clip.clone();
            let status = self.status.clone();
            let locked = self.arrange_locked.clone();
            let kind_state = self.add_track_kind.clone();
            ButtonView::new("Add track")
                .content(ame_kit::button_glyph(icons::centered_button_icon("add", 28, 23)))
                .small()
                .ghost()
                .disabled(locked.get())
                .tooltip("Add a track of the cycled kind")
                .action_id("arrange.add_track")
                .on_press(move |_| {
                    if locked.get() {
                        return;
                    }
                    let Some(core) = &core else { return };
                    let kind = kind_state.get().min(6) as usize;
                    let track_id = match kind {
                        1 => core.add_midi_track(),
                        2 => core.add_instrument_track(),
                        3 => core.add_vocal_track(),
                        4 => core.add_bus_track(),
                        5 => core.add_aux_track(),
                        6 => core.add_video_track(),
                        _ => core.add_audio_track(),
                    };
                    if track_id == 0 {
                        status.set("TRACK COULD NOT BE ADDED".to_owned());
                        return;
                    }
                    tracks.set(HirariAmeApp::read_arrange_tracks(core));
                    selection.set(track_id);
                    clip.set(None);
                    status.set(ADD_TRACK_KINDS[kind].1.to_owned());
                })
        };
        let duplicate_track = {
            let core = self.core.clone();
            let tracks = self.tracks.clone();
            let selection = self.piano_track.clone();
            let clip = self.selected_clip.clone();
            let status = self.status.clone();
            let locked = self.arrange_locked.clone();
            ButtonView::new("Duplicate track")
                .content(ame_kit::button_glyph(icons::centered_button_icon("duplicate", 28, 23)))
                .small()
                .ghost()
                .disabled(locked.get())
                .tooltip("Duplicate selected track")
                .action_id("arrange.duplicate_track")
                .on_press(move |_| {
                    if locked.get() {
                        return;
                    }
                    let Some(core) = &core else { return };
                    let source = selection.get();
                    if source == 0 {
                        status.set("NO TRACK SELECTED".to_owned());
                        return;
                    }
                    let new_id = core.duplicate_track(source);
                    if new_id == 0 {
                        status.set("TRACK COULD NOT BE DUPLICATED".to_owned());
                        return;
                    }
                    tracks.set(HirariAmeApp::read_arrange_tracks(core));
                    selection.set(new_id);
                    clip.set(None);
                    status.set("TRACK DUPLICATED".to_owned());
                })
        };
        let measured = self.arrange_header_width.get();
        let add_track_header_width = if measured > 0 {
            measured
        } else {
            let (_, center, _) = self.arrange_desk_widths();
            arrange_canvas_geometry(center.saturating_sub(8) as f32, 0.0, 1.0, 0, 1.0, 0.0)
                .header_width as u32
        };
        let add_track_footer = View::HStack(vec![
            View::Stack {
                axis: ame_ui::view::StackAxis::Horizontal,
                spacing: 3,
                children: vec![
                    View::Spacer,
                    add_kind_button.into(),
                    add_track.into(),
                    duplicate_track.into(),
                    View::Spacer,
                ],
            }
            .frame(Some(add_track_header_width), Some(28)),
            View::Spacer,
        ])
        .frame(None, Some(28));
        let lane_view_height = upper_height.saturating_sub(116).max(100);
        let lane_count = self.tracks.with(|tracks| {
            tracks
                .iter()
                .filter(|track| !matches!(track.kind.trim(), "Bus" | "Aux"))
                .count()
        }) as u32;
        let lane_content_height = (32 + lane_count * 24).clamp(lane_view_height, 32_768);
        self.arrange_canvas_scrolls = lane_content_height > lane_view_height;
        let canvas = View::canvas("arrange").frame(None, Some(lane_content_height));
        let arrange_lanes = if self.arrange_canvas_scrolls {
            View::ScrollView {
                height: lane_view_height,
                follow_bottom: false,
                scroll_to: None,
                children: vec![canvas],
            }
            .scrollbar(ame_ui::view::ScrollbarVisibility::Never)
        } else {
            canvas
        };
        let arrange_workspace = View::Stack {
            axis: ame_ui::view::StackAxis::Vertical,
            spacing: 2,
            children: vec![arrange_timeline, arrange_lanes, add_track_footer],
        };
        let waveform_has_audio_clip =
            self.selected_clip.get().is_some_and(|(track_id, clip_id)| {
                self.tracks.with(|tracks| {
                    tracks
                        .iter()
                        .find(|track| track.id == track_id)
                        .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
                        .is_some_and(|clip| !clip.midi && clip.id > 0)
                })
            });
        let waveform_view = if waveform_has_audio_clip {
            View::canvas("waveform").frame(None, Some(132))
        } else {
            View::ZStack(vec![
                View::canvas("waveform").frame(None, Some(132)),
                View::Center(vec![View::VStack(vec![
                    icons::sized_icon("waveform", 22),
                    View::Caption("No audio clip selected".to_owned()).font_size(12),
                    View::Caption(
                        "Pick a clip in Arrange to inspect its waveform and edit it here."
                            .to_owned(),
                    )
                    .font_size(11),
                ])]),
            ])
        };
        let waveform_card = View::Card(vec![View::VStack(vec![
            View::HStack(vec![
                icon("waveform"),
                View::Text("AUDIO WAVEFORM".to_owned()),
            ]),
            waveform_view,
        ])]);
    include!("describe_piano_window_header.rs")
    }

}
