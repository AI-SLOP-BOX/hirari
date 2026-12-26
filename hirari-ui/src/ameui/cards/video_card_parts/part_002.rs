

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_path(tag: &str, extension: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "hirari-video-place-{}-{}.{}",
            tag,
            std::process::id(),
            extension
        ))
    }

    /// Minimal synthetic mp4: an `ftyp` box and a `moov`/`mvhd`
    /// (version 0: timescale 1000, duration 4000 => 4.0s). The core
    /// accepts any existing file as a clip source, so the container
    /// only needs to satisfy the duration probe.
    fn synthetic_mp4_bytes() -> Vec<u8> {
        let mut mvhd_payload = vec![0u8; 100];
        mvhd_payload[12..16].copy_from_slice(&1000u32.to_be_bytes());
        mvhd_payload[16..20].copy_from_slice(&4000u32.to_be_bytes());
        let mvhd_len = 8 + mvhd_payload.len();
        let moov_len = 8 + mvhd_len;
        let mut bytes = Vec::new();
        let ftyp_payload: &[u8] = b"isom\0\0\0\0isomiso2";
        bytes.extend_from_slice(&((8 + ftyp_payload.len()) as u32).to_be_bytes());
        bytes.extend_from_slice(b"ftyp");
        bytes.extend_from_slice(ftyp_payload);
        bytes.extend_from_slice(&(moov_len as u32).to_be_bytes());
        bytes.extend_from_slice(b"moov");
        bytes.extend_from_slice(&(mvhd_len as u32).to_be_bytes());
        bytes.extend_from_slice(b"mvhd");
        bytes.extend_from_slice(&mvhd_payload);
        bytes
    }

    fn synthetic_mp4_v1_bytes() -> Vec<u8> {
        // mvhd version 1: u64 creation/modification, timescale 25,
        // duration 100 => 4.0s.
        let mut mvhd_payload = vec![0u8; 112];
        mvhd_payload[0] = 1;
        mvhd_payload[20..24].copy_from_slice(&25u32.to_be_bytes());
        mvhd_payload[24..32].copy_from_slice(&100u64.to_be_bytes());
        let mvhd_len = 8 + mvhd_payload.len();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&((mvhd_len + 8) as u32).to_be_bytes());
        bytes.extend_from_slice(b"moov");
        bytes.extend_from_slice(&(mvhd_len as u32).to_be_bytes());
        bytes.extend_from_slice(b"mvhd");
        bytes.extend_from_slice(&mvhd_payload);
        bytes
    }

    fn synthetic_avi_bytes() -> Vec<u8> {
        // RIFF/AVI + LIST/hdrl + avih (40000 us/frame x 100 frames = 4.0s).
        let mut avih_payload = vec![0u8; 56];
        avih_payload[0..4].copy_from_slice(&40_000u32.to_le_bytes());
        avih_payload[16..20].copy_from_slice(&100u32.to_le_bytes());
        let avih_chunk_len = 8 + avih_payload.len();
        let hdrl_len = 4 + avih_chunk_len;
        let riff_len = 4 + (8 + hdrl_len);
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(riff_len as u32).to_le_bytes());
        bytes.extend_from_slice(b"AVI ");
        bytes.extend_from_slice(b"LIST");
        bytes.extend_from_slice(&(hdrl_len as u32).to_le_bytes());
        bytes.extend_from_slice(b"hdrl");
        bytes.extend_from_slice(b"avih");
        bytes.extend_from_slice(&(avih_payload.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&avih_payload);
        bytes
    }

    fn ebml_element(id: &[u8], payload: &[u8]) -> Vec<u8> {
        let mut bytes = id.to_vec();
        assert!(payload.len() < 127, "test elements use short-form sizes");
        bytes.push(0x80 | payload.len() as u8);
        bytes.extend_from_slice(payload);
        bytes
    }

    fn synthetic_mkv_bytes() -> Vec<u8> {
        // Segment(Info(TimestampScale=1_000_000ns, Duration=4000
        // ticks = 4.0s; Matroska durations are in scale units).
        let mut info_payload = ebml_element(&[0x2A, 0xD7, 0xB1], &1_000_000u32.to_be_bytes()[1..]);
        info_payload.extend_from_slice(&ebml_element(&[0x44, 0x89], &4000.0f64.to_be_bytes()));
        let info = ebml_element(&[0x15, 0x49, 0xA9, 0x66], &info_payload);
        ebml_element(&[0x18, 0x53, 0x80, 0x67], &info)
    }

    fn write_fixture(tag: &str, extension: &str, bytes: &[u8]) -> std::path::PathBuf {
        let path = fixture_path(tag, extension);
        std::fs::write(&path, bytes).expect("fixture must write");
        path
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

    fn project_app() -> (HirariAmeApp, std::rc::Rc<HirariCore>) {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("PROJECT".to_owned());
        let core = app.core.clone().expect("headless core must exist");
        (app, core)
    }

    #[test]
    fn probes_mp4_mvhd_durations() {
        let v0 = write_fixture("probe-v0", "mp4", &synthetic_mp4_bytes());
        assert_eq!(
            probe_video_duration_seconds(&v0.to_string_lossy()),
            Some(4.0)
        );
        let v1 = write_fixture("probe-v1", "mov", &synthetic_mp4_v1_bytes());
        assert_eq!(
            probe_video_duration_seconds(&v1.to_string_lossy()),
            Some(4.0)
        );
        let _ = std::fs::remove_file(&v0);
        let _ = std::fs::remove_file(&v1);
    }

    #[test]
    fn probes_avi_and_ebml_durations() {
        let avi = write_fixture("probe-avi", "avi", &synthetic_avi_bytes());
        assert_eq!(
            probe_video_duration_seconds(&avi.to_string_lossy()),
            Some(4.0)
        );
        let mkv = write_fixture("probe-mkv", "mkv", &synthetic_mkv_bytes());
        assert_eq!(
            probe_video_duration_seconds(&mkv.to_string_lossy()),
            Some(4.0)
        );
        let webm = write_fixture("probe-webm", "webm", &synthetic_mkv_bytes());
        assert_eq!(
            probe_video_duration_seconds(&webm.to_string_lossy()),
            Some(4.0)
        );
        let _ = std::fs::remove_file(&avi);
        let _ = std::fs::remove_file(&mkv);
        let _ = std::fs::remove_file(&webm);
    }

    #[test]
    fn probe_fails_closed_on_garbage_and_missing_files() {
        let garbage = write_fixture("probe-garbage", "mp4", b"not-a-real-video");
        assert_eq!(
            probe_video_duration_seconds(&garbage.to_string_lossy()),
            None
        );
        assert_eq!(
            probe_video_duration_seconds("/nonexistent/hirari-probe-missing.mp4"),
            None
        );
        assert_eq!(probe_video_duration_seconds("clip.wav"), None);
        let _ = std::fs::remove_file(&garbage);
    }

    #[test]
    fn place_at_playhead_button_places_loaded_asset_on_video_track() {
        let clip = write_fixture("place-button", "mp4", &synthetic_mp4_bytes());
        let (app, core) = project_app();
        let video = core.add_video_track();
        assert_ne!(video, 0);
        app.refresh_arrange_state(&core);
        app.video_asset
            .set(Some(clip.to_string_lossy().into_owned()));
        let rate = core.get_sample_rate();
        core.set_playhead((2.0 * rate) as u64);

        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        let button = harness
            .find_button_by_action("video.place_at_playhead")
            .expect("place button must paint");
        assert!(harness.click_button(button).unwrap());

        let regions = video_regions(&core);
        assert_eq!(regions.len(), 1, "one video region must land: {regions:?}");
        let start = regions[0]
            .get("start")
            .and_then(serde_json::Value::as_f64)
            .unwrap();
        let len = regions[0]
            .get("len")
            .and_then(serde_json::Value::as_f64)
            .unwrap();
        assert!(
            (start - 2.0 * rate).abs() <= 2.0,
            "start {start} at playhead 2s"
        );
        assert!(
            (len - 4.0 * rate).abs() <= 2.0,
            "len {len} is the probed 4s"
        );
        // The layout region does not republish the source path
        // under "path"; the clip mapping API does.
        let mapped: serde_json::Value =
            serde_json::from_str(&core.video_clip_at_json(2.5)).unwrap();
        assert_eq!(mapped["ok"], true, "clip mapping must resolve: {mapped}");
        assert!(
            mapped["path"]
                .as_str()
                .unwrap_or_default()
                .contains("place-button"),
            "mapped path must name the placed file: {mapped}"
        );
        let feedback = harness.app().transport_feedback.get().unwrap_or_default();
        assert!(
            feedback.contains("place-button") && feedback.contains("4.0s"),
            "feedback must name clip and duration: {feedback}"
        );
        assert!(
            !feedback.contains("estimated"),
            "probed duration is exact: {feedback}"
        );
        let _ = std::fs::remove_file(&clip);
    }

    #[test]
    fn place_button_is_inert_without_a_loaded_asset() {
        let (app, core) = project_app();
        assert_ne!(core.add_audio_track(), 0);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        let button = harness
            .find_button_by_action("video.place_at_playhead")
            .expect("place button must paint even while disabled");
        let _ = harness.click_button(button);
        assert!(video_regions(&core).is_empty(), "nothing may be placed");
        let feedback = harness.app().transport_feedback.get().unwrap_or_default();
        assert!(
            !feedback.contains("placed"),
            "no placement feedback: {feedback}"
        );
    }

    #[test]
    fn load_video_button_reports_while_another_file_dialog_is_open() {
        // The LOAD VIDEO button already refuses a second dialog
        // behind an open save dialog or its own pending slot; it
        // must report that refusal on the status line (the export
        // and OpenUTAU dialog buttons' style) instead of returning
        // silently, and none of its presses may launch a dialog
        // behind the already-open one.
        let (app, _core) = project_app();
        app.status.set(String::new());
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        harness.app().save_dialog_open.set(true);
        let _ = harness.refresh();
        let button = harness
            .find_button_by_action("video.load")
            .expect("load video button must paint");
        let _ = harness.click_button(button);
        assert_eq!(
            harness.app().status.get(),
            "LOAD VIDEO: ANOTHER FILE DIALOG IS OPEN",
            "the load button must report the dialog conflict"
        );
        assert!(
            harness.app().pending_video_load.borrow().is_empty(),
            "the load button must not launch a dialog behind the open one"
        );
    }

    #[test]
    fn place_creates_a_video_track_when_none_exists() {
        let clip = write_fixture("place-create", "mp4", &synthetic_mp4_bytes());
        let (app, core) = project_app();
        assert_ne!(core.add_audio_track(), 0);
        app.video_asset
            .set(Some(clip.to_string_lossy().into_owned()));

        assert!(app.place_loaded_video_at_playhead());
        let regions = video_regions(&core);
        assert_eq!(regions.len(), 1, "clip must land on the created track");
        let feedback = app.transport_feedback.get().unwrap_or_default();
        assert!(
            feedback.contains("new Video track"),
            "feedback must say a track was created: {feedback}"
        );
        let _ = std::fs::remove_file(&clip);
    }

    #[test]
    fn place_refuses_while_arrange_is_locked() {
        let clip = write_fixture("place-locked", "mp4", &synthetic_mp4_bytes());
        let (app, core) = project_app();
        assert_ne!(core.add_video_track(), 0);
        app.video_asset
            .set(Some(clip.to_string_lossy().into_owned()));
        app.arrange_locked.set(true);

        assert!(!app.place_loaded_video_at_playhead());
        assert!(video_regions(&core).is_empty());
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Arrange is locked")
        );
        let _ = std::fs::remove_file(&clip);
    }

    /// Trim truth: video regions trim through the generic region
    /// machinery (`commit_clip_trim` -> `set_region_trim`) exactly
    /// like audio clips, and the pointer edge zones arm on Video
    /// lanes too (the canvas_impl.rs hit test and the view.rs
    /// cursor gate now include Video; the fade/gain handles stay
    /// Audio/Vocal-only) — the next test drives that pointer
    /// round-trip.
    #[test]
    fn placed_video_clip_trims_through_generic_committer() {
        let clip = write_fixture("place-trim", "mp4", &synthetic_mp4_bytes());
        let (mut app, core) = project_app();
        let video = core.add_video_track();
        assert_ne!(video, 0);
        app.video_asset
            .set(Some(clip.to_string_lossy().into_owned()));
        assert!(app.place_loaded_video_at_playhead());
        app.refresh_arrange_state(&core);

        let (clip_id, length_beats) = {
            let tracks = app.tracks.get();
            let track = tracks
                .iter()
                .find(|track| track.id == video)
                .expect("video lane");
            let clip = track.clips.first().expect("placed clip must mirror");
            (clip.id, clip.length_beats)
        };
        assert!(
            length_beats > 0.0,
            "placed clip must have a timeline length"
        );

        app.trim_clip = Some((video, clip_id));
        app.trim_edge = TrimEdge::Right;
        app.trim_delta_beats = -length_beats * 0.25;
        app.commit_clip_trim();

        // Right trim by a quarter of the clip: the region shrinks
        // and playhead mapping past the new end finds no clip,
        // while inside the trimmed span keeps clip-local time.
        let rate = core.get_sample_rate();
        let regions = video_regions(&core);
        assert_eq!(regions.len(), 1);
        let len = regions[0]
            .get("len")
            .and_then(serde_json::Value::as_f64)
            .unwrap();
        assert!(
            (len - 3.0 * rate).abs() <= 2.0,
            "trimmed length {len} must be ~3s at rate {rate}"
        );
        let inside: serde_json::Value =
            serde_json::from_str(&core.video_clip_at_json(1.0)).unwrap();
        assert_eq!(inside["ok"], true, "inside trimmed clip: {inside}");
        let clip_seconds = inside["clip_seconds"].as_f64().expect("clip_seconds");
        assert!(
            (clip_seconds - 1.0).abs() <= 0.05,
            "clip-local 1s: {clip_seconds}"
        );
        let past_end: serde_json::Value =
            serde_json::from_str(&core.video_clip_at_json(3.5)).unwrap();
        assert_eq!(
            past_end["code"], "no_video_clip_at_position",
            "past the trimmed end no clip covers: {past_end}"
        );
        let _ = std::fs::remove_file(&clip);
    }

    fn arrange_pointer(phase: CanvasPointerPhase, x: f64, y: f64) -> CanvasPointerEvent {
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

    /// Pointer truth: on a Video lane the clip edge zones arm the
    /// generic trim (Down -> Moved -> Up commits through
    /// `set_region_trim`), while the fade/gain handles stay
    /// Audio/Vocal-only — a press on the fade corner arms the left
    /// trim (not a fade) and a press on the gain line arms the body
    /// move (not a gain drag). The cursor gate mirrors the hit test.
    #[test]
    fn pointer_trim_arms_and_round_trips_on_video_lane() {
        let clip = write_fixture("place-ptrim", "mp4", &synthetic_mp4_bytes());
        let (mut app, core) = project_app();
        let video = core.add_video_track();
        assert_ne!(video, 0);
        app.video_asset
            .set(Some(clip.to_string_lossy().into_owned()));
        assert!(app.place_loaded_video_at_playhead());
        app.refresh_arrange_state(&core);
        app.arrange_snap_division.set(16.0);

        let tracks = visible_arrange_tracks(app.tracks.get());
        let lane = tracks
            .iter()
            .position(|track| track.id == video)
            .expect("video lane must be visible");
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 32.0, tracks.len(), 1.0, 0.0);
        app.arrange_geometry = geometry;
        let (clip_id, start_beat, length_beats) = {
            let placed = tracks[lane].clips.first().expect("placed clip must mirror");
            (placed.id, placed.start_beat, placed.length_beats)
        };
        assert!(length_beats > 0.0, "placed clip must span beats");
        let (lane_top, lane_height) =
            geometry.clip_lane(lane, tracks[lane].has_mixed_clips(), false);
        let body_height = (lane_height - 4.0).clamp(2.0, 42.0);
        let body_top = lane_top + (lane_height - body_height) / 2.0;
        let mid_y = f64::from(lane_top + lane_height / 2.0);
        let left_x = f64::from(geometry.x_for_beat(start_beat));
        let right_x = f64::from(geometry.x_for_beat(start_beat + length_beats));
        let px_per_beat = f64::from(geometry.px_per_beat);
        assert!(
            right_x - left_x > 24.0,
            "clip must be wide enough to hold both edge zones"
        );
        // Select the clip so the fade/gain handles would be visible
        // on an Audio lane: every exclusion below is then load-bearing.
        app.selected_clip.set(Some((video, clip_id)));

        // Cursor gate: resize over both Video trim edges, plain
        // pointer on the body (the unity gain line must not resize).
        assert_eq!(
            app.canvas_cursor("arrange", right_x - 3.0, mid_y),
            Some(ame_ui::CursorIcon::EwResize),
            "right Video trim edge advertises resize"
        );
        assert_eq!(
            app.canvas_cursor("arrange", left_x + 3.0, mid_y),
            Some(ame_ui::CursorIcon::EwResize),
            "left Video trim edge advertises resize"
        );
        assert_eq!(
            app.canvas_cursor("arrange", (left_x + right_x) / 2.0, mid_y),
            Some(ame_ui::CursorIcon::Pointer),
            "the gain line must not advertise on a Video lane"
        );

        // The fade-handle corner (top edge, at the fade-in boundary)
        // arms the left trim on Video, never a fade drag.
        let corner_y = f64::from(body_top + 2.0);
        assert!(app.on_canvas_pointer_event(
            "arrange",
            arrange_pointer(CanvasPointerPhase::Down, left_x + 2.0, corner_y)
        ));
        assert!(
            app.clip_fade_drag.is_none(),
            "fade handles stay Audio/Vocal-only"
        );
        assert!(app.clip_gain_drag.is_none());
        assert_eq!(
            app.trim_clip,
            Some((video, clip_id)),
            "the Video left edge arms trim"
        );
        assert_eq!(app.trim_edge, TrimEdge::Left);
        assert!(app.on_canvas_pointer_event(
            "arrange",
            arrange_pointer(CanvasPointerPhase::Up, left_x + 2.0, corner_y)
        ));
        assert_eq!(app.trim_clip, None, "release clears the trim arm");

        // The gain line arms the body move on Video, never a gain drag.
        let centre_x = (left_x + right_x) / 2.0;
        assert!(app.on_canvas_pointer_event(
            "arrange",
            arrange_pointer(CanvasPointerPhase::Down, centre_x, mid_y)
        ));
        assert!(
            app.clip_gain_drag.is_none(),
            "gain handles stay Audio/Vocal-only"
        );
        assert!(app.clip_fade_drag.is_none());
        assert_eq!(app.trim_clip, None, "a body press does not arm trim");
        assert_eq!(
            app.move_clip,
            Some((video, clip_id)),
            "a body press still arms the move"
        );
        assert!(app.on_canvas_pointer_event(
            "arrange",
            arrange_pointer(CanvasPointerPhase::Up, centre_x, mid_y)
        ));
        assert_eq!(app.move_clip, None, "release clears the move arm");

        // Right-edge round-trip: press inside the edge zone, drag a
        // quarter of the clip left, release commits the trim.
        let quarter_beats = length_beats * 0.25;
        let press_x = right_x - 3.0;
        assert!(app.on_canvas_pointer_event(
            "arrange",
            arrange_pointer(CanvasPointerPhase::Down, press_x, mid_y)
        ));
        assert_eq!(
            app.trim_clip,
            Some((video, clip_id)),
            "the Video right edge arms trim"
        );
        assert_eq!(app.trim_edge, TrimEdge::Right);
        assert!(app.clip_fade_drag.is_none() && app.clip_gain_drag.is_none());
        let drag_x = press_x - f64::from(quarter_beats) * px_per_beat;
        assert!(app.on_canvas_pointer_event(
            "arrange",
            arrange_pointer(CanvasPointerPhase::Moved, drag_x, mid_y)
        ));
        let step = 4.0 / 16.0_f32;
        let expected_delta = (-quarter_beats / step).round() * step;
        assert!(
            (app.trim_delta_beats - expected_delta).abs() < 0.01,
            "preview delta {} must be the snapped drag {expected_delta}",
            app.trim_delta_beats
        );
        assert!(app.on_canvas_pointer_event(
            "arrange",
            arrange_pointer(CanvasPointerPhase::Up, drag_x, mid_y)
        ));
        assert_eq!(app.trim_clip, None, "release clears the trim arm");
        let rate = core.get_sample_rate();
        let regions = video_regions(&core);
        assert_eq!(regions.len(), 1);
        let len = regions[0]
            .get("len")
            .and_then(serde_json::Value::as_f64)
            .unwrap();
        assert!(
            (len - 3.0 * rate).abs() <= 0.15 * rate,
            "pointer-trimmed length {len} must be ~3s at rate {rate}"
        );
        let inside: serde_json::Value =
            serde_json::from_str(&core.video_clip_at_json(1.0)).unwrap();
        assert_eq!(inside["ok"], true, "inside trimmed clip: {inside}");
        let past_end: serde_json::Value =
            serde_json::from_str(&core.video_clip_at_json(3.5)).unwrap();
        assert_eq!(
            past_end["code"], "no_video_clip_at_position",
            "past the trimmed end no clip covers: {past_end}"
        );

        // Left-edge round-trip: dragging the left edge right advances
        // the region start and shrinks the length while the right
        // end stays put.
        let (start2_beat, length2_beats) = {
            let tracks = app.tracks.get();
            let trimmed = tracks
                .iter()
                .find(|track| track.id == video)
                .and_then(|track| track.clips.first())
                .expect("trimmed clip must mirror");
            assert!(
                trimmed.length_beats < length_beats,
                "the right trim must shrink the mirrored clip"
            );
            (trimmed.start_beat, trimmed.length_beats)
        };
        let left2_x = f64::from(geometry.x_for_beat(start2_beat));
        assert!(
            f64::from(length2_beats) * px_per_beat > 24.0,
            "trimmed clip must keep both edge zones"
        );
        let press_left_x = left2_x + 2.0;
        assert!(app.on_canvas_pointer_event(
            "arrange",
            arrange_pointer(CanvasPointerPhase::Down, press_left_x, mid_y)
        ));
        assert_eq!(
            app.trim_clip,
            Some((video, clip_id)),
            "the Video left edge arms trim after the right trim"
        );
        assert_eq!(app.trim_edge, TrimEdge::Left);
        let drag_left_x = press_left_x + f64::from(length2_beats * 0.25) * px_per_beat;
        assert!(app.on_canvas_pointer_event(
            "arrange",
            arrange_pointer(CanvasPointerPhase::Moved, drag_left_x, mid_y)
        ));
        assert!(
            app.trim_delta_beats > 0.0,
            "left-edge preview delta must be positive: {}",
            app.trim_delta_beats
        );
        assert!(app.on_canvas_pointer_event(
            "arrange",
            arrange_pointer(CanvasPointerPhase::Up, drag_left_x, mid_y)
        ));
        assert_eq!(app.trim_clip, None, "release clears the trim arm");
        let regions = video_regions(&core);
        assert_eq!(regions.len(), 1);
        let start = regions[0]
            .get("start")
            .and_then(serde_json::Value::as_f64)
            .unwrap();
        let len = regions[0]
            .get("len")
            .and_then(serde_json::Value::as_f64)
            .unwrap();
        assert!(
            start > 0.3 * rate && start < 1.5 * rate,
            "left trim must advance the start by ~0.75s: {start} at rate {rate}"
        );
        assert!(
            len < 3.0 * rate && len > 1.8 * rate,
            "left trim must shrink the length: {len} at rate {rate}"
        );
        assert!(
            ((start + len) - 3.0 * rate).abs() <= 0.2 * rate,
            "left trim keeps the right end at ~3s: start {start} len {len}"
        );
        let before_start: serde_json::Value =
            serde_json::from_str(&core.video_clip_at_json(0.25)).unwrap();
        assert_eq!(
            before_start["code"], "no_video_clip_at_position",
            "before the trimmed start no clip covers: {before_start}"
        );
        let _ = std::fs::remove_file(&clip);
    }
}
