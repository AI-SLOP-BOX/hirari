//! Pointer handling for the mixer canvas. Hit regions and drags use the same
//! strip dimensions as `draw_mixer`, and gestures retain engine IDs rather
//! than fragile positions in a changing track list.
use crate::ameui::shell::draw_mixer::{
    aux_send_dest_ids, compute_strip_sends, fader_gain, is_mixer_return, mixer_columns,
    mixer_fader_extent, mixer_full_layout, mixer_link_chip_top, mixer_send_chip_local_x,
    MIXER_HOVER_MASTER, MIXER_LINK_CHIP_HEIGHT, MIXER_LINK_CHIP_LEFT, MIXER_LINK_CHIP_RIGHT,
    MIXER_SEND_CHIP_BOTTOM, MIXER_SEND_CHIP_TOP, MIXER_SEND_WELL_BOTTOM, MIXER_SEND_WELL_TOP,
};
use crate::ameui::*;
use hirari_core_bridge::{MixerDragTarget, MixerSendDrag};

#[derive(Clone, Copy, Debug)]
pub(in crate::ameui) enum MixerGesture {
    Fader {
        track_id: Option<u32>,
        top: f64,
        bottom: f64,
        initial_gain: f32,
    },
    Pan {
        track_id: u32,
        scale_x: f64,
        origin_x: f64,
        initial_pan: f32,
    },
    Send {
        drag: MixerSendDrag,
        press_y: f64,
        moved: bool,
    },
}

/// Core `load_generation` from the editor-open-slots envelope — the
/// public envelope the diagnostics poll already parses. It bumps only
/// at project-commit points (load finalize, legacy load, backup
/// restore, new project, completed rollbacks), never on in-project
/// edits, so it scopes the link set to one project without touching
/// within-project link semantics (round-34 P2-7). No new core API:
/// the counter itself is `pub(crate)` core-side.
fn mixer_link_load_generation(core: &HirariCore) -> Option<u64> {
    serde_json::from_str::<serde_json::Value>(&core.plugin_editor_open_slots_json())
        .ok()?
        .get("load_generation")?
        .as_u64()
}

impl HirariAmeApp {
    /// Preview one requested drag value and return the APPLIED value
    /// the core actually previewed: for a fader that is the
    /// stack-scaled, base-clamped gain (`track_fader_values(...).0`
    /// inside `preview_mixer_drag`), for pan/master the requested
    /// value itself. `None` when no core is attached or the preview
    /// is refused. Linked drags derive their delta from this applied
    /// value (see `applied_linked_delta`), mirroring pan — where
    /// applied and requested coincide — so a saturated stack primary
    /// whose applied gain no longer moves cannot drag its partners
    /// past its own actual movement (round-34 P3-7).
    fn preview_mixer_value(&self, target: MixerDragTarget, value: f32) -> Option<f32> {
        let applied = self
            .core
            .as_ref()
            .and_then(|core| core.preview_mixer_drag(target, value))?;
        let (id, pan) = match target {
            MixerDragTarget::TrackFader(id) => (id, false),
            MixerDragTarget::TrackPan(id) => (id, true),
            MixerDragTarget::MasterFader => {
                self.master_gain.set(applied);
                return Some(applied);
            }
        };
        self.tracks.update(|tracks| {
            if let Some(track) = tracks.iter_mut().find(|track| track.id == id) {
                if pan {
                    track.pan = applied;
                } else {
                    track.volume = applied;
                }
            }
        });
        Some(applied)
    }

    /// The linked partners' delta for one drag step/commit, in
    /// APPLIED space: the primary's applied value now (the preview
    /// return above; the requested value when no preview applied,
    /// preserving the pre-fix fallback) minus the applied value
    /// captured on press (`mixer_drag_value`, the engine volume).
    /// In the stack-saturated region the primary's applied gain is
    /// pinned at `2 * multiplier` while the requested value keeps
    /// rising, so this delta — unlike the requested one — is zero
    /// there and partners stay put; where the primary is
    /// unsaturated applied and requested deltas coincide.
    fn applied_linked_delta(applied: Option<f32>, requested: f32, initial_applied: f32) -> f32 {
        applied.unwrap_or(requested) - initial_applied
    }

    /// The link set scoped to the current project: when the core
    /// load generation has moved past the stamped one, the set was
    /// built in a previous project (whose track ids restart here),
    /// so it is cleared and the stamp advances. Called at every
    /// partner capture and at the LK toggle; a missing core or an
    /// unparseable envelope keeps the set untouched.
    fn mixer_linked_scoped(&self) -> Vec<u32> {
        match self
            .core
            .as_ref()
            .and_then(|core| mixer_link_load_generation(core))
        {
            Some(generation) => {
                if generation != self.mixer_linked_generation.get() {
                    self.mixer_linked_generation.set(generation);
                    self.mixer_linked_tracks.set(Vec::new());
                }
            }
            None => {
                // Fail-open with a signal (round-35 P3): today the
                // envelope always emits load_generation as u64, so an
                // unparseable envelope means a shape change — warn
                // instead of silently keeping the possibly-stale set
                // (the round-34 P2-7 protection would regress quietly).
                // Core-absent startup keeps the prior quiet behavior.
                if self.core.is_some() {
                    log::warn!(
                        "mixer link scoping: load_generation unreadable from \
                         editor-open slots envelope; keeping link set as-is"
                    );
                }
            }
        }
        self.mixer_linked_tracks.get()
    }

    /// Linked partners for a drag on `primary`: every other
    /// non-return id in the session link set that still exists,
    /// with the drag value it held on press (`target` selects the
    /// fader or pan control, so gain and pan drags share one link
    /// set and one capture rule). Empty when the primary itself is
    /// unlinked — an unlinked control moves alone even if other
    /// tracks are linked among themselves — when the primary is a
    /// return, and when no core is attached. Returns never carry
    /// an LK chip and cannot be linked directly, so a return id
    /// that reaches the set (e.g. a linked track renamed to a
    /// return name afterwards) can neither receive nor carry
    /// linked moves on ANY parameter — the same exclusion
    /// `mixer_linked_toggle_partners` has always applied to
    /// mute/solo (round-34 P3-7).
    fn mixer_linked_partners(
        &self,
        primary: u32,
        target: fn(u32) -> MixerDragTarget,
    ) -> Vec<(u32, f32)> {
        let Some(core) = &self.core else {
            return Vec::new();
        };
        let linked = self.mixer_linked_scoped();
        if !linked.contains(&primary) {
            return Vec::new();
        }
        let tracks = self.tracks.get();
        if tracks
            .iter()
            .find(|track| track.id == primary)
            .is_some_and(is_mixer_return)
        {
            return Vec::new();
        }
        linked
            .iter()
            .copied()
            .filter(|id| *id != primary)
            .filter(|id| {
                tracks
                    .iter()
                    .any(|track| track.id == *id && !is_mixer_return(track))
            })
            .filter_map(|id| {
                core.mixer_drag_value(target(id))
                    .map(|initial| (id, initial))
            })
            .collect()
    }

    /// Preview the linked partners at their press values plus the
    /// primary's APPLIED delta so far (`applied_linked_delta`),
    /// clamped to the control's range: the fader's 0..=2 (the range
    /// `track_fader_values` admits core-side) or pan's -1..=1 (the
    /// range the core routing preview admits). Partner previews
    /// go through the same stack-applied preview as any drag, so a
    /// stack-member partner saturates at its own applied cap.
    fn preview_linked_delta(
        &self,
        target: fn(u32) -> MixerDragTarget,
        applied_delta: f32,
        linked: &[(u32, f32)],
        range: (f32, f32),
    ) {
        for (id, initial) in linked {
            let _ = self.preview_mixer_value(
                target(*id),
                (initial + applied_delta).clamp(range.0, range.1),
            );
        }
    }

    /// Linked partners for a mute/solo toggle on `primary`: every
    /// other non-return id in the session link set that still
    /// exists. Empty when the primary is unlinked — an unlinked
    /// strip toggles alone even if other tracks are linked among
    /// themselves. Returns are never linkable partners (the LK
    /// chip refuses them), so a return id reaching the set can
    /// never receive or carry a linked toggle either.
    fn mixer_linked_toggle_partners(&self, primary: u32) -> Vec<u32> {
        let linked = self.mixer_linked_scoped();
        if !linked.contains(&primary) {
            return Vec::new();
        }
        let tracks = self.tracks.get();
        if tracks
            .iter()
            .find(|track| track.id == primary)
            .is_some_and(is_mixer_return)
        {
            return Vec::new();
        }
        linked
            .iter()
            .copied()
            .filter(|id| *id != primary)
            .filter(|id| {
                tracks
                    .iter()
                    .any(|track| track.id == *id && !is_mixer_return(track))
            })
            .collect()
    }

    /// Apply one linked mute/solo toggle: the pressed strip's new
    /// state (`target`, the flip of its own state) is set
    /// identically on the primary and every linked partner, inside
    /// one undo transaction. The checked setters record through
    /// `record_undo` into `hirari_undo_manager_record`, whose
    /// `record` collects into the open transaction when one is
    /// active, so a single undo restores each strip's own prior
    /// state (a mixed set un-mixes exactly) — the same grouping
    /// the linked fader/pan commits use. A refused setter aborts
    /// the transaction, rolling back the strips already applied.
    ///
    /// Solo model: the engine is solo-in-place with independent
    /// per-track flags — the render block collects every soloed
    /// track into `solo_nodes` and gates the rest on `any_solo`
    /// (`Gating` in `engine_block_host`, gathered in
    /// `engine_block_ffi`), so multiple solos coexist and there is
    /// no exclusive/AFL solo mode to mirror. A linked solo toggle
    /// therefore sets the group's flags identically, like mute,
    /// and leaves every non-linked strip — soloed or not —
    /// untouched; it does not unsolo the rest of the desk.
    fn apply_linked_mute_solo_toggle(
        &self,
        core: &HirariCore,
        primary: u32,
        target: bool,
        partners: &[u32],
        mute: bool,
    ) {
        let report = self.transport_feedback.clone();
        let (label, what) = if mute {
            ("Linked Mute Toggle", "Linked mute toggle")
        } else {
            ("Linked Solo Toggle", "Linked solo toggle")
        };
        core.begin_undo_transaction(label);
        let set = |id: u32| {
            if mute {
                core.set_mute_checked(id, target)
            } else {
                core.set_solo_checked(id, target)
            }
        };
        let mut committed = set(primary);
        for &id in partners {
            committed = set(id) && committed;
        }
        if committed {
            end_undo_checked(core, what, move |msg| report.set(Some(msg)));
        } else {
            abort_undo_checked(core, what, move |msg| report.set(Some(msg)));
        }
    }

    /// Live readout while a fader or pan drag is in flight: the strip
    /// name with the applied dB/pan value, shown on the status line like
    /// the arrange clip drag telemetry.
    fn report_mixer_drag_status(&self, target: MixerDragTarget, value: f32) {
        let db = |gain: f32| {
            if gain <= 0.000_001 {
                "−∞ dB".to_owned()
            } else {
                format!("{:.1} dB", 20.0 * gain.log10())
            }
        };
        let track_name = |id: u32| {
            self.tracks
                .get()
                .into_iter()
                .find(|track| track.id == id)
                .map(|track| track.name.to_uppercase())
                .unwrap_or_else(|| format!("#{id}"))
        };
        match target {
            MixerDragTarget::TrackFader(id) => {
                self.status
                    .set(format!("FADER {} {}", track_name(id), db(value)));
            }
            MixerDragTarget::MasterFader => {
                self.status.set(format!("MASTER FADER {}", db(value)));
            }
            MixerDragTarget::TrackPan(id) => {
                let pan = if value.abs() < 0.005 {
                    "CENTER".to_owned()
                } else {
                    format!("{value:+.2}")
                };
                self.status.set(format!("PAN {} {pan}", track_name(id)));
            }
        }
    }

    fn update_mixer_drag(
        &self,
        phase: CanvasPointerPhase,
        target: MixerDragTarget,
        initial: f32,
        value: f32,
    ) {
        let Some(core) = &self.core else {
            return;
        };
        match phase {
            CanvasPointerPhase::Moved => {
                if let Some(applied) = self.preview_mixer_value(target, value) {
                    self.report_mixer_drag_status(target, applied);
                }
            }
            CanvasPointerPhase::Up => {
                core.finish_mixer_drag(target, initial, value);
                self.master_gain.set(core.master_gain());
            }
            CanvasPointerPhase::Cancelled => {
                core.cancel_mixer_drag(target, initial);
                self.master_gain.set(core.master_gain());
            }
            _ => {}
        }
    }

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

#[cfg(test)]
mod tests {
    use super::*;

    fn pointer(phase: CanvasPointerPhase, x: f64, y: f64) -> CanvasPointerEvent {
        CanvasPointerEvent {
            phase,
            kind: ame_ui::app::CanvasPointerKind::Mouse,
            pointer_id: None,
            x,
            y,
            button: Some(ame_ui::event::PointerButton::Primary),
            pressure: None,
            tilt: None,
            coalesced_samples: Vec::new(),
            modifiers: Default::default(),
            click_count: 1,
            space_pressed: false,
            delta_x: 0.0,
            delta_y: 0.0,
            locked: false,
        }
    }

    #[test]
    fn master_fader_hit_area_spans_the_wide_master_strip() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let tracks = app.tracks.get();
        let columns = mixer_columns(&tracks);
        let scale = 1.6_f64;
        app.mixer_canvas_scale_x = scale as f32;
        app.mixer_canvas_height = 700.0;

        // The master fader is 78 units into a 144-unit strip. At this x a
        // naive 63-unit column calculation would incorrectly hit column N+1.
        let x = 2.0 + (columns.len() as f64 * 63.0 + 78.0) * scale;
        let handled = app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, 80.0));

        assert!(handled);
        assert!(app.master_gain.get() > 1.7);
    }

    #[test]
    fn mixer_fader_pan_and_master_drag_commit_once_or_cancel() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let track_id = core.add_audio_track();
        assert_ne!(track_id, 0);
        app.refresh_arrange_state(&core);
        let tracks = app.tracks.get();
        let columns = mixer_columns(&tracks);
        assert_eq!(columns[0].1.id, track_id);
        let scale = 1.6_f64;
        app.mixer_canvas_scale_x = scale as f32;
        app.mixer_canvas_height = 700.0;
        let master_x = 2.0 + (columns.len() as f64 * 63.0 + 78.0) * scale;
        let gestures = [
            (
                MixerDragTarget::TrackFader(track_id),
                [
                    (2.0 + 28.0 * scale, 90.0),
                    (2.0 + 28.0 * scale, 225.0),
                    (2.0 + 28.0 * scale, 380.0),
                    (2.0 + 28.0 * scale, 540.0),
                ],
            ),
            (
                MixerDragTarget::TrackPan(track_id),
                [
                    (2.0 + 24.0 * scale, 57.0),
                    (2.0 + 29.0 * scale, 57.0),
                    (2.0 + 44.0 * scale, 57.0),
                    (2.0 + 53.0 * scale, 57.0),
                ],
            ),
            (
                MixerDragTarget::MasterFader,
                [
                    (master_x, 90.0),
                    (master_x, 225.0),
                    (master_x, 380.0),
                    (master_x, 540.0),
                ],
            ),
        ];
        for (target, [first, second, third, last]) in gestures {
            let before = core.mixer_drag_value(target).unwrap();
            let history = core.undo_depth();
            let redo = core.redo_depth();
            for (phase, (x, y)) in [
                (CanvasPointerPhase::Down, first),
                (CanvasPointerPhase::Moved, second),
                (CanvasPointerPhase::Cancelled, last),
            ] {
                assert!(app.on_mixer_pointer(pointer(phase, x, y)));
                assert_eq!(core.undo_depth(), history);
                assert_eq!(core.redo_depth(), redo);
                if phase == CanvasPointerPhase::Moved {
                    assert_ne!(core.mixer_drag_value(target), Some(before));
                }
            }
            assert_eq!(core.mixer_drag_value(target), Some(before));
            for (phase, (x, y)) in [
                (CanvasPointerPhase::Down, first),
                (CanvasPointerPhase::Moved, second),
                (CanvasPointerPhase::Moved, third),
            ] {
                assert!(app.on_mixer_pointer(pointer(phase, x, y)));
                assert_eq!(core.undo_depth(), history);
            }
            let last_preview = core.mixer_drag_value(target);
            assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, last.0, last.1)));
            let after = core.mixer_drag_value(target);
            assert_ne!(after, Some(before));
            assert_ne!(
                after, last_preview,
                "the release position is the final value"
            );
            assert_eq!(core.undo_depth(), history + 1);
            core.undo();
            assert_eq!(core.mixer_drag_value(target), Some(before));
            core.redo();
            assert_eq!(core.mixer_drag_value(target), after);
        }
    }

    #[test]
    fn mixer_drag_reports_live_telemetry() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let track_id = core.add_audio_track();
        assert_ne!(track_id, 0);
        app.refresh_arrange_state(&core);
        let tracks = app.tracks.get();
        let columns = mixer_columns(&tracks);
        assert_eq!(columns[0].1.id, track_id);
        let scale = 1.6_f64;
        app.mixer_canvas_scale_x = scale as f32;
        app.mixer_canvas_height = 700.0;
        let name = columns[0].1.name.to_uppercase();
        let fader_x = 2.0 + 28.0 * scale;
        let master_x = 2.0 + (columns.len() as f64 * 63.0 + 78.0) * scale;

        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, fader_x, 90.0)));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Moved, fader_x, 225.0)));
        let fader_status = app.status.get();
        assert!(
            fader_status.starts_with(&format!("FADER {name} ")),
            "unexpected fader telemetry: {fader_status}"
        );
        assert!(fader_status.ends_with(" dB"));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Cancelled, fader_x, 225.0)));

        let pan_x = 2.0 + 44.0 * scale;
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, pan_x, 57.0)));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Moved, 2.0 + 24.0 * scale, 57.0)));
        let pan_status = app.status.get();
        assert!(
            pan_status.starts_with(&format!("PAN {name} ")),
            "unexpected pan telemetry: {pan_status}"
        );
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Cancelled, pan_x, 57.0)));

        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, master_x, 90.0)));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Moved, master_x, 225.0)));
        assert!(app.status.get().starts_with("MASTER FADER "));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Cancelled, master_x, 225.0)));
    }

    #[test]
    fn linked_fader_drag_moves_only_linked_by_the_same_delta_and_undoes_once() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let mut ids = Vec::new();
        for volume in [0.5, 0.8, 0.3] {
            let id = core.add_audio_track();
            assert_ne!(id, 0);
            assert!(core.set_volume(id, volume));
            ids.push(id);
        }
        app.refresh_arrange_state(&core);
        let tracks_snapshot = app.tracks.get();
        let columns = mixer_columns(&tracks_snapshot);
        let ids: Vec<u32> = ids
            .iter()
            .map(|id| {
                columns
                    .iter()
                    .find(|(_, track)| *id == track.id)
                    .map(|(_, track)| track.id)
                    .expect("added track is a mixer column")
            })
            .collect();
        let column_of = |app: &HirariAmeApp, id: u32| {
            mixer_columns(&app.tracks.get())
                .iter()
                .position(|(_, track)| track.id == id)
                .expect("track has a column")
        };
        let scale = 1.6_f64;
        app.mixer_canvas_scale_x = scale as f32;
        app.mixer_canvas_height = 700.0;
        let link_chip = |app: &HirariAmeApp, id: u32| {
            let column = column_of(app, id) as f64;
            (
                2.0 + (column * 63.0 + (MIXER_LINK_CHIP_LEFT + MIXER_LINK_CHIP_RIGHT) / 2.0)
                    * scale,
                mixer_link_chip_top(true) + MIXER_LINK_CHIP_HEIGHT / 2.0,
            )
        };
        let fader_x =
            |app: &HirariAmeApp, id: u32| 2.0 + (column_of(app, id) as f64 * 63.0 + 28.0) * scale;
        let gain = |id: u32| {
            core.mixer_drag_value(MixerDragTarget::TrackFader(id))
                .unwrap()
        };
        let (a, b, c) = (ids[0], ids[1], ids[2]);
        assert_eq!([gain(a), gain(b), gain(c)], [0.5, 0.8, 0.3]);

        // Link A and B through their real LK chips; C stays unlinked.
        for id in [a, b] {
            let (x, y) = link_chip(&app, id);
            assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, y)));
        }
        assert_eq!(app.mixer_linked_tracks.get(), vec![a, b]);
        assert_eq!([gain(a), gain(b), gain(c)], [0.5, 0.8, 0.3]);

        // Drag A's fader: B follows by the same delta, C never moves,
        // and the whole gesture is exactly one undo entry.
        let before = [gain(a), gain(b), gain(c)];
        let depth = core.undo_depth();
        let x = fader_x(&app, a);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, 300.0)));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Moved, x, 350.0)));
        assert_eq!(core.undo_depth(), depth);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, x, 380.0)));
        let after = [gain(a), gain(b), gain(c)];
        let delta_a = after[0] - before[0];
        assert!(delta_a.abs() > 0.05, "the drag must actually move A");
        assert!(
            ((after[1] - before[1]) - delta_a).abs() < 0.0001,
            "linked B must follow A's delta: {:?} -> {:?}",
            before,
            after
        );
        assert_eq!(after[2], before[2], "unlinked C must be untouched");
        assert_eq!(core.undo_depth(), depth + 1);
        core.undo();
        assert_eq!(
            [gain(a), gain(b), gain(c)],
            before,
            "one undo restores the primary and the linked partner together"
        );
        core.redo();
        assert_eq!([gain(a), gain(b), gain(c)], after);

        // Unlink B: the next A drag leaves B alone.
        let (x_chip, y_chip) = link_chip(&app, b);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x_chip, y_chip)));
        assert_eq!(app.mixer_linked_tracks.get(), vec![a]);
        let before = [gain(a), gain(b), gain(c)];
        let depth = core.undo_depth();
        let x = fader_x(&app, a);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, 300.0)));
        // Release at a different height than the first drag ended at,
        // so A's net change is nonzero (a no-net-change release
        // records no undo entry by design).
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, x, 450.0)));
        assert_ne!(gain(a), before[0]);
        assert_eq!(gain(b), before[1], "unlinked B must stop following A");
        assert_eq!(gain(c), before[2]);
        assert_eq!(core.undo_depth(), depth + 1);
        core.undo();
        assert_eq!(gain(a), before[0]);

        // Re-link B and cancel a drag mid-flight: both previews roll
        // back and no history entry is recorded.
        let (x_chip, y_chip) = link_chip(&app, b);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x_chip, y_chip)));
        let before = [gain(a), gain(b), gain(c)];
        let depth = core.undo_depth();
        let x = fader_x(&app, a);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, 300.0)));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Moved, x, 350.0)));
        assert_ne!(gain(b), before[1], "the linked preview must be live");
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Cancelled, x, 350.0)));
        assert_eq!(
            [gain(a), gain(b), gain(c)],
            before,
            "cancel restores the primary and the linked partner"
        );
        assert_eq!(core.undo_depth(), depth);
    }

    #[test]
    fn linked_pan_drag_moves_only_linked_by_the_same_delta_and_undoes_once() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let mut ids = Vec::new();
        for pan in [0.0, 0.25, -0.5] {
            let id = core.add_audio_track();
            assert_ne!(id, 0);
            core.set_track_pan(id, pan);
            ids.push(id);
        }
        app.refresh_arrange_state(&core);
        let tracks_snapshot = app.tracks.get();
        let columns = mixer_columns(&tracks_snapshot);
        let ids: Vec<u32> = ids
            .iter()
            .map(|id| {
                columns
                    .iter()
                    .find(|(_, track)| *id == track.id)
                    .map(|(_, track)| track.id)
                    .expect("added track is a mixer column")
            })
            .collect();
        let column_of = |app: &HirariAmeApp, id: u32| {
            mixer_columns(&app.tracks.get())
                .iter()
                .position(|(_, track)| track.id == id)
                .expect("track has a column")
        };
        let scale = 1.6_f64;
        app.mixer_canvas_scale_x = scale as f32;
        app.mixer_canvas_height = 700.0;
        let link_chip = |app: &HirariAmeApp, id: u32| {
            let column = column_of(app, id) as f64;
            (
                2.0 + (column * 63.0 + (MIXER_LINK_CHIP_LEFT + MIXER_LINK_CHIP_RIGHT) / 2.0)
                    * scale,
                mixer_link_chip_top(true) + MIXER_LINK_CHIP_HEIGHT / 2.0,
            )
        };
        // The pan rail spans local x 22..56 mapped to -1..1, so 39 is center.
        let pan_x = |app: &HirariAmeApp, id: u32, local: f64| {
            2.0 + (column_of(app, id) as f64 * 63.0 + local) * scale
        };
        let pan = |id: u32| {
            core.mixer_drag_value(MixerDragTarget::TrackPan(id))
                .unwrap()
        };
        let (a, b, c) = (ids[0], ids[1], ids[2]);
        assert_eq!([pan(a), pan(b), pan(c)], [0.0, 0.25, -0.5]);

        // Link A and B through their real LK chips; C stays unlinked.
        for id in [a, b] {
            let (x, y) = link_chip(&app, id);
            assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, y)));
        }
        assert_eq!(app.mixer_linked_tracks.get(), vec![a, b]);
        assert_eq!([pan(a), pan(b), pan(c)], [0.0, 0.25, -0.5]);

        // Drag A's pan right: B follows by the same delta, C never
        // moves, and the whole gesture is exactly one undo entry.
        let before = [pan(a), pan(b), pan(c)];
        let depth = core.undo_depth();
        assert!(app.on_mixer_pointer(pointer(
            CanvasPointerPhase::Down,
            pan_x(&app, a, 39.0),
            57.0
        )));
        assert!(app.on_mixer_pointer(pointer(
            CanvasPointerPhase::Moved,
            pan_x(&app, a, 48.0),
            57.0
        )));
        assert_eq!(core.undo_depth(), depth);
        assert_ne!(pan(b), before[1], "the linked preview must be live");
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, pan_x(&app, a, 50.0), 57.0)));
        let after = [pan(a), pan(b), pan(c)];
        let delta_a = after[0] - before[0];
        assert!(delta_a.abs() > 0.05, "the drag must actually move A");
        assert!(
            ((after[1] - before[1]) - delta_a).abs() < 0.0001,
            "linked B must follow A's pan delta: {:?} -> {:?}",
            before,
            after
        );
        assert_eq!(after[2], before[2], "unlinked C must be untouched");
        assert_eq!(core.undo_depth(), depth + 1);
        core.undo();
        assert_eq!(
            [pan(a), pan(b), pan(c)],
            before,
            "one undo restores the primary and the linked partner together"
        );
        core.redo();
        assert_eq!([pan(a), pan(b), pan(c)], after);

        // A drag past the rail's right end clamps the partner at 1.0
        // instead of overshooting; the left end clamps at -1.0.
        core.set_track_pan(b, 0.8);
        assert_eq!(pan(b), 0.8);
        let before = [pan(a), pan(b), pan(c)];
        let depth = core.undo_depth();
        assert!(app.on_mixer_pointer(pointer(
            CanvasPointerPhase::Down,
            pan_x(&app, a, 39.0),
            57.0
        )));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, pan_x(&app, a, 56.0), 57.0)));
        assert!((pan(a) - 1.0).abs() < 0.0001, "A reaches the right extreme");
        assert_eq!(pan(b), 1.0, "B clamps at the right extreme");
        assert_eq!(pan(c), before[2]);
        assert_eq!(core.undo_depth(), depth + 1);
        core.undo();
        assert_eq!([pan(a), pan(b), pan(c)], before);
        core.redo();
        assert_eq!(pan(b), 1.0);

        core.set_track_pan(b, -0.8);
        assert_eq!(pan(b), -0.8);
        let before = [pan(a), pan(b), pan(c)];
        let depth = core.undo_depth();
        assert!(app.on_mixer_pointer(pointer(
            CanvasPointerPhase::Down,
            pan_x(&app, a, 39.0),
            57.0
        )));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, pan_x(&app, a, 22.0), 57.0)));
        assert!((pan(a) + 1.0).abs() < 0.0001, "A reaches the left extreme");
        assert_eq!(pan(b), -1.0, "B clamps at the left extreme");
        assert_eq!(pan(c), before[2]);
        assert_eq!(core.undo_depth(), depth + 1);
        core.undo();
        assert_eq!([pan(a), pan(b), pan(c)], before);

        // Unlink B: the next A pan drag leaves B alone.
        let (x_chip, y_chip) = link_chip(&app, b);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x_chip, y_chip)));
        assert_eq!(app.mixer_linked_tracks.get(), vec![a]);
        let before = [pan(a), pan(b), pan(c)];
        let depth = core.undo_depth();
        assert!(app.on_mixer_pointer(pointer(
            CanvasPointerPhase::Down,
            pan_x(&app, a, 39.0),
            57.0
        )));
        // Release away from the press position so A's net change is
        // nonzero (a no-net-change release records no undo entry).
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, pan_x(&app, a, 30.0), 57.0)));
        assert_ne!(pan(a), before[0]);
        assert_eq!(pan(b), before[1], "unlinked B must stop following A");
        assert_eq!(pan(c), before[2]);
        assert_eq!(core.undo_depth(), depth + 1);
        core.undo();
        assert_eq!(pan(a), before[0]);

        // Re-link B and cancel a drag mid-flight: both previews roll
        // back and no history entry is recorded.
        let (x_chip, y_chip) = link_chip(&app, b);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x_chip, y_chip)));
        core.set_track_pan(b, 0.25);
        let before = [pan(a), pan(b), pan(c)];
        let depth = core.undo_depth();
        assert!(app.on_mixer_pointer(pointer(
            CanvasPointerPhase::Down,
            pan_x(&app, a, 39.0),
            57.0
        )));
        assert!(app.on_mixer_pointer(pointer(
            CanvasPointerPhase::Moved,
            pan_x(&app, a, 48.0),
            57.0
        )));
        assert_ne!(pan(b), before[1], "the linked preview must be live");
        assert!(app.on_mixer_pointer(pointer(
            CanvasPointerPhase::Cancelled,
            pan_x(&app, a, 48.0),
            57.0
        )));
        assert_eq!(
            [pan(a), pan(b), pan(c)],
            before,
            "cancel restores the primary and the linked partner"
        );
        assert_eq!(core.undo_depth(), depth);

        // Membership changed after press cannot change this gesture's
        // reach: partners were captured at Down, so the removed B
        // still follows and the added C does not.
        core.set_track_pan(b, 0.0);
        let before = [pan(a), pan(b), pan(c)];
        let depth = core.undo_depth();
        assert!(app.on_mixer_pointer(pointer(
            CanvasPointerPhase::Down,
            pan_x(&app, a, 39.0),
            57.0
        )));
        app.mixer_linked_tracks.set(vec![a, c]);
        assert!(app.on_mixer_pointer(pointer(
            CanvasPointerPhase::Moved,
            pan_x(&app, a, 48.0),
            57.0
        )));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, pan_x(&app, a, 50.0), 57.0)));
        let after = [pan(a), pan(b), pan(c)];
        let delta_a = after[0] - before[0];
        assert!(delta_a.abs() > 0.05, "the drag must actually move A");
        assert!(
            ((after[1] - before[1]) - delta_a).abs() < 0.0001,
            "captured partner B must still follow: {:?} -> {:?}",
            before,
            after
        );
        assert_eq!(
            after[2], before[2],
            "late-linked C must not join this gesture"
        );
        assert_eq!(core.undo_depth(), depth + 1);
        core.undo();
        assert_eq!([pan(a), pan(b), pan(c)], before);
    }

    #[test]
    fn linked_fader_drag_on_saturated_stack_primary_moves_partners_by_applied_delta_only() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let mut ids = Vec::new();
        for volume in [0.8, 0.5, 0.3] {
            let id = core.add_audio_track();
            assert_ne!(id, 0);
            assert!(core.set_volume(id, volume));
            ids.push(id);
        }
        // A is a Track Stack member at multiplier 0.5: its applied
        // gain caps at 2.0 * 0.5 = 1.0 while requested values reach
        // ~2.0, and its live applied value is the 0.8 base scaled.
        let primary_raw = ids[0];
        assert!(core.upsert_track_stack(1, "Group", &[primary_raw], 0.5, false));
        app.refresh_arrange_state(&core);
        let tracks_snapshot = app.tracks.get();
        let columns = mixer_columns(&tracks_snapshot);
        let ids: Vec<u32> = ids
            .iter()
            .map(|id| {
                columns
                    .iter()
                    .find(|(_, track)| *id == track.id)
                    .map(|(_, track)| track.id)
                    .expect("added track is a mixer column")
            })
            .collect();
        let column_of = |app: &HirariAmeApp, id: u32| {
            mixer_columns(&app.tracks.get())
                .iter()
                .position(|(_, track)| track.id == id)
                .expect("track has a column")
        };
        let scale = 1.6_f64;
        app.mixer_canvas_scale_x = scale as f32;
        app.mixer_canvas_height = 700.0;
        let link_chip = |app: &HirariAmeApp, id: u32| {
            let column = column_of(app, id) as f64;
            (
                2.0 + (column * 63.0 + (MIXER_LINK_CHIP_LEFT + MIXER_LINK_CHIP_RIGHT) / 2.0)
                    * scale,
                mixer_link_chip_top(true) + MIXER_LINK_CHIP_HEIGHT / 2.0,
            )
        };
        let fader_x =
            |app: &HirariAmeApp, id: u32| 2.0 + (column_of(app, id) as f64 * 63.0 + 28.0) * scale;
        let gain = |id: u32| {
            core.mixer_drag_value(MixerDragTarget::TrackFader(id))
                .unwrap()
        };
        let (a, b, c) = (ids[0], ids[1], ids[2]);
        assert_eq!([gain(a), gain(b), gain(c)], [0.4, 0.5, 0.3]);

        for id in [a, b] {
            let (x, y) = link_chip(&app, id);
            assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, y)));
        }
        assert_eq!(app.mixer_linked_tracks.get(), vec![a, b]);

        // Unsaturated region: requested and applied deltas coincide,
        // so B follows A's applied delta exactly, in one undo entry.
        let before = [gain(a), gain(b), gain(c)];
        let depth = core.undo_depth();
        let x = fader_x(&app, a);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, 300.0)));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, x, 380.0)));
        let after = [gain(a), gain(b), gain(c)];
        let applied_delta = after[0] - before[0];
        assert!(applied_delta.abs() > 0.05, "the drag must actually move A");
        assert!(
            ((after[1] - before[1]) - applied_delta).abs() < 0.0001,
            "unsaturated: B must follow A's applied delta: {:?} -> {:?}",
            before,
            after
        );
        assert_eq!(after[2], before[2], "unlinked C must be untouched");
        assert_eq!(core.undo_depth(), depth + 1);
        core.undo();
        assert_eq!([gain(a), gain(b), gain(c)], before);

        // Saturated press: requesting 2.0 through the 0.5 stack pins
        // the applied gain at the 1.0 cap (base clamped at 2.0).
        assert!(core.set_volume(a, 2.0));
        assert_eq!(gain(a), 1.0, "applied gain saturates at 2.0 * 0.5");
        assert!(core.set_volume(b, 0.5));
        let before = [gain(a), gain(b), gain(c)];
        let depth = core.undo_depth();
        let x = fader_x(&app, a);
        // Down/Move/Up all request gains well above the 1.0 cap
        // (y=90 requests ~1.9): the primary's applied gain never
        // moves, so the applied delta is zero throughout and B
        // must not follow the requested-space delta.
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, 90.0)));
        assert_eq!(gain(a), 1.0, "the Down preview saturates at the cap");
        assert_eq!(
            gain(b),
            before[1],
            "saturated preview must not move the partner"
        );
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Moved, x, 110.0)));
        assert_eq!(gain(a), 1.0);
        assert_eq!(gain(b), before[1], "the partner preview stays put");
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, x, 90.0)));
        assert_eq!(
            [gain(a), gain(b), gain(c)],
            before,
            "in saturation neither the primary's applied gain nor the partner moves"
        );
        assert_eq!(
            core.undo_depth(),
            depth,
            "no applied change anywhere records no history"
        );

        // Crossing into saturation: press unsaturated (applied 0.8),
        // release beyond the cap (applied 1.0). B moves by the
        // applied delta (+0.2), not the requested delta (~+1.1).
        assert!(core.set_volume(a, 0.8));
        assert_eq!(gain(a), 0.8);
        let before = [gain(a), gain(b), gain(c)];
        let depth = core.undo_depth();
        let x = fader_x(&app, a);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, 300.0)));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, x, 90.0)));
        let after = [gain(a), gain(b), gain(c)];
        let applied_delta = after[0] - before[0];
        assert!(
            applied_delta > 0.05 && applied_delta < 0.5,
            "applied delta stops at the cap: {applied_delta}"
        );
        assert!(
            ((after[1] - before[1]) - applied_delta).abs() < 0.0001,
            "crossing: B must follow the applied delta only: {:?} -> {:?}",
            before,
            after
        );
        assert_eq!(after[2], before[2], "unlinked C must be untouched");
        assert_eq!(core.undo_depth(), depth + 1);
        core.undo();
        assert_eq!([gain(a), gain(b), gain(c)], before);
    }

    #[test]
    fn renamed_return_linked_track_receives_no_linked_moves() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let mut ids = Vec::new();
        for (volume, pan_value) in [(0.5, 0.0), (0.8, 0.25), (0.3, -0.5)] {
            let id = core.add_audio_track();
            assert_ne!(id, 0);
            assert!(core.set_volume(id, volume));
            core.set_track_pan(id, pan_value);
            ids.push(id);
        }
        app.refresh_arrange_state(&core);
        let tracks_snapshot = app.tracks.get();
        let columns = mixer_columns(&tracks_snapshot);
        let ids: Vec<u32> = ids
            .iter()
            .map(|id| {
                columns
                    .iter()
                    .find(|(_, track)| *id == track.id)
                    .map(|(_, track)| track.id)
                    .expect("added track is a mixer column")
            })
            .collect();
        let column_of = |app: &HirariAmeApp, id: u32| {
            mixer_columns(&app.tracks.get())
                .iter()
                .position(|(_, track)| track.id == id)
                .expect("track has a column")
        };
        let scale = 1.6_f64;
        app.mixer_canvas_scale_x = scale as f32;
        app.mixer_canvas_height = 700.0;
        let link_chip = |app: &HirariAmeApp, id: u32| {
            let column = column_of(app, id) as f64;
            (
                2.0 + (column * 63.0 + (MIXER_LINK_CHIP_LEFT + MIXER_LINK_CHIP_RIGHT) / 2.0)
                    * scale,
                mixer_link_chip_top(true) + MIXER_LINK_CHIP_HEIGHT / 2.0,
            )
        };
        let fader_x =
            |app: &HirariAmeApp, id: u32| 2.0 + (column_of(app, id) as f64 * 63.0 + 28.0) * scale;
        let pan_x = |app: &HirariAmeApp, id: u32, local: f64| {
            2.0 + (column_of(app, id) as f64 * 63.0 + local) * scale
        };
        // M/S centers: local 13/30 on the y 21..=39 row.
        let button_x = |app: &HirariAmeApp, id: u32, local: f64| {
            2.0 + (column_of(app, id) as f64 * 63.0 + local) * scale
        };
        let press_button = |app: &mut HirariAmeApp, id: u32, local: f64| {
            let x = button_x(app, id, local);
            assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, 30.0)));
        };
        let gain = |id: u32| {
            core.mixer_drag_value(MixerDragTarget::TrackFader(id))
                .unwrap()
        };
        let pan = |id: u32| {
            core.mixer_drag_value(MixerDragTarget::TrackPan(id))
                .unwrap()
        };
        let muted = |_app: &HirariAmeApp, id: u32| {
            HirariAmeApp::read_arrange_tracks(&core)
                .iter()
                .find(|track| track.id == id)
                .map(|track| track.muted)
        };
        let solo = |_app: &HirariAmeApp, id: u32| {
            HirariAmeApp::read_arrange_tracks(&core)
                .iter()
                .find(|track| track.id == id)
                .map(|track| track.solo)
        };
        let (a, b, c) = (ids[0], ids[1], ids[2]);
        assert_eq!([gain(a), gain(b), gain(c)], [0.5, 0.8, 0.3]);
        assert_eq!([pan(a), pan(b), pan(c)], [0.0, 0.25, -0.5]);

        // Link A and B while B is still a plain channel strip.
        for id in [a, b] {
            let (x, y) = link_chip(&app, id);
            assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, y)));
        }
        assert_eq!(app.mixer_linked_tracks.get(), vec![a, b]);

        // Rename B to a return name: by the name-based classification
        // it is now a return strip — no usable LK chip (the press
        // cannot even unlink it), yet the id stays in the link set.
        assert!(core.set_track_name(b, "Room Verb"));
        app.refresh_arrange_state(&core);
        let renamed = app
            .tracks
            .get()
            .iter()
            .find(|track| track.id == b)
            .expect("renamed track is in the mirror")
            .clone();
        assert_eq!(renamed.name, "Room Verb");
        assert!(is_mixer_return(&renamed), "B now classifies as a return");
        let (chip_x, chip_y) = link_chip(&app, b);
        assert!(
            !app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, chip_x, chip_y)),
            "the LK chip hit-test refuses returns"
        );
        assert_eq!(
            app.mixer_linked_tracks.get(),
            vec![a, b],
            "the refused chip cannot unlink B; the id remains in the set"
        );

        // Fader: A drags alone; the renamed return receives nothing.
        let before = [gain(a), gain(b), gain(c)];
        let x = fader_x(&app, a);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, 300.0)));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, x, 380.0)));
        assert_ne!(gain(a), before[0], "A itself moves");
        assert_eq!(gain(b), before[1], "renamed return must not follow fader");
        assert_eq!(gain(c), before[2]);

        // Pan: same exclusion.
        let before = [pan(a), pan(b), pan(c)];
        assert!(app.on_mixer_pointer(pointer(
            CanvasPointerPhase::Down,
            pan_x(&app, a, 39.0),
            57.0
        )));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, pan_x(&app, a, 50.0), 57.0)));
        assert_ne!(pan(a), before[0], "A itself pans");
        assert_eq!(pan(b), before[1], "renamed return must not follow pan");
        assert_eq!(pan(c), before[2]);

        // Mute/solo: the original exclusion, still unified.
        press_button(&mut app, a, 13.0);
        assert_eq!(
            [muted(&app, a), muted(&app, b), muted(&app, c)],
            [Some(true), Some(false), Some(false)],
            "renamed return must not follow linked mute"
        );
        press_button(&mut app, a, 30.0);
        assert_eq!(
            [solo(&app, a), solo(&app, b), solo(&app, c)],
            [Some(true), Some(false), Some(false)],
            "renamed return must not follow linked solo"
        );

        // Carry direction: dragging/toggling the renamed return
        // itself stays single-strip — A does not follow it either.
        let before = [gain(a), gain(b)];
        let x = fader_x(&app, b);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, 300.0)));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, x, 380.0)));
        assert_ne!(gain(b), before[1], "B itself moves");
        assert_eq!(gain(a), before[0], "A must not follow the return's drag");

        let before = [pan(a), pan(b)];
        assert!(app.on_mixer_pointer(pointer(
            CanvasPointerPhase::Down,
            pan_x(&app, b, 39.0),
            57.0
        )));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, pan_x(&app, b, 50.0), 57.0)));
        assert_ne!(pan(b), before[1], "B itself pans");
        assert_eq!(pan(a), before[0], "A must not follow the return's pan");

        // Unmute A first so B's own toggle is distinguishable.
        press_button(&mut app, a, 13.0);
        assert_eq!([muted(&app, a), muted(&app, b)], [Some(false), Some(false)]);
        press_button(&mut app, b, 13.0);
        assert_eq!(
            [muted(&app, a), muted(&app, b)],
            [Some(false), Some(true)],
            "the return's own toggle stays single-strip"
        );
    }

    #[test]
    fn send_drag_restores_the_exact_route_on_cancel_and_undo() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let source = core.add_audio_track();
        let room = core.add_aux_track();
        let delay = core.add_aux_track();
        assert_ne!(source, 0);
        assert_ne!(room, 0);
        assert_ne!(delay, 0);
        assert!(core.set_send_route(source, room, 0.25, true, true));
        app.refresh_arrange_state(&core);
        let scale = 1.6;
        app.mixer_canvas_scale_x = scale as f32;
        app.mixer_canvas_height = 700.0;
        let room_x = 2.0 + 12.0 * scale;
        let delay_x = 2.0 + 40.0 * scale;
        let routes = || {
            let json = core.audio_routes_json();
            let routes: Vec<serde_json::Value> = serde_json::from_str(&json).unwrap();
            routes
                .into_iter()
                .filter(|route| route["send"] == true)
                .collect::<Vec<_>>()
        };
        let before = routes();
        assert_eq!(before.len(), 1);
        assert_eq!(before[0]["pre_fader"], true);
        let depth = core.undo_depth();
        let press = 67.0;

        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, room_x, press)));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Moved, room_x, press + 30.0)));
        assert!(routes().is_empty());
        assert_eq!(core.undo_depth(), depth);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Cancelled, room_x, press + 30.0)));
        assert_eq!(routes(), before);
        assert_eq!(core.undo_depth(), depth);

        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, room_x, press)));
        for y in [press - 12.0, press - 24.0, press - 30.0] {
            assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Moved, room_x, y)));
            assert_eq!(core.undo_depth(), depth);
            assert_eq!(routes()[0]["pre_fader"], true);
        }
        // Commit even when release repeats the final preview value.
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, room_x, press - 30.0)));
        let after = routes();
        assert_eq!(after[0]["gain"], 0.75);
        assert_eq!(after[0]["pre_fader"], true);
        assert_eq!(core.undo_depth(), depth + 1);
        core.undo();
        assert_eq!(routes(), before);

        // A separate preview on the inactive B slot preserves the redo branch.
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, delay_x, press)));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Moved, delay_x, press - 15.0)));
        assert_eq!(routes().len(), 2);
        assert!(app.on_mixer_pointer(pointer(
            CanvasPointerPhase::Cancelled,
            delay_x,
            press - 15.0
        )));
        assert_eq!(routes(), before);
        assert_eq!(core.redo_depth(), 1);
        core.redo();
        assert_eq!(routes(), after);

        // The release event can cross the movement threshold on its own.
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, delay_x, press)));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, delay_x, press - 15.0)));
        assert_eq!(routes().len(), 2);
        assert_eq!(
            core.begin_mixer_send_drag(source, delay).unwrap().gain(),
            0.25
        );
        assert_eq!(core.undo_depth(), depth + 2);
        core.undo();
        assert_eq!(routes(), after);

        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, room_x, press)));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, room_x, press)));
        assert!(routes().is_empty());
        core.undo();
        assert_eq!(routes(), after);
    }

    #[test]
    fn send_pre_post_chip_toggles_core_route_and_label_state() {
        fn tap(
            tracks: &[crate::ui_shared::arrange_model::ArrangeTrack],
            core: &std::rc::Rc<HirariCore>,
            source: u32,
            slot: usize,
        ) -> (f32, bool) {
            // The exact state the paint reads to spell the chip label.
            compute_strip_sends(tracks, Some(core))
                .into_iter()
                .find(|summary| summary.track_id == source)
                .map(|summary| summary.gains[slot])
                .expect("source strip summary")
        }

        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let source = core.add_audio_track();
        let room = core.add_aux_track();
        let delay = core.add_aux_track();
        assert_ne!(source, 0);
        assert_ne!(room, 0);
        assert_ne!(delay, 0);
        assert!(core.set_send_route(source, room, 0.25, true, true));
        assert!(core.set_send_route(source, delay, 0.5, false, true));
        app.refresh_arrange_state(&core);
        let scale = 1.6;
        app.mixer_canvas_scale_x = scale as f32;
        app.mixer_canvas_height = 700.0;
        let (a_left, a_right) = mixer_send_chip_local_x(0);
        let (b_left, b_right) = mixer_send_chip_local_x(1);
        let chip_a_x = 2.0 + (a_left + a_right) / 2.0 * scale;
        let chip_b_x = 2.0 + (b_left + b_right) / 2.0 * scale;
        let chip_y = (MIXER_SEND_CHIP_TOP + MIXER_SEND_CHIP_BOTTOM) / 2.0;
        let routes = || {
            let routes: Vec<serde_json::Value> =
                serde_json::from_str(&core.audio_routes_json()).unwrap();
            routes
                .into_iter()
                .filter(|route| route["send"] == true)
                .collect::<Vec<_>>()
        };
        let send_to = |dest: u32| {
            routes()
                .into_iter()
                .find(|route| route["destination_id"] == dest)
                .expect("live send route")
        };
        let depth = core.undo_depth();
        app.transport_feedback.set(None);
        assert_eq!(tap(&app.tracks.get(), &core, source, 0), (0.25, true));
        assert_eq!(tap(&app.tracks.get(), &core, source, 1), (0.5, false));

        // PRE -> POST on slot A, label state flips with the core tap.
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, chip_a_x, chip_y)));
        assert_eq!(send_to(room)["pre_fader"], false);
        assert_eq!(send_to(room)["gain"], 0.25);
        assert_eq!(core.undo_depth(), depth + 1);
        assert_eq!(app.transport_feedback.get(), None);
        assert_eq!(tap(&app.tracks.get(), &core, source, 0), (0.25, false));
        // A chip press is click-only: it arms no level drag.
        assert!(!app.on_mixer_pointer(pointer(CanvasPointerPhase::Moved, chip_a_x, chip_y + 10.0)));
        assert_eq!(send_to(room)["gain"], 0.25);

        // POST -> PRE on slot B.
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, chip_b_x, chip_y)));
        assert_eq!(send_to(delay)["pre_fader"], true);
        assert_eq!(send_to(delay)["gain"], 0.5);
        assert_eq!(core.undo_depth(), depth + 2);
        assert_eq!(tap(&app.tracks.get(), &core, source, 1), (0.5, true));

        // And back on A, undoably.
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, chip_a_x, chip_y)));
        assert_eq!(send_to(room)["pre_fader"], true);
        assert_eq!(core.undo_depth(), depth + 3);
        core.undo();
        assert_eq!(send_to(room)["pre_fader"], false);
    }

    #[test]
    fn send_pre_post_chip_refuses_when_locked_and_when_inactive() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let source = core.add_audio_track();
        let room = core.add_aux_track();
        let delay = core.add_aux_track();
        assert_ne!(source, 0);
        assert_ne!(room, 0);
        assert_ne!(delay, 0);
        assert!(core.set_send_route(source, room, 0.25, true, true));
        app.refresh_arrange_state(&core);
        let scale = 1.6;
        app.mixer_canvas_scale_x = scale as f32;
        app.mixer_canvas_height = 700.0;
        let (a_left, a_right) = mixer_send_chip_local_x(0);
        let (b_left, b_right) = mixer_send_chip_local_x(1);
        let chip_a_x = 2.0 + (a_left + a_right) / 2.0 * scale;
        let chip_b_x = 2.0 + (b_left + b_right) / 2.0 * scale;
        let chip_y = (MIXER_SEND_CHIP_TOP + MIXER_SEND_CHIP_BOTTOM) / 2.0;
        let room_route = || {
            let routes: Vec<serde_json::Value> =
                serde_json::from_str(&core.audio_routes_json()).unwrap();
            routes
                .into_iter()
                .filter(|route| route["send"] == true)
                .collect::<Vec<_>>()
        };
        let before = room_route();
        assert_eq!(before.len(), 1);
        assert_eq!(before[0]["pre_fader"], true);
        let depth = core.undo_depth();

        // Arrange lock: consumed, reported, and the tap does not move.
        app.arrange_locked.set(true);
        app.transport_feedback.set(None);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, chip_a_x, chip_y)));
        assert_eq!(room_route(), before);
        assert_eq!(core.undo_depth(), depth);
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Toggle send pre-fader FAILED")
        );

        // Inactive slot: there is no live send to re-tap, so the engine
        // refuses and the refusal is reported instead of silently
        // inventing a disabled route.
        app.arrange_locked.set(false);
        app.transport_feedback.set(None);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, chip_b_x, chip_y)));
        assert_eq!(room_route(), before);
        assert_eq!(core.undo_depth(), depth);
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Toggle send pre-fader FAILED")
        );
    }

    #[test]
    fn unlinked_mute_solo_toggles_report_engine_refusal() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let first = core.add_audio_track();
        let second = core.add_audio_track();
        assert_ne!(first, 0);
        assert_ne!(second, 0);
        app.refresh_arrange_state(&core);
        let scale = 1.6_f64;
        app.mixer_canvas_scale_x = scale as f32;
        app.mixer_canvas_height = 700.0;
        let column_of = |app: &HirariAmeApp, id: u32| {
            mixer_columns(&app.tracks.get())
                .iter()
                .position(|(_, track)| track.id == id)
                .expect("track has a column")
        };
        // M/S centres: local 13/30 on the y 21..=39 row (linked-toggle
        // test geometry).
        let press = |app: &mut HirariAmeApp, id: u32, local: f64| {
            let x = 2.0 + (column_of(app, id) as f64 * 63.0 + local) * scale;
            assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, 30.0)));
        };
        // Read the core truth directly, like the linked-toggle test:
        // a bare core edit below moves the engine without refreshing
        // the app mirror.
        let flags = |id: u32| {
            HirariAmeApp::read_arrange_tracks(&core)
                .iter()
                .find(|track| track.id == id)
                .map(|track| (track.muted, track.solo))
        };

        // Live unlinked toggles apply and stay silent: engine_checked
        // reports only on failure, like the record-arm sibling.
        app.transport_feedback.set(None);
        press(&mut app, first, 13.0);
        assert_eq!(flags(first), Some((true, false)));
        assert_eq!(app.transport_feedback.get(), None);
        press(&mut app, first, 30.0);
        assert_eq!(flags(first), Some((true, true)));
        assert_eq!(app.transport_feedback.get(), None);

        // The second strip leaves the engine while its mirror row
        // stays: the unlinked solo refusal must report like the
        // linked toggle's checked setters, not vanish.
        assert!(core.remove_track(second));
        app.transport_feedback.set(None);
        press(&mut app, second, 30.0);
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Solo track FAILED")
        );
        assert_eq!(flags(second), None);

        // Same for mute on the first strip once it leaves the engine.
        assert!(core.remove_track(first));
        app.transport_feedback.set(None);
        press(&mut app, first, 13.0);
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Mute track FAILED")
        );
        assert_eq!(flags(first), None);
    }

    #[test]
    fn fader_drag_undo_restores_the_unscaled_stack_gain() {
        let context = StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.set_volume(track, 0.8));
        assert!(core.upsert_track_stack(1, "Group", &[track], 0.5, false));
        let target = MixerDragTarget::TrackFader(track);
        let before = core.mixer_drag_value(target).unwrap();
        assert_eq!(before, 0.4);
        let history = core.undo_depth();

        assert_eq!(core.preview_mixer_drag(target, 1.5), Some(1.0));
        assert_eq!(core.undo_depth(), history);
        assert!(core.finish_mixer_drag(target, before, 0.7));
        assert_eq!(core.undo_depth(), history + 1);
        core.undo();
        assert_eq!(core.mixer_drag_value(target), Some(0.4));
        assert!(core.set_track_stack_gain(1, 1.0));
        assert_eq!(core.mixer_drag_value(target), Some(0.8));
    }

    #[test]
    fn desk_mix_fits_narrow_window_without_scrolling() {
        use ame_ui::view::{ViewKind, ViewNode};

        fn canvas_id(node: &ViewNode) -> Option<ame_ui::view::ViewId> {
            if matches!(&node.kind, ViewKind::Canvas { canvas_id } if canvas_id == "mixer_dock") {
                return Some(node.id);
            }
            node.children.iter().find_map(canvas_id)
        }

        // (tracks, window width, expected scale): 13 tracks fit a 900px
        // window at ~93%; the former 18-track @1024 setup fits at ~80%
        // (fit_percent 79) instead of overflowing at the old 120% floor.
        // Both scales are below 1.15, so the M/S/R buttons and insert
        // chips only appear because the desk canvas is tall (>= 300px).
        for (track_count, window_width, expected_scale) in [(13, 900, 0.93), (18, 1024, 0.80)] {
            let context = StateContext::default();
            let app = create_app(&context, None, None);
            let core = app.core.clone().unwrap();
            let mut first_track = 0;
            for _ in 0..track_count {
                let track_id = core.add_audio_track();
                assert_ne!(track_id, 0);
                if first_track == 0 {
                    first_track = track_id;
                }
            }
            app.show_genesis.set(false);
            app.workspace_screen.set("MIXER".to_owned());
            app.refresh_arrange_state(&core);
            let viewport = ame_ui::app::Viewport {
                width: window_width,
                height: 600,
            };
            let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
            harness.set_full_bleed(true).unwrap();
            harness.resize(viewport).unwrap();
            let id = canvas_id(&harness.tree().root).expect("the full mixer is visible");
            let [_x, _y, width, height] = harness.layout_metrics(id).unwrap().bounds.map(f64::from);
            assert!(
                (width - f64::from(window_width)).abs() <= 8.0,
                "canvas {width} must fit the {window_width}px window without scrolling"
            );
            assert!(
                height >= 300.0,
                "desk canvas height {height} must take the height-gated full layout"
            );
            let _ = harness.capture_snapshot().unwrap();
            let scale = f64::from(harness.app().mixer_canvas_scale_x);
            assert!(
                (scale - expected_scale).abs() < 0.02,
                "scale {scale} must be ~{expected_scale} at {track_count} tracks / {window_width}px"
            );
            assert!(scale < 1.15, "fit scale must be below the old full gate");
            let columns = harness
                .app()
                .tracks
                .with(|tracks| mixer_columns(tracks).len());
            assert_eq!(columns, track_count as usize);
            let master_x = 2.0 + (columns as f64 * 63.0 + 78.0) * scale;
            assert!(
                master_x < f64::from(window_width),
                "Master at {master_x} must be reachable without scrolling"
            );
            // The M button on the first strip (local x 6..=20, y 21..=39)
            // toggles mute at fit scale.
            let mute_x = 2.0 + 13.0 * scale;
            assert!(harness
                .canvas_pointer(
                    "mixer_dock",
                    CanvasPointerPhase::Down,
                    mute_x,
                    30.0,
                    Default::default(),
                )
                .unwrap());
            let muted = harness.app().tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|track| track.id == first_track)
                    .map(|track| track.muted)
            });
            assert_eq!(muted, Some(true), "M button must toggle mute at fit scale");
            // The Master fader drags at fit scale, without any scrolling.
            assert!(harness
                .canvas_pointer(
                    "mixer_dock",
                    CanvasPointerPhase::Down,
                    master_x,
                    80.0,
                    Default::default(),
                )
                .unwrap());
            assert!(harness.app().master_gain.get() > 1.7);
            assert!(harness
                .canvas_pointer(
                    "mixer_dock",
                    CanvasPointerPhase::Up,
                    master_x,
                    80.0,
                    Default::default(),
                )
                .unwrap());
        }
    }

    #[test]
    fn narrow_mix_keeps_full_channel_width_and_scrolls_to_the_master() {
        use ame_ui::view::{ViewKind, ViewNode};

        fn canvas_id(node: &ViewNode) -> Option<ame_ui::view::ViewId> {
            if matches!(&node.kind, ViewKind::Canvas { canvas_id } if canvas_id == "mixer_dock") {
                return Some(node.id);
            }
            node.children.iter().find_map(canvas_id)
        }

        let context = StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        // 30 tracks at 1024px: fit is ~50%, below the 78% floor, so the
        // desk keeps 78% strips and scrolls horizontally to Master.
        for _ in 0..30 {
            assert_ne!(core.add_audio_track(), 0);
        }
        app.show_genesis.set(false);
        app.workspace_screen.set("MIXER".to_owned());
        app.refresh_arrange_state(&core);
        let viewport = ame_ui::app::Viewport {
            width: 1024,
            height: 900,
        };
        let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();
        let id = canvas_id(&harness.tree().root).expect("the full mixer is visible");
        let [x, y, width, height] = harness.layout_metrics(id).unwrap().bounds.map(f64::from);
        assert!(width > f64::from(viewport.width));
        assert!(
            (width - 1591.0).abs() <= 8.0,
            "canvas {width} must be the 78% floor width for 30 tracks"
        );
        let before = harness.capture_snapshot().unwrap();
        let scale = f64::from(harness.app().mixer_canvas_scale_x);
        assert!(
            (scale - 0.78).abs() < 0.02,
            "scale {scale} must sit on the 78% floor when fit is below it"
        );
        let columns = harness
            .app()
            .tracks
            .with(|tracks| mixer_columns(tracks).len());
        let distance = width - f64::from(viewport.width);
        assert!(harness
            .scroll_at(x + 12.0, y + height / 2.0, -distance, 0.0, false)
            .unwrap());
        let after = harness.capture_snapshot().unwrap();
        assert_ne!(before, after, "the visible channels must move");
        let master_x = 2.0 + (columns as f64 * 63.0 + 78.0) * scale;
        assert!(master_x - distance < f64::from(viewport.width));
        assert!(harness
            .canvas_pointer(
                "mixer_dock",
                CanvasPointerPhase::Down,
                master_x,
                80.0,
                Default::default(),
            )
            .unwrap());
        assert!(harness.app().master_gain.get() > 1.7);
        assert!(harness
            .canvas_pointer(
                "mixer_dock",
                CanvasPointerPhase::Up,
                master_x,
                80.0,
                Default::default(),
            )
            .unwrap());
        // This harness version reuses retained layout on full-bleed clicks
        // even when the click replaces the view tree. Native redraw checks
        // tree identity before reusing, so exercise the toggle with reuse off.
        harness.set_full_bleed(false).unwrap();
        let controls = harness
            .find_button("mixer.controls.toggle")
            .expect("channel controls button");
        assert!(harness.click_button(controls).unwrap());
        assert!(harness.app().show_native_mixer_controls.get());
        assert!(canvas_id(&harness.tree().root).is_none());
    }

    #[test]
    fn linked_mute_toggle_flips_the_set_in_one_undo_and_unlink_stops_it() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let mut ids = Vec::new();
        for _ in 0..3 {
            let id = core.add_audio_track();
            assert_ne!(id, 0);
            ids.push(id);
        }
        let aux = core.add_aux_track();
        assert_ne!(aux, 0);
        app.refresh_arrange_state(&core);
        let tracks_snapshot = app.tracks.get();
        let columns = mixer_columns(&tracks_snapshot);
        let column_id = |id: u32| {
            columns
                .iter()
                .find(|(_, track)| id == track.id)
                .map(|(_, track)| track.id)
                .expect("added track is a mixer column")
        };
        let (a, b, c, aux) = (
            column_id(ids[0]),
            column_id(ids[1]),
            column_id(ids[2]),
            column_id(aux),
        );
        let column_of = |app: &HirariAmeApp, id: u32| {
            mixer_columns(&app.tracks.get())
                .iter()
                .position(|(_, track)| track.id == id)
                .expect("track has a column")
        };
        let scale = 1.6_f64;
        app.mixer_canvas_scale_x = scale as f32;
        app.mixer_canvas_height = 700.0;
        let link_chip = |app: &HirariAmeApp, id: u32| {
            let column = column_of(app, id) as f64;
            (
                2.0 + (column * 63.0 + (MIXER_LINK_CHIP_LEFT + MIXER_LINK_CHIP_RIGHT) / 2.0)
                    * scale,
                mixer_link_chip_top(true) + MIXER_LINK_CHIP_HEIGHT / 2.0,
            )
        };
        // M/S/R centers: local 13/30/47 on the y 21..=39 row.
        let button_x = |app: &HirariAmeApp, id: u32, local: f64| {
            2.0 + (column_of(app, id) as f64 * 63.0 + local) * scale
        };
        let press_mute = |app: &mut HirariAmeApp, id: u32| {
            let x = button_x(app, id, 13.0);
            assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, 30.0)));
        };
        // Read the core truth directly: a bare `core.undo()` below
        // moves the engine without refreshing the app mirror.
        let muted = |_app: &HirariAmeApp, id: u32| {
            HirariAmeApp::read_arrange_tracks(&core)
                .iter()
                .find(|track| track.id == id)
                .map(|track| track.muted)
        };

        // Link A and B through their real LK chips; C and the aux
        // return stay unlinked.
        for id in [a, b] {
            let (x, y) = link_chip(&app, id);
            assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, y)));
        }
        assert_eq!(app.mixer_linked_tracks.get(), vec![a, b]);
        assert_eq!(
            [
                muted(&app, a),
                muted(&app, b),
                muted(&app, c),
                muted(&app, aux)
            ],
            [Some(false), Some(false), Some(false), Some(false)]
        );

        // Press A's M: the whole set mutes in exactly one undo entry.
        let depth = core.undo_depth();
        press_mute(&mut app, a);
        assert_eq!(
            [
                muted(&app, a),
                muted(&app, b),
                muted(&app, c),
                muted(&app, aux)
            ],
            [Some(true), Some(true), Some(false), Some(false)],
            "linked B mutes with A; unlinked C and the return stay live"
        );
        assert_eq!(core.undo_depth(), depth + 1);
        core.undo();
        assert_eq!(
            [muted(&app, a), muted(&app, b)],
            [Some(false), Some(false)],
            "one undo unmutes the set together"
        );
        core.redo();
        assert_eq!([muted(&app, a), muted(&app, b)], [Some(true), Some(true)]);

        // Pressing the partner strip toggles the set back off.
        let depth = core.undo_depth();
        press_mute(&mut app, b);
        assert_eq!(
            [muted(&app, a), muted(&app, b), muted(&app, c)],
            [Some(false), Some(false), Some(false)]
        );
        assert_eq!(core.undo_depth(), depth + 1);
        core.undo();
        assert_eq!([muted(&app, a), muted(&app, b)], [Some(true), Some(true)]);
        core.redo();
        assert_eq!([muted(&app, a), muted(&app, b)], [Some(false), Some(false)]);

        // Mixed set: the pressed strip's flip is the target for all,
        // and undo restores each strip's own prior state.
        assert!(core.set_mute_checked(b, true));
        app.refresh_arrange_state(&core);
        assert_eq!([muted(&app, a), muted(&app, b)], [Some(false), Some(true)]);
        let depth = core.undo_depth();
        press_mute(&mut app, a);
        assert_eq!(
            [muted(&app, a), muted(&app, b)],
            [Some(true), Some(true)],
            "A's flip (to muted) is applied identically, not flipped per strip"
        );
        assert_eq!(core.undo_depth(), depth + 1);
        core.undo();
        assert_eq!(
            [muted(&app, a), muted(&app, b)],
            [Some(false), Some(true)],
            "undo restores the exact mixed prior states"
        );
        core.redo();

        // A return id in the set is inert in both directions: a
        // linked press does not reach it, and its own M press
        // carries nothing to the set.
        assert!(core.set_mute_checked(aux, true));
        app.refresh_arrange_state(&core);
        app.mixer_linked_tracks.set(vec![a, b, aux]);
        let depth = core.undo_depth();
        press_mute(&mut app, a);
        assert_eq!(
            [muted(&app, a), muted(&app, b), muted(&app, aux)],
            [Some(false), Some(false), Some(true)],
            "the return partner is not toggled by the linked press"
        );
        assert_eq!(core.undo_depth(), depth + 1);
        let depth = core.undo_depth();
        press_mute(&mut app, aux);
        assert_eq!(
            [muted(&app, a), muted(&app, b), muted(&app, aux)],
            [Some(false), Some(false), Some(false)],
            "the return's own toggle stays single-strip"
        );
        assert_eq!(core.undo_depth(), depth + 1);
        app.mixer_linked_tracks.set(vec![a, b]);

        // Unlink B: the next A press leaves B alone.
        let (x_chip, y_chip) = link_chip(&app, b);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x_chip, y_chip)));
        assert_eq!(app.mixer_linked_tracks.get(), vec![a]);
        let depth = core.undo_depth();
        press_mute(&mut app, a);
        assert_eq!(
            [muted(&app, a), muted(&app, b), muted(&app, c)],
            [Some(true), Some(false), Some(false)],
            "unlinked B must stop following A"
        );
        assert_eq!(core.undo_depth(), depth + 1);
        core.undo();
        assert_eq!(muted(&app, a), Some(false));

        // A never-linked strip keeps the plain single toggle.
        let depth = core.undo_depth();
        press_mute(&mut app, c);
        assert_eq!(
            [muted(&app, a), muted(&app, b), muted(&app, c)],
            [Some(false), Some(false), Some(true)]
        );
        assert_eq!(core.undo_depth(), depth + 1);
    }

    #[test]
    fn linked_solo_toggle_solos_the_group_without_unsoloing_others() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let mut ids = Vec::new();
        for _ in 0..4 {
            let id = core.add_audio_track();
            assert_ne!(id, 0);
            ids.push(id);
        }
        app.refresh_arrange_state(&core);
        let tracks_snapshot = app.tracks.get();
        let columns = mixer_columns(&tracks_snapshot);
        let ids: Vec<u32> = ids
            .iter()
            .map(|id| {
                columns
                    .iter()
                    .find(|(_, track)| *id == track.id)
                    .map(|(_, track)| track.id)
                    .expect("added track is a mixer column")
            })
            .collect();
        let column_of = |app: &HirariAmeApp, id: u32| {
            mixer_columns(&app.tracks.get())
                .iter()
                .position(|(_, track)| track.id == id)
                .expect("track has a column")
        };
        let scale = 1.6_f64;
        app.mixer_canvas_scale_x = scale as f32;
        app.mixer_canvas_height = 700.0;
        let link_chip = |app: &HirariAmeApp, id: u32| {
            let column = column_of(app, id) as f64;
            (
                2.0 + (column * 63.0 + (MIXER_LINK_CHIP_LEFT + MIXER_LINK_CHIP_RIGHT) / 2.0)
                    * scale,
                mixer_link_chip_top(true) + MIXER_LINK_CHIP_HEIGHT / 2.0,
            )
        };
        let button_x = |app: &HirariAmeApp, id: u32, local: f64| {
            2.0 + (column_of(app, id) as f64 * 63.0 + local) * scale
        };
        let press_solo = |app: &mut HirariAmeApp, id: u32| {
            let x = button_x(app, id, 30.0);
            assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, 30.0)));
        };
        // Read the core truth directly: a bare `core.undo()` below
        // moves the engine without refreshing the app mirror.
        let solo = |_app: &HirariAmeApp, id: u32| {
            HirariAmeApp::read_arrange_tracks(&core)
                .iter()
                .find(|track| track.id == id)
                .map(|track| track.solo)
        };
        let (a, b, c, d) = (ids[0], ids[1], ids[2], ids[3]);

        // The engine is solo-in-place: C is already soloed before
        // the linked toggle, and that state must survive it.
        assert!(core.set_solo_checked(c, true));
        app.refresh_arrange_state(&core);
        for id in [a, b] {
            let (x, y) = link_chip(&app, id);
            assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, y)));
        }
        assert_eq!(app.mixer_linked_tracks.get(), vec![a, b]);
        assert_eq!(
            [solo(&app, a), solo(&app, b), solo(&app, c), solo(&app, d)],
            [Some(false), Some(false), Some(true), Some(false)]
        );

        // Press A's S: the group solos identically in one undo
        // entry; C's pre-existing solo is not cleared.
        let depth = core.undo_depth();
        press_solo(&mut app, a);
        assert_eq!(
            [solo(&app, a), solo(&app, b), solo(&app, c), solo(&app, d)],
            [Some(true), Some(true), Some(true), Some(false)],
            "linked solo matches mute semantics and never unsolos the desk"
        );
        assert_eq!(core.undo_depth(), depth + 1);
        core.undo();
        assert_eq!(
            [solo(&app, a), solo(&app, b), solo(&app, c), solo(&app, d)],
            [Some(false), Some(false), Some(true), Some(false)],
            "one undo unsolos only the linked group"
        );
        core.redo();

        // Pressing the partner's S unsolos the group; C stays solo.
        let depth = core.undo_depth();
        press_solo(&mut app, b);
        assert_eq!(
            [solo(&app, a), solo(&app, b), solo(&app, c), solo(&app, d)],
            [Some(false), Some(false), Some(true), Some(false)]
        );
        assert_eq!(core.undo_depth(), depth + 1);
        core.undo();
        assert_eq!([solo(&app, a), solo(&app, b)], [Some(true), Some(true)]);
        // The press below flips the mirror snapshot, so sync it to
        // the core state the bare undo just restored.
        app.refresh_arrange_state(&core);

        // Unlink B: the next A press is single-strip again.
        let (x_chip, y_chip) = link_chip(&app, b);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x_chip, y_chip)));
        assert_eq!(app.mixer_linked_tracks.get(), vec![a]);
        let depth = core.undo_depth();
        press_solo(&mut app, a);
        assert_eq!(
            [solo(&app, a), solo(&app, b), solo(&app, c), solo(&app, d)],
            [Some(false), Some(true), Some(true), Some(false)],
            "unlinked B must stop following A"
        );
        assert_eq!(core.undo_depth(), depth + 1);

        // A never-linked strip keeps the plain single toggle.
        let depth = core.undo_depth();
        press_solo(&mut app, d);
        assert_eq!(
            [solo(&app, a), solo(&app, b), solo(&app, c), solo(&app, d)],
            [Some(false), Some(true), Some(true), Some(true)]
        );
        assert_eq!(core.undo_depth(), depth + 1);
    }

    #[test]
    fn linked_set_does_not_survive_project_load_but_relinks_in_new_project() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let column_of = |app: &HirariAmeApp, id: u32| {
            mixer_columns(&app.tracks.get())
                .iter()
                .position(|(_, track)| track.id == id)
                .expect("track has a column")
        };
        let scale = 1.6_f64;
        app.mixer_canvas_scale_x = scale as f32;
        app.mixer_canvas_height = 700.0;
        let link_chip = |app: &HirariAmeApp, id: u32| {
            let column = column_of(app, id) as f64;
            (
                2.0 + (column * 63.0 + (MIXER_LINK_CHIP_LEFT + MIXER_LINK_CHIP_RIGHT) / 2.0)
                    * scale,
                mixer_link_chip_top(true) + MIXER_LINK_CHIP_HEIGHT / 2.0,
            )
        };
        let fader_x =
            |app: &HirariAmeApp, id: u32| 2.0 + (column_of(app, id) as f64 * 63.0 + 28.0) * scale;
        let pan_x = |app: &HirariAmeApp, id: u32, local: f64| {
            2.0 + (column_of(app, id) as f64 * 63.0 + local) * scale
        };
        let gain = |id: u32| {
            core.mixer_drag_value(MixerDragTarget::TrackFader(id))
                .unwrap()
        };
        let pan = |id: u32| {
            core.mixer_drag_value(MixerDragTarget::TrackPan(id))
                .unwrap()
        };
        // Project A: four tracks at known volumes/pans, middle two linked.
        let mut added = Vec::new();
        for (volume, pan_value) in [(0.5, 0.0), (0.8, 0.25), (0.3, -0.5), (0.6, 0.1)] {
            let id = core.add_audio_track();
            assert_ne!(id, 0);
            assert!(core.set_volume(id, volume));
            core.set_track_pan(id, pan_value);
            added.push(id);
        }
        app.refresh_arrange_state(&core);
        let tracks_snapshot = app.tracks.get();
        let columns = mixer_columns(&tracks_snapshot);
        let map_ids = |columns: &[(usize, &crate::ui_shared::arrange_model::ArrangeTrack)],
                       added: &[u32]| {
            added
                .iter()
                .map(|id| {
                    columns
                        .iter()
                        .find(|(_, track)| *id == track.id)
                        .map(|(_, track)| track.id)
                        .expect("added track is a mixer column")
                })
                .collect::<Vec<u32>>()
        };
        let a_ids = map_ids(&columns, &added);
        // Link the middle two: after a load the allocator restarts
        // low (past the bootstrap id), so B reuses these ids.
        let (a, b) = (a_ids[1], a_ids[2]);
        for id in [a, b] {
            let (x, y) = link_chip(&app, id);
            assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, y)));
        }
        assert_eq!(app.mixer_linked_tracks.get(), vec![a, b]);
        let generation_a = mixer_link_load_generation(&core).expect("envelope generation");

        // Load project B through the same commit point the UI's New
        // transition drives (`new_project` bumps the core load
        // generation and restarts the track-id allocator, so B's
        // tracks reuse A's ids).
        core.new_project();
        let generation_b = mixer_link_load_generation(&core).expect("envelope generation");
        assert!(generation_b > generation_a);
        let mut added = Vec::new();
        for (volume, pan_value) in [(0.5, 0.0), (0.8, 0.25), (0.3, -0.5), (0.6, 0.1)] {
            let id = core.add_audio_track();
            assert_ne!(id, 0);
            assert!(core.set_volume(id, volume));
            core.set_track_pan(id, pan_value);
            added.push(id);
        }
        app.refresh_arrange_state(&core);
        let tracks_snapshot = app.tracks.get();
        let columns = mixer_columns(&tracks_snapshot);
        let b_ids = map_ids(&columns, &added);
        // Track ids restart per project: B carries strips with A's
        // linked ids — the stale-set collision this test guards.
        let find_id = |want: u32| {
            b_ids
                .iter()
                .copied()
                .find(|id| *id == want)
                .expect("B reuses A's linked track id")
        };
        let (ba, bb) = (find_id(a), find_id(b));
        let bc = b_ids
            .iter()
            .copied()
            .find(|id| *id != ba && *id != bb)
            .expect("B has a bystander track");

        // The stale press: a pan drag on B's same-id strip moves only
        // itself, and capturing clears the stale set.
        let before_pan = [pan(ba), pan(bb), pan(bc)];
        let depth = core.undo_depth();
        assert!(app.on_mixer_pointer(pointer(
            CanvasPointerPhase::Down,
            pan_x(&app, ba, 39.0),
            57.0
        )));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, pan_x(&app, ba, 50.0), 57.0)));
        assert_ne!(pan(ba), before_pan[0], "the pressed strip itself moves");
        assert_eq!(
            pan(bb),
            before_pan[1],
            "stale-linked B strip must not follow"
        );
        assert_eq!(pan(bc), before_pan[2]);
        assert_eq!(core.undo_depth(), depth + 1);
        assert_eq!(
            app.mixer_linked_tracks.get(),
            Vec::<u32>::new(),
            "the stale-generation set is cleared at capture"
        );
        core.undo();
        assert_eq!(pan(ba), before_pan[0]);

        // Within project B the chips link again and mirror normally.
        for id in [ba, bb] {
            let (x, y) = link_chip(&app, id);
            assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, y)));
        }
        assert_eq!(app.mixer_linked_tracks.get(), vec![ba, bb]);
        let before = [gain(ba), gain(bb), gain(bc)];
        let depth = core.undo_depth();
        let x = fader_x(&app, ba);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, 300.0)));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, x, 380.0)));
        let after = [gain(ba), gain(bb), gain(bc)];
        assert!(
            after[0] != before[0],
            "the drag must actually move the primary"
        );
        assert!(
            ((after[1] - before[1]) - (after[0] - before[0])).abs() < 0.0001,
            "relinked B partner follows: {:?} -> {:?}",
            before,
            after
        );
        assert_eq!(after[2], before[2], "unlinked C must be untouched");
        assert_eq!(core.undo_depth(), depth + 1);
        core.undo();
        assert_eq!([gain(ba), gain(bb), gain(bc)], before);
    }

    #[test]
    fn deleted_linked_partner_is_ignored_at_capture() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let column_of = |app: &HirariAmeApp, id: u32| {
            mixer_columns(&app.tracks.get())
                .iter()
                .position(|(_, track)| track.id == id)
                .expect("track has a column")
        };
        let scale = 1.6_f64;
        app.mixer_canvas_scale_x = scale as f32;
        app.mixer_canvas_height = 700.0;
        let link_chip = |app: &HirariAmeApp, id: u32| {
            let column = column_of(app, id) as f64;
            (
                2.0 + (column * 63.0 + (MIXER_LINK_CHIP_LEFT + MIXER_LINK_CHIP_RIGHT) / 2.0)
                    * scale,
                mixer_link_chip_top(true) + MIXER_LINK_CHIP_HEIGHT / 2.0,
            )
        };
        let fader_x =
            |app: &HirariAmeApp, id: u32| 2.0 + (column_of(app, id) as f64 * 63.0 + 28.0) * scale;
        let gain = |id: u32| {
            core.mixer_drag_value(MixerDragTarget::TrackFader(id))
                .unwrap()
        };
        let mut added = Vec::new();
        for volume in [0.5, 0.8, 0.3] {
            let id = core.add_audio_track();
            assert_ne!(id, 0);
            assert!(core.set_volume(id, volume));
            added.push(id);
        }
        app.refresh_arrange_state(&core);
        let tracks_snapshot = app.tracks.get();
        let columns = mixer_columns(&tracks_snapshot);
        let ids: Vec<u32> = added
            .iter()
            .map(|id| {
                columns
                    .iter()
                    .find(|(_, track)| *id == track.id)
                    .map(|(_, track)| track.id)
                    .expect("added track is a mixer column")
            })
            .collect();
        let (a, b, c) = (ids[0], ids[1], ids[2]);
        for id in [a, b] {
            let (x, y) = link_chip(&app, id);
            assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, y)));
        }
        assert_eq!(app.mixer_linked_tracks.get(), vec![a, b]);

        // Delete the linked partner mid-session (the UI delete path
        // prunes selection but not the link set): the next press on
        // A must ignore the dead id and move A alone.
        assert!(core.remove_track(b));
        app.refresh_arrange_state(&core);
        assert!(app.tracks.get().iter().all(|track| track.id != b));
        let before = [gain(a), gain(c)];
        let depth = core.undo_depth();
        let x = fader_x(&app, a);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, 300.0)));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, x, 380.0)));
        assert_ne!(gain(a), before[0], "the pressed strip itself moves");
        assert_eq!(gain(c), before[1], "unlinked C must be untouched");
        assert_eq!(core.undo_depth(), depth + 1);
        core.undo();
        assert_eq!(gain(a), before[0]);
    }
}
