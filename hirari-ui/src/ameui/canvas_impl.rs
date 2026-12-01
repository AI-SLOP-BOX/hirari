//! Canvas interaction + drawing helpers for the AmeUI shell.
use crate::ameui::*;
use crate::ameui::shell::draw_mixer::{aux_send_dest_ids, send_gain_for};
use hirari_core_bridge::midi_note_edit::MidiNoteUpsertResult;

impl HirariAmeApp {
pub(in crate::ameui) fn canvas_pointer_event_impl(
        &mut self,
        canvas_id: &str,
        event: CanvasPointerEvent,
    ) -> bool {
        if canvas_id == "eq_dock" {
            return self.on_eq_dock_pointer(event);
        }
        if canvas_id == "tempo_graph" {
            return self.on_tempo_graph_pointer(event);
        }
        if canvas_id == "mixer_dock" {
            // The strip's EQ thumbnail is a direct-manipulation surface;
            // it must win before the generic strip rows claim the press.
            if self.on_strip_eq_pointer(event.clone()) {
                return true;
            }
            let all_tracks = self.tracks.get().clone();
            let aux_tracks = all_tracks
                .iter()
                .filter(|track| {
                    track.kind.trim() == "Aux"
                        || track.name == "Room Verb"
                        || track.name == "Delay 1/4"
                })
                .cloned()
                .collect::<Vec<_>>();
            let mut tracks = all_tracks.clone();
            tracks.retain(|track| {
                track.kind.trim() != "Bus"
                    && track.kind.trim() != "Aux"
                    && track.name != "Room Verb"
                    && track.name != "Delay 1/4"
            });
            let scale_x = f64::from(self.mixer_canvas_scale_x).clamp(0.5, 2.2);
            let logical_x = (event.x - 2.0).max(0.0) / scale_x;
            let channel = (logical_x / 63.0).floor() as usize;
            let channel = channel.min(tracks.len() + 2);
            let local_x = logical_x - channel as f64 * 63.0;
            let full_mixer = scale_x > 1.15;
            let fader_top = if full_mixer { 60.0 } else { 62.0 };
            let fader_bottom = f64::from(self.mixer_canvas_height) - 82.0;
            let apply_fader = |app: &mut Self, target: usize, y: f64| {
                let ratio = (1.0 - (y - fader_top) / (fader_bottom - fader_top).max(1.0))
                    .clamp(0.0, 1.0) as f32;
                let db =
                    MIXER_FADER_MIN_DB + ratio as f32 * (MIXER_FADER_MAX_DB - MIXER_FADER_MIN_DB);
                let gain = 10.0_f32.powf(db / 20.0).clamp(0.0, 2.0);
                if target < tracks.len() {
                    if let Some(core) = &app.core {
                        core.set_track_fader(tracks[target].id, gain);
                    }
                } else if target < tracks.len() + 2 {
                    if let (Some(core), Some(aux)) =
                        (&app.core, aux_tracks.get(target - tracks.len()))
                    {
                        core.set_track_fader(aux.id, gain);
                    }
                } else if target == tracks.len() + 2 {
                    if let Some(core) = &app.core {
                        if core.set_master_gain(gain) {
                            app.master_gain.set(gain);
                        }
                    }
                }
            };
            // Send-slot interaction: drag vertically to ride the send gain,
            // click to toggle the send on (unity) or off. The slots and
            // their hit rects share geometry with the send-row paint so the
            // drawn and targetable surfaces can never diverge.
            let send_slot_at = |local_x: f64, y: f64| -> Option<u32> {
                if !full_mixer || !(62.0..=71.0).contains(&y) {
                    return None;
                }
                if (4.0..=26.0).contains(&local_x) {
                    Some(0)
                } else if (32.0..=54.0).contains(&local_x) {
                    Some(1)
                } else {
                    None
                }
            };
            let apply_send_gain = |app: &mut Self, channel: usize, slot: u32, gain: f32| {
                if let (Some(core), Some(track)) = (&app.core, tracks.get(channel)) {
                    let Some(dest_id) = aux_send_dest_ids(&all_tracks).get(slot as usize).copied()
                    else {
                        return;
                    };
                    core.set_route_gain(track.id, dest_id, gain.clamp(0.01, 1.0), true);
                }
            };
            let apply_pan = |app: &mut Self, target: usize, x: f64| {
                if let (Some(core), Some(track)) = (&app.core, tracks.get(target)) {
                    // The pan rail is drawn from channel-local x=22..56.
                    // Clamp while dragging beyond the rail to reach hard L/R.
                    let pan = (((x - target as f64 * 63.0 - 22.0) / 34.0) * 2.0 - 1.0)
                        .clamp(-1.0, 1.0) as f32;
                    core.set_track_pan(track.id, pan);
                }
            };
            match event.phase {
                CanvasPointerPhase::Down => {
                    if let Some(slot) = send_slot_at(local_x, event.y) {
                        if channel < tracks.len() {
                            let start_gain =
                                send_gain_for(&all_tracks, tracks[channel].id, slot as usize, self.core.as_ref());
                            self.mixer_send_drag =
                                Some((channel, slot, start_gain, event.y));
                            return true;
                        }
                    }
                    // Insert chips: clicking one selects that plugin on that
                    // channel in the PARAMETERS strip (Cubase's channel-
                    // settings behavior), reusing the existing editor state.
                    if full_mixer
                        && channel < tracks.len()
                        && ((f64::from(self.mixer_canvas_height) - 74.0)
                            ..=(f64::from(self.mixer_canvas_height) - 60.0))
                            .contains(&event.y)
                    {
                        let chip_slot = if local_x >= 4.0 && local_x < 58.0 {
                            ((local_x - 4.0) / 13.5).floor() as u32
                        } else {
                            u32::MAX
                        };
                        if (0..4).contains(&chip_slot)
                            && track_plugin_at(&tracks[channel], chip_slot as usize)
                        {
                            self.piano_track.set(tracks[channel].id);
                            self.selected_plugin.set(chip_slot);
                            return true;
                        }
                    }
                    if full_mixer && channel < tracks.len() && (21.0..=39.0).contains(&event.y) {
                        let control = match local_x {
                            6.0..=20.0 => Some(0),
                            23.0..=37.0 => Some(1),
                            40.0..=54.0 => Some(2),
                            _ => None,
                        };
                        if let (Some(control), Some(core)) = (control, &self.core) {
                            let track = &tracks[channel];
                            match control {
                                0 => core.set_mute(track.id, !track.muted),
                                1 => core.set_solo(track.id, !track.solo),
                                _ => {
                                    let _ = core.set_track_armed(track.id, !track.record_armed);
                                }
                            }
                            self.tracks.set(parse_arrange_tracks(
                                &core.get_project_layout_json(),
                                |samples| core.samples_to_beats(samples),
                            ));
                            return true;
                        }
                    }
                    if channel < tracks.len()
                        && (if full_mixer { 52.0..=62.0 } else { 44.0..=54.0 }).contains(&event.y)
                        && (22.0..=56.0).contains(&local_x)
                    {
                        self.mixer_pan_channel = Some(channel);
                        apply_pan(self, channel, logical_x);
                        return true;
                    }
                    let fader_hit = (fader_top..=fader_bottom).contains(&event.y)
                        && ((channel < tracks.len() && (22.0..40.0).contains(&local_x))
                            || ((tracks.len()..tracks.len() + 2).contains(&channel)
                                && (22.0..40.0).contains(&local_x))
                            || (channel == tracks.len() + 2 && (78.0..105.0).contains(&local_x)));
                    if fader_hit {
                        self.mixer_drag_channel = Some(channel);
                        apply_fader(self, channel, event.y);
                        return true;
                    }
                    false
                }
                CanvasPointerPhase::Moved => {
                    if let Some((drag_channel, slot, start_gain, press_y)) = self.mixer_send_drag {
                        // 60px of vertical travel spans the full 0..1 send
                        // range, so a slot drag feels like a mini fader.
                        let gain = (start_gain + ((press_y - event.y) / 60.0) as f32)
                            .clamp(0.0, 1.0);
                        if gain > 0.004 {
                            apply_send_gain(self, drag_channel, slot, gain);
                        }
                        return true;
                    }
                    if let Some(pan_channel) = self.mixer_pan_channel {
                        apply_pan(self, pan_channel, logical_x);
                        true
                    } else if let Some(drag_channel) = self.mixer_drag_channel {
                        let drag_channel_x = drag_channel as f64 * 63.0;
                        let local_x = logical_x - drag_channel_x;
                        if (drag_channel < tracks.len() && (36.0..54.0).contains(&local_x))
                            || ((tracks.len()..tracks.len() + 2).contains(&drag_channel)
                                && (36.0..54.0).contains(&local_x))
                            || (drag_channel == tracks.len() + 2
                                && (78.0..105.0).contains(&local_x))
                        {
                            apply_fader(self, drag_channel, event.y);
                        }
                        true
                    } else {
                        false
                    }
                }
                CanvasPointerPhase::Up | CanvasPointerPhase::Cancelled => {
                    if let Some((drag_channel, slot, start_gain, press_y)) =
                        self.mixer_send_drag.take()
                    {
                        // A click without drag toggles: an active send
                        // switches off, an idle one starts at unity.
                        if (event.y - press_y).abs() < 3.0 {
                            if let (Some(core), Some(track)) = (&self.core, tracks.get(drag_channel))
                            {
                                if start_gain > 0.002 {
                                    if let Some(dest_id) = aux_send_dest_ids(&all_tracks)
                                        .get(slot as usize)
                                        .copied()
                                    {
                                        let _ = core.set_route(track.id, dest_id, false);
                                    }
                                } else {
                                    apply_send_gain(self, drag_channel, slot, 1.0);
                                }
                            }
                        }
                        return true;
                    }
                    let active = self.mixer_drag_channel.take().is_some()
                        || self.mixer_pan_channel.take().is_some();
                    active
                }
            }
        } else {
            if canvas_id == "piano" {
                return self.on_piano_pointer(event);
            }
            if canvas_id != "arrange" {
                return false;
            }
            match event.phase {
                CanvasPointerPhase::Down => {
                    let tool = self.arrange_tool.get();
                    if tool == 8
                        && (event.y as f32) >= self.arrange_geometry.ruler_height
                        && (event.x as f32) >= self.arrange_geometry.header_width
                    {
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
                        if !matches!(track.name.as_str(), "Bass" | "Sub" | "Chords" | "Lead") {
                            self.status
                                .set("CHOOSE A MIDI TRACK TO DRAW NOTES".to_owned());
                            return true;
                        }
                        let Some(core) = self.core.clone() else {
                            return true;
                        };
                        let snap = 4.0 / self.arrange_snap_division.get().max(1.0);
                        let raw_beat = self.arrange_geometry.beat_for_x(event.x as f32).max(0.0);
                        let beat = (raw_beat / snap).floor() * snap;
                        let note_length = f64::from(snap.max(0.0625));
                        let lane_top = self.arrange_geometry.ruler_height
                            + lane_index as f32 * self.arrange_geometry.lane_height;
                        let lane_fraction = ((event.y as f32 - lane_top)
                            / self.arrange_geometry.lane_height.max(1.0))
                        .clamp(0.0, 1.0);
                        let pitch = (84.0 - lane_fraction * 36.0).round().clamp(48.0, 84.0) as u8;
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
                            let _ = core.end_undo_transaction();
                            self.selected_clip.set(Some((track_id, clip_id)));
                            self.status.set(if muted {
                                "CLIP UNMUTED".to_owned()
                            } else {
                                "CLIP MUTED".to_owned()
                            });
                            self.refresh_arrange_state(&core);
                        } else {
                            let _ = core.abort_undo_transaction();
                            self.status.set("CLIP MUTE REJECTED".to_owned());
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
                        .filter(|(_, clip_id)| *clip_id > 0) else {
                            return true;
                        };
                        let Some(core) = self.core.clone() else {
                            return true;
                        };
                        if tool == 3 {
                            let beat = f64::from(
                                self.arrange_geometry.beat_for_x(event.x as f32).max(0.0),
                            );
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
                            let header = f64::from(self.arrange_geometry.header_width);
                            let button_size = 19.0_f64;
                            let gap = 4.0_f64;
                            let buttons_start = header - (button_size * 3.0 + gap * 2.0) - 7.0;
                            let relative_x = event.x - buttons_start;
                            let control = if (0.0..button_size).contains(&relative_x) {
                                Some(0)
                            } else if (button_size + gap..button_size * 2.0 + gap)
                                .contains(&relative_x)
                            {
                                Some(1)
                            } else if (button_size * 2.0 + gap * 2.0..button_size * 3.0 + gap * 2.0)
                                .contains(&relative_x)
                            {
                                Some(2)
                            } else {
                                None
                            };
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
                        let edge_beats = 3.0 / f64::from(self.arrange_geometry.px_per_beat.max(1.0));
                        let sections = self.arranger_sections.get();
                        if event.click_count >= 2 {
                            if let Some(hit) = sections.iter().find(|section| {
                                f64::from(beat) >= f64::from(section.start_beat)
                                    && f64::from(beat) < f64::from(section.end_beat)
                            }) {
                                if let Some(core) = &self.core {
                                    if core.delete_arranger_section(hit.id) {
                                        self.status
                                            .set(format!("SECTION {} DELETED", hit.name));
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
                            } else if f64::from(section.end_beat) - f64::from(beat)
                                <= edge_beats
                            {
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
                    if (event.y as f32) < self.arrange_geometry.ruler_height {
                        // The section chips sit in the ruler band; a press
                        // on one arms the cycle brace to that section so
                        // the SEC tools and loop transport act on it. A
                        // press between chips still pans (slice 4).
                        let beat = self.arrange_geometry.beat_for_x(event.x as f32);
                        let marker_hit = self
                            .markers
                            .get()
                            .iter()
                            .filter(|marker| marker.beat >= 0.0)
                            .find(|marker| {
                                let start = f64::from(marker.beat);
                                let end = self
                                    .markers
                                    .get()
                                    .iter()
                                    .map(|next| next.beat)
                                    .filter(|next| *next > start)
                                    .fold(f64::INFINITY, f64::min);
                                let b = f64::from(beat);
                                b >= start && b < end
                            })
                            .map(|marker| marker.beat as f32);
                        if let Some(start) = marker_hit {
                            if let Some(core) = &self.core {
                                let end = self
                                    .markers
                                    .get()
                                    .iter()
                                    .map(|next| next.beat)
                                    .filter(|next| *next > f64::from(start))
                                    .fold(f64::INFINITY, f64::min);
                                if end.is_finite() {
                                    let start_sample =
                                        core.beats_to_samples(f64::from(start));
                                    let end_sample = core.beats_to_samples(end);
                                    if end_sample > start_sample
                                        && core.set_cycle_range(start_sample, end_sample, true)
                                    {
                                        self.cycle_start_beats.set(start);
                                        self.cycle_end_beats.set(end as f32);
                                        self.loop_enabled.set(true);
                                        self.status.set(format!(
                                            "SECTION {}..{:.1} ARMED",
                                            start, end
                                        ));
                                    }
                                }
                            }
                            return true;
                        }
                        // Ruler drag pans; lane drags seek (slice 4). The
                        // cycle brace is edited on the TimelineView ruler.
                        self.panning = true;
                        self.pan_last_x = event.x;
                        true
                    } else if (event.y as f32) >= self.arrange_geometry.ruler_height
                        && (event.x as f32) >= self.arrange_geometry.header_width
                        && self.auto_mode.get()
                    {
                        // Automation mode: press near a point to move it,
                        // elsewhere on the lane to add one (parity).
                        if self.arrange_locked.get() {
                            return true;
                        }
                        let tracks = visible_arrange_tracks(self.tracks.get());
                        let lane_index = ((event.y as f32 - self.arrange_geometry.ruler_height)
                            / self.arrange_geometry.lane_height)
                            as usize;
                        let lane = self.auto_lane.get();
                        let mut found: Option<AutoEdit> = None;
                        if let Some(track) = tracks.get(lane_index) {
                            // Lanes 2+ are the track's persisted
                            // plugin-parameter lanes, edited in a 0..1
                            // normalized window like the mixer page.
                            let empty_points: Vec<
                                crate::ui_shared::arrange_model::AutomationPoint,
                            > = Vec::new();
                            let points: &[crate::ui_shared::arrange_model::AutomationPoint] =
                                match lane {
                                    0 => &track.volume_automation,
                                    1 => &track.pan_automation,
                                    lane_index => track
                                        .plugin_automation
                                        .get((lane_index - 2) as usize)
                                        .map(|lane| lane.points.as_slice())
                                        .unwrap_or(&empty_points),
                                };
                            let local_y = event.y as f32;
                            let lane_top = self.arrange_geometry.ruler_height
                                + lane_index as f32 * self.arrange_geometry.lane_height;
                            let inner = (self.arrange_geometry.lane_height - 8.0).max(4.0);
                            let (min_value, max_value) = match lane {
                                0 => (0.0_f32, 2.0_f32),
                                1 => (-1.0_f32, 1.0_f32),
                                _ => (0.0_f32, 1.0_f32),
                            };
                            let span = max_value - min_value;
                            let nearest = points.iter().enumerate().min_by(|(_, a), (_, b)| {
                                let da = ((a.beat
                                    - self.arrange_geometry.beat_for_x(event.x as f32))
                                    * self.arrange_geometry.px_per_beat)
                                    .abs();
                                let db = ((b.beat
                                    - self.arrange_geometry.beat_for_x(event.x as f32))
                                    * self.arrange_geometry.px_per_beat)
                                    .abs();
                                da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
                            });
                            if let Some((point_index, point)) = nearest {
                                let py = lane_top
                                    + 4.0
                                    + inner * (1.0 - (point.value - min_value) / span);
                                if (py - local_y).abs() <= 6.0 {
                                    found = Some(AutoEdit {
                                        track_id: track.id,
                                        lane,
                                        point_index: Some(point_index),
                                        down_x: event.x,
                                        down_y: event.y,
                                        orig_beat: point.beat,
                                        orig_value: point.value,
                                        delta_beats: 0.0,
                                        delta_value: 0.0,
                                    });
                                    self.auto_point.set(Some(point_index));
                                    self.auto_track.set(track.id);
                                }
                            }
                            if found.is_none() {
                                let beat = self.arrange_geometry.beat_for_x(event.x as f32);
                                let value =
                                    min_value + span * (1.0 - ((local_y - lane_top - 4.0) / inner));
                                self.auto_track.set(track.id);
                                found = Some(AutoEdit {
                                    track_id: track.id,
                                    lane,
                                    point_index: None,
                                    down_x: event.x,
                                    down_y: event.y,
                                    orig_beat: beat,
                                    orig_value: value.clamp(min_value, max_value),
                                    delta_beats: 0.0,
                                    delta_value: 0.0,
                                });
                            }
                        }
                        if let Some(edit) = found {
                            self.auto_edit = Some(edit);
                            return true;
                        }
                        return false;
                    } else {
                        // Provisional until the click threshold is crossed:
                        // a clip press selects immediately (parity) and
                        // arms a move; empty space arms a seek.
                        self.seeking = true;
                        self.down_x = event.x;
                        self.down_y = event.y;
                        let tracks = visible_arrange_tracks(self.tracks.get());
                        self.down_clip = clip_at(
                            &tracks,
                            &self.arrange_geometry,
                            event.x as f32,
                            event.y as f32,
                        );
                        match self.down_clip {
                            Some((track_id, clip_id)) => {
                                self.selected_clip.set(Some((track_id, clip_id)));
                                let clip =
                                    tracks.iter().find(|track| track.id == track_id).and_then(
                                        |track| track.clips.iter().find(|clip| clip.id == clip_id),
                                    );
                                let track_kind = tracks
                                    .iter()
                                    .find(|track| track.id == track_id)
                                    .map(|track| track.kind.clone());
                                match clip {
                                    Some(_) if self.arrange_locked.get() => {
                                        self.down_mode = LaneDrag::Hold
                                    }
                                    Some(clip) if clip.locked => self.down_mode = LaneDrag::Hold,
                                    Some(clip) if clip.midi => self.down_mode = LaneDrag::Hold,
                                    Some(clip) => {
                                        // Edge zones trim (Audio/Vocal only, as
                                        // in the dock); the body moves.
                                        let audio_lane = track_kind
                                            .as_deref()
                                            .is_some_and(|kind| kind == "Audio" || kind == "Vocal");
                                        let lane = if self.arrange_geometry.lane_height > 0.0 {
                                            (((event.y as f32 - self.arrange_geometry.ruler_height)
                                                / self.arrange_geometry.lane_height)
                                                .floor()
                                                .max(0.0)) as usize
                                        } else {
                                            0
                                        };
                                        let lane_top = self.arrange_geometry.y_for_lane(lane);
                                        let lane_height = self.arrange_geometry.lane_height;
                                        // Fade handles sit on the clip's top edge
                                        // and are the first, most precise targets
                                        // (they overlap the trim corners).
                                        if audio_lane && !self.arrange_locked.get() {
                                            if let Some(edge) = clip_fade_handle_at(
                                                &self.arrange_geometry,
                                                lane_top,
                                                lane_height,
                                                clip,
                                                event.x as f32,
                                                event.y as f32,
                                            ) {
                                                self.down_mode = LaneDrag::FadeDrag;
                                                self.clip_fade_drag = Some((
                                                    track_id,
                                                    clip_id,
                                                    edge,
                                                    match edge {
                                                        ClipFadeEdge::In => clip.fade_in,
                                                        ClipFadeEdge::Out => clip.fade_out,
                                                    },
                                                    event.x,
                                                    clip.length_beats,
                                                ));
                                                return true;
                                            }
                                            if self.selected_clip.get() == Some((track_id, clip_id))
                                                && clip_gain_handle_at(
                                                    &self.arrange_geometry,
                                                    lane_top,
                                                    lane_height,
                                                    clip,
                                                    event.x as f32,
                                                    event.y as f32,
                                                )
                                            {
                                                self.down_mode = LaneDrag::GainDrag;
                                                self.clip_gain_drag =
                                                    Some((track_id, clip_id, clip.gain, event.y));
                                                return true;
                                            }
                                        }
                                        let edge = audio_lane.then(|| {
                                            trim_edge_at(
                                                &self.arrange_geometry,
                                                clip,
                                                event.x as f32,
                                            )
                                        });
                                        let edge = edge.flatten();
                                        match edge {
                                            Some(TrimEdge::Left) => {
                                                self.down_mode = LaneDrag::TrimLeft;
                                                self.trim_clip = Some((track_id, clip_id));
                                                self.trim_edge = TrimEdge::Left;
                                                self.trim_delta_beats = 0.0;
                                            }
                                            Some(TrimEdge::Right) => {
                                                self.down_mode = LaneDrag::TrimRight;
                                                self.trim_clip = Some((track_id, clip_id));
                                                self.trim_edge = TrimEdge::Right;
                                                self.trim_delta_beats = 0.0;
                                            }
                                            None => {
                                                // Alt holds the body: slip the inside
                                                // source media while the layout stays
                                                // fixed (Cubase convention). Only 1:1
                                                // (unwarped) regions may slip; warped
                                                // ones fall through to move.
                                                if event.modifiers.alt
                                                    && (f64::from(clip.warp_ratio) - 1.0).abs()
                                                        < 1.0e-9
                                                {
                                                    self.down_mode = LaneDrag::Slip;
                                                    self.slip_clip =
                                                        Some((track_id, clip_id));
                                                    self.slip_down_x = event.x;
                                                    self.slip_delta_beats = 0.0;
                                                } else {
                                                    self.down_mode = LaneDrag::Move;
                                                    self.move_clip = Some((track_id, clip_id));
                                                    self.move_start_beat = clip.start_beat;
                                                    self.move_delta_beats = 0.0;
                                                }
                                            }
                                        }
                                    }
                                    None => self.down_mode = LaneDrag::Seek,
                                }
                            }
                            None => self.down_mode = LaneDrag::Seek,
                        }
                        true
                    }
                }
                CanvasPointerPhase::Moved => {
                    if self.auto_edit.is_some() {
                        if let Some(edit) = self.auto_edit.as_mut() {
                            let px_per_beat = self.arrange_geometry.px_per_beat;
                            let step = 4.0 / self.arrange_snap_division.get().max(1.0);
                            let raw_beats = if px_per_beat > 0.0 {
                                ((event.x - edit.down_x) / f64::from(px_per_beat)) as f32
                            } else {
                                0.0
                            };
                            edit.delta_beats = (raw_beats / step).round() * step;
                            // Value delta from vertical travel, sign follows the
                            // drawn mapping (up raises the value). Both lanes
                            // span 2 value units, so the scale is uniform.
                            let inner = (self.arrange_geometry.lane_height - 8.0).max(4.0);
                            if inner > 0.0 {
                                edit.delta_value = ((edit.down_y - event.y) as f32 / inner) * 2.0;
                            }
                        }
                        return true;
                    }
                    if self.arranger_lane_drag.is_some() {
                        // The live segment follows the pointer on the snap
                        // grid: move keeps the length, the edges resize.
                        let beat = self.arrange_geometry.beat_for_x(event.x as f32);
                        let step = 4.0 / self.arrange_snap_division.get().max(1.0);
                        let snapped = (f64::from(beat) / f64::from(step)).round() * f64::from(step);
                        if let Some(drag) = self.arranger_lane_drag.as_mut() {
                            match drag.edge {
                                1 => {
                                    drag.start_beat = (snapped as f32).min(drag.end_beat - step);
                                }
                                2 => {
                                    drag.end_beat = (snapped as f32).max(drag.start_beat + step);
                                }
                                _ => {
                                    let length = drag.end_beat - drag.start_beat;
                                    let anchor =
                                        (snapped - f64::from(drag.grab_offset)) as f32;
                                    drag.start_beat = anchor.max(0.0);
                                    drag.end_beat = drag.start_beat + length;
                                }
                            }
                        }
                        return true;
                    }
                    if self.panning {
                        let px_per_beat = self.arrange_geometry.px_per_beat;
                        if px_per_beat > 0.0 {
                            let delta_beats =
                                ((event.x - self.pan_last_x) / f64::from(px_per_beat)) as f32;
                            self.arrange_scroll_beats
                                .set((self.arrange_scroll_beats.get() - delta_beats).max(0.0));
                        }
                        self.pan_last_x = event.x;
                        true
                    } else if self.warp_working.is_some() {
                        self.warp_move(event.x);
                        true
                    } else if self.seeking {
                        match self.down_mode {
                            LaneDrag::Hold => true,
                            LaneDrag::TrimLeft | LaneDrag::TrimRight => {
                                if self.click_distance(&event) <= 4.0 {
                                    true
                                } else {
                                    let px_per_beat = self.arrange_geometry.px_per_beat;
                                    if px_per_beat > 0.0 {
                                        let raw = ((event.x - self.down_x) / f64::from(px_per_beat))
                                            as f32;
                                        let step = 4.0 / self.arrange_snap_division.get().max(1.0);
                                        let snapped = (raw / step).round() * step;
                                        // Clamp the preview delta through the
                                        // same fraction math the commit uses.
                                        self.trim_delta_beats = self.clamped_trim_delta(snapped);
                                    }
                                    true
                                }
                            }
                            LaneDrag::Move => {
                                if self.click_distance(&event) <= 4.0 {
                                    true
                                } else {
                                    let px_per_beat = self.arrange_geometry.px_per_beat;
                                    if px_per_beat > 0.0 {
                                        let raw = ((event.x - self.down_x) / f64::from(px_per_beat))
                                            as f32;
                                        let step = 4.0 / self.arrange_snap_division.get().max(1.0);
                                        let snapped = (raw / step).round() * step;
                                        self.move_delta_beats = snapped.max(-self.move_start_beat);
                                    }
                                    true
                                }
                            }
                            LaneDrag::Slip => {
                                if self.click_distance(&event) <= 4.0 {
                                    true
                                } else {
                                    let px_per_beat = self.arrange_geometry.px_per_beat;
                                    if px_per_beat > 0.0 {
                                        let raw = ((event.x - self.slip_down_x)
                                            / f64::from(px_per_beat))
                                            as f32;
                                        let step = 4.0 / self.arrange_snap_division.get().max(1.0);
                                        let snapped = (raw / step).round() * step;
                                        // Clamp the slip to the media bounds the
                                        // engine enforces: the trim window must
                                        // stay inside the base media.
                                        self.slip_delta_beats =
                                            self.clamped_slip_delta(snapped);
                                    }
                                    true
                                }
                            }
                            LaneDrag::FadeDrag => {
                                if self.click_distance(&event) <= 4.0 {
                                    true
                                } else if let (
                                    Some((track_id, clip_id, edge, orig, down_x, length_beats)),
                                    Some(core),
                                ) = (
                                    self.clip_fade_drag,
                                    self.core.as_ref(),
                                ) {
                                    let px_per_beat = self.arrange_geometry.px_per_beat;
                                    if px_per_beat > 0.0 && length_beats > 0.0 {
                                        let delta_beats =
                                            ((event.x - down_x) / f64::from(px_per_beat)) as f32;
                                        let delta = delta_beats / length_beats;
                                        let (fade_in, fade_out) = match edge {
                                            ClipFadeEdge::In => (
                                                (orig + delta).clamp(0.0, 0.95),
                                                self.clip_fade_preview_out(track_id, clip_id),
                                            ),
                                            ClipFadeEdge::Out => (
                                                self.clip_fade_preview_in(track_id, clip_id),
                                                (orig - delta).clamp(0.0, 0.95),
                                            ),
                                        };
                                        // Fades apply live: the audible envelope
                                        // follows the handle, like the engine
                                        // contract behind the dock's fades.
                                        if core.set_region_fades(track_id, clip_id.max(0) as u32, fade_in, fade_out)
                                        {
                                            self.clip_fade_preview =
                                                Some((track_id, clip_id, fade_in, fade_out));
                                        }
                                    }
                                    true
                                } else {
                                    false
                                }
                            }
                            LaneDrag::GainDrag => {
                                if self.click_distance(&event) <= 4.0 {
                                    true
                                } else if let (
                                    Some((track_id, clip_id, orig, down_y)),
                                    Some(core),
                                ) = (self.clip_gain_drag, self.core.as_ref())
                                {
                                    let travel = (down_y - event.y) / 32.0;
                                    let gain = (orig + travel as f32).clamp(0.0, 2.0);
                                    if core.set_region_gain(track_id, clip_id.max(0) as u32, gain) {
                                        self.clip_gain_preview =
                                            Some((track_id, clip_id, gain));
                                    }
                                    true
                                } else {
                                    false
                                }
                            }
                            LaneDrag::Seek => {
                                if self.click_distance(&event) <= 4.0 {
                                    // Still a click candidate; seek on release.
                                    true
                                } else {
                                    self.seek_arrange(event.x)
                                }
                            }
                        }
                    } else {
                        false
                    }
                }
                CanvasPointerPhase::Up | CanvasPointerPhase::Cancelled => {
                    if self.auto_edit.is_some() {
                        if event.phase == CanvasPointerPhase::Up {
                            self.commit_auto_edit();
                        } else {
                            self.auto_edit = None;
                        }
                        return true;
                    }
                    if event.phase == CanvasPointerPhase::Up {
                        match self.down_mode {
                            LaneDrag::Move => self.commit_clip_move(),
                            LaneDrag::TrimLeft | LaneDrag::TrimRight => self.commit_clip_trim(),
                            LaneDrag::Slip => self.commit_clip_slip(),
                            LaneDrag::FadeDrag => self.commit_clip_fades(),
                            LaneDrag::GainDrag => self.commit_clip_gain(),
                            LaneDrag::Hold => {}
                            LaneDrag::Seek => {
                                if self.seeking && self.click_distance(&event) <= 4.0 {
                                    // Click on empty lane space seeks on release.
                                    self.seek_arrange(self.down_x);
                                }
                            }
                        }
                    }
                    if self.warp_working.take().is_some() {
                        self.warp_up();
                    }
                    if let Some(drag) = self.arranger_lane_drag.take() {
                        self.commit_arranger_lane_drag(drag);
                    }
                    self.seeking = false;
                    self.panning = false;
                    self.down_clip = None;
                    self.move_clip = None;
                    self.move_delta_beats = 0.0;
                    self.trim_clip = None;
                    self.trim_delta_beats = 0.0;
                    self.slip_clip = None;
                    self.slip_delta_beats = 0.0;
                    true
                }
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
            let Some(frame) = self.video_frame.take() else {
                return;
            };
            let Some((width, height)) = self.video_size else {
                return;
            };
            let texture = self.video_reusable.take().unwrap_or_else(|| {
                context.create_render_target(
                    width,
                    height,
                    Some("hirari-video"),
                    wgpu::TextureUsages::COPY_DST,
                )
            });
            context.queue().write_texture(
                texture.as_image_copy(),
                &frame,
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
            if let Some(image) = &self.video_image {
                match context.replace_texture(image, texture) {
                    Ok(previous) => self.video_reusable = Some(previous),
                    Err(error) => {
                        eprintln!("could not refresh video canvas: {error}");
                        return;
                    }
                }
            } else {
                match context.register_texture(texture) {
                    Ok(image) => self.video_image = Some(image),
                    Err(error) => {
                        eprintln!("could not register video canvas: {error}");
                        return;
                    }
                }
            }
            if let Some(image) = &self.video_image {
                context.draw_texture(scene, image, bounds);
            }
            return;
        }
        if canvas_id == "spectrum" {
            let frame = self.plots.snapshot();
            let pixels = plot_raster::spectrum_rgba(&frame);
            let width = plot_raster::WIDTH;
            let height = 96u32;
            let texture = self.spectrum_reusable.take().unwrap_or_else(|| {
                context.create_render_target(
                    width,
                    height,
                    Some("hirari-spectrum"),
                    wgpu::TextureUsages::COPY_DST,
                )
            });
            context.queue().write_texture(
                texture.as_image_copy(),
                &pixels,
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
            if let Some(image) = &self.spectrum_image {
                match context.replace_texture(image, texture) {
                    Ok(previous) => self.spectrum_reusable = Some(previous),
                    Err(error) => {
                        eprintln!("could not refresh spectrum canvas: {error}");
                        return;
                    }
                }
            } else {
                match context.register_texture(texture) {
                    Ok(image) => self.spectrum_image = Some(image),
                    Err(error) => {
                        eprintln!("could not register spectrum canvas: {error}");
                        return;
                    }
                }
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

        // Reuse the prior frame's texture so steady-state drawing allocates
        // nothing: write into it, swap it into the registered image, and keep
        // the texture the image released for the next frame.
        let texture = self.waveform_reusable.take().unwrap_or_else(|| {
            context.create_render_target(
                width,
                height,
                Some("hirari-waveform"),
                wgpu::TextureUsages::COPY_DST,
            )
        });
        context.queue().write_texture(
            texture.as_image_copy(),
            &pixels,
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

        if let Some(image) = &self.waveform_image {
            match context.replace_texture(image, texture) {
                Ok(previous) => self.waveform_reusable = Some(previous),
                Err(error) => {
                    eprintln!("could not update waveform canvas: {error}");
                    return;
                }
            }
        } else {
            match context.register_texture(texture) {
                Ok(image) => self.waveform_image = Some(image),
                Err(error) => {
                    eprintln!("could not register waveform canvas: {error}");
                    return;
                }
            }
        }

        if let Some(image) = &self.waveform_image {
            context.draw_texture(scene, image, bounds);
        }
    }
}

/// Whether the track actually has a plugin in the slot (empty slots are
/// not selectable).
fn track_plugin_at(track: &crate::ui_shared::arrange_model::ArrangeTrack, slot: usize) -> bool {
    track.plugin_types.get(slot).is_some()
}

impl HirariAmeApp {
    /// Commits the arranger-lane gesture: a create names the segment with
    /// the next free letter, a move/resize re-upserts the same id. The
    /// engine upsert is atomic, so an overlap with a different section
    /// refuses with a status line and the gesture simply ends.
    pub(in crate::ameui) fn commit_arranger_lane_drag(
        &mut self,
        drag: ArrangerLaneDrag,
    ) {
        let step = 4.0 / self.arrange_snap_division.get().max(1.0);
        let length = drag.end_beat - drag.start_beat;
        if length < step * 0.5 {
            return;
        }
        let Some(core) = &self.core else {
            return;
        };
        let (id, name) = if drag.id != 0 {
            (drag.id, drag.name.clone())
        } else {
            let used: Vec<char> = self
                .arranger_sections
                .get()
                .iter()
                .filter_map(|section| section.name.chars().next())
                .collect();
            let mut letter = b'A';
            while used.contains(&(letter as char)) && letter <= b'Z' {
                letter += 1;
            }
            let name = if letter <= b'Z' {
                (letter as char).to_string()
            } else {
                format!("S{}", drag.start_beat as u32)
            };
            let next_id = self
                .arranger_sections
                .get()
                .iter()
                .map(|section| section.id)
                .max()
                .unwrap_or(0)
                + 1;
            (next_id, name)
        };
        let start_sample = core.beats_to_samples(f64::from(drag.start_beat.max(0.0)));
        let end_sample = core.beats_to_samples(f64::from(drag.end_beat));
        if end_sample > start_sample
            && core.upsert_arranger_section(id, &name, start_sample, end_sample)
        {
            self.status
                .set(format!("SECTION {name} {:.1}..{:.1}", drag.start_beat, drag.end_beat));
        } else {
            self.status
                .set("SECTION REFUSED (overlap / locked lane)".to_owned());
        }
        self.refresh_arrange_state(core);
    }
}
