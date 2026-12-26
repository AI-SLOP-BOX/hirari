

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
}
