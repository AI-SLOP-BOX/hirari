(|| {


        for &(index, track) in tracks {
            let is_selected = self.piano_track.get() == track.id;
            let is_hovered = hover_strip == track.id && !is_selected;
            let label = match track.name.as_str() {
                "Guitar L" => "Gtr L",
                "Guitar R" => "Gtr R",
                "Chords" => "Chord",
                "Vocals" => "Vocal",
                "Orchestra" => "Orch.",
                "Strings" => "String",
                "Percussion" => "Perc.",
                "Mix Bus" => "MixBus",
                "Atmos Bed" => "Atmos",
                "Dialogue" => "Dialog",
                "Music Bed" => "Music",
                "Print Master" => "Print",
                "Synth Lead" => "Synth",
                "Main Out" => "Main",
                other => other,
            };
            let strip_paths = channel_strip_paths();
            let strip_fit = Affine::translate((x, y0))
                * Affine::scale_non_uniform(regular / 60.0, height / 240.0);
            // A soft outer halo lifts the selected channel off the panel
            // without brightening every other strip.
            if is_hovered {
                scene.stroke(
                    &Stroke::new(2.4),
                    strip_fit,
                    Color::from_rgba8(track.color[0], track.color[1], track.color[2], 42),
                    None,
                    &strip_paths[0],
                );
            }
            if is_selected {
                scene.stroke(
                    &Stroke::new(3.2),
                    strip_fit,
                    Color::from_rgba8(track.color[0], track.color[1], track.color[2], 56),
                    None,
                    &strip_paths[0],
                );
            }
            if is_selected {
                scene.stroke(
                    &Stroke::new(1.1),
                    strip_fit,
                    Color::from_rgba8(track.color[0], track.color[1], track.color[2], 34),
                    None,
                    &strip_paths[0],
                );
                scene.fill(
                    Fill::NonZero,
                    strip_fit,
                    Color::from_rgba8(track.color[0], track.color[1], track.color[2], 14),
                    None,
                    &strip_paths[0],
                );
                scene.stroke(
                    &Stroke::new(1.0),
                    strip_fit,
                    Color::from_rgba8(track.color[0], track.color[1], track.color[2], 205),
                    None,
                    &strip_paths[0],
                );
            } else {
                scene.fill(
                    Fill::NonZero,
                    strip_fit,
                    Color::from_rgba8(32, 29, 47, if is_hovered { 118 } else { 92 }),
                    None,
                    &strip_paths[0],
                );
                scene.stroke(
                    &Stroke::new(0.9),
                    strip_fit,
                    Color::from_rgba8(79, 73, 101, if is_hovered { 172 } else { 112 }),
                    None,
                    &strip_paths[0],
                );
                scene.stroke(
                    &Stroke::new(0.65),
                    strip_fit,
                    Color::from_rgba8(111, 101, 140, if is_hovered { 100 } else { 64 }),
                    None,
                    &strip_paths[1],
                );
            }
            // A channel color band on the leading edge, the way consoles
            // and Cubase mark channel identity when strips are dense.
            let color_band = RoundedRect::new(x + 2.5, y0 + 6.0, x + 5.5, y0 + height - 60.0, 1.5);
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgba8(
                    track.color[0],
                    track.color[1],
                    track.color[2],
                    if is_selected {
                        240
                    } else if is_hovered {
                        214
                    } else {
                        170
                    },
                ),
                None,
                &color_band,
            );
            // Narrow specular edges give each channel a glass inset without
            // brightening the whole strip or competing with the meters.
            for (path_index, alpha) in [
                (2, if is_hovered { 58 } else { 44 }),
                (
                    3,
                    if is_selected {
                        34
                    } else if is_hovered {
                        28
                    } else {
                        20
                    },
                ),
            ] {
                if let Some(edge) = strip_paths.get(path_index) {
                    scene.stroke(
                        &Stroke::new(0.65),
                        strip_fit,
                        Color::from_rgba8(220, 210, 255, alpha),
                        None,
                        edge,
                    );
                }
            }

            // Match the reference strip hierarchy: the name is carried by
            // the colored badge at the bottom, while the live value leads.
            let db = if track.volume <= 0.000_001 {
                "−∞ dB".to_owned()
            } else {
                format!("{:.1} dB", 20.0 * track.volume.log10())
            };
            // The live value sits in a recessed readout window so it reads as
            // an instrument display rather than loose text.
            let readout = RoundedRect::new(
                x + 4.0 * scale_x,
                y0 + 3.0,
                x + regular - 4.0 * scale_x,
                y0 + 20.0,
                5.0,
            );
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgba8(12, 11, 20, 205),
                None,
                &readout,
            );
            scene.stroke(
                &Stroke::new(0.7),
                Affine::IDENTITY,
                Color::from_rgba8(122, 114, 152, 90),
                None,
                &readout,
            );
            draw_centered_text_in_rect(
                context,
                scene,
                &bounds,
                &db,
                x + 2.0,
                y0 + 5.0,
                regular - 4.0,
                16.0,
                9.5,
                if track.volume <= 0.000_001 {
                    secondary
                } else {
                    text
                },
            );
            if full_mixer {
                for (control_index, (label, enabled, color)) in [
                    ("M", track.muted, Color::from_rgb8(245, 128, 145)),
                    ("S", track.solo, Color::from_rgb8(248, 206, 113)),
                    ("R", track.record_armed, Color::from_rgb8(242, 112, 125)),
                ]
                .into_iter()
                .enumerate()
                {
                    let left = x + (6.0 + control_index as f64 * 17.0) * scale_x;
                    let control =
                        RoundedRect::new(left, y0 + 22.0, left + 14.0 * scale_x, y0 + 37.0, 4.0);
                    if enabled {
                        // Enabled controls get a lit fill plus a soft halo so
                        // the state is legible on the small squares.
                        scene.stroke(
                            &Stroke::new(2.6),
                            Affine::IDENTITY,
                            Color::from_rgba8(
                                color.to_rgba8().to_u8_array()[0],
                                color.to_rgba8().to_u8_array()[1],
                                color.to_rgba8().to_u8_array()[2],
                                46,
                            ),
                            None,
                            &control,
                        );
                    }
                    scene.fill(
                        Fill::NonZero,
                        Affine::IDENTITY,
                        if enabled {
                            Color::from_rgba8(
                                color.to_rgba8().to_u8_array()[0],
                                color.to_rgba8().to_u8_array()[1],
                                color.to_rgba8().to_u8_array()[2],
                                132,
                            )
                        } else {
                            Color::from_rgb8(30, 27, 43)
                        },
                        None,
                        &control,
                    );
                    scene.stroke(
                        &Stroke::new(0.7),
                        Affine::IDENTITY,
                        if enabled {
                            color
                        } else {
                            Color::from_rgba8(96, 90, 119, 110)
                        },
                        None,
                        &control,
                    );
                    draw_centered_text_in_rect(
                        context,
                        scene,
                        &bounds,
                        label,
                        left,
                        y0 + 22.0,
                        14.0 * scale_x,
                        15.0,
                        9.5,
                        if enabled { text } else { secondary },
                    );
                }
            }
            let pan_label = if track.pan.abs() < 0.005 {
                "C".to_owned()
            } else if track.pan < 0.0 {
                format!("L {:02}", (track.pan.abs() * 100.0).round() as u32)
            } else {
                format!("R {:02}", (track.pan * 100.0).round() as u32)
            };
            draw_centered_text_in_rect(
                context,
                scene,
                &bounds,
                &pan_label,
                x + 2.0,
                y0 + if full_mixer { 40.0 } else { 32.0 },
                regular - 4.0,
                14.0,
                9.2,
                secondary,
            );
            // Link chip at the pan label row's right edge: lit while
            // the track is in the link set, so a gain or pan drag on
            // any linked strip moves every linked strip by the same
            // delta.
            let link_top = y0 + mixer_link_chip_top(full_mixer);
            let link_left = x + MIXER_LINK_CHIP_LEFT * scale_x;
            let link_chip = RoundedRect::new(
                link_left,
                link_top,
                x + MIXER_LINK_CHIP_RIGHT * scale_x,
                link_top + MIXER_LINK_CHIP_HEIGHT,
                3.0,
            );
            let link_color = Color::from_rgb8(110, 195, 245);
            let is_linked = self
                .mixer_linked_tracks
                .with(|linked| linked.contains(&track.id));
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                if is_linked {
                    Color::from_rgba8(110, 195, 245, 132)
                } else {
                    Color::from_rgb8(30, 27, 43)
                },
                None,
                &link_chip,
            );
            scene.stroke(
                &Stroke::new(0.7),
                Affine::IDENTITY,
                if is_linked {
                    link_color
                } else {
                    Color::from_rgba8(96, 90, 119, 110)
                },
                None,
                &link_chip,
            );
            draw_centered_text_in_rect(
                context,
                scene,
                &bounds,
                "LK",
                link_left,
                link_top,
                (MIXER_LINK_CHIP_RIGHT - MIXER_LINK_CHIP_LEFT) * scale_x,
                MIXER_LINK_CHIP_HEIGHT,
                7.5,
                if is_linked { text } else { secondary },
            );
            let pan = track.pan.clamp(-1.0, 1.0) as f64;
            let pan_y = y0 + if full_mixer { 57.0 } else { 49.0 };
            let pan_start = x + 22.0 * scale_x;
            let pan_end = x + 56.0 * scale_x;
            draw_pan_rail(scene, pan_start, pan_y, scale_x);
            draw_pan_thumb(
                scene,
                pan_start + (pan + 1.0) * 0.5 * (pan_end - pan_start),
                pan_y,
                scale_x,
            );

            // Send row: one mini gain slot per aux return, the way Cubase
            // racks send level next to the fader. An idle slot shows a dim
            // well; the filled part is the live send gain, so the row reads
            // as an honest level display.
            if full_mixer {
                let summary = strip_sends
                    .iter()
                    .find(|summary| summary.track_id == track.id)
                    .copied();
                let chip_top = y0 + MIXER_SEND_WELL_TOP;
                let chip_bottom = y0 + MIXER_SEND_WELL_BOTTOM;
                for (slot, (label, tint)) in [
                    (0, ("A", Color::from_rgb8(186, 127, 237))),
                    (1, ("B", Color::from_rgb8(69, 206, 222))),
                ] {
                    if slot >= aux_tracks.len() {
                        continue;
                    }
                    let (gain, pre_fader) = summary
                        .map(|summary| summary.gains[slot])
                        .unwrap_or((0.0, false));
                    let active = gain > 0.002;
                    let chip_left = x + (4.0 + slot as f64 * 28.0) * scale_x;
                    let chip_right = chip_left + 22.0 * scale_x;
                    let letter_left = chip_left + 3.0 * scale_x;
                    let well = RoundedRect::new(chip_left, chip_top, chip_right, chip_bottom, 3.0);
                    scene.fill(
                        Fill::NonZero,
                        Affine::IDENTITY,
                        Color::from_rgba8(16, 15, 25, 190),
                        None,
                        &well,
                    );
                    if active {
                        scene.stroke(
                            &Stroke::new(0.9),
                            Affine::IDENTITY,
                            Color::from_rgba8(
                                tint.to_rgba8().to_u8_array()[0],
                                tint.to_rgba8().to_u8_array()[1],
                                tint.to_rgba8().to_u8_array()[2],
                                120,
                            ),
                            None,
                            &well,
                        );
                        let fill_start = letter_left + 12.0 * scale_x;
                        let fill_end = fill_start + (chip_right - fill_start) * f64::from(gain);
                        if fill_end > fill_start {
                            let fill = RoundedRect::new(
                                fill_start,
                                chip_top + 2.0,
                                fill_end,
                                chip_bottom - 2.0,
                                1.5,
                            );
                            scene.fill(Fill::NonZero, Affine::IDENTITY, tint, None, &fill);
                        }
                    }
                    scene.stroke(
                        &Stroke::new(if active { 0.9 } else { 0.6 }),
                        Affine::IDENTITY,
                        if active {
                            tint
                        } else {
                            Color::from_rgba8(96, 90, 119, 80)
                        },
                        None,
                        &well,
                    );
                    draw_centered_text_in_rect(
                        context,
                        scene,
                        &bounds,
                        label,
                        letter_left,
                        chip_top,
                        10.0 * scale_x,
                        9.0,
                        7.0,
                        if active {
                            text
                        } else {
                            Color::from_rgba8(103, 97, 128, 190)
                        },
                    );
                    // PRE/POST chip under the well: the tap point of this
                    // send, spelled like the sends card's cycler. PRE is
                    // lit in the slot tint; POST stays neutral. An inactive
                    // slot has no engine tap to show (a disabled send is
                    // dropped core-side), so it reads POST, dimmed.
                    let (pre_left_logical, pre_right_logical) = mixer_send_chip_local_x(slot);
                    let pre_left = x + pre_left_logical * scale_x;
                    let pre_right = x + pre_right_logical * scale_x;
                    let pre_top = y0 + MIXER_SEND_CHIP_TOP;
                    let pre_bottom = y0 + MIXER_SEND_CHIP_BOTTOM;
                    let pre_chip = RoundedRect::new(pre_left, pre_top, pre_right, pre_bottom, 3.0);
                    scene.fill(
                        Fill::NonZero,
                        Affine::IDENTITY,
                        Color::from_rgba8(16, 15, 25, 190),
                        None,
                        &pre_chip,
                    );
                    if pre_fader && active {
                        scene.fill(
                            Fill::NonZero,
                            Affine::IDENTITY,
                            Color::from_rgba8(
                                tint.to_rgba8().to_u8_array()[0],
                                tint.to_rgba8().to_u8_array()[1],
                                tint.to_rgba8().to_u8_array()[2],
                                70,
                            ),
                            None,
                            &pre_chip,
                        );
                    }
                    scene.stroke(
                        &Stroke::new(0.7),
                        Affine::IDENTITY,
                        if pre_fader {
                            tint
                        } else {
                            Color::from_rgba8(96, 90, 119, 80)
                        },
                        None,
                        &pre_chip,
                    );
                    draw_centered_text_in_rect(
                        context,
                        scene,
                        &bounds,
                        if pre_fader { "PRE" } else { "POST" },
                        pre_left,
                        pre_top,
                        pre_right - pre_left,
                        MIXER_SEND_CHIP_BOTTOM - MIXER_SEND_CHIP_TOP,
                        6.5,
                        if pre_fader {
                            tint
                        } else if active {
                            secondary
                        } else {
                            Color::from_rgba8(103, 97, 128, 190)
                        },
                    );
                }
            }

            // A compact combined level column keeps the strip close to the
            // single bright LED meter shown in the reference mixer.
            let meter_top = fader_top + 5.0;
            let meter_bottom = fader_bottom - 2.0;
            let mx = x + 43.0 * scale_x;
            let segments = channel_meter_segment_paths();
            let meter_fit = Affine::translate((mx, meter_top))
                * Affine::scale_non_uniform(scale_x, (meter_bottom - meter_top) / 112.0);
            if let Some(well) = segments.first() {
                scene.fill(
                    Fill::NonZero,
                    meter_fit,
                    Color::from_rgb8(36, 36, 53),
                    None,
                    well,
                );
            }
            let left_peak = peaks.get(index * 2).copied().unwrap_or(0.0);
            let right_peak = peaks.get(index * 2 + 1).copied().unwrap_or(0.0);
            // Meters only ever show real engine peaks: faking idle levels
            // would tell the user signal is passing when it is not.
            let meter_level = f64::from(left_peak.max(right_peak).clamp(0.0, 1.0));
            let active_y = meter_bottom - (meter_bottom - meter_top) * meter_level;
            let lit_fraction =
                ((meter_bottom - active_y) / (meter_bottom - meter_top)).clamp(0.0, 1.0);
            let lit_segments =
                (lit_fraction * segments.len().saturating_sub(1) as f64).ceil() as usize;
            let last = segments.len().saturating_sub(1) as f64;
            for segment_index in 0..lit_segments {
                let fraction = segment_index as f64 / last;
                // LED ramp: green through lime and amber into a red top so
                // clipping territory is visible before it is reached.
                let segment_color = if fraction > 0.85 {
                    Color::from_rgb8(246, 108, 122)
                } else if fraction > 0.68 {
                    Color::from_rgb8(240, 172, 88)
                } else if fraction > 0.5 {
                    Color::from_rgb8(199, 221, 104)
                } else {
                    Color::from_rgb8(75, 219, 153)
                };
                if let Some(segment) = segments.get(segment_index + 1) {
                    scene.fill(Fill::NonZero, meter_fit, segment_color, None, segment);
                }
            }
            // The peak-hold line: the strip's held real peak, drawn as a
            // bright dash at its amplitude. It holds ~1.8s then falls.
            let hold_level = holds.get(index).copied().unwrap_or(0.0).clamp(0.0, 1.0) as f64;
            if hold_level > 0.002 {
                let hold_y = meter_bottom - (meter_bottom - meter_top) * hold_level;
                let hold_rect = RoundedRect::new(
                    mx + 0.5 * scale_x,
                    hold_y - 1.2,
                    mx + 8.5 * scale_x,
                    hold_y + 1.2,
                    1.0,
                );
                let hold_fraction = hold_level;
                let hold_color = if hold_fraction > 0.98 {
                    Color::from_rgb8(255, 96, 110)
                } else if hold_fraction > 0.68 {
                    Color::from_rgb8(250, 190, 105)
                } else {
                    Color::from_rgb8(235, 240, 250)
                };
                scene.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    hold_color,
                    None,
                    &hold_rect,
                );
            }

            // Vertical channel fader, with an actual draggable target handled
            // by canvas_pointer_event_impl.
            let well_x = x + 23.0 * scale_x;
            draw_fader_rail(
                scene,
                well_x,
                fader_top,
                8.0 * scale_x,
                fader_bottom - fader_top,
            );
            draw_fader_scale(
                scene,
                x,
                well_x,
                scale_x,
                fader_top,
                fader_bottom,
                fader_height,
            );
            let normalized = fader_position(track.volume);
            let thumb_y = fader_bottom - normalized * fader_height;
            // A colored level fill from the bottom up to the cap makes the
            // fader value readable at a glance (the rail alone is a hairline).
            if thumb_y < fader_bottom - 2.0 {
                let fill = RoundedRect::new(
                    well_x + 2.6 * scale_x,
                    thumb_y + 2.0,
                    well_x + 5.4 * scale_x,
                    fader_bottom - 1.5,
                    1.4,
                );
                scene.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    Color::from_rgba8(track.color[0], track.color[1], track.color[2], 220),
                    None,
                    &fill,
                );
                let fill_edge = RoundedRect::new(
                    well_x + 2.2 * scale_x,
                    thumb_y + 1.6,
                    well_x + 5.8 * scale_x,
                    fader_bottom - 1.1,
                    1.8,
                );
                scene.stroke(
                    &Stroke::new(0.6),
                    Affine::IDENTITY,
                    Color::from_rgba8(255, 255, 255, 70),
                    None,
                    &fill_edge,
                );
            }
            draw_fader_cap(
                scene,
                well_x - 3.0 * scale_x,
                thumb_y - 11.0,
                14.0 * scale_x,
                22.0,
            );

            // Insert slots replace the old decorative power glyph: a real
            // mixer shows which processors sit on the channel and which are
            // bypassed. Up to four chips above the name badge.
            let insert_top = y0 + height - 74.0;
            let insert_bottom = insert_top + 14.0;
            // The EQ thumbnail sits just above the insert chips: the strip's
            // actual parametric-EQ response, drawn from the batch snapshot.
            if let Some(eq_summary) = strip_eqs
                .iter()
                .find(|summary| summary.track_id == track.id)
            {
                if !eq_summary.bypassed {
                    draw_eq_thumbnail(
                        scene,
                        eq_summary,
                        x + 2.0 * scale_x,
                        insert_top - 24.0,
                        regular,
                        scale_x,
                        sample_rate,
                    );
                }
                // Live gain reduction beside the meter: a dynamics processor
                // pulling the level down shows as a downward fill; no
                // reduction means no bar (empty slots are not drawn).
                let gr_amplitude = eq_summary.gain_reduction;
                if gr_amplitude < 0.999 {
                    let gr_db = (-20.0 * gr_amplitude.max(1.0e-5).log10()).clamp(0.0, 12.0);
                    let gr_top = meter_top;
                    let gr_height = 34.0 * scale_x.min(1.4);
                    let gr_x = mx + 11.0 * scale_x;
                    let fill_height = gr_height * f64::from(gr_db) / 12.0;
                    if fill_height > 0.6 {
                        let bar = RoundedRect::new(
                            gr_x,
                            gr_top,
                            gr_x + 2.6 * scale_x,
                            gr_top + gr_height,
                            1.0,
                        );
                        scene.fill(
                            Fill::NonZero,
                            Affine::IDENTITY,
                            Color::from_rgba8(60, 58, 80, 120),
                            None,
                            &bar,
                        );
                        let lit = RoundedRect::new(
                            gr_x,
                            gr_top,
                            gr_x + 2.6 * scale_x,
                            gr_top + fill_height,
                            1.0,
                        );
                        scene.fill(
                            Fill::NonZero,
                            Affine::IDENTITY,
                            Color::from_rgba8(226, 120, 226, 235),
                            None,
                            &lit,
                        );
                    }
                }
            }
            for slot in 0..4 {
                let chip_left = x + (4.0 + slot as f64 * 13.5) * scale_x;
                let chip_right = chip_left + 11.5 * scale_x;
                let chip = RoundedRect::new(chip_left, insert_top, chip_right, insert_bottom, 3.0);
                if let Some(&plugin_type) = track.plugin_types.get(slot) {
                    let bypassed = track.plugin_bypass.get(slot).copied().unwrap_or(false);
                    let (label, tint) = insert_chip_style(plugin_type, slot);
                    let rgba = tint.to_rgba8().to_u8_array();
                    if bypassed {
                        scene.stroke(
                            &Stroke::new(0.7),
                            Affine::IDENTITY,
                            Color::from_rgba8(rgba[0], rgba[1], rgba[2], 90),
                            None,
                            &chip,
                        );
                    } else {
                        scene.fill(
                            Fill::NonZero,
                            Affine::IDENTITY,
                            Color::from_rgba8(rgba[0], rgba[1], rgba[2], 60),
                            None,
                            &chip,
                        );
                        scene.stroke(
                            &Stroke::new(0.8),
                            Affine::IDENTITY,
                            Color::from_rgba8(rgba[0], rgba[1], rgba[2], 190),
                            None,
                            &chip,
                        );
                    }
                    // Scale the label with the chip so 2-3 character
                    // codes stay inside at fit scales below 1.0.
                    draw_centered_text_in_rect(
                        context,
                        scene,
                        &bounds,
                        label,
                        chip_left,
                        insert_top,
                        chip_right - chip_left,
                        14.0,
                        (5.6 * scale_x.clamp(0.62, 1.0)) as f32,
                        if bypassed {
                            Color::from_rgba8(rgba[0], rgba[1], rgba[2], 110)
                        } else {
                            Color::from_rgba8(240, 238, 250, 215)
                        },
                    );
                    // Empty slots stay invisible: a row of dim boxes per strip
                    // is noise; only occupied processors earn a chip.
                }
            }
            let badge_fit = Affine::translate((x + 3.0 * scale_x, badge_top))
                * Affine::scale_non_uniform(scale_x, 1.0);
            scene.fill(
                Fill::NonZero,
                badge_fit,
                Color::from_rgba8(
                    track.color[0],
                    track.color[1],
                    track.color[2],
                    if is_selected { 96 } else { 56 },
                ),
                None,
                &channel_badge_paths()[0],
            );
            scene.stroke(
                &Stroke::new(3.0),
                badge_fit,
                Color::from_rgba8(track.color[0], track.color[1], track.color[2], 16),
                None,
                &channel_badge_paths()[0],
            );
            scene.stroke(
                &Stroke::new(if is_selected { 1.9 } else { 1.5 }),
                badge_fit,
                Color::from_rgba8(track.color[0], track.color[1], track.color[2], 255),
                None,
                &channel_badge_paths()[0],
            );
            let badge_icon_size = 24.0 * scale_x.min(1.25);
            draw_arrange_track_icon(
                scene,
                &track.name,
                badge_icon_size,
                x + (regular - badge_icon_size) / 2.0,
                badge_icon_center - badge_icon_size / 2.0,
                Color::from_rgb8(track.color[0], track.color[1], track.color[2]),
            );
            let badge_text = context.elide_text(
                label,
                (regular - 10.0 * scale_x) as f32,
                12.0,
                &bounds,
                None,
            );
            draw_centered_text_in_rect(
                context,
                scene,
                &bounds,
                &badge_text,
                x + 5.0 * scale_x,
                badge_label_top,
                regular - 10.0 * scale_x,
                20.0,
                12.0,
                text,
            );
            x += stride;
        }
    include!("draw_mixer_aux_buses.rs")

})()
