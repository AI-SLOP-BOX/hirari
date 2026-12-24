//! Tempo-map graph: the TEMPO card's canvas is a curve editor over the
//! engine's own tempo event list. The paint and the hit test share one
//! geometry, so what you can grab is exactly what you see.
use crate::ameui::*;

pub(in crate::ameui) const TEMPO_GRAPH_HEIGHT: f32 = 128.0;

/// Transport status text for a tempo-event position at `bpm`/`beat`.
/// One format shared by the live drag readout (pointer Moved) and the
/// pointer-up confirmation, so dragging shows the values it will
/// commit to.
fn tempo_drag_readout(bpm: f64, beat: f64) -> String {
    format!("TEMPO {bpm:.1} BPM @ {beat:.2} BEATS")
}

pub(in crate::ameui) struct TempoGraphGeometry {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
    beats: f64,
}

impl TempoGraphGeometry {
    fn local(width: f64, height: f64, beats: f64) -> Self {
        Self {
            left: 8.0,
            top: 10.0,
            right: (width - 8.0).max(48.0),
            bottom: (height - 16.0).max(40.0),
            beats: beats.max(1.0),
        }
    }

    fn x_at_beat(&self, beat: f64) -> f64 {
        self.left + ((beat / self.beats).clamp(0.0, 1.0)) * (self.right - self.left)
    }

    fn beat_at_x(&self, x: f64) -> f64 {
        ((x - self.left) / (self.right - self.left).max(1.0)).clamp(0.0, 1.0) * self.beats
    }

    /// BPM 20..=300 spans the full chart height.
    fn bpm_at_y(&self, y: f64) -> f64 {
        ((self.bottom - y) / (self.bottom - self.top).max(1.0)).clamp(0.0, 1.0) * 280.0 + 20.0
    }

    fn y_at_bpm(&self, bpm: f64) -> f64 {
        let t = ((bpm.clamp(20.0, 300.0) - 20.0) / 280.0).clamp(0.0, 1.0);
        self.bottom - t * (self.bottom - self.top)
    }

    /// Painted points after this event's own point for one curve
    /// segment. A step holds flat to the next event then jumps; a
    /// ramp goes straight to the next bpm. The last event has no
    /// successor, so it holds its bpm flat to the right edge (STEP
    /// and RAMP alike) — a single-event map still paints a line.
    fn segment_endpoints(
        &self,
        bpm: f64,
        ramp: bool,
        next: Option<(f64, f64, bool)>,
    ) -> Vec<(f64, f64)> {
        let y0 = self.y_at_bpm(bpm);
        match next {
            None => vec![(self.right, y0)],
            Some((next_beat, next_bpm, _)) => {
                let x1 = self.x_at_beat(next_beat);
                let y1 = self.y_at_bpm(next_bpm);
                if ramp {
                    vec![(x1, y1)]
                } else {
                    vec![(x1, y0), (x1, y1)]
                }
            }
        }
    }
}

impl HirariAmeApp {
    pub(in crate::ameui) fn draw_tempo_graph(
        &mut self,
        scene: &mut vello::Scene,
        bounds: CanvasBounds,
        context: &CanvasContext,
    ) {
        let width = f64::from(bounds.width);
        let height = f64::from(bounds.height);
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        self.tempo_graph_bounds = Some((bounds.x, bounds.y, bounds.width, bounds.height));
        let Some(core) = self.core.clone() else {
            return;
        };
        let events: Vec<(f64, f64, bool)> = core
            .get_tempo_events()
            .chunks_exact(3)
            .map(|chunk| (chunk[0], chunk[1], chunk[2] != 0.0))
            .collect();
        let beats = self.timeline_end_beats.get().max(16.0) as f64;
        let geometry = TempoGraphGeometry::local(width, height, beats);
        let selected = self.tempo_event_selected.get() as usize;
        let hovered = self.tempo_hover_event.get();
        // Scene coordinates are absolute window pixels: every painted
        // point must be offset by the canvas origin. Pointer events
        // arrive canvas-local, so hit testing stays un-offset.
        let origin_x = f64::from(bounds.x);
        let origin_y = f64::from(bounds.y);
        let px = |x: f64| origin_x + x;
        let py = |y: f64| origin_y + y;
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            themed(context.theme().background, 255),
            None,
            &Rect::new(origin_x, origin_y, origin_x + width, origin_y + height),
        );
        // BPM rails: labelled gridlines at console-friendly tempos.
        let grid = Stroke::new(0.5);
        for bpm in [40.0, 60.0, 80.0, 120.0, 160.0, 200.0, 240.0] {
            let y = geometry.y_at_bpm(bpm);
            scene.stroke(
                &grid,
                Affine::IDENTITY,
                Color::from_rgba8(84, 88, 98, 170),
                None,
                &Line::new((px(geometry.left), py(y)), (px(geometry.right), py(y))),
            );
            context.draw_text_glyphs_in_rect(
                scene,
                &bounds,
                &format!("{bpm:.0}"),
                origin_x + geometry.right - 18.0,
                origin_y + y - 5.0,
                18.0,
                10.0,
                8.0,
                Color::from_rgba8(150, 154, 162, 205),
                None,
                CanvasTextVAlign::Center,
            );
        }
        // The curve: a step holds its bpm flat, a ramp interpolates toward
        // the next event's bpm. One segment per event; the last event
        // holds flat to the right edge (see `segment_endpoints`).
        let curve = Stroke::new(1.6);
        for (index, (beat, bpm, ramp)) in events.iter().enumerate() {
            let x0 = geometry.x_at_beat(*beat);
            let y0 = geometry.y_at_bpm(*bpm);
            let mut segment = vello::kurbo::BezPath::new();
            segment.move_to((px(x0), py(y0)));
            for (x, y) in geometry.segment_endpoints(*bpm, *ramp, events.get(index + 1).copied()) {
                segment.line_to((px(x), py(y)));
            }
            scene.stroke(
                &curve,
                Affine::IDENTITY,
                Color::from_rgb8(150, 214, 190),
                None,
                &segment,
            );
        }
        // Nodes: the selected one bright and ringed, the hovered one
        // lifted with an accent halo, the rest dimmer.
        for (index, (beat, bpm, ramp)) in events.iter().enumerate() {
            let x = geometry.x_at_beat(*beat);
            let y = geometry.y_at_bpm(*bpm);
            let is_selected = index == selected;
            let is_hovered = hovered == index as i32 && !is_selected;
            if is_hovered {
                scene.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    Color::from_rgba8(150, 214, 190, 64),
                    None,
                    &vello::kurbo::Circle::new((px(x), py(y)), 9.0),
                );
            }
            let node = vello::kurbo::Circle::new(
                (px(x), py(y)),
                if is_selected {
                    5.5
                } else if is_hovered {
                    4.8
                } else {
                    4.0
                },
            );
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                if is_selected || is_hovered {
                    Color::from_rgb8(234, 233, 245)
                } else {
                    Color::from_rgba8(234, 233, 245, 190)
                },
                None,
                &node,
            );
            if is_selected || is_hovered {
                scene.stroke(
                    &Stroke::new(if is_hovered { 1.0 } else { 1.2 }),
                    Affine::IDENTITY,
                    Color::from_rgb8(150, 214, 190),
                    None,
                    &node,
                );
            }
            if *ramp {
                let flag =
                    RoundedRect::new(px(x) - 2.0, py(y) + 6.0, px(x) + 2.0, py(y) + 11.0, 1.0);
                scene.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    Color::from_rgb8(150, 214, 190),
                    None,
                    &flag,
                );
            }
        }
        // Playhead for orientation.
        let playhead_x = geometry.x_at_beat(f64::from(self.playhead_beats.get()));
        scene.stroke(
            &grid,
            Affine::IDENTITY,
            Color::from_rgba8(240, 240, 255, 120),
            None,
            &Line::new(
                (px(playhead_x), py(geometry.top)),
                (px(playhead_x), py(geometry.bottom)),
            ),
        );
    }

    pub(in crate::ameui) fn on_tempo_graph_pointer(&mut self, event: CanvasPointerEvent) -> bool {
        let Some(core) = self.core.clone() else {
            // Missing engine (init-failed run): a press is an edit
            // gesture, so report like a core refusal instead of
            // dead-clicking silently. Hover/move/up phases are not
            // gestures and stay quiet so they cannot spam the status.
            if event.phase == CanvasPointerPhase::Down {
                self.status.set("Tempo event edit FAILED".to_owned());
            }
            return false;
        };
        let Some((_, _, width, height)) = self.tempo_graph_bounds else {
            return false;
        };
        let beats = self.timeline_end_beats.get().max(16.0) as f64;
        let geometry = TempoGraphGeometry::local(f64::from(width), f64::from(height), beats);
        let events: Vec<(f64, f64, bool)> = core
            .get_tempo_events()
            .chunks_exact(3)
            .map(|chunk| (chunk[0], chunk[1], chunk[2] != 0.0))
            .collect();
        let node_at = |x: f64, y: f64| -> Option<usize> {
            for (index, (beat, bpm, _)) in events.iter().enumerate() {
                let (nx, ny) = (geometry.x_at_beat(*beat), geometry.y_at_bpm(*bpm));
                if (x - nx).hypot(y - ny) <= 9.0 {
                    return Some(index);
                }
            }
            None
        };
        // Hover highlight for the node under the idle pointer: cleared on
        // Leave and presses, skipped while a drag owns the graph.
        let mut hover_changed = false;
        if matches!(
            event.phase,
            CanvasPointerPhase::Enter | CanvasPointerPhase::Moved | CanvasPointerPhase::Leave
        ) && event.button.is_none()
            && self.tempo_drag.is_none()
        {
            let next = if event.phase == CanvasPointerPhase::Leave {
                -1
            } else {
                node_at(event.x, event.y).map_or(-1, |index| index as i32)
            };
            if next != self.tempo_hover_event.get() {
                self.tempo_hover_event.set(next);
                hover_changed = true;
            }
        }
        match event.phase {
            CanvasPointerPhase::Enter | CanvasPointerPhase::Leave => hover_changed,
            CanvasPointerPhase::Down => {
                if self.tempo_hover_event.get() >= 0 {
                    self.tempo_hover_event.set(-1);
                    hover_changed = true;
                }
                if let Some(index) = node_at(event.x, event.y) {
                    self.tempo_event_selected.set(index as u32);
                    let (orig_beat, orig_bpm, _) = events[index];
                    // Double-click deletes the grabbed event.
                    if let Some((last_beat, last_instant)) = self.tempo_graph_click {
                        if (last_beat - orig_beat).abs() < 1.0e-6
                            && last_instant.elapsed().as_millis() < 400
                        {
                            self.tempo_graph_click = None;
                            let report = self.status.clone();
                            if engine_checked(
                                core.remove_tempo_event(orig_beat),
                                "Tempo event delete",
                                move |msg| report.set(msg),
                            ) {
                                self.tempo_event_selected.set(0);
                            }
                            return true;
                        }
                    }
                    self.tempo_graph_click = Some((orig_beat, std::time::Instant::now()));
                    self.tempo_drag = Some((orig_beat, orig_bpm));
                    true
                } else {
                    // Double-click on open curve space adds an event at
                    // that beat with the bpm under the press: drawing a
                    // tempo map by hand needs nothing but the graph.
                    let beat = geometry.beat_at_x(event.x).max(0.0);
                    if let Some((last_beat, last_instant)) = self.tempo_graph_click {
                        if (last_beat - beat).abs() < 1.0
                            && last_instant.elapsed().as_millis() < 400
                        {
                            self.tempo_graph_click = None;
                            let bpm = geometry.bpm_at_y(event.y).clamp(20.0, 300.0);
                            if core.set_tempo_event((beat * 4.0).round() / 4.0, bpm, false) {
                                self.tempo.set(bpm as f32);
                                self.status.set(format!(
                                    "TEMPO ADDED {:.1} BPM @ {:.2} BEATS",
                                    bpm,
                                    (beat * 4.0).round() / 4.0
                                ));
                                return true;
                            }
                        }
                    }
                    self.tempo_graph_click = Some((beat, std::time::Instant::now()));
                    false
                }
            }
            CanvasPointerPhase::Moved => {
                let Some((orig_beat, orig_bpm)) = self.tempo_drag else {
                    return hover_changed;
                };
                let Some(&(_, _, ramp)) = events
                    .iter()
                    .find(|(beat, _, _)| (*beat - orig_beat).abs() < 1.0e-6)
                else {
                    return true;
                };
                // Horizontal moves the event's beat (snapped to 1/4),
                // vertical sets the bpm; the engine key is the beat, so a
                // moved event is removed at its old beat and re-set at the
                // new one.
                let new_beat = geometry.beat_at_x(event.x);
                let snapped = (new_beat * 4.0).round() / 4.0;
                let new_bpm = geometry.bpm_at_y(event.y);
                let moved = (snapped - orig_beat).abs() > 1.0e-6;
                let bpm_changed = (new_bpm - orig_bpm).abs() > 0.05;
                if !moved && !bpm_changed {
                    return true;
                }
                if moved {
                    let report = self.status.clone();
                    // P0: if the remove refuses, abort the move instead of
                    // stranding the event at its old beat with a new one
                    // also written (or vice versa).
                    if !engine_checked(
                        core.remove_tempo_event(orig_beat),
                        "Tempo event remove",
                        move |msg| {
                            if report.get() != msg {
                                report.set(msg);
                            }
                        },
                    ) {
                        return true;
                    }
                }
                if !core.set_tempo_event(snapped.max(0.0), new_bpm.clamp(20.0, 300.0), ramp) {
                    if moved {
                        // Never strand the map without the original point.
                        if !core.set_tempo_event(orig_beat, orig_bpm, ramp) {
                            log::warn!(
                                "tempo event restore failed at {orig_beat} beats after failed move"
                            );
                            self.status.set("TEMPO EVENT RESTORE FAILED".to_owned());
                        }
                    }
                    return true;
                }
                self.tempo_drag = Some((snapped, new_bpm));
                self.tempo.set(new_bpm.clamp(20.0, 300.0) as f32);
                // Live readout: same transport status the pointer-up
                // confirmation uses, updated on every applied move.
                self.status.set(tempo_drag_readout(
                    new_bpm.clamp(20.0, 300.0),
                    snapped.max(0.0),
                ));
                true
            }
            CanvasPointerPhase::Up | CanvasPointerPhase::Cancelled => {
                let Some((orig_beat, _)) = self.tempo_drag.take() else {
                    return false;
                };
                // Refresh the selection index against the current list.
                let events: Vec<(f64, f64, bool)> = core
                    .get_tempo_events()
                    .chunks_exact(3)
                    .map(|chunk| (chunk[0], chunk[1], chunk[2] != 0.0))
                    .collect();
                if let Some(index) = events
                    .iter()
                    .position(|(beat, _, _)| (*beat - orig_beat).abs() < 1.0e-6)
                {
                    self.tempo_event_selected.set(index as u32);
                    self.status
                        .set(tempo_drag_readout(events[index].1, events[index].0));
                }
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_tempo_event_segment_runs_flat_to_right_edge() {
        let geometry = TempoGraphGeometry::local(416.0, 128.0, 16.0);
        // Single STEP and single RAMP events both hold flat: there is
        // no next bpm to step or ramp to.
        for ramp in [false, true] {
            let endpoints = geometry.segment_endpoints(120.0, ramp, None);
            assert_eq!(endpoints.len(), 1, "ramp={ramp}");
            assert!(
                (endpoints[0].0 - geometry.right).abs() < 1.0e-9,
                "last event must paint to the right edge: {endpoints:?}"
            );
            assert!((endpoints[0].1 - geometry.y_at_bpm(120.0)).abs() < 1.0e-9);
        }
        // A last event mid-chart is flat from its own x onward too.
        let endpoints = geometry.segment_endpoints(80.0, false, None);
        assert_eq!(endpoints.len(), 1);
        assert!((endpoints[0].0 - geometry.right).abs() < 1.0e-9);
        assert!((endpoints[0].1 - geometry.y_at_bpm(80.0)).abs() < 1.0e-9);
    }

    #[test]
    fn non_last_tempo_segments_keep_step_and_ramp_endpoints() {
        let geometry = TempoGraphGeometry::local(416.0, 128.0, 16.0);
        let next = Some((4.0, 120.0, false));
        let step = geometry.segment_endpoints(60.0, false, next);
        assert_eq!(step.len(), 2);
        assert!((step[0].0 - geometry.x_at_beat(4.0)).abs() < 1.0e-9);
        assert!((step[0].1 - geometry.y_at_bpm(60.0)).abs() < 1.0e-9);
        assert!((step[1].0 - geometry.x_at_beat(4.0)).abs() < 1.0e-9);
        assert!((step[1].1 - geometry.y_at_bpm(120.0)).abs() < 1.0e-9);
        let ramp = geometry.segment_endpoints(60.0, true, next);
        assert_eq!(
            ramp,
            vec![(geometry.x_at_beat(4.0), geometry.y_at_bpm(120.0))]
        );
    }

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
    fn tempo_drag_readout_matches_pointer_up_status_format() {
        assert_eq!(tempo_drag_readout(90.0, 6.0), "TEMPO 90.0 BPM @ 6.00 BEATS");
    }

    #[test]
    fn tempo_drag_moved_shows_live_readout() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.set_tempo_event(4.0, 120.0, true));
        app.timeline_end_beats.set(16.0);
        app.tempo_graph_bounds = Some((0.0, 0.0, 416.0, 128.0));
        let geometry = TempoGraphGeometry::local(416.0, 128.0, 16.0);

        // Grab the 4-beat/120 BPM node, then drag it to 6 beats/90 BPM.
        assert!(app.on_tempo_graph_pointer(pointer(
            CanvasPointerPhase::Down,
            geometry.x_at_beat(4.0),
            geometry.y_at_bpm(120.0)
        )));
        assert!(app.on_tempo_graph_pointer(pointer(
            CanvasPointerPhase::Moved,
            geometry.x_at_beat(6.0),
            geometry.y_at_bpm(90.0)
        )));
        // The status shows the values being dragged to, live — the
        // same text pointer-up will confirm.
        assert_eq!(app.status.get(), "TEMPO 90.0 BPM @ 6.00 BEATS");
        // The engine keys events by sample position and converts
        // beat<->samples through the live map, so the stored event's
        // getter beat can drift a fraction from the dragged-to beat;
        // the bpm/ramp and the approximate position are the contract.
        let events: Vec<(f64, f64, bool)> = core
            .get_tempo_events()
            .chunks_exact(3)
            .map(|chunk| (chunk[0], chunk[1], chunk[2] != 0.0))
            .collect();
        assert!(
            events.iter().any(|(beat, bpm, ramp)| *ramp
                && (*bpm - 90.0).abs() < 1.0e-6
                && (*beat - 6.0).abs() < 0.5),
            "dragged event must land near 6 beats at 90 BPM ramp: {events:?}"
        );

        assert!(app.on_tempo_graph_pointer(pointer(
            CanvasPointerPhase::Up,
            geometry.x_at_beat(6.0),
            geometry.y_at_bpm(90.0)
        )));
        assert_eq!(app.status.get(), "TEMPO 90.0 BPM @ 6.00 BEATS");
    }

    #[test]
    fn tempo_graph_hover_tracks_node_under_idle_pointer() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.set_tempo_event(4.0, 100.0, false));
        assert!(core.set_tempo_event(8.0, 140.0, false));
        app.timeline_end_beats.set(16.0);
        app.tempo_graph_bounds = Some((0.0, 0.0, 416.0, 128.0));
        let geometry = TempoGraphGeometry::local(416.0, 128.0, 16.0);
        let hover = |phase: CanvasPointerPhase, x: f64, y: f64| {
            let mut event = pointer(phase, x, y);
            event.button = None;
            event
        };
        let x = geometry.x_at_beat(4.0);
        let y = geometry.y_at_bpm(100.0);
        assert!(app.on_tempo_graph_pointer(hover(CanvasPointerPhase::Moved, x, y)));
        assert_eq!(app.tempo_hover_event.get(), 0);
        assert!(app.on_tempo_graph_pointer(hover(
            CanvasPointerPhase::Moved,
            geometry.x_at_beat(8.0),
            geometry.y_at_bpm(140.0)
        )));
        assert_eq!(app.tempo_hover_event.get(), 1);
        assert!(app.on_tempo_graph_pointer(hover(
            CanvasPointerPhase::Moved,
            geometry.left + 1.0,
            geometry.bottom - 1.0
        )));
        assert_eq!(app.tempo_hover_event.get(), -1);
        assert!(app.on_tempo_graph_pointer(hover(CanvasPointerPhase::Moved, x, y)));
        assert_eq!(app.tempo_hover_event.get(), 0);
        assert!(app.on_tempo_graph_pointer(hover(CanvasPointerPhase::Leave, 0.0, 0.0)));
        assert_eq!(app.tempo_hover_event.get(), -1);
    }

    #[test]
    fn tempo_graph_press_without_core_reports_instead_of_dead_clicking() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        // Engine-init-failed run mode: the graph canvas still
        // receives presses, so a missing core must report like a
        // core refusal instead of dead-clicking silently.
        app.core = None;
        app.tempo_graph_bounds = Some((0.0, 0.0, 416.0, 128.0));
        app.status.set("KEEP".to_owned());

        // Non-gesture phases are not edits: they stay quiet and do
        // not overwrite the status line.
        for phase in [
            CanvasPointerPhase::Enter,
            CanvasPointerPhase::Leave,
            CanvasPointerPhase::Moved,
            CanvasPointerPhase::Up,
            CanvasPointerPhase::Cancelled,
        ] {
            assert!(
                !app.on_tempo_graph_pointer(pointer(phase, 10.0, 10.0)),
                "a non-gesture phase without a core must not be handled"
            );
            assert_eq!(
                app.status.get(),
                "KEEP",
                "a non-gesture phase must stay quiet"
            );
        }

        assert!(!app.on_tempo_graph_pointer(pointer(CanvasPointerPhase::Down, 10.0, 10.0)));
        assert_eq!(app.status.get(), "Tempo event edit FAILED");
        assert!(
            app.tempo_drag.is_none(),
            "a press without a core must not start a drag"
        );
    }
}
