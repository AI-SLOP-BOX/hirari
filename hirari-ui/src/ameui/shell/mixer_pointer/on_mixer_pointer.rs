

impl HirariAmeApp {


    pub(in crate::ameui) fn on_mixer_pointer(&mut self, event: CanvasPointerEvent) -> bool {
        let scale_x = f64::from(self.mixer_canvas_scale_x).clamp(0.001, 2.2);
        let height = f64::from(self.mixer_canvas_height);
        let full = mixer_full_layout(scale_x, height);
        let (top, bottom) = mixer_fader_extent(height, full);

        // Hover highlight: the channel strip (or master) under the idle
        // pointer. Cleared on press and Leave; returns true only when the
        // hover changed so the window repaints without disturbing drags.
        let mut hover_changed = false;
        if self.mixer_gesture.is_none()
            && self.strip_eq_drag.is_none()
            && matches!(
                event.phase,
                CanvasPointerPhase::Enter | CanvasPointerPhase::Moved | CanvasPointerPhase::Leave
            )
            && event.button.is_none()
        {
            let next = if event.phase == CanvasPointerPhase::Leave {
                0
            } else {
                let x = event.x - 2.0;
                if x < 0.0 {
                    0
                } else {
                    let logical_x = x / scale_x;
                    let tracks = self.tracks.get();
                    let columns = mixer_columns(&tracks);
                    let master_left = columns.len() as f64 * 63.0;
                    if logical_x >= master_left {
                        if logical_x < master_left + 144.0 {
                            MIXER_HOVER_MASTER
                        } else {
                            0
                        }
                    } else {
                        let column = (logical_x / 63.0).floor() as usize;
                        columns.get(column).map(|(_, track)| track.id).unwrap_or(0)
                    }
                }
            };
            if next != self.mixer_hover_track.get() {
                self.mixer_hover_track.set(next);
                hover_changed = true;
            }
        }
        if event.phase == CanvasPointerPhase::Down && self.mixer_hover_track.get() != 0 {
            self.mixer_hover_track.set(0);
            hover_changed = true;
        }

        // Finish an owned gesture before allowing the EQ thumbnails or any
        // other strip control to see the event.
        if let Some(gesture) = self.mixer_gesture {
            match gesture {
                MixerGesture::Fader {
                    track_id,
                    top,
                    bottom,
                    initial_gain,
                } => {
                    // Partners captured on press live on the app
                    // (the gesture enum stays `Copy`); empty for the
                    // master fader and unlinked primaries.
                    let linked = self.mixer_active_linked.clone();
                    let target =
                        track_id.map_or(MixerDragTarget::MasterFader, MixerDragTarget::TrackFader);
                    let position = 1.0 - (event.y - top) / (bottom - top).max(1.0);
                    let value = fader_gain(position);
                    if linked.is_empty() {
                        self.update_mixer_drag(event.phase, target, initial_gain, value);
                    } else {
                        match event.phase {
                            CanvasPointerPhase::Moved => {
                                let applied = self.preview_mixer_value(target, value);
                                if let Some(applied) = applied {
                                    self.report_mixer_drag_status(target, applied);
                                }
                                let delta =
                                    Self::applied_linked_delta(applied, value, initial_gain);
                                self.preview_linked_delta(
                                    MixerDragTarget::TrackFader,
                                    delta,
                                    &linked,
                                    (0.0, 2.0),
                                );
                            }
                            CanvasPointerPhase::Up => {
                                // One undo transaction for the whole
                                // linked gesture: the primary and every
                                // partner finish inside it, so a single
                                // undo restores all of them. A failed
                                // partner finish has already restored
                                // itself; the abort rolls back the rest.
                                if let Some(core) = &self.core {
                                    let report = self.transport_feedback.clone();
                                    // Applied-space delta, as in the
                                    // preview above: previewing the
                                    // release value changes no history,
                                    // and its applied return is the
                                    // same value `finish_mixer_drag`
                                    // will commit for the primary.
                                    let applied = self.preview_mixer_value(target, value);
                                    let delta =
                                        Self::applied_linked_delta(applied, value, initial_gain);
                                    core.begin_undo_transaction("Linked Fader Move");
                                    let mut committed =
                                        core.finish_mixer_drag(target, initial_gain, value);
                                    for (id, initial) in &linked {
                                        let partner = (*initial + delta).clamp(0.0, 2.0);
                                        committed = core.finish_mixer_drag(
                                            MixerDragTarget::TrackFader(*id),
                                            *initial,
                                            partner,
                                        ) && committed;
                                    }
                                    self.master_gain.set(core.master_gain());
                                    if committed {
                                        end_undo_checked(core, "Linked fader move", move |msg| {
                                            report.set(Some(msg))
                                        });
                                    } else {
                                        abort_undo_checked(core, "Linked fader move", move |msg| {
                                            report.set(Some(msg))
                                        });
                                    }
                                }
                            }
                            CanvasPointerPhase::Cancelled => {
                                if let Some(core) = &self.core {
                                    core.cancel_mixer_drag(target, initial_gain);
                                    for (id, initial) in &linked {
                                        core.cancel_mixer_drag(
                                            MixerDragTarget::TrackFader(*id),
                                            *initial,
                                        );
                                    }
                                    self.master_gain.set(core.master_gain());
                                }
                            }
                            _ => {}
                        }
                    }
                }
                MixerGesture::Pan {
                    track_id,
                    scale_x,
                    origin_x,
                    initial_pan,
                } => {
                    // Partners captured on press live on the app
                    // (the gesture enum stays `Copy`); empty for
                    // returns (which carry no LK chip) and unlinked
                    // primaries, whose path stays the plain drag.
                    let linked = self.mixer_active_linked.clone();
                    let target = MixerDragTarget::TrackPan(track_id);
                    // The rail is x=22..56 in channel-local strip units.
                    let local = (event.x - origin_x) / scale_x;
                    let pan = (((local - 22.0) / 34.0) * 2.0 - 1.0).clamp(-1.0, 1.0) as f32;
                    if linked.is_empty() {
                        self.update_mixer_drag(event.phase, target, initial_pan, pan);
                    } else {
                        match event.phase {
                            CanvasPointerPhase::Moved => {
                                let applied = self.preview_mixer_value(target, pan);
                                if let Some(applied) = applied {
                                    self.report_mixer_drag_status(target, applied);
                                }
                                let delta = Self::applied_linked_delta(applied, pan, initial_pan);
                                self.preview_linked_delta(
                                    MixerDragTarget::TrackPan,
                                    delta,
                                    &linked,
                                    (-1.0, 1.0),
                                );
                            }
                            CanvasPointerPhase::Up => {
                                // One undo transaction for the whole
                                // linked gesture: the primary and every
                                // partner finish inside it, so a single
                                // undo restores all of them. A failed
                                // partner finish has already restored
                                // itself; the abort rolls back the rest.
                                if let Some(core) = &self.core {
                                    let report = self.transport_feedback.clone();
                                    // Same applied-space delta as the
                                    // preview path (for pan applied ==
                                    // requested, so this is the delta
                                    // the pan path has always used).
                                    let applied = self.preview_mixer_value(target, pan);
                                    let delta =
                                        Self::applied_linked_delta(applied, pan, initial_pan);
                                    core.begin_undo_transaction("Linked Pan Move");
                                    let mut committed =
                                        core.finish_mixer_drag(target, initial_pan, pan);
                                    for (id, initial) in &linked {
                                        let partner = (*initial + delta).clamp(-1.0, 1.0);
                                        committed = core.finish_mixer_drag(
                                            MixerDragTarget::TrackPan(*id),
                                            *initial,
                                            partner,
                                        ) && committed;
                                    }
                                    self.master_gain.set(core.master_gain());
                                    if committed {
                                        end_undo_checked(core, "Linked pan move", move |msg| {
                                            report.set(Some(msg))
                                        });
                                    } else {
                                        abort_undo_checked(core, "Linked pan move", move |msg| {
                                            report.set(Some(msg))
                                        });
                                    }
                                }
                            }
                            CanvasPointerPhase::Cancelled => {
                                if let Some(core) = &self.core {
                                    core.cancel_mixer_drag(target, initial_pan);
                                    for (id, initial) in &linked {
                                        core.cancel_mixer_drag(
                                            MixerDragTarget::TrackPan(*id),
                                            *initial,
                                        );
                                    }
                                    self.master_gain.set(core.master_gain());
                                }
                            }
                            _ => {}
                        }
                    }
                }
                MixerGesture::Send {
                    drag,
                    press_y,
                    moved,
                } => {
                    if let Some(core) = &self.core {
                        let displacement = press_y - event.y;
                        let did_move = moved || displacement.abs() >= 3.0;
                        let initial_gain = drag.gain();
                        let drag_gain = (initial_gain + (displacement / 60.0) as f32)
                            .clamp(0.0, initial_gain.max(1.0));
                        match event.phase {
                            CanvasPointerPhase::Moved if did_move => {
                                core.preview_mixer_send_drag(drag, drag_gain);
                                self.status.set(format!("SEND {:.0}%", drag_gain * 100.0));
                                self.mixer_gesture = Some(MixerGesture::Send {
                                    drag,
                                    press_y,
                                    moved: true,
                                });
                            }
                            CanvasPointerPhase::Up => {
                                let gain = if did_move {
                                    drag_gain
                                } else if initial_gain > 0.0 {
                                    0.0
                                } else {
                                    1.0
                                };
                                core.finish_mixer_send_drag(drag, gain);
                            }
                            CanvasPointerPhase::Cancelled if moved => {
                                core.cancel_mixer_send_drag(drag)
                            }
                            _ => {}
                        }
                    }
                }
            }
            if matches!(
                event.phase,
                CanvasPointerPhase::Up | CanvasPointerPhase::Cancelled
            ) {
                self.mixer_gesture = None;
                self.mixer_active_linked.clear();
                if let Some(core) = &self.core {
                    self.refresh_arrange_state(core);
                }
            }
            return true;
        }

        if self.strip_eq_drag.is_some() {
            return self.on_strip_eq_pointer(event);
        }
        if event.phase != CanvasPointerPhase::Down
            || event
                .button
                .is_some_and(|button| button != ame_ui::event::PointerButton::Primary)
        {
            return hover_changed;
        }
        if self.on_strip_eq_pointer(event.clone()) {
            return true;
        }

        let all_tracks = self.tracks.get();
        let columns = mixer_columns(&all_tracks);
        let x = event.x - 2.0;
        if x < 0.0 {
            return hover_changed;
        }
        let logical_x = x / scale_x;
        let master_column = columns.len();
        let raw_column = (logical_x / 63.0).floor() as usize;
        // The master strip is 144 logical units wide; treating it as one
        // 63-unit channel makes its fader (at x=78) fall into a phantom
        // column. Keep the whole master region on a single hit target.
        let (column, local_x) = if logical_x >= master_column as f64 * 63.0 {
            (master_column, logical_x - master_column as f64 * 63.0)
        } else {
            (raw_column, logical_x - raw_column as f64 * 63.0)
        };

        // PRE/POST chips under the send wells: click-only tap-point
        // toggles, tested before the wells arm a level drag so a press
        // on a chip never starts (or is mistaken for) a gain gesture.
        // The arrange lock refuses the edit; an engine refusal (e.g. the
        // slot has no live send to re-tap) surfaces the same FAILED
        // feedback through `engine_checked`, never silently.
        if full
            && (MIXER_SEND_CHIP_TOP..=MIXER_SEND_CHIP_BOTTOM).contains(&event.y)
            && column < master_column
            && !is_mixer_return(columns[column].1)
        {
            let slot = (0..2).find(|slot| {
                let (left, right) = mixer_send_chip_local_x(*slot);
                (left..=right).contains(&local_x)
            });
            if let (Some(slot), Some(destination)) = (
                slot,
                slot.and_then(|slot| aux_send_dest_ids(&all_tracks).get(slot).copied()),
            ) {
                let source = columns[column].1.id;
                let report = self.transport_feedback.clone();
                if self.arrange_locked.get() {
                    engine_checked(false, "Toggle send pre-fader", move |msg| {
                        report.set(Some(msg));
                    });
                    return true;
                }
                match &self.core {
                    Some(core) => {
                        // Same read the paint labels from: gain and tap
                        // of the live route, (0, POST) when there is none.
                        // An enabled route always carries gain > 0 core-side.
                        let (gain, pre_fader) = compute_strip_sends(&all_tracks, Some(core))
                            .into_iter()
                            .find(|summary| summary.track_id == source)
                            .map(|summary| summary.gains[slot])
                            .unwrap_or((0.0, false));
                        let report = self.transport_feedback.clone();
                        if engine_checked(
                            core.set_send_route(source, destination, gain, !pre_fader, gain > 0.0),
                            "Toggle send pre-fader",
                            move |msg| report.set(Some(msg)),
                        ) {
                            self.refresh_arrange_state(core);
                        }
                    }
                    None => {
                        engine_checked(false, "Toggle send pre-fader", move |msg| {
                            report.set(Some(msg));
                        });
                    }
                }
                return true;
            }
        }

        // The two compact send cells are only painted on the tall Mix page.
        if full
            && (MIXER_SEND_WELL_TOP..=MIXER_SEND_WELL_BOTTOM).contains(&event.y)
            && column < master_column
            && !is_mixer_return(columns[column].1)
        {
            let slot = if (4.0..=26.0).contains(&local_x) {
                Some(0)
            } else if (32.0..=54.0).contains(&local_x) {
                Some(1)
            } else {
                None
            };
            if let Some(drag) = slot.and_then(|slot| {
                let destination = aux_send_dest_ids(&all_tracks).get(slot).copied()?;
                self.core
                    .as_ref()?
                    .begin_mixer_send_drag(columns[column].1.id, destination)
            }) {
                self.mixer_gesture = Some(MixerGesture::Send {
                    drag,
                    press_y: event.y,
                    moved: false,
                });
                return true;
            }
        }

        // Mute, solo and record-arm buttons are live engine controls.
        // M/S are immediate Down toggles (no drag gesture to commit):
        // on a linked strip the pressed strip's flipped state becomes
        // the whole set's state in one undo transaction; unlinked
        // strips and returns keep the plain single-track toggle, and
        // record-arm is never linked.
        if full && column < master_column && (21.0..=39.0).contains(&event.y) {
            let control = match local_x {
                6.0..=20.0 => Some(0),
                23.0..=37.0 => Some(1),
                40.0..=54.0 => Some(2),
                _ => None,
            };
            if let (Some(control), Some(core)) = (control, &self.core) {
                let track = columns[column].1;
                match control {
                    0 | 1 => {
                        let mute = control == 0;
                        let target = if mute { !track.muted } else { !track.solo };
                        let partners = if is_mixer_return(track) {
                            Vec::new()
                        } else {
                            self.mixer_linked_toggle_partners(track.id)
                        };
                        if partners.is_empty() {
                            // The checked facades are what the legacy
                            // void setters wrap, so a live toggle is
                            // unchanged; a refusal (e.g. the track left
                            // the engine since the mirror was published)
                            // reports like the linked toggle above and
                            // the record-arm sibling below instead of
                            // dying silently.
                            let report = self.transport_feedback.clone();
                            if mute {
                                engine_checked(
                                    core.set_mute_checked(track.id, target),
                                    "Mute track",
                                    move |msg| report.set(Some(msg)),
                                );
                            } else {
                                engine_checked(
                                    core.set_solo_checked(track.id, target),
                                    "Solo track",
                                    move |msg| report.set(Some(msg)),
                                );
                            }
                        } else {
                            self.apply_linked_mute_solo_toggle(
                                core, track.id, target, &partners, mute,
                            );
                        }
                    }
                    _ => {
                        let report = self.transport_feedback.clone();
                        engine_checked(
                            core.set_track_armed(track.id, !track.record_armed),
                            "Arm track",
                            move |msg| report.set(Some(msg)),
                        );
                    }
                }
                self.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                return true;
            }
        }

        // Gain-link chip at the pan label row's right edge: toggles
        // this channel strip's membership in the session link set.
        // Tested before the pan rail (whose band overlaps the chip's
        // lower corner in the dock layout) and never on returns or
        // the master strip. Membership alone moves nothing; it takes
        // effect on the next gain or pan drag — or mute/solo toggle —
        // on any linked strip. A set left over from a previous
        // project is reconciled (cleared) first, so this press links
        // in the current project instead of toggling stale ids.
        if column < master_column
            && !is_mixer_return(columns[column].1)
            && (MIXER_LINK_CHIP_LEFT..=MIXER_LINK_CHIP_RIGHT).contains(&local_x)
            && (mixer_link_chip_top(full)..=mixer_link_chip_top(full) + MIXER_LINK_CHIP_HEIGHT)
                .contains(&event.y)
        {
            let track = columns[column].1;
            let mut linked = self.mixer_linked_scoped();
            let now_linked = if let Some(position) = linked.iter().position(|id| *id == track.id) {
                linked.remove(position);
                false
            } else {
                linked.push(track.id);
                true
            };
            self.mixer_linked_tracks.set(linked);
            self.status.set(format!(
                "{} — {}",
                if now_linked { "LINKED" } else { "UNLINKED" },
                track.name.to_uppercase()
            ));
            return true;
        }

        // Pan rail and thumb share the same mapping, including auxiliary
        // returns. Track identity remains fixed for the length of the drag.
        let pan_y = if full { 57.0 } else { 49.0 };
        if column < master_column
            && (pan_y - 8.0..=pan_y + 8.0).contains(&event.y)
            && (20.0..=58.0).contains(&local_x)
        {
            let track = columns[column].1;
            let target = MixerDragTarget::TrackPan(track.id);
            let Some(initial_pan) = self
                .core
                .as_ref()
                .and_then(|core| core.mixer_drag_value(target))
            else {
                return false;
            };
            let pan = (((local_x - 22.0) / 34.0) * 2.0 - 1.0).clamp(-1.0, 1.0) as f32;
            // Partners are captured on press (ids + press drag
            // values), so toggling links mid-drag cannot change
            // this gesture's reach. Returns carry no LK chip and
            // are excluded at capture (even if a rename put one in
            // the set), so they keep the plain single-track drag.
            let linked = self.mixer_linked_partners(track.id, MixerDragTarget::TrackPan);
            self.mixer_active_linked = linked.clone();
            let applied = self.preview_mixer_value(target, pan);
            let delta = Self::applied_linked_delta(applied, pan, initial_pan);
            self.preview_linked_delta(MixerDragTarget::TrackPan, delta, &linked, (-1.0, 1.0));
            let origin_x = 2.0 + column as f64 * 63.0 * scale_x;
            self.mixer_gesture = Some(MixerGesture::Pan {
                track_id: track.id,
                scale_x,
                origin_x,
                initial_pan,
            });
            return true;
        }

        // Hit the complete visible fader cap/rail, not a narrower region to
        // one side of it. Master is 144 units wide and owns its own fader.
        if (top - 12.0..=bottom + 12.0).contains(&event.y) {
            let target = if column < master_column && (17.0..=39.0).contains(&local_x) {
                Some(Some(columns[column].1.id))
            } else if column == master_column && (69.0..=101.0).contains(&local_x) {
                Some(None)
            } else {
                None
            };
            if let Some(track_id) = target {
                let target =
                    track_id.map_or(MixerDragTarget::MasterFader, MixerDragTarget::TrackFader);
                let Some(initial_gain) = self
                    .core
                    .as_ref()
                    .and_then(|core| core.mixer_drag_value(target))
                else {
                    return false;
                };
                // Partners are captured on press (ids + press drag
                // values), so toggling links mid-drag cannot change
                // this gesture's reach.
                let linked = track_id.map_or_else(Vec::new, |id| {
                    self.mixer_linked_partners(id, MixerDragTarget::TrackFader)
                });
                self.mixer_active_linked = linked.clone();
                self.mixer_gesture = Some(MixerGesture::Fader {
                    track_id,
                    top,
                    bottom,
                    initial_gain,
                });
                let gain = fader_gain(1.0 - (event.y - top) / (bottom - top).max(1.0));
                let applied = self.preview_mixer_value(target, gain);
                let delta = Self::applied_linked_delta(applied, gain, initial_gain);
                self.preview_linked_delta(MixerDragTarget::TrackFader, delta, &linked, (0.0, 2.0));
                return true;
            }
        }

        // Plugin chips select the corresponding processor in the inspector.
        if full
            && column < master_column
            && (height - 74.0..=height - 60.0).contains(&event.y)
            && (4.0..58.0).contains(&local_x)
        {
            let slot = ((local_x - 4.0) / 13.5).floor() as usize;
            let track = columns[column].1;
            if track.plugin_types.get(slot).is_some() {
                self.piano_track.set(track.id);
                self.selected_plugin.set(slot as u32);
                return true;
            }
        }

        hover_changed
    }

}
