(|| {


        for (aux_index, &(peak_index, track)) in aux_tracks.iter().enumerate() {
            let label = match aux_index {
                0 => "A".to_owned(),
                1 => "B".to_owned(),
                _ => (aux_index + 1).to_string(),
            };
            let name = match track.name.as_str() {
                "Room Verb" => "Room",
                "Delay 1/4" => "Delay",
                name => name,
            };
            let [r, g, b] = track.color;
            let color = Color::from_rgb8(r, g, b);
            let frame = RoundedRect::new(x, y0 + 1.0, x + regular, y0 + height - 2.0, 9.0);
            scene.fill(Fill::NonZero, Affine::IDENTITY, panel, None, &frame);
            scene.stroke(&Stroke::new(1.0), Affine::IDENTITY, border, None, &frame);
            // The live return level sits in the same recessed readout as the
            // channels; the A/B identity lives on the colored tag below.
            let aux_volume = track.volume;
            let aux_db = if aux_volume <= 0.000_001 {
                "−∞ dB".to_owned()
            } else {
                format!("{:.1} dB", 20.0 * aux_volume.max(0.000_001).log10())
            };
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
                &aux_db,
                x + 2.0,
                y0 + 5.0,
                regular - 4.0,
                16.0,
                8.5,
                text,
            );
            for channel in 0..2 {
                let meter_x = x + (43.0 + channel as f64 * 6.0) * scale_x;
                let meter_well = RoundedRect::new(
                    meter_x,
                    fader_top + 5.0,
                    meter_x + 4.0 * scale_x,
                    fader_bottom - 2.0,
                    2.0,
                );
                scene.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    Color::from_rgb8(36, 36, 53),
                    None,
                    &meter_well,
                );
                // Return meters only light what the engine actually pushes;
                // a static decorative column would imply level passing
                // through an otherwise idle send.
                let aux_peak = f64::from(
                    peaks
                        .get(peak_index * 2 + channel)
                        .copied()
                        .unwrap_or_default()
                        .abs()
                        .clamp(0.0, 1.0),
                );
                let lit_segments = (aux_peak * 14.0).ceil() as usize;
                for segment_index in 0..lit_segments {
                    let segment_y =
                        fader_bottom - 4.0 - segment_index as f64 * (fader_height - 8.0) / 14.0;
                    let segment_color = if segment_index > 11 {
                        Color::from_rgb8(246, 108, 122)
                    } else if segment_index > 9 {
                        Color::from_rgb8(240, 172, 88)
                    } else if segment_index > 6 {
                        Color::from_rgb8(199, 221, 104)
                    } else {
                        Color::from_rgb8(75, 219, 153)
                    };
                    let segment = RoundedRect::new(
                        meter_x,
                        segment_y,
                        meter_x + 4.0 * scale_x,
                        segment_y + 2.0,
                        1.0,
                    );
                    scene.fill(
                        Fill::NonZero,
                        Affine::IDENTITY,
                        segment_color,
                        None,
                        &segment,
                    );
                }
            }
            let well_x = x + 23.0 * scale_x;
            draw_fader_rail(
                scene,
                well_x,
                fader_top,
                8.0 * scale_x,
                fader_bottom - fader_top,
            );
            let volume = track.volume.max(0.000_001);
            let normalized = fader_position(volume);
            let thumb_y = fader_bottom - normalized * fader_height;
            // Same colored level fill as the channel returns for one fader
            // vocabulary across the whole mixer.
            if thumb_y < fader_bottom - 2.0 {
                let return_fill = RoundedRect::new(
                    well_x + 2.6 * scale_x,
                    thumb_y + 2.0,
                    well_x + 5.4 * scale_x,
                    fader_bottom - 1.5,
                    1.4,
                );
                scene.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    Color::from_rgba8(
                        color.to_rgba8().to_u8_array()[0],
                        color.to_rgba8().to_u8_array()[1],
                        color.to_rgba8().to_u8_array()[2],
                        220,
                    ),
                    None,
                    &return_fill,
                );
            }
            draw_fader_cap(
                scene,
                well_x - 3.0 * scale_x,
                thumb_y - 11.0,
                14.0 * scale_x,
                22.0,
            );
            let aux_pan = track.pan.clamp(-1.0, 1.0) as f64;
            draw_centered_text_in_rect(
                context,
                scene,
                &bounds,
                if aux_pan.abs() < 0.005 { "C" } else { "L/R" },
                x + 2.0,
                y0 + if full_mixer { 40.0 } else { 34.0 },
                regular - 4.0,
                14.0,
                7.0,
                secondary,
            );
            let aux_pan_y = y0 + if full_mixer { 57.0 } else { 49.0 };
            let aux_pan_start = x + 22.0 * scale_x;
            let aux_pan_end = x + 56.0 * scale_x;
            draw_pan_rail(scene, aux_pan_start, aux_pan_y, scale_x);
            draw_pan_thumb(
                scene,
                aux_pan_start + (aux_pan + 1.0) * 0.5 * (aux_pan_end - aux_pan_start),
                aux_pan_y,
                scale_x,
            );
            let badge_fit = Affine::translate((x + 3.0 * scale_x, badge_top))
                * Affine::scale_non_uniform(scale_x, 1.0);
            let badge_outline = &channel_badge_paths()[0];
            scene.fill(
                Fill::NonZero,
                badge_fit,
                Color::from_rgba8(r, g, b, 112),
                None,
                badge_outline,
            );
            scene.stroke(&Stroke::new(1.5), badge_fit, color, None, badge_outline);
            let badge = RoundedRect::new(
                x + 20.0 * scale_x,
                badge_icon_center - 10.0,
                x + 40.0 * scale_x,
                badge_icon_center + 10.0,
                6.0,
            );
            scene.fill(Fill::NonZero, Affine::IDENTITY, color, None, &badge);
            draw_centered_text_in_rect(
                context,
                scene,
                &bounds,
                &label,
                x + 20.0 * scale_x,
                badge_icon_center - 10.0,
                20.0 * scale_x,
                20.0,
                14.0,
                Color::from_rgb8(250, 248, 255),
            );
            let badge_text =
                context.elide_text(name, (regular - 10.0 * scale_x) as f32, 12.0, &bounds, None);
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

        let master_width = 144.0 * scale_x;
        let master = RoundedRect::new(x, y0 + 1.0, x + master_width, y0 + height - 2.0, 9.0);
        if hover_strip == MIXER_HOVER_MASTER {
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgba8(44, 40, 70, 60),
                None,
                &master,
            );
        }
        scene.fill(Fill::NonZero, Affine::IDENTITY, panel, None, &master);
        scene.stroke(&Stroke::new(1.0), Affine::IDENTITY, border, None, &master);
        if hover_strip == MIXER_HOVER_MASTER {
            scene.stroke(
                &Stroke::new(1.2),
                Affine::IDENTITY,
                Color::from_rgba8(160, 142, 245, 160),
                None,
                &master,
            );
        }
        // Recessed readout, matching the channel strips above their meters.
        let master_readout_db = {
            let master_gain = self.master_gain.get();
            if master_gain <= 0.000_001 {
                "−∞ dB".to_owned()
            } else {
                format!("{:.1} dB", 20.0 * master_gain.log10())
            }
        };
        let master_readout =
            RoundedRect::new(x + 10.0, y0 + 3.0, x + master_width - 10.0, y0 + 20.0, 5.0);
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::from_rgba8(12, 11, 20, 205),
            None,
            &master_readout,
        );
        scene.stroke(
            &Stroke::new(0.7),
            Affine::IDENTITY,
            Color::from_rgba8(122, 114, 152, 90),
            None,
            &master_readout,
        );
        draw_centered_text_in_rect(
            context,
            scene,
            &bounds,
            &master_readout_db,
            x + 8.0,
            y0 + 5.0,
            master_width - 16.0,
            16.0,
            10.0,
            text,
        );
        for channel in 0..2 {
            let meter_x = x + (106.0 + channel as f64 * 8.0) * scale_x;
            let master_bar = RoundedRect::new(
                meter_x,
                fader_top,
                meter_x + 5.0 * scale_x,
                fader_bottom,
                2.0,
            );
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgb8(35, 37, 54),
                None,
                &master_bar,
            );
            // The master column lights only what the true-peak meter heard,
            // exactly like the channel strips.
            let peak = if channel == 0 {
                self.true_peak_l.get()
            } else {
                self.true_peak_r.get()
            };
            let master_level = f64::from(peak.abs().clamp(0.0, 1.0));
            let lit_master_segments = (master_level * 20.0).ceil() as usize;
            for i in 0..lit_master_segments {
                let y = fader_bottom - fader_height * (i + 1) as f64 / 20.0;
                let meter_color = if i > 17 {
                    Color::from_rgb8(246, 108, 122)
                } else if i > 14 {
                    Color::from_rgb8(239, 183, 80)
                } else {
                    Color::from_rgb8(68, 215, 155)
                };
                let segment = RoundedRect::new(meter_x, y, meter_x + 5.0 * scale_x, y + 3.0, 1.0);
                scene.fill(Fill::NonZero, Affine::IDENTITY, meter_color, None, &segment);
            }
        }
        let master_x = x + 78.0 * scale_x;
        draw_fader_rail(
            scene,
            master_x,
            fader_top,
            9.0 * scale_x,
            fader_bottom - fader_top,
        );
        // The master strip is wide enough to carry the numeric dB scale a
        // console fader panel shows; channels get the dashes only.
        for value in [-60, -36, -18, -12, -6, 0, 6] {
            let gain = 10f64.powf(f64::from(value) / 20.0) as f32;
            let y = fader_bottom - fader_position(gain) * fader_height;
            let y = y.clamp(fader_top + 2.0, fader_bottom - 2.0);
            let major = value % 6 == 0;
            let dash = Line::new(
                (master_x - 8.0 * scale_x, y),
                (master_x - (if major { 2.5 } else { 4.0 }) * scale_x, y),
            );
            scene.stroke(
                &Stroke::new(0.7),
                Affine::IDENTITY,
                if major {
                    Color::from_rgba8(160, 152, 184, 165)
                } else {
                    Color::from_rgba8(140, 133, 168, 110)
                },
                None,
                &dash,
            );
            if major {
                // +6 dB sits above unity: it must read "+6", not "−6"
                // (the old format negated every value through a literal
                // minus sign, duplicating the −6 label at the top).
                let label = if value == 0 {
                    "0".to_owned()
                } else if value > 0 {
                    format!("+{value}")
                } else {
                    format!("−{}", -value)
                };
                draw_centered_text_in_rect(
                    context,
                    scene,
                    &bounds,
                    &label,
                    x + 40.0 * scale_x,
                    y - 5.5,
                    22.0,
                    11.0,
                    8.0,
                    Color::from_rgba8(158, 150, 182, 190),
                );
            }
        }
        let master_gain = self.master_gain.get().clamp(0.000_001, 2.0);
        let gain = fader_position(master_gain);
        let thumb_y = fader_bottom - gain * fader_height;
        // Accent fill under the cap keeps the master fader in the same
        // visual language as the channels.
        if thumb_y < fader_bottom - 2.0 {
            let master_fill = RoundedRect::new(
                master_x + 3.0 * scale_x,
                thumb_y + 2.0,
                master_x + 6.0 * scale_x,
                fader_bottom - 1.5,
                1.4,
            );
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgba8(167, 139, 250, 220),
                None,
                &master_fill,
            );
        }
        draw_fader_cap(
            scene,
            master_x - 4.0 * scale_x,
            thumb_y - 9.0,
            17.0 * scale_x,
            18.0,
        );
        for (channel, label) in [(0.0, "L"), (1.0, "R")] {
            let meter_center = x + (108.5 + channel * 8.0) * scale_x;
            draw_centered_text_in_rect(
                context,
                scene,
                &bounds,
                label,
                meter_center - 5.0 * scale_x,
                fader_bottom + 6.0,
                10.0 * scale_x,
                12.0,
                7.0,
                secondary,
            );
        }
        let master_badge_fit = Affine::translate((x + 5.0 * scale_x, badge_top))
            * Affine::scale_non_uniform(scale_x, 1.0);
        scene.fill(
            Fill::NonZero,
            master_badge_fit,
            Color::from_rgb8(38, 37, 55),
            None,
            &master_badge_paths()[0],
        );
        scene.stroke(
            &Stroke::new(1.0),
            master_badge_fit,
            Color::from_rgb8(87, 83, 117),
            None,
            &master_badge_paths()[0],
        );
        for (offset, knob_y) in [(0.0, -1.0), (11.0, 4.0), (22.0, -4.0)] {
            let rail_x = x + (61.0 + offset) * scale_x;
            scene.stroke(
                &Stroke::new(1.6),
                Affine::IDENTITY,
                Color::from_rgb8(193, 183, 228),
                None,
                &Line::new(
                    (rail_x, badge_icon_center - 7.0),
                    (rail_x, badge_icon_center + 7.0),
                ),
            );
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgb8(190, 183, 220),
                None,
                &Circle::new((rail_x, badge_icon_center + knob_y), 2.8),
            );
        }
        draw_centered_text_in_rect(
            context,
            scene,
            &bounds,
            "Master",
            x + 10.0 * scale_x,
            badge_label_top,
            124.0 * scale_x,
            20.0,
            12.0,
            text,
        );

        // Mixer header overlay (SHOW HIDDEN toggle, CENTER SELECTED,
        // visible/total caption): drawn last so it reads over the
        // strips' readout row, in the canvas-local rects the press
        // hit-test in on_strip_eq_pointer shares. The master strip is
        // not a track and is never counted or filtered here.
        {
            let header_right = (x0 + MIXER_HEADER_RIGHT).min(x0 + width);
            let header_bg = RoundedRect::new(x0, y0, header_right, y0 + MIXER_HEADER_H, 0.0);
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgba8(16, 15, 25, 238),
                None,
                &header_bg,
            );
            scene.stroke(
                &Stroke::new(0.7),
                Affine::IDENTITY,
                Color::from_rgba8(96, 90, 119, 140),
                None,
                &Line::new(
                    (x0, y0 + MIXER_HEADER_H),
                    (header_right, y0 + MIXER_HEADER_H),
                ),
            );
            let chip =
                |rect: &(f64, f64, f64, f64), label: &str, lit: bool, scene: &mut vello::Scene| {
                    let chip_rect =
                        RoundedRect::new(x0 + rect.0, y0 + rect.1, x0 + rect.2, y0 + rect.3, 4.0);
                    scene.fill(
                        Fill::NonZero,
                        Affine::IDENTITY,
                        if lit {
                            Color::from_rgba8(109, 94, 180, 210)
                        } else {
                            Color::from_rgb8(30, 27, 43)
                        },
                        None,
                        &chip_rect,
                    );
                    scene.stroke(
                        &Stroke::new(0.8),
                        Affine::IDENTITY,
                        if lit {
                            Color::from_rgb8(167, 139, 250)
                        } else {
                            Color::from_rgba8(96, 90, 119, 170)
                        },
                        None,
                        &chip_rect,
                    );
                    draw_centered_text_in_rect(
                        context,
                        scene,
                        &bounds,
                        label,
                        x0 + rect.0,
                        y0 + rect.1,
                        rect.2 - rect.0,
                        rect.3 - rect.1,
                        9.0,
                        if lit { text } else { secondary },
                    );
                };
            chip(&MIXER_SHOW_HIDDEN_RECT, "SHOW HIDDEN", show_hidden, scene);
            chip(&MIXER_CENTER_SELECTED_RECT, "CENTER SELECTED", false, scene);
            chip(&MIXER_STRIP_WIDTH_MINUS_RECT, "−", false, scene);
            chip(&MIXER_STRIP_WIDTH_PLUS_RECT, "+", false, scene);
            draw_centered_text_in_rect(
                context,
                scene,
                &bounds,
                &format!(
                    "WIDTH {}%",
                    crate::ui_shared::preferences::clamp_mixer_strip_width_percent(Some(
                        u64::from(self.mixer_strip_width_percent.get())
                    ))
                ),
                x0 + MIXER_STRIP_WIDTH_LABEL_RECT.0,
                y0 + MIXER_STRIP_WIDTH_LABEL_RECT.1,
                MIXER_STRIP_WIDTH_LABEL_RECT.2 - MIXER_STRIP_WIDTH_LABEL_RECT.0,
                MIXER_STRIP_WIDTH_LABEL_RECT.3 - MIXER_STRIP_WIDTH_LABEL_RECT.1,
                9.5,
                secondary,
            );
            let visible = tracks.len() + aux_tracks.len();
            let count_label = format!("{visible}/{}", all_tracks.len());
            draw_centered_text_in_rect(
                context,
                scene,
                &bounds,
                &count_label,
                x0 + MIXER_COUNT_RECT.0,
                y0 + MIXER_COUNT_RECT.1,
                MIXER_COUNT_RECT.2 - MIXER_COUNT_RECT.0,
                MIXER_COUNT_RECT.3 - MIXER_COUNT_RECT.1,
                9.5,
                secondary,
            );
            // Persistent hint, never a silent unhide: when the selected
            // track is filtered out of the desk, the header says so
            // until SHOW HIDDEN is turned on.
            let selected_id = self.piano_track.get();
            let selected_is_hidden = !show_hidden
                && selected_id != 0
                && all_tracks
                    .iter()
                    .any(|track| track.id == selected_id && track.hidden);
            if selected_is_hidden {
                draw_centered_text_in_rect(
                    context,
                    scene,
                    &bounds,
                    "SELECTED HIDDEN",
                    x0 + MIXER_HEADER_RIGHT + 8.0,
                    y0 + 2.0,
                    (width - MIXER_HEADER_RIGHT - 16.0).max(0.0),
                    16.0,
                    9.5,
                    Color::from_rgb8(248, 206, 113),
                );
            }
        }
    
})()
