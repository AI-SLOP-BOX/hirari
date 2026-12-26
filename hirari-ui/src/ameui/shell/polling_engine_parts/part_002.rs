

impl HirariAmeApp {

    /// Follow-playhead auto-scroll: while playing (and enabled on the
    /// ARRANGE page), keep the playhead inside the visible timeline
    /// window, advancing the scroll when it crosses the right 90% band
    /// (or sits behind the left edge) with a clamped 15% lead-in.
    pub(in crate::ameui) fn auto_scroll_playhead(&self, playhead: f64) {
        if !self.arrange_auto_scroll.get() || self.workspace_screen.get() != "ARRANGE" {
            return;
        }
        let geometry = self.arrange_geometry;
        let total_width = self.arrange_bounds.2;
        if geometry.px_per_beat <= 0.0 || total_width <= geometry.header_width + 1.0 {
            return;
        }
        let visible = f64::from((total_width - geometry.header_width) / geometry.px_per_beat);
        if !visible.is_finite() || visible <= 0.0 {
            return;
        }
        let scroll = f64::from(self.arrange_scroll_beats.get());
        if !(playhead > scroll + visible * 0.9 || playhead < scroll) {
            return;
        }
        let target = (playhead - visible * 0.15).max(0.0);
        let timeline_end = f64::from(self.timeline_end_beats.get().max(1.0));
        let max_scroll = (timeline_end - visible).max(0.0);
        let clamped = target.clamp(0.0, max_scroll);
        if (clamped - scroll).abs() > 0.001 {
            self.arrange_scroll_beats.set(clamped as f32);
        }
    }

    /// Poll-driven ARA harvest (batch 466): asks the core to
    /// harvest+apply the bound session's latest plug-in analysis.
    /// The core dedups unchanged snapshots (no undo entry, no
    /// status churn), so this is cheap steady-state; a genuinely
    /// new analysis (plug-in model change) applies once and
    /// reports here. Unbound/inactive sessions are silent.
    fn poll_ara_harvest(&self, core: &hirari_core_bridge::HirariCore) {
        let response = core.ara2_harvest_bound_session_json();
        let value: serde_json::Value = serde_json::from_str(&response).unwrap_or_default();
        let applied = value.get("ok") == Some(&serde_json::Value::Bool(true))
            && value.get("unchanged") != Some(&serde_json::Value::Bool(true));
        if applied {
            if let Some(count) = value.get("segments").and_then(serde_json::Value::as_u64) {
                self.status
                    .set(format!("ARA HARVEST APPLIED: {count} SEGMENTS"));
            }
            // Batch 480: keep the persisted archive in step with
            // newly applied analysis (best-effort; the harvest
            // status above already reported the apply).
            let _ = core.ara2_store_bound_session_archive_json();
        }
    }

    /// Batch 491: harvests the finished core archive worker and
    /// reports exactly what the synchronous archive reported.
    fn poll_project_archive_harvest(&self, core: &hirari_core_bridge::HirariCore) {
        let Some(result) = core.poll_project_archive() else {
            return;
        };
        let Some(request) = self.archive_request.get() else {
            return;
        };
        self.archive_request.set(None);
        match result {
            Ok(count) => {
                self.status.set(format!(
                    "PROJECT ARCHIVED: {count} file(s) in {}",
                    request.dir_display
                ));
                self.set_transport_feedback(format!(
                    "Archived {count} file(s) to {}",
                    request.dir_display
                ));
            }
            Err(error) => {
                self.status.set("ARCHIVE FAILED".to_owned());
                self.set_transport_feedback(format!(
                    "Project archive failed for {}: {error}",
                    request.dir_display
                ));
            }
        }
    }

    /// Batch 492: harvests the finished core export worker and
    /// reports exactly what the synchronous export reported.
    fn poll_project_export_harvest(&self, core: &hirari_core_bridge::HirariCore) {
        let Some(result) = core.poll_project_export() else {
            return;
        };
        let Some(request) = self.pending_export.get() else {
            return;
        };
        self.pending_export.set(None);
        match result {
            Ok(count) => self.set_transport_feedback(format!(
                "Exported {count} notes to {}",
                request.path_display
            )),
            Err(error) => self.set_transport_feedback(format!(
                "{} export failed for {}: {error}",
                request.kind_label, request.path_display
            )),
        }
    }

    /// Batch 493: harvests the finished core import worker and
    /// reports its diagnostic exactly like the synchronous drain.
    fn poll_project_import_harvest(&self, core: &hirari_core_bridge::HirariCore) {
        let Some(result) = core.poll_project_import() else {
            return;
        };
        let Some(kind_label) = self.note_import_request.get() else {
            return;
        };
        self.note_import_request.set(None);
        match result {
            Ok(diagnostic) => self.report_note_import_result(core, &diagnostic, kind_label),
            Err(error) => {
                self.set_transport_feedback(format!("{kind_label} import failed: {error}"))
            }
        }
    }
}
