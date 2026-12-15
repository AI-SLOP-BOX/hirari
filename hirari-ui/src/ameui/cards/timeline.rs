//! View cards for the AmeUI shell.
use crate::ameui::*;

/// Commits a loop-brace drag the way the marker callbacks report: a
/// missing engine or a refused range lands in the transport feedback
/// instead of swallowing the drag silently, and the local cycle
/// mirror only moves when the engine accepted the range.
fn commit_loop_region_change(
    core: &Option<std::rc::Rc<HirariCore>>,
    feedback: &State<Option<String>>,
    loop_enabled: &State<bool>,
    cycle_start_beats: &State<f32>,
    cycle_end_beats: &State<f32>,
    start: f32,
    end: f32,
) -> bool {
    let Some(core) = core else {
        feedback.set(Some("Set loop range FAILED".to_owned()));
        return false;
    };
    let start_sample = core.beats_to_samples(f64::from(start));
    let end_sample = core.beats_to_samples(f64::from(end));
    if end_sample <= start_sample {
        feedback.set(Some("Set loop range FAILED".to_owned()));
        return false;
    }
    let report = feedback.clone();
    if !engine_checked(
        core.set_cycle_range(start_sample, end_sample, true),
        "Set loop range",
        move |msg| report.set(Some(msg)),
    ) {
        return false;
    }
    loop_enabled.set(true);
    cycle_start_beats.set(start);
    cycle_end_beats.set(end);
    true
}

impl HirariAmeApp {
    pub(crate) fn timeline_view(&self) -> View {
        // Timeline ruler above the arrange canvas: same zoom/scroll as the
        // canvas (px/beat units in beats-domain mode), matching lane-header
        // indent, markers synced to the engine, scrub seeks the engine
        // playhead. The canvas keeps drawing lanes/clips below it.
        // `describe()` builds this view before the arrange canvas is painted,
        // so `arrange_geometry` and `arrange_bounds` are still zero on the
        // first frame. Derive the same canvas width from the surrounding
        // layout instead of freezing the fallback header indent into the
        // TimelineView's state for the lifetime of the window.
        let (_, center_width, _) = self.arrange_desk_widths();
        let estimated_canvas_width = center_width.saturating_sub(8).max(1) as f32;
        let measured_canvas_width = self.arrange_canvas_width.get();
        let measured_header_width = self.arrange_header_width.get();
        let canvas_width = if measured_canvas_width > 0 {
            measured_canvas_width as f32
        } else {
            estimated_canvas_width
        };
        let header_indent = if measured_header_width > 0 {
            measured_header_width as f32
        } else {
            arrange_canvas_geometry(estimated_canvas_width, 0.0, 1.0, 0, 1.0, 0.0).header_width
        };
        let last_timeline_width = (canvas_width - header_indent).max(1.0);
        let timeline_end_beats = self.timeline_end_beats.get();
        let ruler_signature = self
            .core
            .as_ref()
            .map(|core| {
                time_signature_at(
                    &valid_time_signatures(&core.get_time_signature_events()),
                    self.arrange_scroll_beats.get() as f32,
                )
            })
            .unwrap_or((4, 4));
        let arrange_zoom = self.arrange_zoom.get();
        let base_px_per_beat = if timeline_end_beats > 0.0 {
            f64::from(last_timeline_width / timeline_end_beats)
        } else {
            60.0
        };
        // AmeUI validates the zoom before the first arrange-canvas layout has
        // measured its width. Keep the initial fallback inside the public
        // TimelineView range so the first project frame can render.
        let zoom_px_per_beat = (base_px_per_beat * f64::from(arrange_zoom)).clamp(0.1, 20_000.0);
        let marker_list = self.markers.get();
        let mut sorted_markers = marker_list.clone();
        sorted_markers.sort_by(|a, b| {
            a.beat
                .partial_cmp(&b.beat)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.id.cmp(&b.id))
        });
        let timeline_zoom = self.arrange_zoom.clone();
        let timeline_scroll = self.arrange_scroll_beats.clone();
        let timeline_playhead = self.playhead_beats.clone();
        let timeline_seek_core = self.core.clone();
        let timeline_delete_core = self.core.clone();
        let timeline_move_core = self.core.clone();
        let timeline_range_core = self.core.clone();
        let sorted_marker_ids: Vec<u32> = sorted_markers.iter().map(|marker| marker.id).collect();
        let sorted_marker_delete_ids = sorted_marker_ids.clone();
        let sorted_marker_range_ids = sorted_marker_ids.clone();
        let sorted_marker_move_ids = sorted_marker_ids;
        let cycle_core = self.core.clone();
        let cycle_start_beats = self.cycle_start_beats.clone();
        let cycle_end_beats = self.cycle_end_beats.clone();
        let loop_enabled = self.loop_enabled.clone();
        let snap_division = self.arrange_snap_division.clone();
        let cycle_range = (self.cycle_end_beats.get() > self.cycle_start_beats.get()).then(|| {
            (
                f64::from(self.cycle_start_beats.get()),
                f64::from(self.cycle_end_beats.get()),
            )
        });
        let marker_add_core = self.core.clone();
        let marker_add_refresh = self.markers.clone();
        let marker_add_feedback = self.transport_feedback.clone();
        let marker_delete_feedback = self.transport_feedback.clone();
        let marker_move_feedback = self.transport_feedback.clone();
        let marker_range_feedback = self.transport_feedback.clone();
        let loop_region_feedback = self.transport_feedback.clone();
        let marker_refresh = self.markers.clone();
        let marker_range_refresh = self.markers.clone();
        // 26px ruler numbers + a 10px band under them: the loop brace lives
        // in the track area the ruler paints below its numbers, so the
        // widget must own that strip for the brace to exist at all.
        let arrange_timeline = TimelineView::new(
            self.playhead_beats.get(),
            f64::from(timeline_end_beats.max(1.0)),
            36,
        )
        .ruler_height(26)
        .header_indent(header_indent as u32)
        .beats_domain(u32::from(ruler_signature.0), u32::from(ruler_signature.1))
        .zoom_if(Some(zoom_px_per_beat as f32))
        .offset_if(Some(f64::from(
            arrange_canvas_geometry(
                canvas_width,
                0.0,
                timeline_end_beats,
                0,
                arrange_zoom,
                self.arrange_scroll_beats.get(),
            )
            .scroll_beats,
        )))
        // Hand the ruler the marker list itself: without .markers(...)
        // the widget hit-tests an empty list, so its flag drag/delete
        // gestures could never fire the callbacks below (only marker
        // add via empty-area double-click worked). Order must stay the
        // sorted order sorted_marker_ids was derived from.
        .markers(
            sorted_markers
                .into_iter()
                .map(|marker| match marker.end_beat {
                    Some(end) => TimelineMarker::range(marker.beat, end, marker.label),
                    None => TimelineMarker::new(marker.beat, marker.label),
                }),
        )
        .on_scrub(move |beat| {
            if (beat - timeline_playhead.get()).abs() < f64::EPSILON {
                return;
            }
            if let Some(core) = &timeline_seek_core {
                core.set_playhead(core.beats_to_samples(beat));
            }
        })
        .on_navigation(move |zoom, offset| {
            let clamped_zoom = (zoom as f64 / base_px_per_beat) as f32;
            timeline_zoom.set(clamped_zoom.clamp(ARRANGE_ZOOM_MIN, ARRANGE_ZOOM_MAX));
            timeline_scroll.set((offset as f32).max(0.0));
        })
        .on_marker_add(move |beat| {
            let Some(core) = &marker_add_core else {
                return;
            };
            let markers = marker_add_refresh.get();
            let next_id = markers.iter().map(|marker| marker.id).max().unwrap_or(0) + 1;
            let report = marker_add_feedback.clone();
            engine_checked(
                core.upsert_marker(next_id, &format!("Mark {next_id}"), beat, "#646496"),
                "Add marker",
                move |msg| report.set(Some(msg)),
            );
        })
        .on_marker_delete(move |index| {
            let Some(core) = &timeline_delete_core else {
                return;
            };
            if let Some(id) = sorted_marker_delete_ids.get(index) {
                let report = marker_delete_feedback.clone();
                engine_checked(core.delete_marker(*id), "Delete marker", move |msg| {
                    report.set(Some(msg))
                });
            }
        })
        // The loop brace is the engine's real cycle range, edited by
        // dragging the ruler band or its locator handles. A drag means
        // intent: the cycle engages with the dragged range, snapped to
        // the current snap division like the lane tools.
        .loop_region_if(cycle_range)
        .on_loop_region_change(move |start, end| {
            let step = 4.0 / snap_division.get().max(1.0);
            let (start, end) =
                cycle_range_from_drag(snap_beats(start as f32, step), snap_beats(end as f32, step))
                    .unwrap_or((start as f32, end as f32));
            commit_loop_region_change(
                &cycle_core,
                &loop_region_feedback,
                &loop_enabled,
                &cycle_start_beats,
                &cycle_end_beats,
                start,
                end,
            );
        })
        .on_marker_move(move |index, beat| {
            let Some(core) = &timeline_move_core else {
                return;
            };
            let markers = marker_refresh.get();
            let Some(marker) = sorted_marker_move_ids
                .get(index)
                .and_then(|id| markers.iter().find(|marker| marker.id == *id))
            else {
                return;
            };
            let shifted_end = marker.end_beat.map(|end| end + (beat - marker.beat));
            let color = format!(
                "#{:02x}{:02x}{:02x}",
                marker.color[0], marker.color[1], marker.color[2]
            );
            let report = marker_move_feedback.clone();
            engine_checked(
                core.upsert_marker_with_end_beat(
                    marker.id,
                    &marker.label,
                    beat,
                    &color,
                    shifted_end,
                ),
                "Move marker",
                move |msg| report.set(Some(msg)),
            );
        })
        .on_marker_range_change(move |index, start, end| {
            let Some(core) = &timeline_range_core else {
                return;
            };
            let markers = marker_range_refresh.get();
            let Some(marker) = sorted_marker_range_ids
                .get(index)
                .and_then(|id| markers.iter().find(|marker| marker.id == *id))
            else {
                return;
            };
            let color = format!(
                "#{:02x}{:02x}{:02x}",
                marker.color[0], marker.color[1], marker.color[2]
            );
            let report = marker_range_feedback.clone();
            engine_checked(
                core.upsert_marker_with_end_beat(
                    marker.id,
                    &marker.label,
                    start,
                    &color,
                    Some(end),
                ),
                "Range marker",
                move |msg| report.set(Some(msg)),
            );
        });
        let arrange_timeline: View = arrange_timeline.into();
        arrange_timeline
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loop_region_commit_reports_missing_engine_and_refusals() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(check_loop_region_commit)
            .unwrap()
            .join()
            .unwrap();
    }

    fn check_loop_region_commit() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let feedback = app.transport_feedback.clone();
        let loop_enabled = app.loop_enabled.clone();
        let cycle_start_beats = app.cycle_start_beats.clone();
        let cycle_end_beats = app.cycle_end_beats.clone();

        // Missing engine: report like a core refusal and leave the
        // local cycle mirror untouched.
        loop_enabled.set(false);
        cycle_start_beats.set(1.0);
        cycle_end_beats.set(2.0);
        feedback.set(None);
        let no_core: Option<std::rc::Rc<HirariCore>> = None;
        assert!(!commit_loop_region_change(
            &no_core,
            &feedback,
            &loop_enabled,
            &cycle_start_beats,
            &cycle_end_beats,
            4.0,
            8.0,
        ));
        assert_eq!(
            feedback.get().as_deref(),
            Some("Set loop range FAILED")
        );
        assert!(!loop_enabled.get());
        assert_eq!(cycle_start_beats.get(), 1.0);
        assert_eq!(cycle_end_beats.get(), 2.0);

        // Accepted range: engages the loop and mirrors into the engine.
        feedback.set(None);
        assert!(commit_loop_region_change(
            &app.core,
            &feedback,
            &loop_enabled,
            &cycle_start_beats,
            &cycle_end_beats,
            4.0,
            8.0,
        ));
        assert!(loop_enabled.get());
        assert_eq!(cycle_start_beats.get(), 4.0);
        assert_eq!(cycle_end_beats.get(), 8.0);
        assert_eq!(core.cycle_start_sample(), core.beats_to_samples(4.0));
        assert_eq!(core.cycle_end_sample(), core.beats_to_samples(8.0));

        // Inverted range: refused with feedback, mirror and engine kept.
        feedback.set(None);
        assert!(!commit_loop_region_change(
            &app.core,
            &feedback,
            &loop_enabled,
            &cycle_start_beats,
            &cycle_end_beats,
            8.0,
            4.0,
        ));
        assert_eq!(
            feedback.get().as_deref(),
            Some("Set loop range FAILED")
        );
        assert!(loop_enabled.get());
        assert_eq!(cycle_start_beats.get(), 4.0);
        assert_eq!(cycle_end_beats.get(), 8.0);
        assert_eq!(core.cycle_start_sample(), core.beats_to_samples(4.0));
        assert_eq!(core.cycle_end_sample(), core.beats_to_samples(8.0));
    }
}
