

impl HirariAmeApp {


    fn render_score_image_at(&self, width: u32, scale: f32) -> Result<ame_ui::RgbaImage, String> {
        let theme = notation_last_theme();
        ame_ui::render_canvas_offscreen(
            width,
            NOTATION_EXPORT_HEIGHT,
            scale,
            theme.background,
            &theme,
            &[],
            |scene, bounds, context| {
                self.draw_notation(scene, bounds, context);
            },
        )
    }

    /// Exports the current notation window as a PNG (batch 429,
    /// AmeUI #124): the same follow-playhead window `draw_notation`
    /// paints, rendered offscreen at 1280x520 logical at 2x (see the
    /// export test) through `ame_ui::render_canvas_offscreen`, then
    /// written with `save_png_rgba`.
    /// Document title used on printed score PDFs: the saved project's
    /// file stem (without the dirty marker), else the untitled session
    /// name, falling back to "Hirari score".
    fn score_pdf_document_title(&self) -> String {
        let name = self
            .project_path
            .borrow()
            .as_deref()
            .and_then(|path| std::path::Path::new(path).file_stem())
            .map(|stem| stem.to_string_lossy().into_owned())
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| self.untitled_project_name.get().to_owned());
        let name = name.trim().trim_end_matches('*').trim().to_owned();
        if name.is_empty() {
            "Hirari score".to_owned()
        } else {
            name
        }
    }

    pub(in crate::ameui) fn export_score_png(&self, path: &std::path::Path) -> Result<(), String> {
        let image = self.render_score_image(NOTATION_EXPORT_SCALE)?;
        ame_ui::save_png_rgba(image.width(), image.height(), image.as_raw(), path)
    }

    /// Exports the current notation window as a print-ready PDF
    /// (batch 540): the same offscreen painter at 3x, embedded as a
    /// FlateDecode RGB image on an A4 landscape page. This is a raster
    /// print export of the current window, not vector engraving
    /// (declared).
    pub(in crate::ameui) fn export_score_pdf(&self, path: &std::path::Path) -> Result<(), String> {
        let image = self.render_score_image(NOTATION_PDF_EXPORT_SCALE)?;
        let paper = notation_pdf_paper(notation_view_snapshot().pdf_paper);
        let title = self.score_pdf_document_title();
        let bytes = score_pdf_bytes_multi_paper_with_title(
            &[(image.width(), image.height(), image.as_raw())],
            paper,
            &title,
        )?;
        std::fs::write(path, bytes).map_err(|error| format!("PDF write failed: {error}"))
    }

    /// System break beats for all-pages exports (batch 570/579):
    /// labelled rehearsal marks plus meter/key change beats
    /// (the same beats the painter doubles bars at), merged as
    /// the desired-break set for [`notation_pdf_system_windows`]' DP.
    /// Manual score-PDF page breaks stored in Core (sorted unique beats).
    fn notation_pdf_page_breaks(&self) -> Vec<f64> {
        let Some(core) = &self.core else {
            return Vec::new();
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&core.score_page_breaks_json())
        else {
            return Vec::new();
        };
        value
            .get("breaks")
            .and_then(serde_json::Value::as_array)
            .map(|breaks| {
                breaks
                    .iter()
                    .filter_map(serde_json::Value::as_f64)
                    .collect()
            })
            .unwrap_or_default()
    }

    fn notation_pdf_break_beats(&self) -> Vec<f64> {
        let mut beats: Vec<f64> = self
            .markers
            .get()
            .iter()
            .filter(|marker| !marker.label.trim().is_empty())
            .map(|marker| marker.beat)
            .collect();
        let meter_events = self.core.as_ref().map_or_else(Vec::new, |core| {
            crate::ui_shared::arrange_model::valid_time_signatures(
                &core.get_time_signature_events(),
            )
        });
        beats.extend(notation_change_barline_beats(
            &meter_events,
            &self.key_signature_events.get(),
        ));
        if let Some(core) = &self.core {
            if let Ok(value) =
                serde_json::from_str::<serde_json::Value>(&core.score_system_breaks_json())
            {
                if let Some(breaks) = value.get("breaks").and_then(serde_json::Value::as_array) {
                    beats.extend(breaks.iter().filter_map(serde_json::Value::as_f64));
                }
            }
        }
        beats.extend(self.notation_pdf_page_breaks());
        beats
    }

    /// Exports the whole score as a multi-page PDF (batch 542):
    /// successive windows at the selected span (32/64/128 beats,
    /// capped at [`NOTATION_PDF_MAX_PAGES`] pages) starting at
    /// beat 0, one raster page each. Pages slice at span
    /// boundaries (notes sounding across a boundary follow the
    /// window paint's intersection rule — declared v1). The
    /// session view state is restored afterwards.
    pub(in crate::ameui) fn export_score_pdf_all(
        &self,
        path: &std::path::Path,
    ) -> Result<(), String> {
        let view = notation_view_snapshot();
        let _systems_guard = NotationPdfSystemsGuard::enter(view.pdf_systems_per_page);
        let span = sanitize_notation_window_beats(view.window_beats);
        let track_id = self.piano_track.get();
        let end_beat = self
            .piano_notes
            .get()
            .iter()
            .filter(|note| note.track_id == track_id)
            .map(|note| f64::from(note.start_beat) + f64::from(note.length_beats))
            .fold(0.0f64, |a, b| a.max(b));
        let measure_starts = self.measure_starts.get();
        let paper = notation_pdf_paper(view.pdf_paper);
        // Batch 570/579: rehearsal marks and meter/key changes
        // are desired system breaks (DP discount).
        let break_beats = self.notation_pdf_break_beats();
        let systems =
            notation_pdf_system_windows(end_beat, &measure_starts, span, paper, &break_beats);
        let saved = notation_view_snapshot();
        let mut images: Vec<(u32, u32, Vec<u8>)> = Vec::with_capacity(systems.len());
        for (system_index, (start, sys_span)) in systems.iter().enumerate() {
            NOTATION_VIEW.with(|cell| {
                let mut view = cell.borrow_mut();
                view.follow = false;
                view.manual_start = Some(*start);
                view.window_beats = *sys_span;
            });
            // Batch 570: non-final systems justify to the slot
            // width; the final system keeps its natural width.
            let justified = system_index + 1 < systems.len() || view.pdf_justify_last;
            let image = self.render_score_image_at(
                notation_pdf_system_canvas_width_justified(*sys_span, paper, justified),
                NOTATION_PDF_EXPORT_SCALE,
            )?;
            images.push((image.width(), image.height(), image.as_raw().to_vec()));
        }
        NOTATION_VIEW.with(|cell| *cell.borrow_mut() = saved);
        let refs: Vec<(u32, u32, &[u8])> = images
            .iter()
            .map(|(w, h, raw)| (*w, *h, raw.as_slice()))
            .collect();
        // Batch 548: stack systems per page (2 landscape / 3
        // portrait); manual page breaks and the systems-per-page
        // setting split the pages here.
        let per_page = notation_pdf_systems_per_page(paper);
        let system_starts: Vec<f64> = systems.iter().map(|(start, _)| *start).collect();
        let page_breaks = self.notation_pdf_page_breaks();
        let ranges = notation_pdf_page_ranges(&system_starts, &page_breaks, per_page);
        let pages: Vec<Vec<(u32, u32, &[u8])>> = ranges
            .iter()
            .map(|(start, end)| refs[*start..*end].to_vec())
            .collect();
        let title = self.score_pdf_document_title();
        let bytes = score_pdf_bytes_systems_paper_with_title(&pages, paper, &title)?;
        std::fs::write(path, bytes).map_err(|error| format!("PDF write failed: {error}"))
    }

    /// Captures the notation scene itself (batch 544) instead of
    /// rasterizing it: same offscreen setup as
    /// `ame_ui::render_canvas_offscreen` (device/engine/context
    /// via public APIs), painted at logical size with a 3x text
    /// scale factor, so the vector decoder sees logical coords.
    fn capture_score_scene(&self) -> Result<vello::Scene, String> {
        self.capture_score_scene_at(NOTATION_EXPORT_WIDTH)
    }

    fn capture_score_scene_at(&self, width: u32) -> Result<vello::Scene, String> {
        let theme = notation_last_theme();
        let mut context = vello::util::RenderContext::new();
        let device_id = pollster::block_on(context.device(None))
            .ok_or_else(|| "no wgpu adapter found for offscreen canvas render".to_owned())?;
        let device = &context.devices[device_id].device;
        let queue = &context.devices[device_id].queue;
        let mut engine =
            ame_ui::core::engine::Engine::new(device).map_err(|error| error.to_string())?;
        let mut canvas_ctx =
            ame_ui::app::CanvasContext::new(device, queue, &mut engine, &theme, &[]);
        let bounds = ame_ui::app::CanvasBounds {
            x: 0.0,
            y: 0.0,
            width: width as f32,
            height: NOTATION_EXPORT_HEIGHT as f32,
            clip_x: 0.0,
            clip_y: 0.0,
            clip_width: width as f32,
            clip_height: NOTATION_EXPORT_HEIGHT as f32,
            scale_factor: NOTATION_PDF_EXPORT_SCALE,
        };
        let mut scene = vello::Scene::new();
        self.draw_notation(&mut scene, bounds, &mut canvas_ctx);
        Ok(scene)
    }

    /// Exports the current notation window as a vector PDF
    /// (batch 544): the captured scene's paths become PDF path
    /// operators; plain-label glyph runs become font outlines,
    /// and rasterized image patches are traced to outlines.
    /// Unsupported brushes
    /// linear/radial gradients decode to shadings (batch 586), sweep gradients to wedge slices (batch 591), blur rects to layered rounded rects (batch 592), and solid-brush glyph runs to font outlines (batch 593).
    pub(in crate::ameui) fn export_score_pdf_vector(
        &self,
        path: &std::path::Path,
    ) -> Result<(), String> {
        let scene = self.capture_score_scene()?;
        let title = self.score_pdf_document_title();
        let bytes = score_pdf_vector_bytes_paper_with_title(
            &scene,
            f64::from(NOTATION_EXPORT_WIDTH),
            f64::from(NOTATION_EXPORT_HEIGHT),
            notation_pdf_paper(notation_view_snapshot().pdf_paper),
            &title,
        )?;
        std::fs::write(path, bytes).map_err(|error| format!("PDF write failed: {error}"))
    }

    /// Exports the whole score as a multi-page vector PDF
    /// (batch 545): the batch-542 page slicing applied to scene
    /// captures (32-page cap, span boundaries — declared, like
    /// the raster all-pages export).
    pub(in crate::ameui) fn export_score_pdf_vector_all(
        &self,
        path: &std::path::Path,
    ) -> Result<(), String> {
        let view = notation_view_snapshot();
        let _systems_guard = NotationPdfSystemsGuard::enter(view.pdf_systems_per_page);
        let span = sanitize_notation_window_beats(view.window_beats);
        let track_id = self.piano_track.get();
        let end_beat = self
            .piano_notes
            .get()
            .iter()
            .filter(|note| note.track_id == track_id)
            .map(|note| f64::from(note.start_beat) + f64::from(note.length_beats))
            .fold(0.0f64, |a, b| a.max(b));
        let measure_starts = self.measure_starts.get();
        let paper = notation_pdf_paper(view.pdf_paper);
        // Batch 570/579: rehearsal marks and meter/key changes
        // are desired system breaks (DP discount).
        let break_beats = self.notation_pdf_break_beats();
        let systems =
            notation_pdf_system_windows(end_beat, &measure_starts, span, paper, &break_beats);
        let saved = notation_view_snapshot();
        let collected: Result<Vec<vello::Scene>, String> = systems
            .iter()
            .enumerate()
            .map(|(system_index, (start, sys_span))| {
                NOTATION_VIEW.with(|cell| {
                    let mut view = cell.borrow_mut();
                    view.follow = false;
                    view.manual_start = Some(*start);
                    view.window_beats = *sys_span;
                });
                // Batch 570: non-final systems justify to the
                // slot width; the final keeps its natural width.
                let justified = system_index + 1 < systems.len() || view.pdf_justify_last;
                self.capture_score_scene_at(notation_pdf_system_canvas_width_justified(
                    *sys_span, paper, justified,
                ))
            })
            .collect();
        NOTATION_VIEW.with(|cell| *cell.borrow_mut() = saved);
        let scenes = collected?;
        // Batch 548: decode each system into its page slot
        // (2 per landscape page / 3 per portrait); manual page
        // breaks and the systems-per-page setting split pages.
        let per_page = notation_pdf_systems_per_page(paper);
        let system_starts: Vec<f64> = systems.iter().map(|(start, _)| *start).collect();
        let page_breaks = self.notation_pdf_page_breaks();
        let ranges = notation_pdf_page_ranges(&system_starts, &page_breaks, per_page);
        let mut pages: Vec<Vec<VectorPageContent>> = Vec::with_capacity(ranges.len());
        for (range_start, range_end) in ranges {
            let mut page: Vec<VectorPageContent> = Vec::with_capacity(range_end - range_start);
            for (slot_in_page, i) in (range_start..range_end).enumerate() {
                let scene = &scenes[i];
                // Batch 552 natural widths; batch 570 justifies
                // non-final systems to the slot width (same width
                // the capture above used).
                let justified = i + 1 < systems.len() || view.pdf_justify_last;
                let canvas_w = f64::from(notation_pdf_system_canvas_width_justified(
                    systems[i].1,
                    paper,
                    justified,
                ));
                let aspect = canvas_w / f64::from(NOTATION_EXPORT_HEIGHT);
                let rect = notation_pdf_system_slot(paper, aspect, slot_in_page);
                page.push(decode_vector_page_rect(
                    scene,
                    canvas_w,
                    f64::from(NOTATION_EXPORT_HEIGHT),
                    rect,
                    f64::from(paper.1),
                )?);
            }
            pages.push(page);
        }
        let title = self.score_pdf_document_title();
        let bytes = assemble_vector_pdf_pages_with_title(&pages, paper, &title);
        std::fs::write(path, bytes).map_err(|error| format!("PDF write failed: {error}"))
    }

    /// Key signature for marquee resolution (batch 448): same
    /// core read the Down arm uses, factored out for the Up arm.
    fn notation_key_signature(&self) -> KeySignatureContract {
        self.core
            .as_ref()
            .map_or_else(KeySignatureContract::default, |core| core.key_signature())
    }

    pub(in crate::ameui) fn on_notation_pointer(&mut self, event: CanvasPointerEvent) -> bool {
        let track_id = self.piano_track.get();
        let geometry = notation_geometry_snapshot()
            .unwrap_or_else(|| NotationGeometry::new(0.0, 0.0, 640.0, 260.0));
        // Edits and previews must redraw: bump the dirty generation and
        // the piano scene revision in lockstep, exactly like
        // `on_piano_pointer` (the notation canvas subscribes to the
        // same revision).
        self.dirty_piano
            .set((track_id, self.dirty_piano.get().1.wrapping_add(1)));
        self.piano_scene_revision
            .set(self.piano_scene_revision.get().wrapping_add(1));
        // Hover highlight for the notehead under an idle pointer; cleared
        // on Leave and presses, skipped while an edit/marquee owns the drag.
        let mut hover_changed = false;
        if matches!(
            event.phase,
            CanvasPointerPhase::Enter | CanvasPointerPhase::Moved | CanvasPointerPhase::Leave
        ) && event.button.is_none()
            && self.piano_edit.is_none()
            && self.piano_marquee.is_none()
        {
            let next = if event.phase == CanvasPointerPhase::Leave {
                None
            } else {
                let notes = self.piano_notes.get();
                let visible: Vec<(usize, PianoNote)> = notes
                    .iter()
                    .enumerate()
                    .filter(|(_, note)| {
                        let beat = f64::from(note.start_beat.max(0.0));
                        note.track_id == track_id
                            && notation_note_intersects_window(
                                beat,
                                f64::from(note.length_beats),
                                geometry.window_start,
                                geometry.window_end(),
                            )
                    })
                    .map(|(index, note)| (index, note.clone()))
                    .collect();
                let key_signature = self
                    .core
                    .as_ref()
                    .map_or_else(KeySignatureContract::default, |core| core.key_signature());
                let key_events = self.key_signature_events.get();
                let ottava_shifts = ottava_shifts_for_piano_notes(&notes, track_id);
                notation_note_at(
                    &geometry,
                    &key_events,
                    key_signature,
                    &visible,
                    event.x,
                    event.y,
                    &ottava_shifts,
                )
            };
            if next != self.notation_hover_note.get() {
                self.notation_hover_note.set(next);
                hover_changed = true;
            }
        }
        match event.phase {
            CanvasPointerPhase::Enter | CanvasPointerPhase::Leave => hover_changed,
            CanvasPointerPhase::Down => {
                self.notation_hover_note.set(None);
                let notes = self.piano_notes.get();
                let visible: Vec<(usize, PianoNote)> = notes
                    .iter()
                    .enumerate()
                    .filter(|(_, note)| {
                        // Same interval-intersection semantics as the
                        // paint: a note sounding into the window from
                        // before its left edge is hit by its body span
                        // inside the window (see
                        // `notation_note_intersects_window`).
                        let beat = f64::from(note.start_beat.max(0.0));
                        note.track_id == track_id
                            && notation_note_intersects_window(
                                beat,
                                f64::from(note.length_beats),
                                geometry.window_start,
                                geometry.window_end(),
                            )
                    })
                    .map(|(index, note)| (index, note.clone()))
                    .collect();
                let key_signature = self
                    .core
                    .as_ref()
                    .map_or_else(KeySignatureContract::default, |core| core.key_signature());
                let key_events = self.key_signature_events.get();
                // Batch 502: ottava-displaced heads hit-test on
                // their displayed rows.
                let ottava_shifts = ottava_shifts_for_piano_notes(&notes, track_id);
                // Batch 447: a press on a note's end edge must arm
                // Resize even when it lands at/after the exclusive
                // end beat (where `notation_note_at`'s half-open body
                // test misses and the press would otherwise Add a new
                // note). The handle check itself (row + 8px window)
                // is shared; copy/group contexts still fall through
                // to the generic arms below.
                let resize_press = if event.modifiers.shift
                    || event.modifiers.control
                    || event.modifiers.super_key
                {
                    None
                } else {
                    visible
                        .iter()
                        .find(|(index, candidate)| {
                            notation_resize_hit(
                                &geometry,
                                &key_events,
                                key_signature,
                                candidate,
                                ottava_shift_for(&ottava_shifts, *index),
                                event.x,
                                event.y,
                                8.0,
                            )
                        })
                        .map(|(index, _)| *index)
                };
                match notation_note_at(
                    &geometry,
                    &key_events,
                    key_signature,
                    &visible,
                    event.x,
                    event.y,
                    &ottava_shifts,
                ) {
                    Some(global_index) => {
                        let Some(note) = notes.get(global_index).cloned() else {
                            return false;
                        };
                        // Effective multi-selection: primary + Shift extras.
                        let mut effective = self.selected_notes.get();
                        if let Some(primary) = self.selected_note.get() {
                            if !effective.contains(&primary) {
                                effective.push(primary);
                            }
                        }
                        effective.sort_unstable();
                        if event.modifiers.shift {
                            // Shift-click toggles this note in the
                            // selection and never arms a drag edit.
                            if effective.contains(&global_index) {
                                effective.retain(|index| *index != global_index);
                            } else {
                                effective.push(global_index);
                            }
                            effective.sort_unstable();
                            effective.dedup();
                            let primary = if effective.contains(&global_index) {
                                Some(global_index)
                            } else {
                                effective.first().copied()
                            };
                            self.selected_notes.set(effective);
                            self.selected_note.set(primary);
                            return true;
                        }
                        // A press on a note inside a multi-selection
                        // drags the whole group; any other press resets
                        // to single.
                        let group_drag = effective.len() > 1 && effective.contains(&global_index);
                        if !group_drag {
                            self.selected_notes.set(Vec::new());
                        }
                        self.selected_note.set(Some(global_index));
                        if self.arrange_locked.get() {
                            self.status.set("NOTATION: ARRANGE LOCKED".to_owned());
                            return true;
                        }
                        let copy_drag = event.modifiers.control || event.modifiers.super_key;
                        // Batch 447: a press on the note's end edge
                        // (within the handle window, same row) arms a
                        // Resize instead of a Move — single-note edits
                        // only, and never under copy-drag. The head
                        // itself stays a Move handle. (A press a hair
                        // past the end can still resolve here: the
                        // generic body test is half-open, so the
                        // handle window is checked on the hit note —
                        // and also for the exclusive-end miss in the
                        // `None` arm below via `resize_press`.)
                        let resize_hit = !group_drag
                            && !copy_drag
                            && notation_resize_hit(
                                &geometry,
                                &key_events,
                                key_signature,
                                &note,
                                ottava_shift_for(&ottava_shifts, global_index),
                                event.x,
                                event.y,
                                8.0,
                            );
                        if resize_hit {
                            self.piano_edit = Some(PianoEdit {
                                kind: PianoEditKind::Resize,
                                note_index: Some(global_index),
                                down_x: event.x,
                                down_y: event.y,
                                orig_pitch: note.pitch,
                                orig_start: note.start_beat,
                                orig_length: note.length_beats,
                                delta_beats: 0.0,
                                delta_pitches: 0,
                                copy: false,
                                others: Vec::new(),
                                voice: 0,
                            });
                            return true;
                        }
                        let others = if group_drag {
                            effective
                                .iter()
                                .filter(|index| **index != global_index)
                                .filter_map(|index| {
                                    notes
                                        .get(*index)
                                        .map(|other| (*index, other.pitch, other.start_beat))
                                })
                                .collect()
                        } else {
                            Vec::new()
                        };
                        // A press anywhere else on the head/body arms
                        // a Move; only the end-edge handle (checked
                        // above) arms a Resize.
                        self.piano_edit = Some(PianoEdit {
                            kind: PianoEditKind::Move,
                            note_index: Some(global_index),
                            down_x: event.x,
                            down_y: event.y,
                            orig_pitch: note.pitch,
                            orig_start: note.start_beat,
                            orig_length: note.length_beats,
                            delta_beats: 0.0,
                            delta_pitches: 0,
                            copy: copy_drag,
                            others,
                            voice: 0,
                        });
                        true
                    }
                    None => {
                        // Batch 447: exclusive-end resize press (see
                        // `resize_press` above) — arm Resize on that
                        // note instead of adding a new one. Locked
                        // arrange still only selects.
                        if let Some(global_index) = resize_press {
                            let Some(note) = notes.get(global_index).cloned() else {
                                return false;
                            };
                            self.selected_notes.set(Vec::new());
                            self.selected_note.set(Some(global_index));
                            if self.arrange_locked.get() {
                                self.status.set("NOTATION: ARRANGE LOCKED".to_owned());
                                return true;
                            }
                            self.piano_edit = Some(PianoEdit {
                                kind: PianoEditKind::Resize,
                                note_index: Some(global_index),
                                down_x: event.x,
                                down_y: event.y,
                                orig_pitch: note.pitch,
                                orig_start: note.start_beat,
                                orig_length: note.length_beats,
                                delta_beats: 0.0,
                                delta_pitches: 0,
                                copy: false,
                                others: Vec::new(),
                                voice: 0,
                            });
                            return true;
                        }
                        if event.modifiers.shift {
                            // Batch 448: Shift-drag on empty staff
                            // space marquees notes (selection-only, so
                            // it also works under the arrange lock);
                            // it must not accidentally add a note.
                            self.notation_marquee = Some((event.x, event.y, event.x, event.y));
                            return true;
                        }
                        if self.arrange_locked.get() {
                            self.status.set("NOTATION: ARRANGE LOCKED".to_owned());
                            return true;
                        }
                        if track_id == 0 {
                            self.status.set("NOTATION: NO TRACK SELECTED".to_owned());
                            return true;
                        }
                        self.selected_notes.set(Vec::new());
                        let step = 4.0 / self.arrange_snap_division.get().max(1.0);
                        let beat = geometry.beat_at_local_x(event.x).min(
                            (geometry.window_start as f32 + geometry.window_beats as f32 - step)
                                .max(geometry.window_start as f32),
                        );
                        self.piano_edit = Some(PianoEdit {
                            kind: PianoEditKind::Add,
                            note_index: None,
                            down_x: event.x,
                            down_y: event.y,
                            orig_pitch: geometry.pitch_at_local_y(event.y),
                            orig_start: beat,
                            orig_length: 0.0,
                            delta_beats: 0.0,
                            delta_pitches: 0,
                            copy: false,
                            others: Vec::new(),
                            // Batch 459: score adds take the input
                            // voice selector's current voice.
                            voice: self.notation_input_voice.get().min(3),
                        });
                        true
                    }
                }
            }
            CanvasPointerPhase::Moved => {
                // Batch 448: a live marquee owns the drag (no edit is
                // armed alongside it).
                if let Some(marquee) = &mut self.notation_marquee {
                    marquee.2 = event.x;
                    marquee.3 = event.y;
                    return true;
                }
                let Some(edit) = self.piano_edit.as_mut() else {
                    return hover_changed;
                };
                let step = 4.0 / self.arrange_snap_division.get().max(1.0);
                let raw_beats = if geometry.px_per_beat > 0.0 {
                    ((event.x - edit.down_x) / geometry.px_per_beat) as f32
                } else {
                    0.0
                };
                edit.delta_beats = (raw_beats / step).round() * step;
                // Pitch delta through the staff-step mapping, not
                // pixels-per-semitone: the natural pitch of the current
                // row minus the natural pitch of the press row, added
                // to the note's own chromatic pitch at commit. A white
                // key source therefore lands on the destination row's
                // natural; a sharp source keeps its sharp offset.
                let down_pitch = i32::from(geometry.pitch_at_local_y(edit.down_y));
                edit.delta_pitches = i32::from(geometry.pitch_at_local_y(event.y)) - down_pitch;
                true
            }
            CanvasPointerPhase::Up => {
                // Batch 448: finish a Shift-drag marquee (selection
                // only — no edit, no undo). Hits ADD to the existing
                // selection (Shift semantics, piano-roll parity); the
                // first hit becomes primary. An empty rect preserves
                // the selection (the piano/arrange marquee behaviour).
                if let Some((x1, y1, x2, y2)) = self.notation_marquee.take() {
                    // Rebuild the same window-filtered visible set the
                    // Down arm hit-tested (track + window scope), so a
                    // note scrolled out of the window mid-drag cannot
                    // be selected by a stale rect.
                    let notes_now = self.piano_notes.get();
                    let visible_now: Vec<(usize, PianoNote)> = notes_now
                        .iter()
                        .enumerate()
                        .filter(|(_, note)| {
                            let beat = f64::from(note.start_beat.max(0.0));
                            note.track_id == track_id
                                && notation_note_intersects_window(
                                    beat,
                                    f64::from(note.length_beats),
                                    geometry.window_start,
                                    geometry.window_end(),
                                )
                        })
                        .map(|(index, note)| (index, note.clone()))
                        .collect();
                    let marquee_key_events = self.key_signature_events.get();
                    let marquee_shifts = ottava_shifts_for_piano_notes(&notes_now, track_id);
                    let hits = notation_notes_in_marquee(
                        &geometry,
                        &marquee_key_events,
                        self.notation_key_signature(),
                        &visible_now,
                        x1,
                        y1,
                        x2,
                        y2,
                        &marquee_shifts,
                    );
                    let mut effective = self.selected_notes.get();
                    if let Some(primary) = self.selected_note.get() {
                        if !effective.contains(&primary) {
                            effective.push(primary);
                        }
                    }
                    effective.extend(hits.iter().copied());
                    effective.sort_unstable();
                    effective.dedup();
                    if let Some(first) = hits.first() {
                        self.selected_note.set(Some(*first));
                    }
                    self.selected_notes.set(effective.clone());
                    self.status
                        .set(format!("{} NOTES SELECTED", effective.len()));
                    return true;
                }
                // A no-delta press is a click-select: discard the armed
                // edit without committing (a commit would clear the
                // selection the click just made), so the shared
                // selection mirrors survive for Delete. Real drags and
                // adds (and copy clicks) commit through the piano
                // roll's committer as one undo step.
                let click_select = self.piano_edit.as_ref().is_some_and(|edit| {
                    matches!(edit.kind, PianoEditKind::Move | PianoEditKind::Resize)
                        && !edit.copy
                        && edit.delta_beats == 0.0
                        && edit.delta_pitches == 0
                });
                if click_select {
                    self.piano_edit = None;
                } else if self.piano_edit.is_some() {
                    self.commit_piano_edit();
                }
                true
            }
            CanvasPointerPhase::Cancelled => {
                self.piano_edit = None;
                self.notation_marquee = None;
                true
            }
        }
    }

}
