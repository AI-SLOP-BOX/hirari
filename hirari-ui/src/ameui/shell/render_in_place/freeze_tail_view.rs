

impl HirariAmeApp {
    /// Freeze-tail and freeze wet/dry cyclers (render row, beside the
    /// freeze button): the tail cycles the capture beyond the project
    /// end; the wet cycler chooses the next capture's tap point.
    /// Thread-local per-core like the RIP options; the freeze start
    /// reads the same selections. Both live in this one view because
    /// the row that mounts it (`cards/clip_inspector.rs`, outside this
    /// change's ownership) pushes `freeze_tail_view()` as a single
    /// child — composing the wet cycler here places it beside the tail
    /// without touching that row.
    pub(in crate::ameui) fn freeze_tail_view(&self) -> View {
        let core_key = self.render_in_place_core_key();
        let index = freeze_tail_index_for(core_key);
        let disabled = self.core.is_none()
            || self.playing.get()
            || self.audio_export_busy()
            || self.recording_active.get()
            || self.recording_processing.get();
        let feedback = self.transport_feedback.clone();
        let tail = ButtonView::new(format!("Tail {}", rip_tail_label(index)))
            .small()
            .secondary()
            .tooltip(
                "Freeze tail captured beyond the project end (None, 1 s, 2 s, 5 s, 10 s, 30 s) — click to cycle",
            )
            .action_id("inspector.freeze_tail")
            .disabled(disabled)
            .on_press(move |_| {
                let next = cycle_freeze_tail_for(core_key);
                feedback.set(Some(format!(
                    "Freeze tail: {}",
                    rip_tail_label(next)
                )));
            });
        View::Wrap {
            item_spacing: 4,
            line_spacing: 4,
            children: vec![
                View::from(tail),
                self.freeze_wet_view(),
                self.freeze_cycle_range_view(),
            ],
        }
    }

    /// Freeze Range button: freezes the current cycle range (padded —
    /// the snapshot is silent before the cycle start and ends at the
    /// cycle end plus the freeze tail; see `track_freeze_host`). With no
    /// cycle set it reports that instead of freezing the whole track.
    /// This view only mounts in the inspector row for `piano_track`
    /// (see `freeze_tail_view`), so the press reads that track live.
    pub(in crate::ameui) fn freeze_cycle_range_view(&self) -> View {
        let core_key = self.render_in_place_core_key();
        let disabled = self.core.is_none()
            || self.playing.get()
            || self.audio_export_busy()
            || self.recording_active.get()
            || self.recording_processing.get();
        let core = self.core.clone();
        let piano_track = self.piano_track.clone();
        let tracks = self.tracks.clone();
        let project_path = self.project_path.clone();
        let freeze_progress = self.freeze_progress.clone();
        let freeze_cancelling = self.freeze_cancelling.clone();
        let freeze_track_name = self.freeze_track_name.clone();
        let feedback = self.transport_feedback.clone();
        ButtonView::new("Freeze Range")
            .small()
            .secondary()
            .tooltip(
                "Freeze the cycle range only (silent before the cycle start, tail after its end) — set a cycle range first",
            )
            .action_id("inspector.freeze_range")
            .disabled(disabled)
            .on_press(move |_| {
                let Some(core) = &core else { return };
                let track_id = piano_track.get();
                if track_id == 0 {
                    feedback.set(Some(
                        "Select a track before freezing a range".to_owned()
                    ));
                    return;
                }
                if core.is_track_frozen(track_id) {
                    feedback.set(Some("Track is already frozen".to_owned()));
                    return;
                }
                let Some(range) = cycle_sample_range(
                    core.cycle_start_sample(),
                    core.cycle_end_sample(),
                ) else {
                    feedback.set(Some(
                        "Set a cycle range before freezing it".to_owned()
                    ));
                    return;
                };
                let name = tracks.with(|tracks| {
                    tracks
                        .iter()
                        .find(|track| track.id == track_id)
                        .map(|track| track.name.clone())
                });
                let Some(name) = name else {
                    feedback.set(Some("Selected track is unavailable".to_owned()));
                    return;
                };
                match core.start_track_freeze_range(
                    track_id,
                    project_path.borrow().clone(),
                    range.start,
                    range.end,
                    freeze_tail_seconds_for(core_key),
                    freeze_wet_for(core_key),
                ) {
                    Ok(()) => {
                        freeze_progress.set(0);
                        freeze_cancelling.set(false);
                        freeze_track_name.set(Some(name));
                    }
                    Err(error) => feedback.set(Some(error.to_string())),
                }
            })
            .into()
    }

    /// Freeze capture cycler: DRY captures pre-fader (live strip applies
    /// on playback); WET captures post-fader baked audio (strip bypassed
    /// on playback). Default DRY keeps the historical capture semantics.
    pub(in crate::ameui) fn freeze_wet_view(&self) -> View {
        let core_key = self.render_in_place_core_key();
        let wet = freeze_wet_for(core_key);
        let disabled = self.core.is_none()
            || self.playing.get()
            || self.audio_export_busy()
            || self.recording_active.get()
            || self.recording_processing.get();
        let feedback = self.transport_feedback.clone();
        ButtonView::new(format!("Freeze {}", if wet { "WET" } else { "DRY" }))
            .small()
            .secondary()
            .tooltip(
                "Freeze capture: DRY captures pre-fader (live strip applies on playback) or WET captures post-fader baked (strip bypassed on playback) — click to cycle",
            )
            .action_id("inspector.freeze_wet")
            .disabled(disabled)
            .on_press(move |_| {
                let next = cycle_freeze_wet_for(core_key);
                feedback.set(Some(if next {
                    "Freeze capture: WET (post-fader baked)".to_owned()
                } else {
                    "Freeze capture: DRY (pre-fader, live strip applies)".to_owned()
                }));
            })
            .into()
    }

    pub(in crate::ameui) fn toggle_track_freeze(&self, track_id: u32) {
        if self.project_transition_active() {
            return;
        }
        let Some(core) = &self.core else { return };
        if core.is_playing()
            || self.audio_export_busy()
            || self.close_confirm.get()
            || self.save_dialog_open.get()
            || self.recording_active.get()
            || self.recording_processing.get()
        {
            self.set_transport_feedback(
                "Stop playback, recording or export before changing track freeze".to_owned(),
            );
            return;
        }
        let Some(name) = self.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|track| {
                    track.id == track_id
                        && matches!(
                            track.kind.as_str(),
                            "Audio" | "Vocal" | "Midi" | "Instrument"
                        )
                })
                .map(|track| track.name.clone())
        }) else {
            return;
        };
        if core.is_track_frozen(track_id) {
            if core.unfreeze_track(track_id) {
                self.refresh_arrange_state(core);
                self.set_transport_feedback(format!("Unfroze {name}"));
            } else {
                self.set_transport_feedback(format!("Could not unfreeze {name}"));
            }
            return;
        }
        match core.start_track_freeze(
            track_id,
            self.project_path.borrow().clone(),
            freeze_tail_seconds_for(self.render_in_place_core_key()),
            freeze_wet_for(self.render_in_place_core_key()),
        ) {
            Ok(()) => {
                self.freeze_progress.set(0);
                self.freeze_cancelling.set(false);
                self.freeze_track_name.set(Some(name));
            }
            Err(error) => self.set_transport_feedback(error.to_string()),
        }
    }

    /// Freeze every still-live freezable track in one sequential worker
    /// job (Track menu, "Freeze all tracks"): the batch twin of
    /// `toggle_track_freeze`'s freeze arm, with the same tail/wet
    /// selections and the same progress overlay — the overlay name is
    /// the track count, so completion reads e.g. "Froze 3 tracks".
    /// Already-frozen tracks are skipped (the worker would only
    /// re-render them onto a fresh artifact); with nothing to do it
    /// says so instead of starting an empty job.
    pub(in crate::ameui) fn freeze_all_tracks(&self) {
        if self.project_transition_active() {
            return;
        }
        let Some(core) = &self.core else { return };
        if core.is_playing()
            || self.audio_export_busy()
            || self.close_confirm.get()
            || self.save_dialog_open.get()
            || self.recording_active.get()
            || self.recording_processing.get()
        {
            self.set_transport_feedback(
                "Stop playback, recording or export before changing track freeze".to_owned(),
            );
            return;
        }
        let targets = self
            .tracks
            .with(|tracks| freeze_all_targets(tracks, &|track_id| core.is_track_frozen(track_id)));
        if targets.is_empty() {
            self.set_transport_feedback("No unfrozen tracks to freeze".to_owned());
            return;
        }
        let count = targets.len();
        match core.start_track_freeze_all(
            targets,
            self.project_path.borrow().clone(),
            freeze_tail_seconds_for(self.render_in_place_core_key()),
            freeze_wet_for(self.render_in_place_core_key()),
        ) {
            Ok(()) => {
                self.freeze_progress.set(0);
                self.freeze_cancelling.set(false);
                self.freeze_track_name.set(Some(if count == 1 {
                    "1 track".to_owned()
                } else {
                    format!("{count} tracks")
                }));
            }
            Err(error) => self.set_transport_feedback(error.to_string()),
        }
    }

    pub(in crate::ameui) fn poll_freeze(&self, core: &HirariCore) -> bool {
        let Some(name) = self.freeze_track_name.get() else {
            return false;
        };
        if let Some(result) = core.poll_track_freeze() {
            self.refresh_arrange_state(core);
            // Capture the latched cancel before clearing it: an `Ok`
            // that races a cancel completed its publish anyway (see
            // `freeze_completed_caption`), so the caption must
            // acknowledge the cancel instead of a bare "Froze …".
            let was_cancelling = self.freeze_cancelling.get();
            self.set_transport_feedback(match result {
                Ok(()) => freeze_completed_caption(&name, was_cancelling),
                Err(error) => error.to_string(),
            });
            self.freeze_cancelling.set(false);
            self.freeze_track_name.set(None);
        } else if let Some(progress) = core.track_freeze_progress() {
            self.freeze_progress.set(progress);
        }
        true
    }

    pub(in crate::ameui) fn cancel_freeze(&self) {
        if self.freeze_track_name.get().is_none() {
            return;
        }
        if self
            .core
            .as_ref()
            .is_some_and(|core| core.cancel_track_freeze())
        {
            self.freeze_cancelling.set(true);
        } else {
            self.set_transport_feedback("Freeze cancel FAILED".to_owned());
        }
    }

    pub(in crate::ameui) fn freeze_progress_view(&self, name: String) -> View {
        let cancelling = self.freeze_cancelling.get();
        View::Card(vec![
            View::Text(if cancelling {
                format!("Cancelling freeze for {name}…")
            } else {
                format!("Freezing {name}…")
            })
            .font_size(15),
            View::ProgressBar(self.freeze_progress.get()),
            View::HStack(vec![
                View::Spacer,
                ButtonView::new("Cancel")
                    .content(
                        View::Center(vec![View::Text("Cancel".to_owned())])
                            .frame(Some(64), Some(20)),
                    )
                    .action_id("freeze.cancel")
                    .secondary()
                    .disabled(cancelling)
                    .into(),
            ]),
        ])
        .frame(Some(400), None)
    }

    fn render_in_place_core_key(&self) -> usize {
        self.core
            .as_ref()
            .map_or(0, |core| std::rc::Rc::as_ptr(core) as usize)
    }

    pub(in crate::ameui) fn render_in_place_options(&self) -> RenderInPlaceOptions {
        rip_options_for(self.render_in_place_core_key())
    }

    /// WET/DRY and tail cyclers for the track inspector's Render in Place
    /// row. The row itself is built in `cards/clip_inspector.rs` (outside
    /// this change's ownership): place this view beside the RENDER IN
    /// PLACE button there. Each press cycles the same thread-local
    /// selection the start handler reads and sets transport feedback —
    /// a `State` set, which also forces the rebuild that repaints the
    /// new labels. Disabled while a render/export/recording owns the
    /// engine, mirroring the RENDER IN PLACE button.
    pub(in crate::ameui) fn render_in_place_options_view(&self) -> View {
        let options = self.render_in_place_options();
        let core_key = self.render_in_place_core_key();
        let disabled = self.core.is_none()
            || self.audio_export_busy()
            || self.recording_active.get()
            || self.recording_processing.get();
        let mode_feedback = self.transport_feedback.clone();
        let dry_wet = ButtonView::new(format!("RIP {}", rip_mode_label(options)))
            .small()
            .secondary()
            .tooltip(
                "Render in Place source: WET post-fader (track fader applies) or DRY pre-fader (inserts kept, fader gain ignored) — click to cycle",
            )
            .action_id("inspector.render_mode")
            .disabled(disabled)
            .on_press(move |_| {
                let next = cycle_rip_dry_wet_for(core_key);
                mode_feedback.set(Some(format!(
                    "Render in Place: {}",
                    rip_variant_text(next)
                )));
            });
        let range_feedback = self.transport_feedback.clone();
        let range_mode = options.range_mode;
        let range_button =
            ButtonView::new(format!("RIP {}", rip_range_label(range_mode)))
                .small()
                .secondary()
                .tooltip(
                    "Render in Place range: FULL renders the source track's extent at its own position or CYCLE renders only the cycle range at the cycle start (no tail appended) — click to cycle",
                )
                .action_id("inspector.render_range")
                .disabled(disabled)
                .on_press(move |_| {
                    let next = cycle_rip_range_for(core_key);
                    range_feedback.set(Some(format!(
                        "Render in Place: {}",
                        rip_variant_text(next)
                    )));
                });
        let tail_feedback = self.transport_feedback.clone();
        let tail = ButtonView::new(format!("Tail {}", rip_tail_label(options.tail_index)))
            .small()
            .secondary()
            .tooltip(
                "Render in Place tail after the track ends (None, 1 s, 2 s, 5 s, 10 s, 30 s) — click to cycle",
            )
            .action_id("inspector.render_tail")
            .disabled(disabled)
            .on_press(move |_| {
                let next = cycle_rip_tail_for(core_key);
                tail_feedback.set(Some(format!(
                    "Render in Place: {}",
                    rip_variant_text(next)
                )));
            });
        View::Wrap {
            item_spacing: 4,
            line_spacing: 4,
            children: vec![
                View::from(dry_wet),
                View::from(tail),
                View::from(range_button),
            ],
        }
    }

    pub(in crate::ameui) fn start_render_in_place(&self, track_id: u32) {
        if self.project_transition_active()
            || self.audio_export_busy()
            || self.close_confirm.get()
            || self.save_dialog_open.get()
            || self.recording_active.get()
            || self.recording_processing.get()
        {
            return;
        }
        let Some(core) = &self.core else { return };
        let Some(source_name) = self.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|track| track.id == track_id)
                .map(|track| track.name.clone())
        }) else {
            return;
        };
        let options = self.render_in_place_options();
        let cycle_range = match resolve_rip_range(
            options.range_mode,
            core.cycle_start_sample(),
            core.cycle_end_sample(),
        ) {
            Ok(range) => range,
            Err(reason) => {
                self.set_transport_feedback(reason.to_owned());
                return;
            }
        };
        // FULL renders the source's own extent (exact samples from the
        // core layout/midi stores) at its own start; CYCLE renders the
        // cycle window at the cycle start. The plan folds the tail into
        // the FULL window, since a ranged stem suppresses the bounce
        // plan's tail append.
        let tail_seconds = render_tail_seconds(options.tail_index as i32);
        let source_window = match options.range_mode {
            RipRangeMode::Full => core.render_in_place_source_window(track_id),
            RipRangeMode::Cycle => None,
        };
        let plan = rip_render_plan(
            options.range_mode,
            cycle_range,
            source_window,
            rip_tail_samples(tail_seconds, core.get_sample_rate()),
        );
        let directory = match HirariCore::create_render_in_place_directory(
            self.project_path.borrow().as_deref(),
        ) {
            Ok(path) => path,
            Err(error) => {
                self.set_transport_feedback(format!(
                    "Could not prepare rendered audio storage ({error})"
                ));
                return;
            }
        };
        let prepared = core.stem_batch_prepare_range(
            &directory.to_string_lossy(),
            2,
            &[track_id],
            tail_seconds,
            options.pre_fader,
            true,
            plan.render_range.clone(),
        );
        if let Some(reason) = prepare_rejected(&prepared) {
            let _ = std::fs::remove_dir(&directory);
            self.set_transport_feedback(reason);
            return;
        }
        let caption = format!(
            "Rendering {source_name} in place ({})…",
            rip_variant_text(options)
        );
        self.audio_export_cancelling.set(false);
        self.queue_next_stem(core, caption.clone());
        if !self.stem_export_active.get() {
            let _ = std::fs::remove_dir(&directory);
            self.set_transport_feedback(self.render_caption.get());
            return;
        }
        self.set_transport_feedback(caption);
        self.render_in_place.replace(Some(RenderInPlaceJob {
            source_name,
            directory,
            placement_sample: plan.placement_sample,
            decoding: None,
        }));
    }

    pub(in crate::ameui) fn finish_render_in_place_bounce(
        &self,
        core: &HirariCore,
        rendered: bool,
    ) {
        let Some(mut job) = self.render_in_place.take() else {
            return;
        };
        self.stem_export_active.set(false);
        let cancelled = self.audio_export_cancelling.get()
            || core
                .get_bounce_status()
                .is_some_and(|(state, _)| state == 5);
        let result = stem_step(&core.stem_batch_settle(rendered));
        let output = match result {
            StemStep::Complete { ref outputs, .. } if outputs.len() == 1 => outputs
                .first()
                .map(PathBuf::from)
                .filter(|path| path.parent() == Some(job.directory.as_path())),
            _ => None,
        };
        if let Some(path) = output.filter(|_| !cancelled) {
            let (sender, receiver) = mpsc::channel();
            let handle = std::thread::Builder::new()
                .name("hirari-render-import".to_owned())
                .spawn(move || {
                    let _ = sender.send(PreparedRenderedTrack::decode(path));
                });
            if handle.is_ok() {
                job.decoding = Some(receiver);
                self.render_in_place.replace(Some(job));
                self.render_caption
                    .set("Preparing the rendered clip…".to_owned());
                self.set_transport_feedback("Preparing the rendered clip…".to_owned());
                return;
            }
        }
        core.stem_batch_abort();
        let reason = if cancelled {
            "Render in place cancelled".to_owned()
        } else {
            match result {
                StemStep::Failed(reason) => format!("Render in place failed ({reason})"),
                _ => "Could not prepare the rendered clip".to_owned(),
            }
        };
        self.discard_render_in_place(job, reason);
    }

    pub(in crate::ameui) fn poll_render_in_place_import(&self) {
        let result = {
            let job = self.render_in_place.borrow();
            let Some(receiver) = job.as_ref().and_then(|job| job.decoding.as_ref()) else {
                return;
            };
            match receiver.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Err(anyhow::anyhow!("Render decoder stopped"))
                }
            }
        };
        let Some(job) = self.render_in_place.take() else {
            return;
        };
        if self.audio_export_cancelling.get() {
            drop(result);
            self.discard_render_in_place(job, "Render in place cancelled".to_owned());
            return;
        }
        let name = format!("{} RIP", job.source_name);
        let imported = result.and_then(|audio| {
            self.core
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("Audio engine is unavailable"))?
                .import_rendered_track(audio, &name, job.placement_sample)
        });
        match (imported, &self.core) {
            (Ok((track, region)), Some(core)) => {
                self.selected_clip.set(Some((track, region as i32)));
                self.piano_track.set(track);
                self.refresh_arrange_state(core);
                self.set_transport_feedback(format!("Rendered to {name}"));
                self.render_caption.set(format!("Rendered to {name}"));
            }
            (Err(error), _) => self.discard_render_in_place(job, error.to_string()),
            (Ok(_), None) => unreachable!("the import requires an engine"),
        }
    }

    fn discard_render_in_place(&self, job: RenderInPlaceJob, reason: String) {
        // This directory was exclusively allocated for this one render.
        let _ = std::fs::remove_dir_all(&job.directory);
        self.audio_export_cancelling.set(false);
        self.render_caption.set(reason.clone());
        self.set_transport_feedback(reason);
    }
}

#[cfg(test)]
mod tests {
    include!("finish.rs");
    include!("render_in_place_dry_ignores_fader_gain_and_tail_reaches_the_render.rs");
}
