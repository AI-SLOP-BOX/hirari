

impl HirariAmeApp {

    pub(in crate::ameui) fn draw_mixer_dock(
        &mut self,
        scene: &mut vello::Scene,
        bounds: CanvasBounds,
        context: &CanvasContext,
    ) {

        let x0 = f64::from(bounds.x);
        let y0 = f64::from(bounds.y);
        let width = f64::from(bounds.width);
        let height = f64::from(bounds.height);
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        self.mixer_canvas_height = height as f32;
        let all_tracks = self.tracks.get();
        // Publish the visibility mirror before enumerating columns so
        // the paint and mixer_pointer filter identically this frame.
        let show_hidden = self.mixer_show_hidden.get();
        set_mixer_show_hidden_mirror(show_hidden);
        let columns = mixer_columns(&all_tracks);
        let (tracks, aux_tracks) = columns.split_at(
            columns
                .iter()
                .take_while(|(_, track)| !is_mixer_return(track))
                .count(),
        );
        let peaks = self.mixer_peaks.get();
        let holds = self.mixer_peak_holds.get();
        // The strip send row reads routing directly: the poll thread does
        // not run in headless capture, and a repaint-time JSON parse of a
        // handful of routes is cheaper than a stale rack.
        let strip_sends = compute_strip_sends(&self.tracks.get(), self.core.as_ref());
        // REQ-669: the whole desk's EQ thumbnails come from one batch read.
        let strip_eqs = compute_strip_eqs(&self.tracks.get(), self.core.as_ref());
        let sample_rate = self.effective_sample_rate();
        let theme = context.theme();
        let panel = Color::from_rgb8(25, 31, 46);
        let border = Color::from_rgb8(68, 84, 116);
        // Full-width desk surface behind the strips: with only a few
        // channels the Mix page used to show a narrow strip panel and a
        // large blank page to its right. Painting the desk across the
        // whole canvas makes the empty area read as mixer space.
        let desk = RoundedRect::new(x0 + 2.0, y0 + 1.0, x0 + width - 2.0, y0 + height - 2.0, 9.0);
        let desk_fill = vello::peniko::Gradient::new_linear((x0, y0), (x0, y0 + height))
            .with_stops([
                (0.0, Color::from_rgba8(25, 32, 50, 255)),
                (0.45, Color::from_rgba8(16, 21, 34, 255)),
                (1.0, Color::from_rgba8(10, 13, 22, 255)),
            ]);
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            &desk_fill,
            None,
            &desk,
        );
        let desk_glow = vello::peniko::Gradient::new_radial(
            (x0 + width * 0.22, y0 + height * 0.04),
            (width * 0.55).max(180.0) as f32,
        )
        .with_stops([
            (0.0, Color::from_rgba8(54, 126, 255, 38)),
            (0.55, Color::from_rgba8(42, 86, 210, 14)),
            (1.0, Color::from_rgba8(0, 0, 0, 0)),
        ]);
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            &desk_glow,
            None,
            &desk,
        );
        scene.stroke(
            &Stroke::new(1.0),
            Affine::IDENTITY,
            Color::from_rgba8(120, 154, 232, 48),
            None,
            &desk,
        );
        let text = theme.text;
        let secondary = theme.secondary_text;
        let columns = tracks.len() + aux_tracks.len();
        // Cap the stretch-to-fill scale at the effective percent the
        // view published (fit scale x user strip width): at 100% the
        // cap equals the historical scale, below 100% strips stop at
        // the narrower width instead of stretching back to the
        // panel, and above 100% the canvas content is already wider
        // so the cap and the stretch coincide. Pointer hit-testing
        // and CENTER SELECTED read this published scale, so they
        // follow the custom width with no mapping changes. Shared
        // helper (`mixer_paint_scale_x`) so paint and scroll_to can
        // never diverge at the 32 768 canvas cap (round-36 P3).
        let effective_percent = self.mixer_effective_scale_percent.get();
        let scale_x = crate::ameui::cards::mixer_strips::mixer_paint_scale_x(
            width,
            (columns as f64 * MIXER_COLUMN_STRIDE + 144.0) as u32,
            effective_percent,
        );
        self.mixer_canvas_scale_x = scale_x as f32;
        // CENTER SELECTED scroll (AmeUI #121): the framework
        // HorizontalScrollView owns the real pan now —
        // `scrollable_mixer_view` (cards/mixer_strips) passes
        // `mixer_scroll_offset` × scale as its `scroll_to` command,
        // and the paint shift moves this canvas's bounds with the
        // content. No canvas-internal shift remains: strips start
        // at the content origin, and pointer events arrive in the
        // same content space (local_x = window_x - bounds.x, with
        // bounds.x already shifted by the paint offset), so the
        // strip mapping in mixer_pointer needs no offset term.
        let hover_strip = self.mixer_hover_track.get();
        let mut x = x0 + 2.0;
        if columns == 0 {
            // Keep the hint clear of the master strip, which sits at the
            // desk origin: center it in the free area to the master's right.
            let master_right = x + 144.0 * scale_x;
            let hint_left = master_right + 8.0;
            let hint_width = (x0 + width - 8.0) - hint_left;
            if hint_width >= 110.0 {
                let center_y = y0 + height * 0.42;
                draw_centered_text_in_rect(
                    context,
                    scene,
                    &bounds,
                    "NO TRACKS YET",
                    hint_left,
                    center_y,
                    hint_width,
                    24.0,
                    14.0,
                    text,
                );
                if hint_width >= 230.0 {
                    draw_centered_text_in_rect(
                        context,
                        scene,
                        &bounds,
                        "Add a track in Arrange to see mixer strips here",
                        hint_left,
                        center_y + 28.0,
                        hint_width,
                        20.0,
                        11.5,
                        secondary,
                    );
                }
            }
        }
        // The dock uses reference-sized strips. The full Mix page widens
        // those same SVG parts to occupy its available width.
        let regular = 60.0 * scale_x;
        let stride = 63.0 * scale_x;
        let full_mixer = mixer_full_layout(scale_x, height);
        // The send wells and their PRE/POST chips occupy the bands below
        // the pan rail; only the full Mix page is tall enough to give up
        // those bands (the fader top moves down to suit, see
        // `mixer_fader_extent`).
        let (top, bottom) = mixer_fader_extent(height, full_mixer);
        let fader_top = y0 + top;
        let fader_bottom = y0 + bottom;
        let fader_height = bottom - top;
        // Both badge SVGs are 57px tall. Align their origins and content rows
        // across tracks, returns, and master, below the insert chips.
        let badge_top = y0 + height - 59.0;
        let badge_icon_center = badge_top + 17.0;
        let badge_label_top = badge_top + 31.0;
    include!("draw_mixer_track_strips.rs")
    }

}
