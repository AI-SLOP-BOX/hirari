

impl HirariAmeApp {

    /// Claims the one-shot ticker slot: the first caller wins and
    /// every later claim fails (never reset). The periodic poll now
    /// runs on the framework tick (`App::on_tick`, #104) instead of a
    /// detached thread, so this guard survives only for its unit test.
    #[allow(dead_code)]
    pub(in crate::ameui) fn claim_ticker(&self) -> bool {
        !self
            .ticker_started
            .swap(true, std::sync::atomic::Ordering::AcqRel)
    }

    /// The arrange-dock mixer/EQ split for a total mixer-dock width:
    /// `(eq_width, mixer_channel_width)`. Single source (round-36
    /// P3): this file paints the split from it and draw_mixer's
    /// CENTER SELECTED measures the dock viewport through it —
    /// previously duplicated arithmetic could drift silently.
    pub(in crate::ameui) fn mixer_dock_split(mixer_width: u32) -> (u32, u32) {
        let eq_width = (mixer_width * 255 / 1000).clamp(154, 368);
        (eq_width, mixer_width.saturating_sub(eq_width + 20))
    }

    pub(in crate::ameui) fn arrange_desk_widths(&self) -> (u32, u32, u32) {
        let width = self.viewport_width.get();
        let width = if self.vertical_rail.get() {
            width.saturating_sub(64)
        } else {
            width
        };
        let browser = (width * 143 / 1000).clamp(132, 224);
        let inspector = (width * 16 / 100).clamp(174, 228);
        let center = width.saturating_sub(browser + inspector + 16);
        (browser, center, inspector)
    }

    /// Reads the live state the menu table's disabled/checked items need.
    pub(in crate::ameui) fn menu_snapshot(&self) -> MenuSnapshot {
        let (undo_depth, redo_depth, undo_name, redo_name) = self
            .core
            .as_ref()
            .map(|core| {
                (
                    core.undo_depth(),
                    core.redo_depth(),
                    core.undo_top_name(),
                    core.redo_top_name(),
                )
            })
            .unwrap_or((0, 0, String::new(), String::new()));
        let selected_track = self.piano_track.get();
        let (can_move_track_up, can_move_track_down) = self.tracks.with(|tracks| {
            tracks
                .iter()
                .position(|track| track.id == selected_track)
                .map(|index| (index > 0, index + 1 < tracks.len()))
                .unwrap_or((false, false))
        });
        let selected = self.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|track| track.id == selected_track)
                .cloned()
        });
        let (selected_track_freezable, selected_track_frozen) = match &selected {
            Some(track) => (
                matches!(track.kind.trim(), "Audio" | "Vocal" | "Midi" | "Instrument"),
                self.core
                    .as_ref()
                    .is_some_and(|core| core.is_track_frozen(track.id)),
            ),
            None => (false, false),
        };
        let can_freeze_all = self.core.as_ref().is_some_and(|core| {
            self.tracks.with(|tracks| {
                tracks.iter().any(|track| {
                    track.id != 0
                        && matches!(track.kind.trim(), "Audio" | "Vocal" | "Midi" | "Instrument")
                        && !core.is_track_frozen(track.id)
                })
            })
        });
        MenuSnapshot {
            undo_depth,
            redo_depth,
            undo_name,
            redo_name,
            focus_mode: self.focus_mode.get(),
            vertical_rail: self.vertical_rail.get(),
            loop_enabled: self.loop_enabled.get(),
            arrange_locked: self.arrange_locked.get(),
            arrange_auto_scroll: self.arrange_auto_scroll.get(),
            can_delete_clip: self.can_delete_arrange_clip(),
            has_selected_clip: self.selected_clip.get().is_some(),
            selected_clip_muted: self.selected_clip.get().is_some_and(|(track_id, clip_id)| {
                self.tracks.with(|tracks| {
                    tracks
                        .iter()
                        .find(|track| track.id == track_id)
                        .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
                        .is_some_and(|clip| clip.muted)
                })
            }),
            selected_clip_reversed: self.selected_clip.get().is_some_and(|(track_id, clip_id)| {
                self.tracks.with(|tracks| {
                    tracks
                        .iter()
                        .find(|track| track.id == track_id)
                        .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
                        .is_some_and(|clip| clip.reverse)
                })
            }),
            selected_clip_locked: self.selected_clip.get().is_some_and(|(track_id, clip_id)| {
                self.tracks.with(|tracks| {
                    tracks
                        .iter()
                        .find(|track| track.id == track_id)
                        .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
                        .is_some_and(|clip| clip.locked)
                })
            }),
            selected_clip_audio: self.selected_clip.get().is_some_and(|(track_id, clip_id)| {
                clip_id > 0
                    && self.tracks.with(|tracks| {
                        tracks
                            .iter()
                            .find(|track| track.id == track_id)
                            .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
                            .is_some_and(|clip| !clip.midi)
                    })
            }),
            selected_track,
            selected_track_hidden: selected.as_ref().is_some_and(|track| track.hidden),
            selected_track_color: selected.as_ref().and_then(|track| track.visual_color),
            selected_track_armed: selected.as_ref().is_some_and(|track| track.record_armed),
            selected_track_phase_inverted: selected
                .as_ref()
                .is_some_and(|track| track.phase_inverted),
            can_move_track_up,
            can_move_track_down,
            auto_mode: self.auto_mode.get(),
            has_auto_selection: !effective_auto_points(
                self.auto_point.get(),
                &self.auto_points.get(),
            )
            .is_empty(),
            has_midi_selection: self.selected_note.get().is_some()
                || !self.selected_notes.get().is_empty(),
            mixer_show_hidden: self.mixer_show_hidden.get(),
            hidden_track_count: self
                .tracks
                .with(|tracks| tracks.iter().filter(|track| track.hidden).count() as u32),
            strip_clipboard_empty: self.strip_settings_clipboard.get().is_none(),
            selected_track_freezable,
            selected_track_frozen,
            can_freeze_all,
            has_project_path: self
                .project_path
                .borrow()
                .as_deref()
                .is_some_and(|path| !path.trim().is_empty()),
            workspace_screen: self.workspace_screen.get(),
        }
    }
}
