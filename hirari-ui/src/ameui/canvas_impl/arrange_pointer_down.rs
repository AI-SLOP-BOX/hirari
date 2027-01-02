

impl HirariAmeApp {


    fn arrange_pointer_down(&mut self, event: CanvasPointerEvent) -> bool {

                    self.arrange_active_pointer_id = Some(event.pointer_id);
                    self.arrange_hover_clip.set((0, 0));
                    self.arrange_hover_track.set(0);
                    self.arrange_hover_marker.set(0);
                    self.arrange_hover_auto.set((0, 0));
                    self.arrange_hover_handle.set((0, 0, 0));
                    self.arrange_hover_section.set(0);
                    let tool = self.arrange_tool.get();
                    if tool == 8
                        && (event.y as f32) >= self.arrange_geometry.ruler_height
                        && (event.x as f32) >= self.arrange_geometry.header_width
                    {
                        // Warp tool: clips with warp markers edit
                        // those; clips without any fall back to
                        // hitpoint editing inside `warp_down`.
                        if self.warp_down(event.x, event.y) {
                            return true;
                        }
                    }
                    if tool == 2
                        && (event.y as f32) >= self.arrange_geometry.ruler_height
                        && (event.x as f32) >= self.arrange_geometry.header_width
                    {
                        let tracks = visible_arrange_tracks(self.tracks.get());
                        if let Some((track_id, clip_id)) = clip_at(
                            &tracks,
                            &self.arrange_geometry,
                            event.x as f32,
                            event.y as f32,
                        ) {
                            if clip_id > 0 {
                                if let Some(core) = self.core.clone() {
                                    let beat =
                                        f64::from(self.arrange_geometry.beat_for_x(event.x as f32));
                                    if core.split_region(track_id, clip_id as u32, beat) {
                                        self.selected_clip.set(Some((track_id, clip_id)));
                                        self.status.set(format!("CLIP SPLIT AT {beat:.2} BEATS"));
                                        self.refresh_arrange_state(&core);
                                    }
                                }
                            }
                        }
                        return true;
                    }
                    if tool == 1
                        && (event.y as f32) >= self.arrange_geometry.ruler_height
                        && (event.x as f32) >= self.arrange_geometry.header_width
                    {
                        if self.arrange_locked.get() {
                            return true;
                        }
                        let tracks = visible_arrange_tracks(self.tracks.get());
                        let lane_index = ((event.y as f32 - self.arrange_geometry.ruler_height)
                            / self.arrange_geometry.lane_height.max(1.0))
                        .floor() as usize;
                        let Some(track) = tracks.get(lane_index) else {
                            return true;
                        };
                        let Some(pitch) = self.arrange_geometry.midi_pencil_pitch(
                            lane_index,
                            track,
                            event.y as f32,
                        ) else {
                            self.status.set(
                                if track.accepts_midi_notes() {
                                    "DRAW ON THE MIDI ROW"
                                } else {
                                    "CHOOSE A MIDI OR INSTRUMENT TRACK"
                                }
                                .to_owned(),
                            );
                            return true;
                        };
                        let Some(core) = self.core.clone() else {
                            return true;
                        };
                        let snap = 4.0 / self.arrange_snap_division.get().max(1.0);
                        let raw_beat = self.arrange_geometry.beat_for_x(event.x as f32).max(0.0);
                        let beat = (raw_beat / snap).floor() * snap;
                        let note_length = f64::from(snap.max(0.0625));
                        let start = core.beats_to_samples(f64::from(beat));
                        let end = core.beats_to_samples(f64::from(beat) + note_length);
                        let result = core.set_midi_note_checked(
                            track.id,
                            pitch,
                            96,
                            start,
                            end.saturating_sub(start),
                        );
                        match result {
                            MidiNoteUpsertResult::Accepted => {
                                self.status
                                    .set(format!("MIDI NOTE ADDED · {pitch} · {beat:.2}"));
                            }
                            MidiNoteUpsertResult::Unchanged => {
                                self.status
                                    .set(format!("MIDI NOTE UNCHANGED · {pitch} · {beat:.2}"));
                            }
                            MidiNoteUpsertResult::Rejected => {
                                self.status
                                    .set(format!("MIDI NOTE REJECTED · {pitch} · {beat:.2}"));
                                return true;
                            }
                        }
                        self.piano_track.set(track.id);
                        self.selected_clip.set(None);
                        self.refresh_arrange_state(&core);
                        return true;
                    }
                    // Mute tool: click a clip to flip its region mute (the
                    // click-solo of arrangement editing; one undo entry per
                    // toggle like the inspector).
                    if tool == 6
                        && (event.y as f32) >= self.arrange_geometry.ruler_height
                        && (event.x as f32) >= self.arrange_geometry.header_width
                    {
                        let tracks = visible_arrange_tracks(self.tracks.get());
                        let Some((track_id, clip_id)) = clip_at(
                            &tracks,
                            &self.arrange_geometry,
                            event.x as f32,
                            event.y as f32,
                        )
                        .filter(|(_, clip_id)| *clip_id > 0) else {
                            return true;
                        };
                        let Some(core) = self.core.clone() else {
                            return true;
                        };
                        if self.arrange_locked.get() {
                            return true;
                        }
                        let muted = tracks
                            .iter()
                            .find(|track| track.id == track_id)
                            .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
                            .map(|clip| clip.muted)
                            .unwrap_or(false);
                        core.begin_undo_transaction(if muted {
                            "Unmute Clips"
                        } else {
                            "Mute Clips"
                        });
                        let applied = core.set_region_muted(track_id, clip_id as u32, !muted);
                        if applied {
                            let ended =
                                end_undo_checked(&core, "Clip mute", |msg| self.status.set(msg));
                            self.refresh_arrange_state(&core);
                            if ended {
                                self.selected_clip.set(Some((track_id, clip_id)));
                                self.status.set(if muted {
                                    "CLIP UNMUTED".to_owned()
                                } else {
                                    "CLIP MUTED".to_owned()
                                });
                            }
                        } else {
                            self.status.set("CLIP MUTE REJECTED".to_owned());
                            abort_undo_checked(&core, "Clip mute", |_| {
                                let current = self.status.get();
                                self.status.set(format!("{current} · UNDO ABORT FAILED"));
                            });
                        }
                        return true;
                    }
                    // Lock tool: click a clip to flip its region lock. The
                    // engine itself refuses every edit on a locked clip
                    // (move, trim, delete, scalar edits already checked; the
                    // move/delete hosts were closed this round), so the seal
                    // is enforced where the audio lives, not just in this UI.
                    if tool == 7
                        && (event.y as f32) >= self.arrange_geometry.ruler_height
                        && (event.x as f32) >= self.arrange_geometry.header_width
                    {
                        let tracks = visible_arrange_tracks(self.tracks.get());
                        let Some((track_id, clip_id)) = clip_at(
                            &tracks,
                            &self.arrange_geometry,
                            event.x as f32,
                            event.y as f32,
                        )
                        .filter(|(_, clip_id)| *clip_id > 0) else {
                            return true;
                        };
                        let Some(core) = self.core.clone() else {
                            return true;
                        };
                        let locked = tracks
                            .iter()
                            .find(|track| track.id == track_id)
                            .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
                            .map(|clip| clip.locked)
                            .unwrap_or(false);
                        let applied = core.set_region_locked(track_id, clip_id as u32, !locked);
                        if applied {
                            self.selected_clip.set(Some((track_id, clip_id)));
                            self.status.set(if locked {
                                "CLIP UNLOCKED".to_owned()
                            } else {
                                "CLIP LOCKED".to_owned()
                            });
                            self.refresh_arrange_state(&core);
                        } else {
                            self.status.set("CLIP LOCK REJECTED".to_owned());
                        }
                        return true;
                    }
                    if matches!(tool, 3 | 4)
                        && (event.y as f32) >= self.arrange_geometry.ruler_height
                        && (event.x as f32) >= self.arrange_geometry.header_width
                    {
                        let tracks = visible_arrange_tracks(self.tracks.get());
                        let Some((track_id, clip_id)) = clip_at(
                            &tracks,
                            &self.arrange_geometry,
                            event.x as f32,
                            event.y as f32,
                        )
                        .filter(|(_, clip_id)| tool == 3 || *clip_id > 0) else {
                            return true;
                        };
                        let Some(core) = self.core.clone() else {
                            return true;
                        };
                        if tool == 3 {
                            let beat = f64::from(
                                self.arrange_geometry.beat_for_x(event.x as f32).max(0.0),
                            );
                            if clip_id < 0 {
                                self.duplicate_midi_clip(&core, &tracks, track_id, clip_id);
                                return true;
                            }
                            let duplicate_id =
                                core.duplicate_region(track_id, clip_id as u32, beat);
                            if duplicate_id != 0 {
                                self.selected_clip
                                    .set(Some((track_id, duplicate_id as i32)));
                                self.status.set(format!("CLIP DUPLICATED AT {beat:.2}"));
                                self.refresh_arrange_state(&core);
                            }
                            return true;
                        }
                        let source = self.sync_link_source.get();
                        if source.is_none() {
                            self.sync_link_source.set(Some((track_id, clip_id as u32)));
                            self.status.set("SELECT A SECOND CLIP TO LINK".to_owned());
                            return true;
                        }
                        let (source_track, source_region) = source.unwrap_or_default();
                        self.sync_link_source.set(None);
                        if (source_track, source_region) == (track_id, clip_id as u32) {
                            self.status.set("LINK CANCELLED".to_owned());
                            return true;
                        }
                        let existing_group = tracks
                            .iter()
                            .find(|track| track.id == source_track)
                            .and_then(|track| {
                                track
                                    .clips
                                    .iter()
                                    .find(|clip| clip.id == source_region as i32)
                            })
                            .map(|clip| clip.sync_group)
                            .unwrap_or(0);
                        let group = if existing_group == 0 {
                            tracks
                                .iter()
                                .flat_map(|track| track.clips.iter())
                                .map(|clip| clip.sync_group)
                                .max()
                                .unwrap_or(0)
                                .saturating_add(1)
                                .max(1)
                        } else {
                            existing_group
                        };
                        if core.set_region_sync_group(source_track, source_region, group)
                            && core.set_region_sync_group(track_id, clip_id as u32, group)
                        {
                            self.status.set("CLIPS LINKED".to_owned());
                            self.refresh_arrange_state(&core);
                        } else {
                            self.status.set("CLIP LINK FAILED".to_owned());
                        }
                        return true;
                    }
                    // Double-click splits the clip under the cursor at the
                    // click beat (the landed click_count makes the second
                    // press reliable instead of arming a move/seek).
                    if event.click_count >= 2
                        && (event.y as f32) >= self.arrange_geometry.ruler_height
                        && (event.x as f32) >= self.arrange_geometry.header_width
                    {
                        let tracks = visible_arrange_tracks(self.tracks.get());
                        if let Some((track_id, clip_id)) = clip_at(
                            &tracks,
                            &self.arrange_geometry,
                            event.x as f32,
                            event.y as f32,
                        ) {
                            if clip_id < 0 {
                                self.selected_midi_onsets.set(
                                    tracks
                                        .iter()
                                        .find(|track| track.id == track_id)
                                        .and_then(|track| {
                                            track.clips.iter().find(|clip| clip.id == clip_id)
                                        })
                                        .and_then(|clip| clip.midi_onsets),
                                );
                                self.selected_clip.set(Some((track_id, clip_id)));
                                self.piano_track.set(track_id);
                                return true;
                            }
                            if let Some(core) = self.core.clone() {
                                let beat =
                                    f64::from(self.arrange_geometry.beat_for_x(event.x as f32));
                                if core.split_region(track_id, clip_id as u32, beat) {
                                    self.selected_clip.set(Some((track_id, clip_id)));
                                    self.status.set(format!("CLIP SPLIT AT {beat:.2} BEATS"));
                                    self.refresh_arrange_state(&core);
                                }
                            }
                            return true;
                        }
                    }
                    // The header controls are drawn directly into the timeline
                    // canvas, so route their hit targets to the same engine
                    // actions as the mixer channel strip.
                    if (event.y as f32) >= self.arrange_geometry.ruler_height
                        && (event.x as f32) < self.arrange_geometry.header_width
                        && self.arrange_geometry.lane_height > 0.0
                    {
                        let lane = ((event.y as f32 - self.arrange_geometry.ruler_height)
                            / self.arrange_geometry.lane_height)
                            .floor() as usize;
                        let tracks = visible_arrange_tracks(self.tracks.get());
                        if let Some(track) = tracks.get(lane) {
                            let lane_y = f64::from(self.arrange_geometry.y_for_lane(lane));
                            let control = (0..3).find(|&index| {
                                let (left, top, size) =
                                    self.arrange_geometry.track_control_rect(index);
                                (left..left + size).contains(&event.x)
                                    && (lane_y + top..lane_y + top + size).contains(&event.y)
                            });
                            if let Some(core) = self.core.clone() {
                                match control {
                                    Some(0) => core.set_mute(track.id, !track.muted),
                                    Some(1) => core.set_solo(track.id, !track.solo),
                                    Some(2) => {
                                        let _ = core.set_track_armed(track.id, !track.record_armed);
                                    }
                                    _ => {
                                        self.piano_track.set(track.id);
                                        self.selected_clip.set(None);
                                        return true;
                                    }
                                }
                                self.refresh_arrange_state(&core);
                            }
                            return true;
                        }
                    }
                    // The arranger lane lives in the ruler band's bottom
                    // half (18..ruler). Press on a segment to move/resize
                    // it, press on empty lane to draw a new one, double
                    // press to delete. Commits are atomic upserts through
                    // the engine (overlaps refuse with a status line).
                    let lane_top = self.arrange_geometry.ruler_height - 14.0;
                    if (event.y as f32) >= lane_top
                        && (event.y as f32) < self.arrange_geometry.ruler_height
                        && (event.x as f32) >= self.arrange_geometry.header_width
                    {
                        if self.arrange_locked.get() {
                            return true;
                        }
                        let beat = self.arrange_geometry.beat_for_x(event.x as f32);
                        let edge_beats =
                            3.0 / f64::from(self.arrange_geometry.px_per_beat.max(1.0));
                        let sections = self.arranger_sections.get();
                        if event.click_count >= 2 {
                            if let Some(hit) = sections.iter().find(|section| {
                                f64::from(beat) >= f64::from(section.start_beat)
                                    && f64::from(beat) < f64::from(section.end_beat)
                            }) {
                                if let Some(core) = &self.core {
                                    if core.delete_arranger_section(hit.id) {
                                        self.status.set(format!("SECTION {} DELETED", hit.name));
                                        self.refresh_arrange_state(core);
                                    }
                                }
                            }
                            return true;
                        }
                        let hit = sections.iter().find(|section| {
                            f64::from(beat) >= f64::from(section.start_beat)
                                && f64::from(beat) < f64::from(section.end_beat)
                        });
                        if let Some(section) = hit {
                            let edge = if f64::from(beat) - f64::from(section.start_beat)
                                <= edge_beats
                            {
                                1u8
                            } else if f64::from(section.end_beat) - f64::from(beat) <= edge_beats {
                                2u8
                            } else {
                                0u8
                            };
                            self.arranger_lane_drag = Some(ArrangerLaneDrag {
                                id: section.id,
                                name: section.name.clone(),
                                edge,
                                start_beat: section.start_beat,
                                end_beat: section.end_beat,
                                grab_offset: (beat - section.start_beat) as f32,
                            });
                            return true;
                        }
                        // Empty lane: start drawing a new segment.
                        self.arranger_lane_drag = Some(ArrangerLaneDrag {
                            id: 0,
                            name: String::new(),
                            edge: 2,
                            start_beat: beat,
                            end_beat: beat,
                            grab_offset: 0.0,
                        });
                        return true;
                    }
    include!("canvas_pointer_ruler_hover.rs")
    }

    /// Uploads `pixels` into the caller's one persistent texture and
    /// registers it by borrow (#105): the texture is created once at
    /// the given size, rewritten in place each frame, then either
    /// `update_texture`d into the existing registered image or
    /// `try_register_texture`d on first use. On error both the texture
    /// and any registered handle stay in the caller's slots, so the
    /// caller keeps its source frame for the next draw instead of
    /// reallocating (and, for video, the poll will not re-stash a
    /// frame whose revision it already advanced past).
    ///
    /// Both failure arms are queued upstream for
    /// `App::on_canvas_draw_error`: `update_texture` always pushed
    /// into `draw_errors`, and `try_register_texture` now does too
    /// via `record_error` (AmeUI #125, landed upstream — the local
    /// `report_error` here was the batch-431 removal of that
    /// workaround; re-reporting would double-queue). A success
    /// clears only this canvas's entry in `last_error` (round-11
    /// B1) so a later recurrence on this canvas surfaces again.
    /// Returns whether the registered image now holds `pixels`.
    fn upload_persistent_canvas_texture(
        context: &mut CanvasContext<'_>,
        persistent: &mut Option<wgpu::Texture>,
        image_slot: &mut Option<CanvasTexture>,
        last_error: &mut HashMap<String, String>,
        canvas_id: &str,
        width: u32,
        height: u32,
        label: &str,
        pixels: &[u8],
    ) -> bool {
        // A size change (video) retires both the persistent texture
        // and its registration: `update_texture` validates against the
        // registered image size and would refuse the new dimensions.
        if persistent
            .as_ref()
            .is_some_and(|texture| texture.width() != width || texture.height() != height)
        {
            if let Some(old_image) = image_slot.take() {
                context.unregister_texture(old_image);
            }
            *persistent = None;
        }
        let texture = persistent.get_or_insert_with(|| {
            context.create_render_target(width, height, Some(label), wgpu::TextureUsages::COPY_DST)
        });
        context.queue().write_texture(
            texture.as_image_copy(),
            pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        if image_slot.is_some() {
            let handle = image_slot.as_mut().expect("image slot checked above");
            match context.update_texture(handle, texture) {
                Ok(()) => {
                    super::view::clear_canvas_draw_error(last_error, canvas_id);
                    true
                }
                // Upstream already queued this error for
                // `on_canvas_draw_error` (B2-verified `draw_errors`
                // push in `update_texture`, so no `report_error` here
                // — that would double-queue); the handle and the
                // persistent texture remain intact for a retry.
                Err(_) => false,
            }
        } else {
            match context.try_register_texture(texture) {
                Ok(handle) => {
                    *image_slot = Some(handle);
                    super::view::clear_canvas_draw_error(last_error, canvas_id);
                    true
                }
                // Upstream queues this error too (#125:
                // `try_register_texture` routes through
                // `record_error`), so no `report_error` here.
                Err(_) => false,
            }
        }
    }

    pub(in crate::ameui) fn draw_canvas_impl(
        &mut self,
        canvas_id: &str,
        scene: &mut vello::Scene,
        bounds: CanvasBounds,
        context: &mut CanvasContext<'_>,
        _viewport: Viewport,
        _tree: &ViewTree,
    ) {
        if canvas_id == "mixer_dock" {
            self.draw_mixer_dock(scene, bounds, context);
            return;
        }
        if canvas_id == "eq_dock" {
            self.draw_eq_dock(scene, bounds, context);
            return;
        }
        if canvas_id == "tempo_graph" {
            self.draw_tempo_graph(scene, bounds, context);
            return;
        }
        if canvas_id == "master_meter" {
            self.draw_master_meter(scene, bounds, context);
            return;
        }
        if canvas_id == "synth_visual" {
            self.draw_synth_visual(scene, bounds, context);
            return;
        }
        if canvas_id == "studio_backdrop" {
            self.draw_studio_backdrop(scene, bounds, context);
            return;
        }
        if canvas_id == "arrange_overview" {
            self.draw_arrange_overview(scene, bounds);
            return;
        }
        if canvas_id == "arrange" {
            self.draw_arrange(scene, bounds, context);
            return;
        }
        if canvas_id == "notation" {
            self.draw_notation(scene, bounds, context);
            return;
        }
        if canvas_id == "piano" {
            self.draw_piano(scene, bounds, context);
            return;
        }
        if canvas_id == "video" {
            let Some((width, height)) = self.video_size else {
                return;
            };
            let Some(frame) = self.video_frame.as_ref() else {
                return;
            };
            if !Self::upload_persistent_canvas_texture(
                context,
                &mut self.video_texture,
                &mut self.video_image,
                &mut self.canvas_draw_errors,
                "video",
                width,
                height,
                "hirari-video",
                frame,
            ) {
                // Keep `video_frame` for the next draw: `poll_video`
                // already advanced `video_revision` past this frame,
                // so the poll will not re-stash it — dropping it here
                // would lose the frame until the next revision.
                return;
            }
            // Only a successful upload consumes the frame.
            self.video_frame = None;
            if let Some(image) = &self.video_image {
                context.draw_texture(scene, image, bounds);
            }
            return;
        }
        if canvas_id == "spectrum" {
            // The plot store keeps the snapshot, so a failed upload is
            // retried from the same pixels on the next draw.
            let frame = self.plots.snapshot();
            let pixels = plot_raster::spectrum_rgba(&frame);
            let width = plot_raster::WIDTH;
            let height = 96u32;
            if !Self::upload_persistent_canvas_texture(
                context,
                &mut self.spectrum_texture,
                &mut self.spectrum_image,
                &mut self.canvas_draw_errors,
                "spectrum",
                width,
                height,
                "hirari-spectrum",
                &pixels,
            ) {
                return;
            }
            if let Some(image) = &self.spectrum_image {
                context.draw_texture(scene, image, bounds);
            }
            return;
        }
        if canvas_id != "waveform" {
            return;
        }
        let mut frame = self.plots.snapshot();
        if let Some(peaks) = self
            .selected_clip
            .get()
            .and_then(|key| self.clip_peaks.get().get(&key).cloned())
        {
            let clip_peaks: Vec<[f32; 2]> = peaks
                .chunks_exact(2)
                .filter_map(|pair| {
                    let high = pair[0];
                    let low = pair[1];
                    (high.is_finite() && low.is_finite())
                        .then_some([low.clamp(-1.0, 1.0), high.clamp(-1.0, 1.0)])
                })
                .collect();
            if !clip_peaks.is_empty() {
                frame.waveform_min_max = clip_peaks;
            }
        }
        let pixels = plot_raster::waveform_rgba(&frame);
        let width = plot_raster::WIDTH;
        let height = plot_raster::HEIGHT;

        // One persistent texture, rewritten in place each frame (#105);
        // the plot store keeps the snapshot, so a failed upload retries
        // from the same pixels on the next draw.
        if !Self::upload_persistent_canvas_texture(
            context,
            &mut self.waveform_texture,
            &mut self.waveform_image,
            &mut self.canvas_draw_errors,
            "waveform",
            width,
            height,
            "hirari-waveform",
            &pixels,
        ) {
            return;
        }

        if let Some(image) = &self.waveform_image {
            context.draw_texture(scene, image, bounds);
        }
    }

}
