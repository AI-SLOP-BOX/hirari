
impl HirariAmeApp {



    /// Right-click menu for the arrangement canvas. The framework
    /// offers a Secondary press to `on_canvas_pointer_event` first;
    /// the arrange entry rejects Secondary (see canvas_impl), so this
    /// query is reached. Header hits build the track menu, clip hits
    /// the clip menu, everything else (ruler, empty lanes) is empty.
    /// Rename/color/hide items are omitted on purpose: the core has
    /// `set_track_name` but no UI text-entry path for it exists to
    /// reuse, and there is no track-color setter or hide field at all.
    fn __app_on_canvas_context_menu(
        &mut self,
        canvas_id: &str,
        x: f64,
        y: f64,
    ) -> Vec<ame_ui::view::ContextMenuItem> {
        type Item = ame_ui::view::ContextMenuItem;
        if canvas_id != "arrange"
            || self.project_transition_active()
            || self.freeze_track_name.get().is_some()
            || !x.is_finite()
            || !y.is_finite()
        {
            return Vec::new();
        }
        let geometry = self.arrange_geometry;
        if geometry.lane_height <= 0.0 || (y as f32) < geometry.ruler_height {
            return Vec::new();
        }
        let (x, y) = (x as f32, y as f32);
        let tracks = visible_arrange_tracks(self.tracks.get());
        let locked = self.arrange_locked.get();
        let strip_clipboard_empty = self.strip_settings_clipboard.get().is_none();
        let frozen = |track_id: u32| {
            self.core
                .as_ref()
                .is_some_and(|core| core.is_track_frozen(track_id))
        };
        let freezable =
            |kind: &str| matches!(kind.trim(), "Audio" | "Vocal" | "Midi" | "Instrument");
        // Track header lane: left of the clip area, below the ruler.
        if x < geometry.header_width {
            let lane = ((y - geometry.ruler_height) / geometry.lane_height).floor() as usize;
            let Some(track) = tracks.get(lane) else {
                return Vec::new();
            };
            self.piano_track.set(track.id);
            let track_id = track.id;
            let mut items = Vec::new();
            if freezable(&track.kind) {
                let is_frozen = frozen(track_id);
                items.push(
                    Item::new(
                        format!("inspector.freeze.{track_id}"),
                        if is_frozen {
                            "Unfreeze track"
                        } else {
                            "Freeze track"
                        },
                    )
                    .checked(is_frozen),
                );
            }
            items
                .push(Item::new(format!("ctx.track.mute.{track_id}"), "Mute").checked(track.muted));
            items.push(Item::new(format!("ctx.track.solo.{track_id}"), "Solo").checked(track.solo));
            if matches!(track.kind.trim(), "Audio" | "Vocal") {
                items.push(
                    Item::new(format!("ctx.track.arm.{track_id}"), "Arm recording")
                        .checked(track.record_armed),
                );
            }
            // Strip-settings clipboard: copy is read-only (never locked
            // out); the pastes apply the copied chain + strip to this
            // track, or to every track except the copied source, as one
            // undo step with kind mismatches refused by name. Ctrl+C /
            // Ctrl+V / Ctrl+Shift+V drive the same clipboard from the
            // Mixer page (ARRANGE/MIDI keep those keys for clips/notes).
            items.push(Item::new(
                format!("ctx.track.strip_copy.{track_id}"),
                "Copy Strip Settings  Mixer Ctrl+C",
            ));
            items.push(
                Item::new(
                    format!("ctx.track.strip_paste.{track_id}"),
                    "Paste Strip Settings  Mixer Ctrl+V",
                )
                .disabled(locked || strip_clipboard_empty),
            );
            items.push(
                Item::new(
                    format!("ctx.track.strip_paste_all.{track_id}"),
                    "Paste Strip Settings to All Other Tracks  Mixer Ctrl+Shift+V",
                )
                .disabled(locked || strip_clipboard_empty),
            );
            items.push(
                Item::new(format!("ctx.track.rename.{track_id}"), "Rename track").disabled(locked),
            );
            let (can_move_up, can_move_down) = self.tracks.with(|tracks| {
                tracks
                    .iter()
                    .position(|candidate| candidate.id == track_id)
                    .map(|index| (index > 0, index + 1 < tracks.len()))
                    .unwrap_or((false, false))
            });
            items.push(
                Item::new(format!("ctx.track.move_up.{track_id}"), "Move track up")
                    .disabled(locked || !can_move_up),
            );
            items.push(
                Item::new(format!("ctx.track.move_down.{track_id}"), "Move track down")
                    .disabled(locked || !can_move_down),
            );
            for (label, color) in crate::ui_shared::arrange_model::TRACK_COLOR_PALETTE {
                items.push(
                    Item::new(
                        format!("ctx.track.color.{track_id}.{color:06x}"),
                        format!("Color: {label}"),
                    )
                    .disabled(locked)
                    .checked(
                        track.visual_color
                            == Some(crate::ui_shared::arrange_model::packed_track_color(color)),
                    ),
                );
            }
            // No "Default" color item: the Core setter has no clear
            // operation (color 0 is valid black, not a sentinel), so
            // palette-by-index cannot be restored via the bridge yet.
            items.push(
                Item::new(
                    format!("ctx.track.hide.{track_id}"),
                    if track.hidden {
                        "Show track"
                    } else {
                        "Hide track"
                    },
                )
                .disabled(locked)
                .checked(track.hidden),
            );
            items.push(Item::separator());
            items.push(
                Item::new(format!("ctx.track.duplicate.{track_id}"), "Duplicate track")
                    .disabled(locked),
            );
            items.push(
                Item::new(format!("ctx.track.delete.{track_id}"), "Delete track").disabled(locked),
            );
            return items;
        }
        // Clip area: empty lane space gets no menu.
        let Some((track_id, clip_id)) = clip_at(&tracks, &geometry, x, y) else {
            return Vec::new();
        };
        let Some(track) = tracks.iter().find(|track| track.id == track_id) else {
            return Vec::new();
        };
        let Some(clip) = track.clips.iter().find(|clip| clip.id == clip_id) else {
            return Vec::new();
        };
        // Mirror a plain left-click selection so the inspector and the
        // delete arm below agree on the target.
        self.selected_clips.set(Vec::new());
        self.selected_clip.set(Some((track_id, clip_id)));
        self.selected_midi_onsets.set(clip.midi_onsets);
        self.piano_track.set(track_id);
        let beat_milli = (f64::from(geometry.beat_for_x(x).max(0.0)) * 1000.0).round() as i64;
        let split_disabled = locked || clip.locked || clip.midi || clip_id <= 0;
        let delete_disabled = locked || clip.locked || (clip_id <= 0 && clip.midi_onsets.is_none());
        let mut items = vec![
            Item::new(
                format!("ctx.clip.split.{track_id}.{clip_id}.{beat_milli}"),
                "Split at click beat",
            )
            .disabled(split_disabled),
            Item::separator(),
            Item::new(format!("ctx.clip.copy.{track_id}.{clip_id}"), "Copy clip")
                .disabled(locked || clip.locked),
            Item::new(format!("ctx.clip.cut.{track_id}.{clip_id}"), "Cut clip")
                .disabled(locked || clip.locked),
            Item::new(
                format!("ctx.clip.mute.{track_id}.{clip_id}"),
                if clip.muted {
                    "Unmute clip"
                } else {
                    "Mute clip"
                },
            )
            .checked(clip.muted)
            .disabled(locked),
            Item::new(
                format!("ctx.clip.reverse.{track_id}.{clip_id}"),
                if clip.reverse {
                    "Unreverse clip"
                } else {
                    "Reverse clip"
                },
            )
            .checked(clip.reverse)
            .disabled(locked || clip.locked || clip.midi || clip_id <= 0),
            Item::new(
                format!("ctx.clip.lock.{track_id}.{clip_id}"),
                if clip.locked {
                    "Unlock clip"
                } else {
                    "Lock clip"
                },
            )
            .checked(clip.locked)
            .disabled(locked),
            Item::new(
                format!("ctx.clip.gain_reset.{track_id}.{clip_id}"),
                "Reset clip gain",
            )
            .disabled(locked || clip.locked),
            Item::new(
                format!("ctx.clip.fades_reset.{track_id}.{clip_id}"),
                "Reset clip fades",
            )
            .disabled(locked || clip.locked || clip.midi || clip_id <= 0),
            Item::new(
                format!("ctx.clip.loop_cycle.{track_id}.{clip_id}"),
                "Cycle clip loop",
            )
            .disabled(locked || clip.locked || clip.midi || clip_id <= 0),
            Item::new(
                format!("ctx.clip.fill_cycle.{track_id}.{clip_id}"),
                "Fill cycle with clip",
            )
            .disabled(locked || clip.locked || clip.midi || clip_id <= 0),
            Item::new(
                format!("ctx.clip.ripple_delete.{track_id}.{clip_id}"),
                "Ripple delete clip",
            )
            .disabled(locked || clip.locked || clip.midi || clip_id <= 0),
            Item::new(
                format!("ctx.clip.fade_in_shape.{track_id}.{clip_id}"),
                "Cycle fade in shape",
            )
            .disabled(locked || clip.locked || clip.midi || clip_id <= 0),
            Item::new(
                format!("ctx.clip.fade_out_shape.{track_id}.{clip_id}"),
                "Cycle fade out shape",
            )
            .disabled(locked || clip.locked || clip.midi || clip_id <= 0),
            Item::new(
                format!("ctx.clip.pitch_up.{track_id}.{clip_id}"),
                "Raise clip pitch +1",
            )
            .disabled(locked || clip.locked || clip.midi || clip_id <= 0),
            Item::new(
                format!("ctx.clip.pitch_down.{track_id}.{clip_id}"),
                "Lower clip pitch -1",
            )
            .disabled(locked || clip.locked || clip.midi || clip_id <= 0),
            Item::new(
                format!("ctx.clip.pitch_reset.{track_id}.{clip_id}"),
                "Reset clip pitch",
            )
            .disabled(locked || clip.locked || clip.midi || clip_id <= 0),
            Item::new(
                format!("ctx.clip.trim_reset.{track_id}.{clip_id}"),
                "Reset clip trim",
            )
            .disabled(locked || clip.locked || clip.midi || clip_id <= 0),
            Item::new(
                format!("ctx.clip.rename.{track_id}.{clip_id}"),
                "Rename clip…",
            )
            .disabled(locked || clip.locked || clip.midi || clip_id <= 0),
            Item::new(
                format!("ctx.clip.duplicate.{track_id}.{clip_id}"),
                "Duplicate clip",
            )
            .disabled(locked || clip.locked),
            Item::new(
                format!("ctx.clip.delete.{track_id}.{clip_id}"),
                "Delete clip",
            )
            .disabled(delete_disabled),
        ];
        if freezable(&track.kind) {
            let is_frozen = frozen(track_id);
            items.push(
                Item::new(
                    format!("inspector.freeze.{track_id}"),
                    if is_frozen {
                        "Unfreeze track"
                    } else {
                        "Freeze track"
                    },
                )
                .checked(is_frozen),
            );
        }
        items
    }


    fn __app_on_canvas_pointer_event(&mut self, canvas_id: &str, event: CanvasPointerEvent) -> bool {
        if self.project_transition_active() {
            return false;
        }
        if self.freeze_track_name.get().is_some() {
            return false;
        }
        self.canvas_pointer_event_impl(canvas_id, event)
    }


    fn __app_canvas_move_coalescing_ms(&self) -> Option<f64> {
        // A held preview must paint even when the pointer moves just once.
        if self.move_clip.is_some()
            || self.clip_fade_drag.is_some()
            || self.clip_gain_drag.is_some()
            // Hitpoint drags paint a live working set each move
            // (local only, no core write until release).
            || self
                .warp_working
                .as_ref()
                .is_some_and(|drag| drag.hitpoint_mode)
        {
            None
        } else {
            Some(8.0)
        }
    }


    fn __app_draw_canvas(
        &mut self,
        canvas_id: &str,
        scene: &mut vello::Scene,
        bounds: CanvasBounds,
        context: &mut CanvasContext<'_>,
        _viewport: Viewport,
        _tree: &ViewTree,
    ) {
        // While a load worker owns the Core, painting canvases would
        // read mid-hydration mirrors into a scene the overlay covers.
        if self.project_transition_active() {
            return;
        }
        self.draw_canvas_impl(canvas_id, scene, bounds, context, _viewport, _tree)
    }


}
