

impl HirariAmeApp {


    /// Launches the open-project dialog. The project-bar Open button used
    /// to do this in an `on_press` closure; it now carries only its
    /// `project.open` action id so the button, the File menu, and the
    /// native menu all funnel through the one `on_event` arm (the
    /// framework fires both paths for a button carrying both, which
    /// would double-launch the dialog). A launch behind the open save
    /// dialog reports the conflict on the transport feedback line (the
    /// Save As / export / video cards' dialog-busy reports' style)
    /// instead of dead-clicking quietly.
    pub(in crate::ameui) fn open_project_dialog(&self) {
        if self.save_dialog_open.get() {
            self.set_transport_feedback("OPEN PROJECT: ANOTHER FILE DIALOG IS OPEN".to_owned());
            return;
        }
        let dialog =
            ame_ui::platform::NativeFileDialog::new().add_filter("Hirari project", &["hirari"]);
        let dialog = match self.project_path.borrow().as_deref() {
            Some(path) => dialog.set_directory(
                std::path::Path::new(path)
                    .parent()
                    .map(|parent| parent.to_path_buf())
                    .unwrap_or_default(),
            ),
            None => dialog,
        };
        store_dialog_handle(&self.pending_open, dialog.pick_file_handle());
    }

    /// Folder-pick behind `library.scan` (AUDIO library SCAN button and
    /// the browser footer `+`). Both buttons are
    /// `ButtonPressHandling::LocalOnly` (#131, batch 434): their
    /// guarded `on_press` is the single click path and no longer
    /// also delivers this action. This handler remains for direct
    /// ActionInvoked dispatch (harness `invoke_action`, future menu
    /// entries); the pending-slot guard still absorbs repeats. Like the
    /// other dialog launchers it never opens behind the save dialog
    /// and reports the conflict on the status line.
    pub(in crate::ameui) fn open_library_scan_dialog(&self) {
        if self.save_dialog_open.get() || dialog_slot_pending(&self.pending_library) {
            self.status
                .set("LIBRARY SCAN: ANOTHER FILE DIALOG IS OPEN".to_owned());
            return;
        }
        let dialog = ame_ui::platform::NativeFileDialog::new();
        store_dialog_handle(&self.pending_library, dialog.pick_folder_handle());
    }

    /// Folder-pick behind `project.archive` (File menu / native menu).
    /// Guarded like `open_project_dialog`: never launches while the
    /// save dialog is open or an archive dialog is already pending,
    /// and never without a saved project path to archive from (the
    /// menu item is disabled in that state, but the arm re-checks).
    pub(in crate::ameui) fn open_archive_project_dialog(&self) {
        if self.save_dialog_open.get() || dialog_slot_pending(&self.pending_archive) {
            self.set_transport_feedback("ARCHIVE PROJECT: ANOTHER FILE DIALOG IS OPEN".to_owned());
            return;
        }
        let dialog = ame_ui::platform::NativeFileDialog::new();
        let dialog = match self.project_path.borrow().as_deref() {
            Some(path) if !path.trim().is_empty() => dialog.set_directory(
                std::path::Path::new(path)
                    .parent()
                    .map(|parent| parent.to_path_buf())
                    .unwrap_or_default(),
            ),
            _ => return,
        };
        store_dialog_handle(&self.pending_archive, dialog.pick_folder_handle());
    }

    /// Save-file dialog behind `project.save_as_template` (File menu).
    /// Seeded at the user templates directory with a suggested name
    /// from the current project stem; the poll drain writes an
    /// independent snapshot there without touching the current
    /// project. Guards mirror Save As: never during a project
    /// transition or export, never behind the save dialog, and never
    /// twice while one template dialog is already pending. The
    /// templates directory is created on demand so the picker's
    /// seeded directory exists.
    pub(in crate::ameui) fn open_save_template_dialog(&self) {
        if self.save_dialog_open.get() || dialog_slot_pending(&self.pending_template) {
            self.set_transport_feedback("SAVE AS TEMPLATE: ANOTHER FILE DIALOG IS OPEN".to_owned());
            return;
        }
        if self.project_transition_active() || self.core.is_none() || self.audio_export_busy() {
            return;
        }
        let Some(dir) = crate::ui_shared::template_starter::ensure_user_templates_dir() else {
            self.set_transport_feedback(
                "Could not save template: user templates directory is unavailable".to_owned(),
            );
            return;
        };
        let suggested = suggested_template_file_name(
            self.project_path.borrow().as_deref(),
            self.untitled_project_name.get(),
        );
        let dialog = ame_ui::platform::NativeFileDialog::new()
            .set_file_name(suggested)
            .add_filter("Hirari project", &["hirari"])
            .set_directory(dir);
        store_dialog_handle(&self.pending_template, dialog.save_file_handle());
    }

    /// Pick-file behind `project.import_midi` (File menu / native menu).
    /// Guarded like the archive launch, plus the arrange lock: a locked
    /// arrange refuses with feedback instead of opening a dialog whose
    /// import could only be refused at drain time.
    pub(in crate::ameui) fn open_midi_import_dialog(&self) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        if self.save_dialog_open.get() || dialog_slot_pending(&self.pending_midi_import) {
            self.set_transport_feedback("IMPORT MIDI: ANOTHER FILE DIALOG IS OPEN".to_owned());
            return;
        }
        let dialog =
            ame_ui::platform::NativeFileDialog::new().add_filter("MIDI file", &["mid", "midi"]);
        store_dialog_handle(&self.pending_midi_import, dialog.pick_file_handle());
    }

    /// Pick-file behind `project.import_musicxml`, with the same guards
    /// as [`Self::open_midi_import_dialog`].
    pub(in crate::ameui) fn open_musicxml_import_dialog(&self) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        if self.save_dialog_open.get() || dialog_slot_pending(&self.pending_musicxml_import) {
            self.set_transport_feedback("IMPORT MUSICXML: ANOTHER FILE DIALOG IS OPEN".to_owned());
            return;
        }
        let dialog = ame_ui::platform::NativeFileDialog::new()
            .add_filter("MusicXML", &["musicxml", "mxl", "xml"]);
        store_dialog_handle(&self.pending_musicxml_import, dialog.pick_file_handle());
    }

    /// Pick-file behind `project.import_reaper`: a REAPER `.RPP`
    /// project imported as a migration aid, with the same lock/save/
    /// pending guards as the MIDI/MusicXML pickers. The completion
    /// report overlay opens when the import lands.
    pub(in crate::ameui) fn open_reaper_import_dialog(&self) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        if self.save_dialog_open.get() || dialog_slot_pending(&self.pending_daw_import) {
            self.set_transport_feedback("IMPORT REAPER: ANOTHER FILE DIALOG IS OPEN".to_owned());
            return;
        }
        let dialog =
            ame_ui::platform::NativeFileDialog::new().add_filter("REAPER project", &["rpp"]);
        store_dialog_handle(&self.pending_daw_import, dialog.pick_file_handle());
    }

    /// Pick-file behind `project.import_als`: an Ableton Live Set
    /// (`.als`) imported as a migration aid under the same guards.
    pub(in crate::ameui) fn open_ableton_import_dialog(&self) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        if self.save_dialog_open.get() || dialog_slot_pending(&self.pending_ableton_import) {
            self.set_transport_feedback("IMPORT ABLETON: ANOTHER FILE DIALOG IS OPEN".to_owned());
            return;
        }
        let dialog = ame_ui::platform::NativeFileDialog::new()
            .add_filter("Ableton Live Set", &["als"]);
        store_dialog_handle(&self.pending_ableton_import, dialog.pick_file_handle());
    }

    /// Reports one engine note-import diagnostic (dialog drain or file
    /// drop) on the status + feedback lines. Success refreshes the
    /// arrange track mirror first so the new tracks paint immediately;
    /// the counts come straight from the core report.
    pub(in crate::ameui) fn report_note_import_result(
        &self,
        core: &HirariCore,
        diagnostic: &str,
        label: &str,
    ) {
        let value: serde_json::Value = serde_json::from_str(diagnostic).unwrap_or_default();
        if value.get("ok").and_then(serde_json::Value::as_bool) == Some(true) {
            let tracks = value
                .get("tracks")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);
            let notes = value
                .get("notes")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);
            let tempo_events = value
                .get("tempo_events")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);
            let controllers_written = value
                .get("controllers_written")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);
            let controllers_dropped_out_of_range = value
                .get("dropped_out_of_range")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);
            let controllers_dropped_lane_cap = value
                .get("dropped_lane_cap")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);
            self.tracks.set(HirariAmeApp::read_arrange_tracks(core));
            let (status, feedback) = note_import_status_text(
                label,
                tracks,
                notes,
                tempo_events,
                controllers_written,
                controllers_dropped_out_of_range,
                controllers_dropped_lane_cap,
            );
            self.status.set(status);
            self.set_transport_feedback(feedback);
        } else {
            let message = value
                .get("message")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("the engine import was rejected");
            self.status.set(format!("{label} IMPORT FAILED"));
            self.set_transport_feedback(format!("{label} import failed: {message}"));
        }
    }

    /// Focus-mode toggle behind `focus.toggle` (project-bar button, View
    /// menu, native menu): persists first and only moves the mirror on
    /// success, exactly as the old button closure did.
    pub(in crate::ameui) fn toggle_focus_mode_action(&self) {
        let next = !self.focus_mode.get();
        let report = self.status.clone();
        if engine_checked(
            crate::ui_shared::preferences::store_focus_mode(next).is_ok(),
            "Store focus mode",
            move |msg| report.set(msg),
        ) {
            self.focus_mode.set(next);
        }
    }

    /// Adds one track of `kind` (0 Audio, 1 MIDI, 2 Instrument, 3 Vocal,
    /// 4 Bus, 5 Aux, 6 Video — the footer cycler's numbering). The menu
    /// ids are per-kind (`track.add.*`) because the footer buttons carry
    /// the cycled-kind ids plus an `on_press`, so reusing those ids from
    /// a menu would either add the wrong kind or double-add.
    pub(in crate::ameui) fn add_track_of_kind(&self, kind: usize) {
        const ADDED: [&str; 7] = [
            "AUDIO TRACK ADDED",
            "MIDI TRACK ADDED",
            "INSTRUMENT TRACK ADDED",
            "VOCAL TRACK ADDED",
            "BUS TRACK ADDED",
            "AUX TRACK ADDED",
            "VIDEO TRACK ADDED",
        ];
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        let Some(core) = &self.core else { return };
        let kind = kind.min(6);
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
            self.status.set("TRACK COULD NOT BE ADDED".to_owned());
            return;
        }
        self.tracks.set(HirariAmeApp::read_arrange_tracks(core));
        self.piano_track.set(track_id);
        self.selected_clip.set(None);
        self.status.set(ADDED[kind].to_owned());
    }

    /// Deletes a track from the arrange header context menu. No
    /// confirmation flow exists for track deletion anywhere in the UI
    /// (clip deletion is likewise immediate), so this mirrors that: the
    /// engine removal is one undoable step and the feedback line says so.
    pub(in crate::ameui) fn delete_track_by_id(&self, track_id: u32) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        let Some(core) = &self.core else { return };
        let name = self
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|track| track.id == track_id)
                    .map(|track| track.name.clone())
            })
            .unwrap_or_default();
        if !core.remove_track(track_id) {
            self.set_transport_feedback(format!("Could not delete track {name}"));
            return;
        }
        self.refresh_arrange_state(core);
        if self.piano_track.get() == track_id {
            self.piano_track.set(
                self.tracks
                    .with(|tracks| tracks.first().map(|track| track.id))
                    .unwrap_or(0),
            );
        }
        if self
            .selected_clip
            .get()
            .is_some_and(|(track, _)| track == track_id)
        {
            self.selected_clip.set(None);
        }
        self.selected_clips.set(
            self.selected_clips
                .get()
                .into_iter()
                .filter(|(track, _)| *track != track_id)
                .collect(),
        );
        self.set_transport_feedback(format!("Deleted track {name}. Ctrl+Z to undo."));
    }

    /// Toggles mute/solo/arm for one track (arrange header context menu),
    /// mirroring the header canvas controls: engine write, then the
    /// arrangement mirror refresh.
    pub(in crate::ameui) fn toggle_ctx_track_flag(&self, flag: &str, track_id: u32) {
        let Some(track) = self
            .tracks
            .with(|tracks| tracks.iter().find(|track| track.id == track_id).cloned())
        else {
            return;
        };
        let Some(core) = &self.core else { return };
        match flag {
            "mute" => core.set_mute(track_id, !track.muted),
            "solo" => core.set_solo(track_id, !track.solo),
            "arm" => {
                let _ = core.set_track_armed(track_id, !track.record_armed);
            }
            _ => return,
        }
        self.refresh_arrange_state(core);
    }

    /// Copies one track's channel-strip settings (insert chain plus
    /// gain/pan/mute/solo) to the strip clipboard, from the arrange
    /// header context menu or a mixer strip button. The capture goes
    /// through the core track-preset machinery; the preset JSON rides
    /// in `strip_settings_clipboard` until a paste consumes it.
    pub(in crate::ameui) fn copy_ctx_track_strip_settings(&self, track_id: u32) {
        let Some(core) = &self.core else {
            self.status.set("STRIP COPY FAILED".to_owned());
            self.set_transport_feedback("Copy strip settings failed: engine not ready".to_owned());
            return;
        };
        crate::ameui::cards::track_presets_card::copy_strip_settings(
            core,
            track_id,
            &self.strip_settings_clipboard,
            &self.status,
            &self.transport_feedback,
        );
    }

    /// Pastes the copied strip settings onto `target_track_ids` as ONE
    /// core undo transaction, with per-track kind-mismatch refusals
    /// named in the feedback line. The paste-all menu arm expands to
    /// every mirrored track except the clipboard's source.
    pub(in crate::ameui) fn paste_ctx_track_strip_settings(&self, target_track_ids: &[u32]) {
        let Some(core) = &self.core else {
            self.status.set("STRIP PASTE FAILED".to_owned());
            self.set_transport_feedback("Paste strip settings failed: engine not ready".to_owned());
            return;
        };
        crate::ameui::cards::track_presets_card::paste_strip_settings(
            core,
            &self.strip_settings_clipboard,
            target_track_ids,
            self.arrange_locked.get(),
            &self.tracks,
            &self.status,
            &self.transport_feedback,
        );
    }

    /// Sets one track's custom color from the arrange header context
    /// menu (fixed palette ids `ctx.track.color.{tid}.{rrggbb}`), via
    /// the checked diagnostic twin; the arrangement mirror refreshes
    /// only on success so a refusal leaves the palette color painted.
    pub(in crate::ameui) fn set_ctx_track_color(&self, track_id: u32, color: u32) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        let Some(core) = &self.core else { return };
        let report = self.transport_feedback.clone();
        if engine_checked(
            diagnostic_ok(&core.set_track_color_diagnostic_json(track_id, color)),
            "Set track color",
            move |msg| report.set(Some(msg)),
        ) {
            self.refresh_arrange_state(core);
            self.status.set(format!("TRACK COLOR #{color:06X}"));
        }
    }

    /// Toggles one track's hidden-in-arrange state from the header
    /// context menu, via the checked diagnostic twin. The track stays
    /// in the full mirror (mixer and lists keep it); only
    /// `visible_arrange_tracks` drops its lane. Selection state is
    /// left untouched: the inspector and piano guards already fall
    /// back cleanly when the selected track leaves the lanes.
    pub(in crate::ameui) fn toggle_ctx_track_hidden(&self, track_id: u32) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        let Some(core) = &self.core else { return };
        let Some(track) = self
            .tracks
            .with(|tracks| tracks.iter().find(|track| track.id == track_id).cloned())
        else {
            return;
        };
        let next = !track.hidden;
        let report = self.transport_feedback.clone();
        if engine_checked(
            diagnostic_ok(&core.set_track_hidden_diagnostic_json(track_id, next)),
            if next { "Hide track" } else { "Show track" },
            move |msg| report.set(Some(msg)),
        ) {
            self.refresh_arrange_state(core);
            self.status
                .set(if next { "TRACK HIDDEN" } else { "TRACK SHOWN" }.to_owned());
        }
    }

    /// About modal, following the `with_project_confirmation` overlay
    /// shape in `shell/close_guard.rs` (centered card over the base,
    /// `dismiss_action_id` routes backdrop dismissal through the same
    /// action as the button). That helper is close-specific (its card
    /// text and save/discard/cancel wiring), so About gets this sibling
    /// here instead of reusing `close_confirm`; the only shared state
    /// choice is the dedicated `about_open` cell in `mod.rs`.
    /// Workspace rail: the seven workspaces as icon buttons in a slim
    /// left column, shown instead of the horizontal tab strip while
    /// `vertical_rail` is on. Each button keeps the workspace.<screen>
    /// action id and tooltip, so the menu, shortcuts and palette paths
    /// stay the same; the active workspace is the primary button.
    pub(in crate::ameui) fn workspace_rail_view(&self, height: u32) -> View {
        let active_screen = self.workspace_screen.get();
        let mut buttons = Vec::new();
        for (screen, label, glyph) in [
            ("ARRANGE", "Arrange", "arrangement"),
            ("MIXER", "Mix", "mixer"),
            ("MIDI", "Edit", "piano"),
            ("AUDIO", "Sound", "waveform"),
            ("PLUGINS", "Browse", "library"),
            ("MASTER", "Master", "meter"),
            ("PROJECT", "Session", "project"),
        ] {
            if screen == "MASTER" {
                buttons.push(ame_ui::view::Divider().frame(Some(28), Some(1)));
            }
            let button = ButtonView::new(label)
                .content(icons::sized_icon(glyph, 18))
                .small()
                .press_scale(0.96)
                .tooltip(label)
                .action_id(format!("workspace.{}", screen.to_ascii_lowercase()));
            let button = if active_screen == screen {
                button.primary()
            } else {
                let page = self.workspace_screen.clone();
                let screen = screen.to_owned();
                button
                    .secondary()
                    .on_press(move |_| page.set(screen.clone()))
            };
            let button: View = button.into();
            buttons.push(button.frame(Some(40), Some(40)));
        }
        let column = View::Stack {
            axis: ame_ui::view::StackAxis::Vertical,
            spacing: 4,
            children: buttons,
        };
        frosted_frame(vec![column], "#211D30F2", "#49415F", 14.0, 6, 4, 12)
            .frame(Some(56), Some(height))
    }

    /// Keyboard shortcut cheatsheet: every app-wide key binding in one
    /// frosted modal, grouped by transport, workspaces, navigation,
    /// editing, MIDI and library. Ctrl/Cmd+/ opens it, Esc or the
    /// Dismiss button closes it, and the overlay backdrop dismisses too.
    /// Track rename modal: a focused text field prefilled with the
    /// current name, Enter or Rename commits through Core, Cancel/Esc/
    /// backdrop dismisses. Shown over the shell while the target id is
    /// non-zero.
    pub(in crate::ameui) fn with_track_rename_overlay(&self, base: View) -> View {
        let target = self.track_rename_target.get();
        if target == 0 {
            return base;
        }
        let current_name = self.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|track| track.id == target)
                .map(|track| track.name.clone())
                .unwrap_or_default()
        });
        let text_initial = self.track_rename_text.get();
        let text_state = self.track_rename_text.clone();
        let submit_core = self.core.clone();
        let submit_target = self.track_rename_target.clone();
        let submit_text = self.track_rename_text.clone();
        let submit_tracks = self.tracks.clone();
        let submit_status = self.status.clone();
        let submit_feedback = self.transport_feedback.clone();
        let field: View = TextFieldView::new(text_initial.clone(), "Track name")
            .change_action_id("track.rename.text")
            .submit_action_id("track.rename.submit")
            .on_change(move |value| text_state.set(value))
            .on_submit(move || {
                let id = submit_target.get();
                if id == 0 {
                    return;
                }
                let name = submit_text.get().trim().to_owned();
                if name.is_empty() {
                    submit_feedback.set(Some("Track name cannot be empty".to_owned()));
                    return;
                }
                let Some(core) = &submit_core else {
                    submit_feedback.set(Some("Rename track FAILED".to_owned()));
                    return;
                };
                if core.set_track_name(id, &name) {
                    submit_tracks.set(HirariAmeApp::read_arrange_tracks(core));
                    submit_target.set(0);
                    submit_status.set(format!("TRACK RENAMED · {name}"));
                } else {
                    submit_feedback.set(Some("Could not rename track".to_owned()));
                }
            })
            .into();
        let can_apply = !text_initial.trim().is_empty() && !self.arrange_locked.get();
        let dialog = frosted_frame(
            vec![
                View::HStack(vec![
                    icons::sized_icon("arrangement", 18),
                    View::Text("Rename Track".to_owned())
                        .font_size(16)
                        .weight(ame_ui::view::TextWeight::Bold),
                    View::Spacer,
                    View::Caption(format!("TRACK {target}")),
                ]),
                readable_caption(format!("Current name: {current_name}")),
                field,
                View::HStack(vec![
                    View::Spacer,
                    ButtonView::new("Cancel")
                        .content(
                            View::Center(vec![View::Text("Cancel".to_owned())])
                                .frame(Some(62), Some(22)),
                        )
                        .action_id("track.rename.cancel")
                        .secondary()
                        .into(),
                    ButtonView::new("Rename")
                        .content(
                            View::Center(vec![View::Text("Rename".to_owned())])
                                .frame(Some(62), Some(22)),
                        )
                        .action_id("track.rename.apply")
                        .primary()
                        .disabled(!can_apply)
                        .into(),
                ]),
            ],
            "#1B1728F5",
            "#5C517A",
            16.0,
            16,
            10,
            12,
        )
        .frame(Some(440), None);
        let dialog = View::Opacity {
            opacity: self.modal_fade.get(),
            animation: Some(ame_ui::view::AnimationSpec::new(
                140,
                ame_ui::view::Easing::EaseOutCubic,
            )),
            child: Box::new(dialog),
        };
        View::Overlay {
            base: Box::new(base),
            foreground: Box::new(View::Center(vec![dialog])),
            dismiss_action_id: Some("track.rename.cancel".to_owned()),
        }
    }

    /// Marker rename modal, mirroring the track rename overlay: a
    /// focused label field prefilled with the current label, Enter or
    /// Rename commits through Core rename_marker, Cancel/Esc/backdrop
    /// dismisses.
    pub(in crate::ameui) fn with_marker_rename_overlay(&self, base: View) -> View {
        let target = self.marker_rename_target.get();
        if target == 0 {
            return base;
        }
        let Some(current) = self
            .markers
            .get()
            .into_iter()
            .find(|marker| marker.id == target)
        else {
            return base;
        };
        let current_label = current.label.clone();
        let beat = current.beat;
        let text_initial = self.marker_rename_text.get();
        let text_state = self.marker_rename_text.clone();
        let submit_core = self.core.clone();
        let submit_target = self.marker_rename_target.clone();
        let submit_text = self.marker_rename_text.clone();
        let submit_markers = self.markers.clone();
        let submit_status = self.status.clone();
        let submit_feedback = self.transport_feedback.clone();
        let field: View = TextFieldView::new(text_initial.clone(), "Marker label")
            .change_action_id("marker.rename.text")
            .submit_action_id("marker.rename.submit")
            .on_change(move |value| text_state.set(value))
            .on_submit(move || {
                let id = submit_target.get();
                if id == 0 {
                    return;
                }
                let label = submit_text.get().trim().to_owned();
                if label.is_empty() {
                    submit_feedback.set(Some("Marker name cannot be empty".to_owned()));
                    return;
                }
                if label.len() > 128 {
                    submit_feedback.set(Some("Marker name exceeds 128 bytes".to_owned()));
                    return;
                }
                if label.contains('\0') {
                    submit_feedback.set(Some("Marker name contains invalid characters".to_owned()));
                    return;
                }
                let Some(core) = &submit_core else {
                    submit_feedback.set(Some("Rename marker FAILED".to_owned()));
                    return;
                };
                if core.rename_marker(id, &label) {
                    submit_markers.set(parse_markers(&core.markers_json()));
                    submit_target.set(0);
                    submit_status.set(format!("MARKER RENAMED · {label}"));
                } else {
                    submit_feedback.set(Some("Could not rename marker".to_owned()));
                }
            })
            .into();
        let can_apply = !text_initial.trim().is_empty() && !self.arrange_locked.get();
        let dialog = frosted_frame(
            vec![
                View::HStack(vec![
                    icons::sized_icon("arrangement", 18),
                    View::Text("Rename Marker".to_owned())
                        .font_size(16)
                        .weight(ame_ui::view::TextWeight::Bold),
                    View::Spacer,
                    View::Caption(format!("MARKER {target}")),
                ]),
                View::Caption(format!("Beat {beat:.2} · {current_label}")),
                field,
                View::HStack(vec![
                    View::Spacer,
                    ButtonView::new("Cancel")
                        .content(
                            View::Center(vec![View::Text("Cancel".to_owned())])
                                .frame(Some(62), Some(22)),
                        )
                        .action_id("marker.rename.cancel")
                        .secondary()
                        .into(),
                    ButtonView::new("Rename")
                        .content(
                            View::Center(vec![View::Text("Rename".to_owned())])
                                .frame(Some(62), Some(22)),
                        )
                        .action_id("marker.rename.apply")
                        .primary()
                        .disabled(!can_apply)
                        .into(),
                ]),
            ],
            "#1B1728F5",
            "#5C517A",
            16.0,
            16,
            10,
            12,
        )
        .frame(Some(460), None);
        let dialog = View::Opacity {
            opacity: self.modal_fade.get(),
            animation: Some(ame_ui::view::AnimationSpec::new(
                140,
                ame_ui::view::Easing::EaseOutCubic,
            )),
            child: Box::new(dialog),
        };
        View::Overlay {
            base: Box::new(base),
            foreground: Box::new(View::Center(vec![dialog])),
            dismiss_action_id: Some("marker.rename.cancel".to_owned()),
        }
    }
}
