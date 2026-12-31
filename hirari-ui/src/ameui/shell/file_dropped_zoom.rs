//! Engine-bound shell methods for the AmeUI app, split out of ameui/mod.rs.
use crate::ameui::*;

/// Which importer a dropped file routes to, by extension alone (the
/// same filters the File-menu import dialogs offer). Everything not
/// recognized as a note or video file keeps the historical
/// audio-region path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ameui) enum DropImportKind {
    Audio,
    Midi,
    MusicXml,
    ReaperProject,
    AbletonLiveSet,
    Video,
}

/// Pure extension dispatch for [`HirariAmeApp::on_file_dropped`].
pub(in crate::ameui) fn drop_import_kind(path: &str) -> DropImportKind {
    let extension = std::path::Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default();
    if extension.eq_ignore_ascii_case("mid") || extension.eq_ignore_ascii_case("midi") {
        DropImportKind::Midi
    } else if extension.eq_ignore_ascii_case("musicxml")
        || extension.eq_ignore_ascii_case("mxl")
        || extension.eq_ignore_ascii_case("xml")
    {
        DropImportKind::MusicXml
    } else if extension.eq_ignore_ascii_case("rpp") {
        DropImportKind::ReaperProject
    } else if extension.eq_ignore_ascii_case("als") {
        DropImportKind::AbletonLiveSet
    } else if extension.eq_ignore_ascii_case("mp4")
        || extension.eq_ignore_ascii_case("mov")
        || extension.eq_ignore_ascii_case("mkv")
        || extension.eq_ignore_ascii_case("webm")
        || extension.eq_ignore_ascii_case("avi")
    {
        DropImportKind::Video
    } else {
        DropImportKind::Audio
    }
}

impl HirariAmeApp {
    /// A dropped audio file becomes a clip on the lane under the drop
    /// point (falling back to the piano track and the playhead), via the
    /// engine's queued import, like the audio import. Dropped note
    /// files (.mid/.midi/.musicxml/.xml/.mxl) instead route to the
    /// matching note importer, which creates its own tracks at face
    /// beats — the drop lane/beat does not offset them. Dropped video
    /// files (.mp4/.mov/.mkv/.webm/.avi) place a clip at the drop
    /// beat (playhead when no coordinates ride along) on the Video
    /// lane under the point when there is one, else the
    /// selected/first Video track (created when none exists) — the
    /// same placement as the VIDEO card's PLACE AT PLAYHEAD.
    /// Reports a REAPER `.RPP` migration import: refreshes the arrange
    /// and marker mirrors, publishes the completion report overlay
    /// (source/file/counts/missing files), and sets the status and
    /// feedback lines. Shared by the file-drop path and the migration
    /// dialog drain so both show the same result.
    pub(in crate::ameui) fn report_reaper_import_result(
        &self,
        core: &HirariCore,
        diagnostic: &str,
        path: &str,
    ) {
        let mut value: serde_json::Value = serde_json::from_str(diagnostic).unwrap_or_default();
        if value.get("ok").and_then(serde_json::Value::as_bool) == Some(true) {
            self.refresh_arrange_state(core);
            self.markers.set(parse_markers(&core.markers_json()));
            let tracks = value
                .get("tracks")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);
            let regions = value
                .get("regions")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);
            let markers = value
                .get("markers")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);
            let missing = value
                .get("missing_files")
                .and_then(serde_json::Value::as_array)
                .map_or(0, Vec::len);
            value["source"] = serde_json::Value::String("REAPER .RPP".to_owned());
            value["file"] = serde_json::Value::String(
                std::path::Path::new(path)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("Project.RPP")
                    .to_owned(),
            );
            self.status.set(format!(
                "REAPER PROJECT IMPORTED: {tracks} TRACKS · {regions} REGIONS · {markers} MARKERS"
            ));
            self.set_transport_feedback(if missing > 0 {
                format!("REAPER import: {missing} missing audio file(s)")
            } else {
                "REAPER import complete".to_owned()
            });
            self.migration_report.set(value.to_string());
        } else {
            let code = value
                .get("code")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("failed");
            self.set_transport_feedback(format!("REAPER import failed: {code}"));
        }
    }

    /// Reports an Ableton Live Set migration import with the same
    /// overlay/status surface as the REAPER importer.
    pub(in crate::ameui) fn report_ableton_import_result(
        &self,
        core: &HirariCore,
        diagnostic: &str,
        path: &str,
    ) {
        let mut value: serde_json::Value = serde_json::from_str(diagnostic).unwrap_or_default();
        if value.get("ok").and_then(serde_json::Value::as_bool) == Some(true) {
            self.refresh_arrange_state(core);
            self.markers.set(parse_markers(&core.markers_json()));
            let tracks = value.get("tracks").and_then(serde_json::Value::as_u64).unwrap_or(0);
            let regions = value.get("regions").and_then(serde_json::Value::as_u64).unwrap_or(0);
            let midi_notes = value
                .get("midi_notes")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);
            let markers = value.get("markers").and_then(serde_json::Value::as_u64).unwrap_or(0);
            let missing = value
                .get("missing_files")
                .and_then(serde_json::Value::as_array)
                .map_or(0, Vec::len);
            value["source"] = serde_json::Value::String("Ableton Live Set (.als)".to_owned());
            value["file"] = serde_json::Value::String(
                std::path::Path::new(path)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("Live Set.als")
                    .to_owned(),
            );
            self.status.set(format!(
                "ABLETON LIVE SET IMPORTED: {tracks} TRACKS · {regions} CLIPS · {midi_notes} NOTES · {markers} MARKERS"
            ));
            self.set_transport_feedback(if missing > 0 {
                format!("Ableton import: {missing} missing sample file(s)")
            } else {
                "Ableton import complete".to_owned()
            });
            self.migration_report.set(value.to_string());
        } else {
            let code = value
                .get("code")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("failed");
            self.set_transport_feedback(format!("Ableton import failed: {code}"));
        }
    }

    pub(in crate::ameui) fn on_file_dropped(&mut self, path: &str, x: Option<f64>, y: Option<f64>) {
        let Some(core) = self.core.clone() else {
            return;
        };
        match drop_import_kind(path) {
            DropImportKind::Midi => {
                if self.arrange_locked.get() {
                    self.set_transport_feedback("Arrange is locked".to_owned());
                    return;
                }
                let diagnostic = core.import_midi_file_diagnostic_json(path);
                self.report_note_import_result(&core, &diagnostic, "MIDI");
                return;
            }
            DropImportKind::MusicXml => {
                if self.arrange_locked.get() {
                    self.set_transport_feedback("Arrange is locked".to_owned());
                    return;
                }
                let diagnostic = core.import_musicxml_file_diagnostic_json(path);
                self.report_note_import_result(&core, &diagnostic, "MusicXML");
                return;
            }
            DropImportKind::ReaperProject => {
                if self.arrange_locked.get() {
                    self.set_transport_feedback("Arrange is locked".to_owned());
                    return;
                }
                let diagnostic = core.import_reaper_project_diagnostic_json(path);
                self.report_reaper_import_result(&core, &diagnostic, path);
                return;
            }
            DropImportKind::AbletonLiveSet => {
                if self.arrange_locked.get() {
                    self.set_transport_feedback("Arrange is locked".to_owned());
                    return;
                }
                let diagnostic = core.import_ableton_live_set_diagnostic_json(path);
                self.report_ableton_import_result(&core, &diagnostic, path);
                return;
            }
            DropImportKind::Video => {
                if self.arrange_locked.get() {
                    self.set_transport_feedback("Arrange is locked".to_owned());
                    return;
                }
                let (bounds_x, bounds_y, _, _) = self.arrange_bounds;
                let geometry = self.arrange_geometry;
                let tracks = visible_arrange_tracks(self.tracks.get());
                let (preferred_track, beat) = match (x, y) {
                    (Some(drop_x), Some(drop_y)) => {
                        let local_x = drop_x as f32 - bounds_x;
                        let local_y = drop_y as f32 - bounds_y;
                        if geometry.lane_height <= 0.0 || local_y < geometry.ruler_height {
                            return;
                        }
                        let lane =
                            ((local_y - geometry.ruler_height) / geometry.lane_height) as usize;
                        let Some(track) = tracks.get(lane) else {
                            return;
                        };
                        let preferred = (track.kind == "Video").then_some(track.id);
                        (preferred, f64::from(geometry.beat_for_x(local_x)))
                    }
                    _ => (None, self.playhead_beats.get()),
                };
                self.video_asset.set(Some(path.to_owned()));
                let start_seconds =
                    core.beats_to_samples(beat) as f64 / core.get_sample_rate().max(1.0);
                self.place_video_file_at(path, start_seconds, preferred_track);
                return;
            }
            DropImportKind::Audio => {
                if self.arrange_locked.get() {
                    self.set_transport_feedback("Arrange is locked".to_owned());
                    return;
                }
            }
        }
        let (bounds_x, bounds_y, _, _) = self.arrange_bounds;
        let geometry = self.arrange_geometry;
        let tracks = visible_arrange_tracks(self.tracks.get());
        let (track_id, beat) = match (x, y) {
            (Some(drop_x), Some(drop_y)) => {
                let local_x = drop_x as f32 - bounds_x;
                let local_y = drop_y as f32 - bounds_y;
                if geometry.lane_height <= 0.0 || local_y < geometry.ruler_height {
                    return;
                }
                let lane = ((local_y - geometry.ruler_height) / geometry.lane_height) as usize;
                let Some(track) = tracks.get(lane) else {
                    return;
                };
                (track.id, f64::from(geometry.beat_for_x(local_x)))
            }
            _ => {
                let track_id = self.piano_track.get();
                (track_id, self.playhead_beats.get())
            }
        };
        if track_id == 0 {
            return;
        }
        let ticket = core.queue_region_import_at_beat(track_id, path, beat);
        if ticket == 0 {
            self.status.set("IMPORT FAILED".to_owned());
            return;
        }
        self.status.set(format!(
            "IMPORTING: {}",
            std::path::Path::new(path)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_owned())
        ));
        self.pending_import = Some((ticket, path.to_owned(), track_id));
    }
    /// Zooms the arrange canvas by `factor`, anchored at canvas x so the
    /// beat under the pointer stays put (wheel and pinch share this).
    pub(in crate::ameui) fn zoom_arrange_at(&self, x: f32, factor: f32) {
        let geometry = self.arrange_geometry;
        if geometry.px_per_beat <= 0.0 || !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let zoom_old = self.arrange_zoom.get();
        let zoom_new = (zoom_old * factor).clamp(ARRANGE_ZOOM_MIN, ARRANGE_ZOOM_MAX);
        let timeline_end = self.timeline_end_beats.get();
        let timeline_width = geometry.px_per_beat * timeline_end / zoom_old;
        let px_new = timeline_width / timeline_end * zoom_new;
        let beat = geometry.beat_for_x(x);
        let scroll_new = beat - (x - geometry.header_width) / px_new;
        self.arrange_zoom.set(zoom_new);
        self.arrange_scroll_beats.set(scroll_new.max(0.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Minimal synthetic mp4 (moov/mvhd timescale 1000, duration
    /// 4000 => 4.0s); mirrors the video_card probe fixture.
    fn synthetic_mp4_bytes() -> Vec<u8> {
        let mut mvhd_payload = vec![0u8; 100];
        mvhd_payload[12..16].copy_from_slice(&1000u32.to_be_bytes());
        mvhd_payload[16..20].copy_from_slice(&4000u32.to_be_bytes());
        let mvhd_len = 8 + mvhd_payload.len();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&((mvhd_len + 8) as u32).to_be_bytes());
        bytes.extend_from_slice(b"moov");
        bytes.extend_from_slice(&(mvhd_len as u32).to_be_bytes());
        bytes.extend_from_slice(b"mvhd");
        bytes.extend_from_slice(&mvhd_payload);
        bytes
    }

    fn fixture_path(tag: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "hirari-video-drop-{}-{}.mp4",
            tag,
            std::process::id()
        ))
    }

    fn video_regions(core: &HirariCore) -> Vec<serde_json::Value> {
        let layout: serde_json::Value =
            serde_json::from_str(&core.get_project_layout_json()).expect("layout parses");
        layout
            .as_array()
            .expect("layout is a track array")
            .iter()
            .filter(|track| track.get("type").and_then(serde_json::Value::as_str) == Some("Video"))
            .flat_map(|track| {
                track
                    .get("regions")
                    .and_then(serde_json::Value::as_array)
                    .cloned()
                    .unwrap_or_default()
            })
            .collect()
    }

    fn drop_app() -> (HirariAmeApp, std::rc::Rc<HirariCore>) {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("headless core must exist");
        (app, core)
    }

    #[test]
    fn drop_import_kind_routes_video_extensions_to_video() {
        for path in [
            "clip.mp4",
            "clip.MP4",
            "clip.mov",
            "clip.MOV",
            "clip.mkv",
            "clip.webm",
            "clip.avi",
            "clip.Avi",
            "/some/dir/clip.mp4",
        ] {
            assert_eq!(drop_import_kind(path), DropImportKind::Video, "{path}");
        }
        // The historical kinds are untouched.
        assert_eq!(drop_import_kind("take.wav"), DropImportKind::Audio);
        assert_eq!(drop_import_kind("take.mp3"), DropImportKind::Audio);
        assert_eq!(drop_import_kind("noext"), DropImportKind::Audio);
        assert_eq!(drop_import_kind("song.mid"), DropImportKind::Midi);
        assert_eq!(drop_import_kind("song.midi"), DropImportKind::Midi);
        assert_eq!(drop_import_kind("score.musicxml"), DropImportKind::MusicXml);
        assert_eq!(drop_import_kind("score.mxl"), DropImportKind::MusicXml);
        assert_eq!(drop_import_kind("score.xml"), DropImportKind::MusicXml);
        assert_eq!(
            drop_import_kind("session.rpp"),
            DropImportKind::ReaperProject
        );
        assert_eq!(
            drop_import_kind("SESSION.RPP"),
            DropImportKind::ReaperProject
        );
        assert_eq!(
            drop_import_kind("session.als"),
            DropImportKind::AbletonLiveSet
        );
        assert_eq!(
            drop_import_kind("SESSION.ALS"),
            DropImportKind::AbletonLiveSet
        );
    }

    #[test]
    fn dropped_reaper_project_imports_tracks_and_reports_missing_audio() {
        let base = std::env::temp_dir().join(format!("hirari-reaper-drop-{}", std::process::id()));
        std::fs::create_dir_all(&base).expect("temp dir must create");
        let rpp = base.join("session.RPP");
        std::fs::write(
            &rpp,
            r#"<REAPER_PROJECT 0.1 "7.0/linux-x86_64" 123
  <TRACK {GUID-1}
    NAME "Dropped Drums"
    <ITEM
      POSITION 0
      LENGTH 1
      <SOURCE WAVE
        FILE "absent.wav"
      >
    >
  >
>
"#,
        )
        .expect("rpp must write");
        let (mut app, core) = drop_app();
        app.on_file_dropped(&rpp.to_string_lossy(), None, None);
        let layout: serde_json::Value =
            serde_json::from_str(&core.get_project_layout_json()).expect("layout JSON");
        let tracks = layout.as_array().expect("track list");
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0]["name"], "Dropped Drums");
        assert!(app.status.get().starts_with("REAPER PROJECT IMPORTED:"));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("REAPER import: 1 missing audio file(s)")
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn dropped_ableton_live_set_imports_tracks_and_reports_missing_samples() {
        let base = std::env::temp_dir().join(format!("hirari-als-drop-{}", std::process::id()));
        std::fs::create_dir_all(&base).expect("temp dir must create");
        let als = base.join("session.als");
        std::fs::write(
            &als,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<Ableton LiveSet="11.0">
  <LiveSet>
    <Tracks>
      <AudioTrack Id="0">
        <Name><EffectiveName Value="Dropped Live"/></Name>
        <ClipSlotList>
          <ClipSlot><ClipSlot><Value>
            <AudioClip Id="0">
              <CurrentStart Value="0"/>
              <FileRef><RelativePath Value="absent.wav"/></FileRef>
            </AudioClip>
          </Value></ClipSlot></ClipSlot>
        </ClipSlotList>
      </AudioTrack>
    </Tracks>
  </LiveSet>
</Ableton>
"#,
        )
        .expect("als must write");
        let (mut app, core) = drop_app();
        app.on_file_dropped(&als.to_string_lossy(), None, None);
        let layout: serde_json::Value =
            serde_json::from_str(&core.get_project_layout_json()).expect("layout JSON");
        let tracks = layout.as_array().expect("track list");
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0]["name"], "Dropped Live");
        assert!(app.status.get().starts_with("ABLETON LIVE SET IMPORTED:"));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Ableton import: 1 missing sample file(s)")
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn dropped_video_places_at_playhead_and_creates_track_without_coords() {
        let clip = fixture_path("playhead");
        std::fs::write(&clip, synthetic_mp4_bytes()).expect("fixture must write");
        let (mut app, core) = drop_app();
        assert_ne!(core.add_audio_track(), 0);
        app.refresh_arrange_state(&core);
        app.playhead_beats.set(4.0);

        app.on_file_dropped(&clip.to_string_lossy(), None, None);

        let regions = video_regions(&core);
        assert_eq!(regions.len(), 1, "drop must place one video region");
        let rate = core.get_sample_rate();
        let start = regions[0]
            .get("start")
            .and_then(serde_json::Value::as_f64)
            .unwrap();
        let expected = core.beats_to_samples(4.0) as f64;
        assert!(
            (start - expected).abs() <= 2.0,
            "start {start} must sit at playhead beat 4 ({expected} samples)"
        );
        let len = regions[0]
            .get("len")
            .and_then(serde_json::Value::as_f64)
            .unwrap();
        assert!(
            (len - 4.0 * rate).abs() <= 2.0,
            "len {len} is the probed 4s"
        );
        assert_eq!(
            app.video_asset.get().as_deref(),
            Some(clip.to_string_lossy().as_ref())
        );
        assert!(
            app.pending_import.is_none(),
            "video drop must not queue audio import"
        );
        let feedback = app.transport_feedback.get().unwrap_or_default();
        assert!(
            feedback.contains("4.0s"),
            "feedback names duration: {feedback}"
        );
        let _ = std::fs::remove_file(&clip);
    }

    #[test]
    fn dropped_video_on_video_lane_uses_drop_beat_and_lane() {
        let clip = fixture_path("lane");
        std::fs::write(&clip, synthetic_mp4_bytes()).expect("fixture must write");
        let (mut app, core) = drop_app();
        assert_ne!(core.add_audio_track(), 0);
        let video = core.add_video_track();
        assert_ne!(video, 0);
        app.refresh_arrange_state(&core);

        let tracks = visible_arrange_tracks(app.tracks.get());
        let lane = tracks
            .iter()
            .position(|track| track.id == video)
            .expect("video lane must be visible");
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 32.0, tracks.len(), 1.0, 0.0);
        app.arrange_geometry = geometry;
        app.arrange_bounds = (0.0, 0.0, 1100.0, 400.0);
        let x = f64::from(geometry.x_for_beat(8.0));
        let y = f64::from(geometry.y_for_lane(lane) + geometry.lane_height / 2.0);

        app.on_file_dropped(&clip.to_string_lossy(), Some(x), Some(y));

        let regions = video_regions(&core);
        assert_eq!(regions.len(), 1);
        let start = regions[0]
            .get("start")
            .and_then(serde_json::Value::as_f64)
            .unwrap();
        let expected = core.beats_to_samples(8.0) as f64;
        assert!(
            (start - expected).abs() <= 2.0,
            "start {start} must sit at drop beat 8 ({expected} samples)"
        );
        let _ = std::fs::remove_file(&clip);
    }

    #[test]
    fn dropped_audio_refuses_while_arrange_is_locked() {
        let (mut app, core) = drop_app();
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        app.piano_track.set(track);
        app.arrange_locked.set(true);

        app.on_file_dropped("/nonexistent/hirari-drop-locked.wav", None, None);

        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Arrange is locked"),
            "locked audio drop must refuse like the MIDI/MusicXML/video drops"
        );
        assert!(
            app.pending_import.is_none(),
            "locked audio drop must not queue an import"
        );
        assert!(
            !app.status.get().starts_with("IMPORTING"),
            "locked audio drop must not report an import: {}",
            app.status.get()
        );

        // Unlocked, the same drop keeps the historical queued-import path.
        app.arrange_locked.set(false);
        app.on_file_dropped("/nonexistent/hirari-drop-locked.wav", None, None);
        assert!(
            app.status.get().starts_with("IMPORTING:"),
            "unlocked audio drop must queue the import: {}",
            app.status.get()
        );
        assert!(app.pending_import.is_some());
    }

    #[test]
    fn dropped_video_refuses_while_arrange_is_locked() {
        let clip = fixture_path("locked");
        std::fs::write(&clip, synthetic_mp4_bytes()).expect("fixture must write");
        let (mut app, core) = drop_app();
        app.arrange_locked.set(true);

        app.on_file_dropped(&clip.to_string_lossy(), None, None);

        assert!(video_regions(&core).is_empty());
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Arrange is locked")
        );
        let _ = std::fs::remove_file(&clip);
    }
}
