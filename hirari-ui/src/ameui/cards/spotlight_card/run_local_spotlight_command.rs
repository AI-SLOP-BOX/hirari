

/// Executes a locally dispatched spotlight command. Save, New and
/// RenderMaster never reach here from their buttons (they are
/// ActionOnly and dispatch centrally); their arms stay empty for
/// exhaustiveness, as before.
fn run_local_spotlight_command(deps: &SpotlightDeps, command: SpotlightCommand) {
    let Some(core) = &deps.core else { return };
    if let Some(key) = spotlight_special_key(command) {
        push_spotlight_recent(&deps.spotlight_recent, key);
    }
    match command {
        SpotlightCommand::TogglePlay => {
            deps.transport_commands
                .borrow_mut()
                .push(TransportCommand::TogglePlay);
        }
        SpotlightCommand::ToggleLoop => {
            // Transport-bar pattern: `set_loop` is
            // void (and refuses during a recording
            // preview), so re-read the engine truth
            // after the set and only move the local
            // mirror on a match.
            let target = !deps.loop_enabled.get();
            let accepted = {
                core.set_loop(target);
                core.is_loop_enabled() == target
            };
            let report = deps.transport_feedback.clone();
            if engine_checked(accepted, "Toggle loop", move |msg| {
                report.set(Some(msg));
            }) {
                deps.loop_enabled.set(target);
            }
        }
        SpotlightCommand::ToggleMetronome => {
            // Same re-read-verify as transport:
            // `set_metronome_enabled` is void, so
            // only move the mirror when the engine
            // readback matches the target.
            let target = !deps.metronome_enabled.get();
            let accepted = {
                core.set_metronome_enabled(target);
                core.is_metronome_enabled() == target
            };
            let report = deps.transport_feedback.clone();
            if engine_checked(accepted, "Toggle metronome", move |msg| {
                report.set(Some(msg));
            }) {
                deps.metronome_enabled.set(target);
            }
        }
        // Intentionally empty here: these dispatch
        // centrally via the "spotlight.save project"
        // / "spotlight.new project" action aliases in
        // `view.rs`, which the framework fires
        // alongside this press.
        SpotlightCommand::Save | SpotlightCommand::New => {}
        SpotlightCommand::SnapCycle => {
            const DIVISIONS: [u32; 5] = [1, 2, 4, 8, 16];
            let current = deps.arrange_snap_division.get() as u32;
            let next = DIVISIONS
                .iter()
                .find(|division| **division > current)
                .copied()
                .unwrap_or(DIVISIONS[0]);
            deps.arrange_snap_division.set(next as f32);
        }
        SpotlightCommand::ZoomIn => {
            deps.arrange_zoom
                .set((deps.arrange_zoom.get() * 1.25).min(ARRANGE_ZOOM_MAX));
        }
        SpotlightCommand::ZoomOut => {
            deps.arrange_zoom
                .set((deps.arrange_zoom.get() / 1.25).max(ARRANGE_ZOOM_MIN));
        }
        SpotlightCommand::Fit => {
            deps.arrange_zoom.set(1.0);
        }
        // Intentionally empty here: this dispatches
        // centrally via the "spotlight.render master"
        // action alias in `view.rs`, which the
        // framework fires alongside this press.
        SpotlightCommand::RenderMaster => {}
        SpotlightCommand::ExportMidi => {
            // Same wired flow as the export card's
            // MIDI button: defer while a save dialog
            // is already open or a MIDI dialog is
            // pending, otherwise launch into the
            // shared pending slot the poll drains.
            // A busy deferral reports on the feedback
            // line (the loop/metronome failure channel
            // above) instead of dead-clicking quietly.
            if deps.save_dialog_open.get() || dialog_slot_pending(&deps.pending_midi) {
                deps.transport_feedback
                    .set(Some("EXPORT MIDI: ANOTHER FILE DIALOG IS OPEN".to_owned()));
                return;
            }
            let dialog = ame_ui::platform::NativeFileDialog::new()
                .set_file_name("project.mid")
                .add_filter("MIDI file", &["mid", "midi"]);
            store_dialog_handle(&deps.pending_midi, dialog.save_file_handle());
        }
        SpotlightCommand::LockToggle => {
            deps.arrange_locked.set(!deps.arrange_locked.get());
            deps.dirty_layout
                .set(deps.dirty_layout.get().wrapping_add(1));
        }
        SpotlightCommand::Undo => {
            let _ = core.undo();
        }
    }
}

impl HirariAmeApp {
    fn spotlight_deps(&self) -> SpotlightDeps {
        SpotlightDeps {
            core: self.core.clone(),
            transport_commands: self.transport_commands.clone(),
            loop_enabled: self.loop_enabled.clone(),
            metronome_enabled: self.metronome_enabled.clone(),
            transport_feedback: self.transport_feedback.clone(),
            arrange_snap_division: self.arrange_snap_division.clone(),
            arrange_zoom: self.arrange_zoom.clone(),
            arrange_locked: self.arrange_locked.clone(),
            dirty_layout: self.dirty_layout.clone(),
            pending_midi: self.pending_midi.clone(),
            save_dialog_open: self.save_dialog_open.clone(),
            spotlight_recent: self.spotlight_recent.clone(),
        }
    }

    /// Records a palette special dispatched through the central
    /// action aliases (Save/New/RenderMaster) as a recent entry.
    pub(in crate::ameui) fn note_spotlight_special_recent(&self, command: SpotlightCommand) {
        if let Some(key) = spotlight_special_key(command) {
            push_spotlight_recent(&self.spotlight_recent, key);
        }
    }

    /// The State<bool> that opens one omnibox tool panel.
    fn spotlight_tool_state(&self, tool: SpotlightTool) -> ame_ui::app::State<bool> {
        match tool {
            SpotlightTool::Chords => self.show_chords.clone(),
            SpotlightTool::StepSeq => self.show_step_seq.clone(),
            SpotlightTool::MidiLearn => self.show_midi.clone(),
            SpotlightTool::Notation => self.show_notation.clone(),
            SpotlightTool::Mpe => self.show_mpe.clone(),
            SpotlightTool::NoteExpr => self.show_note_expr.clone(),
            SpotlightTool::Modifiers => self.show_midi_modifiers.clone(),
            SpotlightTool::ChordPads => self.show_chord_pads.clone(),
            SpotlightTool::Arpeggiator => self.show_arpeggiator.clone(),
            SpotlightTool::Sampler => self.show_sampler.clone(),
            SpotlightTool::Sends => self.show_sends.clone(),
            SpotlightTool::ControlRoom => self.show_control_room.clone(),
            SpotlightTool::Vca => self.show_vca.clone(),
            SpotlightTool::Snapshots => self.show_snapshots.clone(),
            SpotlightTool::NativeMixerControls => self.show_native_mixer_controls.clone(),
            SpotlightTool::Diagnostics => self.show_diagnostics.clone(),
            SpotlightTool::MoufuHub => self.show_moufu.clone(),
            SpotlightTool::Video => self.show_video.clone(),
        }
    }

    pub(in crate::ameui) fn open_spotlight_tool(&mut self, tool: SpotlightTool) {
        self.workspace_screen.set(tool.workspace().to_owned());
        self.select_midi_track_for_midi_workspace();
        // Context-sensitive panel switch: jumping to a tool from the
        // omnibox opens that panel alone and closes the other tool
        // cards instead of stacking every previously opened panel.
        for state in [
            self.show_chords.clone(),
            self.show_step_seq.clone(),
            self.show_midi.clone(),
            self.show_notation.clone(),
            self.show_mpe.clone(),
            self.show_note_expr.clone(),
            self.show_midi_modifiers.clone(),
            self.show_chord_pads.clone(),
            self.show_arpeggiator.clone(),
            self.show_sampler.clone(),
            self.show_sends.clone(),
            self.show_control_room.clone(),
            self.show_vca.clone(),
            self.show_snapshots.clone(),
            self.show_native_mixer_controls.clone(),
            self.show_diagnostics.clone(),
            self.show_moufu.clone(),
            self.show_video.clone(),
        ] {
            state.set(false);
        }
        self.spotlight_tool_state(tool).set(true);
        self.show_spotlight.set(false);
        self.spotlight_query.set(String::new());
        self.status.set(format!("{} PANEL OPEN", tool.label()));
    }

    pub(in crate::ameui) fn go_to_spotlight_track(&mut self, track_id: u32) {
        let name = self.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|track| track.id == track_id)
                .map(|track| track.name.clone())
        });
        if name.is_none() {
            return;
        }
        self.piano_track.set(track_id);
        self.selected_clip.set(None);
        self.selected_clips.set(Vec::new());
        self.workspace_screen.set("ARRANGE".to_owned());
        self.show_spotlight.set(false);
        self.spotlight_query.set(String::new());
        if let Some(name) = name {
            self.status.set(format!("TRACK {name} SELECTED"));
        }
    }

    pub(in crate::ameui) fn go_to_spotlight_clip(&mut self, track_id: u32, clip_id: i32) {
        let found = self.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|track| track.id == track_id)
                .and_then(|track| {
                    track
                        .clips
                        .iter()
                        .find(|clip| clip.id == clip_id)
                        .map(|clip| (clip.name.clone(), clip.start_beat))
                })
        });
        let Some((name, start)) = found else { return };
        self.piano_track.set(track_id);
        self.selected_clip.set(Some((track_id, clip_id)));
        self.selected_clips.set(vec![(track_id, clip_id)]);
        self.playhead_beats.set(f64::from(start));
        if let Some(core) = &self.core {
            core.set_playhead(core.beats_to_samples(f64::from(start)));
        }
        self.workspace_screen.set("ARRANGE".to_owned());
        self.show_spotlight.set(false);
        self.spotlight_query.set(String::new());
        self.status.set(format!("CLIP {name} AT BEAT {start:.2}"));
    }

    pub(in crate::ameui) fn go_to_spotlight_marker(&mut self, marker_id: u32) {
        let found = self.markers.with(|markers| {
            markers
                .iter()
                .find(|marker| marker.id == marker_id)
                .map(|marker| (marker.label.clone(), marker.beat))
        });
        let Some((label, beat)) = found else { return };
        self.playhead_beats.set(beat);
        if let Some(core) = &self.core {
            core.set_playhead(core.beats_to_samples(beat));
        }
        self.workspace_screen.set("ARRANGE".to_owned());
        self.show_spotlight.set(false);
        self.spotlight_query.set(String::new());
        self.status.set(format!("MARKER {label} AT BEAT {beat:.2}"));
    }

    pub(in crate::ameui) fn go_to_spotlight_screen(&mut self, screen: &str) {
        self.workspace_screen.set(screen.to_owned());
        self.show_spotlight.set(false);
        self.spotlight_query.set(String::new());
        self.status.set(format!("WORKSPACE {screen}"));
    }

    /// Palette Enter: runs the first painted entry matching the
    /// submitted query and closes the palette, in the same order the
    /// buttons paint (recent on an empty query, then specials, then
    /// menu entries). Save/New/RenderMaster take the same central
    /// dispatch their buttons use; other specials run locally; a menu
    /// entry forwards its action id into the central dispatch its
    /// button relies on. No match keeps the palette open and reports
    /// through the transport feedback.
    pub(in crate::ameui) fn run_first_spotlight_match(&mut self, query: &str) {
        // Menu entries in the same collection order the palette
        // paints them below the specials, so Enter's first match is
        // the first matching painted button.
        let snapshot = self.menu_snapshot();
        let mut section_entries: Vec<SpotlightMenuEntry> = Vec::new();
        for (section, items) in Self::build_menu_table(&snapshot) {
            collect_menu_section_items(&section, &items, &mut section_entries);
        }
        let mut menu_entries: Vec<(String, String, bool, bool)> = Vec::new();
        for entry in &section_entries {
            menu_entries.push((
                entry.label.clone(),
                entry.action_id.clone(),
                entry.disabled,
                entry.checked,
            ));
        }
        let tracks = self.tracks.get();
        let markers = self.markers.get();
        let recent_match = if query.trim().is_empty() {
            self.spotlight_recent
                .get()
                .iter()
                .find_map(|key| resolve_spotlight_recent(key, &section_entries))
        } else {
            None
        };
        let Some(command) = recent_match
            .or_else(|| spotlight_search_target(query, &menu_entries, &tracks, &markers))
        else {
            self.transport_feedback
                .set(Some("SPOTLIGHT: NO MATCHING COMMAND".to_owned()));
            return;
        };
        match &command {
            SpotlightEnterMatch::Special(special) => {
                if let Some(key) = spotlight_special_key(*special) {
                    push_spotlight_recent(&self.spotlight_recent, key);
                }
            }
            SpotlightEnterMatch::MenuAction(action_id) => {
                push_spotlight_recent(&self.spotlight_recent, spotlight_menu_key(action_id));
            }
            SpotlightEnterMatch::Track(_)
            | SpotlightEnterMatch::Clip(..)
            | SpotlightEnterMatch::Marker(_)
            | SpotlightEnterMatch::Screen(_)
            | SpotlightEnterMatch::Tool(_) => {}
        }
        self.show_spotlight.set(false);
        self.spotlight_query.set(String::new());
        self.run_spotlight_enter_match(command);
    }

    /// Quick command palette as an Arc-style modal launcher: a
    /// frosted, pointer-lit panel over a dimmed scrim with the query
    /// field pinned on top, a scrollable grouped result list
    /// (RECENT, QUICK ACTIONS, then each menu section) with shortcut
    /// hints and the top Enter target highlighted, and an empty state
    /// when nothing matches.
    /// Every palette entry as an AmeUI command: quick actions, project
    /// tracks/clips/markers, tools, workspaces and the menu table. The
    /// framework palette supplies keyboard Up/Down selection, Enter/Escape,
    /// ranking, categories and hints; ids are stable keys the host resolves
    /// back into the matching action. Recent keys are moved to the front so
    /// an empty-query Enter repeats the last chosen command.
    fn spotlight_command_entries(&self) -> Vec<ame_ui::view::CommandEntry> {
        use ame_ui::view::CommandEntry;
        let mut entries: Vec<CommandEntry> = Vec::new();
        for (index, (label, command)) in SPOTLIGHT_COMMANDS.into_iter().enumerate() {
            let (title, suffix) = split_spotlight_label(label);
            let mut entry =
                CommandEntry::new(format!("special:{index}"), title).with_category("Quick Actions");
            let shortcut = spotlight_special_shortcut(command);
            let keywords = spotlight_special_keywords(command);
            if let Some(hint) = join_hint_parts(&[suffix.as_deref(), shortcut, keywords]) {
                entry = entry.with_hint(hint);
            }
            entries.push(entry);
        }
        let tracks = self.tracks.get();
        for track in &tracks {
            if !track.name.trim().is_empty() {
                entries.push(
                    CommandEntry::new(format!("track:{}", track.id), track.name.clone())
                        .with_hint(format!("TRACK · {}", track.kind.to_uppercase()))
                        .with_category("Tracks"),
                );
            }
        }
        for track in &tracks {
            for clip in &track.clips {
                if !clip.name.trim().is_empty() {
                    entries.push(
                        CommandEntry::new(
                            format!("clip:{}:{}", track.id, clip.id),
                            clip.name.clone(),
                        )
                        .with_hint(format!("CLIP · {} @ {:.2}", track.name, clip.start_beat))
                        .with_category("Clips"),
                    );
                }
            }
        }
        for marker in &self.markers.get() {
            if !marker.label.trim().is_empty() {
                entries.push(
                    CommandEntry::new(format!("marker:{}", marker.id), marker.label.clone())
                        .with_hint(format!("MARKER · BEAT {:.2}", marker.beat))
                        .with_category("Markers"),
                );
            }
        }
        for tool in SPOTLIGHT_TOOLS {
            entries.push(
                CommandEntry::new(
                    format!("tool:{}", tool.label().to_lowercase()),
                    spotlight_tool_title(tool),
                )
                .with_hint(format!(
                    "{} · {}",
                    tool.workspace(),
                    spotlight_tool_keywords(tool)
                ))
                .with_category("Tools"),
            );
        }
        for (screen, label, _glyph, _summary) in SPOTLIGHT_SCREENS {
            entries.push(
                CommandEntry::new(format!("screen:{screen}"), label)
                    .with_hint("WORKSPACE")
                    .with_category("Go To"),
            );
        }
        let snapshot = self.menu_snapshot();
        let mut menu_entries: Vec<SpotlightMenuEntry> = Vec::new();
        for (section, items) in Self::build_menu_table(&snapshot) {
            collect_menu_section_items(&section, &items, &mut menu_entries);
        }
        for entry in menu_entries {
            if SPOTLIGHT_COVERED_MENU_IDS.contains(&entry.action_id.as_str()) {
                continue;
            }
            let (title, suffix) = split_spotlight_label(&entry.label);
            let mut command = CommandEntry::new(format!("menu:{}", entry.action_id), title)
                .with_category(entry.section);
            let shortcut = spotlight_shortcut_for(&entry.action_id);
            let keywords = spotlight_menu_keywords(&entry.action_id);
            if let Some(hint) = join_hint_parts(&[suffix.as_deref(), shortcut, keywords]) {
                command = command.with_hint(hint);
            }
            if entry.disabled {
                command = command.with_disabled(true);
            }
            entries.push(command);
        }
        entries.retain(|entry| {
            !entry.id.trim().is_empty()
                && !entry.label.trim().is_empty()
                && entry
                    .hint
                    .as_ref()
                    .is_none_or(|hint| !hint.trim().is_empty())
        });
        let mut seen = std::collections::HashSet::new();
        entries.retain(|entry| seen.insert(entry.id.clone()));
        let recent = self.spotlight_recent.get();
        entries.sort_by_key(|entry| {
            recent
                .iter()
                .position(|key| key == &entry.id)
                .unwrap_or(usize::MAX)
        });
        entries
    }

    fn run_spotlight_enter_match(&mut self, command: SpotlightEnterMatch) {
        match command {
            SpotlightEnterMatch::Special(SpotlightCommand::Save) => self.request_project_save(),
            SpotlightEnterMatch::Special(SpotlightCommand::New) => {
                self.request_project_transition(ProjectTransition::New)
            }
            SpotlightEnterMatch::Special(SpotlightCommand::RenderMaster) => {
                self.choose_audio_export(AudioExportKind::Mix)
            }
            SpotlightEnterMatch::Special(other) => {
                let deps = self.spotlight_deps();
                run_local_spotlight_command(&deps, other);
            }
            SpotlightEnterMatch::MenuAction(action_id) => {
                <HirariAmeApp as ame_ui::app::App>::on_event(
                    self,
                    &ame_ui::event::AmeEvent::ActionInvoked {
                        target: ame_ui::view::ViewId(0),
                        action_id,
                        value: None,
                    },
                );
            }
            SpotlightEnterMatch::Track(id) => self.go_to_spotlight_track(id),
            SpotlightEnterMatch::Clip(track, clip) => self.go_to_spotlight_clip(track, clip),
            SpotlightEnterMatch::Marker(id) => self.go_to_spotlight_marker(id),
            SpotlightEnterMatch::Screen(screen) => self.go_to_spotlight_screen(&screen),
            SpotlightEnterMatch::Tool(tool) => self.open_spotlight_tool(tool),
        }
    }

    pub(in crate::ameui) fn run_spotlight_selection_key(&mut self, key: &str) {
        push_spotlight_recent(&self.spotlight_recent, key.to_owned());
        let snapshot = self.menu_snapshot();
        let mut menu_entries: Vec<SpotlightMenuEntry> = Vec::new();
        for (section, items) in Self::build_menu_table(&snapshot) {
            collect_menu_section_items(&section, &items, &mut menu_entries);
        }
        let target = if let Some(index) = key.strip_prefix("special:") {
            index
                .parse::<usize>()
                .ok()
                .and_then(|index| SPOTLIGHT_COMMANDS.get(index))
                .map(|(_, command)| SpotlightEnterMatch::Special(*command))
        } else if let Some(id) = key.strip_prefix("track:") {
            id.parse::<u32>().ok().map(SpotlightEnterMatch::Track)
        } else if let Some(rest) = key.strip_prefix("clip:") {
            rest.split_once(':').and_then(|(track, clip)| {
                Some(SpotlightEnterMatch::Clip(
                    track.parse().ok()?,
                    clip.parse().ok()?,
                ))
            })
        } else if let Some(id) = key.strip_prefix("marker:") {
            id.parse::<u32>().ok().map(SpotlightEnterMatch::Marker)
        } else if let Some(label) = key.strip_prefix("tool:") {
            SPOTLIGHT_TOOLS
                .into_iter()
                .find(|tool| tool.label().to_lowercase() == label)
                .map(SpotlightEnterMatch::Tool)
        } else if let Some(screen) = key.strip_prefix("screen:") {
            SPOTLIGHT_SCREENS
                .iter()
                .any(|(code, ..)| *code == screen)
                .then(|| SpotlightEnterMatch::Screen(screen.to_owned()))
        } else if let Some(action_id) = key.strip_prefix("menu:") {
            (menu_entries.iter().any(|entry| {
                entry.action_id == action_id
                    && !entry.disabled
                    && !SPOTLIGHT_COVERED_MENU_IDS.contains(&entry.action_id.as_str())
            }))
            .then(|| SpotlightEnterMatch::MenuAction(action_id.to_owned()))
        } else {
            None
        };
        self.show_spotlight.set(false);
        self.spotlight_query.set(String::new());
        match target {
            Some(target) => self.run_spotlight_enter_match(target),
            None => self
                .transport_feedback
                .set(Some("SPOTLIGHT: NO MATCHING COMMAND".to_owned())),
        }
    }

    /// The palette is AmeUI's keyboard-first CommandPaletteView: Up/Down
    /// moves the highlighted command and Enter chooses it. The source list
    /// carries every command, track, clip, marker, tool, workspace and
    /// menu-table entry, with category and shortcut hints.
    pub(crate) fn spotlight_card_view(&self) -> View {
        let palette_width = self
            .viewport_width
            .get()
            .saturating_sub(120)
            .clamp(520, 900);
        let entries = self.spotlight_command_entries();
        let query_state = self.spotlight_query.clone();
        let query_reset = self.spotlight_query.clone();
        let pending = self.spotlight_pending.clone();
        let show_state = self.show_spotlight.clone();
        let generation = self.spotlight_generation.clone();
        let palette = ame_ui::view::CommandPaletteView::new(entries)
            .placeholder("Search tracks, clips, tools, commands...")
            .autofocus(true)
            .on_query(move |query| query_state.set(query))
            .on_change(move |key| {
                let mut list = pending.get();
                list.push(key);
                pending.set(list);
                show_state.set(false);
                query_reset.set(String::new());
                generation.set(generation.get().wrapping_add(1));
            });
        let generation_key = self.spotlight_generation.get();
        let palette = View::keyed_zstack(vec![(
            ame_ui::view::StableKey::from(format!("spotlight.palette.{generation_key}")),
            View::from(palette).frame(Some(palette_width.saturating_sub(40)), Some(440)),
        )]);
        let header = View::HStack(vec![
            icons::sized_icon("command", 18),
            View::Text("HIRARI COMMAND".to_owned())
                .font_size(15)
                .weight(ame_ui::view::TextWeight::Bold),
            View::Spacer,
            View::Caption("TYPE · ↑↓ · ENTER · ESC".to_owned()),
        ]);
        crate::ameui::view::frosted_frame(
            vec![header, palette],
            "#161322F5",
            "#5C517A",
            16.0,
            16,
            10,
            20,
        )
        .frame(Some(palette_width), None)
        .pointer_lighting(true)
    }

    pub(in crate::ameui) fn with_spotlight_overlay(&self, base: View) -> View {
        if !self.show_spotlight.get() || self.focus_mode.get() {
            return base;
        }
        let palette = self.spotlight_card_view();
        View::Overlay {
            base: Box::new(base),
            foreground: Box::new(View::Center(vec![palette])),
            dismiss_action_id: Some("spotlight.dismiss".to_owned()),
        }
    }
}

/// Flatten a menu table (recursing into submenus) into leaf entries of
/// (label, action_id, disabled, checked), skipping separators. Pure so
/// the palette's menu coverage can be pinned without a harness.
fn collect_menu_action_items(
    items: &[ame_ui::view::ContextMenuItem],
    out: &mut Vec<(String, String, bool, bool)>,
) {
    for item in items {
        if item.separator {
            continue;
        }
        if !item.submenu.is_empty() {
            collect_menu_action_items(&item.submenu, out);
            continue;
        }
        if item.action_id.is_empty() {
            continue;
        }
        out.push((
            item.label.clone(),
            item.action_id.clone(),
            item.disabled,
            item.checked,
        ));
    }
}

/// Same walk as `collect_menu_action_items`, keeping the top-level menu
/// section each leaf belongs to for the palette's grouped results.
fn collect_menu_section_items(
    section: &str,
    items: &[ame_ui::view::ContextMenuItem],
    out: &mut Vec<SpotlightMenuEntry>,
) {
    for item in items {
        if item.separator {
            continue;
        }
        if !item.submenu.is_empty() {
            collect_menu_section_items(section, &item.submenu, out);
            continue;
        }
        if item.action_id.is_empty() {
            continue;
        }
        out.push(SpotlightMenuEntry {
            section: section.to_owned(),
            label: item.label.clone(),
            action_id: item.action_id.clone(),
            disabled: item.disabled,
            checked: item.checked,
        });
    }
}
