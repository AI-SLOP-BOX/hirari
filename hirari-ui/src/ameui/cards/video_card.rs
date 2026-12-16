//! View cards for the AmeUI shell.
//!
//! Round-15 P3-14: the VIDEO card also PLACES the loaded asset as a
//! clip on a Video track. The core accepts a clip only with a
//! caller-supplied duration (`add_video_region_json` never probes the
//! file), and it exposes no duration getter for the preview asset, so
//! the duration is probed here from container metadata (mp4/mov
//! `mvhd`, avi `avih`/`strh`, mkv/webm EBML `Info/Duration`) — no
//! codec is involved, which keeps placement working on platforms
//! without a video decoder. When the container carries no usable
//! duration, placement falls back to [`FALLBACK_VIDEO_CLIP_SECONDS`]
//! and the feedback says the duration is estimated; the generic
//! region trim can shorten it afterwards.
use crate::ameui::*;
use std::io::{Read, Seek, SeekFrom};

/// Clip length used when a video container carries no usable
/// duration metadata (see the module note). Placement only: the
/// clip can be trimmed to size through the generic region trim.
pub(in crate::ameui) const FALLBACK_VIDEO_CLIP_SECONDS: f64 = 10.0;

/// A placed video clip, as reported back to the feedback line.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PlacedVideoClip {
    pub track_id: u32,
    pub region_id: u32,
    pub duration_seconds: f64,
    pub estimated_duration: bool,
    pub created_track: bool,
}

/// Probes a video container's duration in seconds from its metadata
/// alone (no decoding), by extension. `None` when the container
/// carries no usable duration (or the file cannot be read).
pub(in crate::ameui) fn probe_video_duration_seconds(path: &str) -> Option<f64> {
    let extension = std::path::Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let duration = match extension.as_str() {
        "mp4" | "mov" | "m4v" => probe_mp4_duration(path),
        "avi" => probe_avi_duration(path),
        "mkv" | "webm" => probe_ebml_duration(path),
        _ => None,
    };
    duration.filter(|seconds| seconds.is_finite() && *seconds > 0.0)
}

fn read_exact_at(file: &mut std::fs::File, offset: u64, buffer: &mut [u8]) -> Option<()> {
    file.seek(SeekFrom::Start(offset)).ok()?;
    file.read_exact(buffer).ok()
}

/// Reads one mp4/mov box header at `at` within `[at, end)`, returning
/// the payload start, the box end and the box type.
fn mp4_box_header(file: &mut std::fs::File, at: u64, end: u64) -> Option<(u64, u64, [u8; 4])> {
    if end.saturating_sub(at) < 8 {
        return None;
    }
    let mut header = [0u8; 16];
    read_exact_at(file, at, &mut header[..8])?;
    let size32 = u32::from_be_bytes(header[0..4].try_into().ok()?);
    let box_type: [u8; 4] = header[4..8].try_into().ok()?;
    let (payload_start, box_end) = match size32 {
        1 => {
            read_exact_at(file, at + 8, &mut header[8..16])?;
            let size = u64::from_be_bytes(header[8..16].try_into().ok()?);
            if size < 16 {
                return None;
            }
            (at + 16, at.saturating_add(size).min(end))
        }
        0 => (at + 8, end),
        size => {
            let size = u64::from(size);
            if size < 8 {
                return None;
            }
            (at + 8, at.saturating_add(size).min(end))
        }
    };
    Some((payload_start, box_end, box_type))
}

fn mp4_mvhd_duration(file: &mut std::fs::File, payload: u64) -> Option<f64> {
    let mut version = [0u8; 1];
    read_exact_at(file, payload, &mut version)?;
    let (timescale_at, duration_at, duration_len) = if version[0] == 1 {
        (payload + 20, payload + 24, 8)
    } else {
        (payload + 12, payload + 16, 4)
    };
    let mut timescale = [0u8; 4];
    read_exact_at(file, timescale_at, &mut timescale)?;
    let timescale = u32::from_be_bytes(timescale) as f64;
    if timescale <= 0.0 {
        return None;
    }
    let duration = if duration_len == 8 {
        let mut bytes = [0u8; 8];
        read_exact_at(file, duration_at, &mut bytes)?;
        u64::from_be_bytes(bytes) as f64
    } else {
        let mut bytes = [0u8; 4];
        read_exact_at(file, duration_at, &mut bytes)?;
        u32::from_be_bytes(bytes) as f64
    };
    Some(duration / timescale)
}

fn probe_mp4_duration(path: &str) -> Option<f64> {
    fn walk(file: &mut std::fs::File, start: u64, end: u64, depth: u32) -> Option<f64> {
        if depth > 4 {
            return None;
        }
        let mut at = start;
        while at + 8 <= end {
            let (payload, box_end, box_type) = mp4_box_header(file, at, end)?;
            if &box_type == b"mvhd" {
                return mp4_mvhd_duration(file, payload);
            }
            if &box_type == b"moov" {
                if let Some(duration) = walk(file, payload, box_end, depth + 1) {
                    return Some(duration);
                }
            }
            if box_end <= at {
                return None;
            }
            at = box_end;
        }
        None
    }
    let mut file = std::fs::File::open(path).ok()?;
    let file_len = file.metadata().ok()?.len();
    walk(&mut file, 0, file_len, 0)
}

/// One AVI chunk header at `at` within `[at, end)`: chunk id, payload
/// start and chunk end (padding excluded).
fn avi_chunk_header(file: &mut std::fs::File, at: u64, end: u64) -> Option<([u8; 4], u64, u64)> {
    if end.saturating_sub(at) < 8 {
        return None;
    }
    let mut header = [0u8; 8];
    read_exact_at(file, at, &mut header)?;
    let chunk_id: [u8; 4] = header[0..4].try_into().ok()?;
    let size = u64::from(u32::from_le_bytes(header[4..8].try_into().ok()?));
    let payload = at + 8;
    Some((chunk_id, payload, payload.saturating_add(size).min(end)))
}

fn avi_avih_duration(file: &mut std::fs::File, payload: u64) -> Option<f64> {
    let mut bytes = [0u8; 20];
    read_exact_at(file, payload, &mut bytes)?;
    let micros_per_frame = u32::from_le_bytes(bytes[0..4].try_into().ok()?);
    let total_frames = u32::from_le_bytes(bytes[16..20].try_into().ok()?);
    if micros_per_frame == 0 || total_frames == 0 {
        return None;
    }
    Some(f64::from(total_frames) * f64::from(micros_per_frame) / 1_000_000.0)
}

fn avi_strh_duration(file: &mut std::fs::File, payload: u64) -> Option<f64> {
    let mut bytes = [0u8; 36];
    read_exact_at(file, payload, &mut bytes)?;
    let scale = u32::from_le_bytes(bytes[20..24].try_into().ok()?);
    let rate = u32::from_le_bytes(bytes[24..28].try_into().ok()?);
    let length = u32::from_le_bytes(bytes[32..36].try_into().ok()?);
    if scale == 0 || rate == 0 || length == 0 {
        return None;
    }
    Some(f64::from(length) * f64::from(scale) / f64::from(rate))
}

/// Walks AVI chunks in `[start, end)`, descending into `hdrl`/`strl`
/// lists; returns `(avih_duration, strh_duration)`.
fn avi_walk(file: &mut std::fs::File, start: u64, end: u64) -> (Option<f64>, Option<f64>) {
    let mut avih = None;
    let mut strh = None;
    let mut at = start;
    while at + 8 <= end {
        let Some((chunk_id, payload, chunk_end)) = avi_chunk_header(file, at, end) else {
            break;
        };
        if &chunk_id == b"LIST" && chunk_end.saturating_sub(payload) >= 4 {
            let mut list_type = [0u8; 4];
            if read_exact_at(file, payload, &mut list_type).is_some()
                && (&list_type == b"hdrl" || &list_type == b"strl")
            {
                let (inner_avih, inner_strh) = avi_walk(file, payload + 4, chunk_end);
                avih = avih.or(inner_avih);
                strh = strh.or(inner_strh);
            }
        } else if &chunk_id == b"avih" {
            avih = avih.or_else(|| avi_avih_duration(file, payload));
        } else if &chunk_id == b"strh" {
            strh = strh.or_else(|| avi_strh_duration(file, payload));
        }
        if chunk_end <= at {
            break;
        }
        // Chunks are word-aligned: an odd payload size carries a pad byte.
        at = chunk_end + ((chunk_end - payload) & 1);
    }
    (avih, strh)
}

fn probe_avi_duration(path: &str) -> Option<f64> {
    let mut file = std::fs::File::open(path).ok()?;
    let file_len = file.metadata().ok()?.len();
    if file_len < 12 {
        return None;
    }
    let mut riff = [0u8; 12];
    read_exact_at(&mut file, 0, &mut riff)?;
    if &riff[0..4] != b"RIFF" || &riff[8..12] != b"AVI " {
        return None;
    }
    let (avih, strh) = avi_walk(&mut file, 12, file_len);
    avih.or(strh)
}

/// Reads one EBML element header (id + size) from `bytes` at `pos`.
/// Returns `(id, size, payload_pos)`; `size` is `None` for an
/// unknown-size element.
fn ebml_element_header(bytes: &[u8], pos: usize) -> Option<(u64, Option<u64>, usize)> {
    let first = *bytes.get(pos)?;
    let leading_zeros = first.leading_zeros();
    if leading_zeros >= 8 {
        return None;
    }
    let id_len = leading_zeros as usize + 1;
    if id_len > 4 || pos + id_len > bytes.len() {
        return None;
    }
    let mut raw = 0u64;
    for byte in &bytes[pos..pos + id_len] {
        raw = (raw << 8) | u64::from(*byte);
    }
    let size_pos = pos + id_len;
    let size_first = *bytes.get(size_pos)?;
    let size_zeros = size_first.leading_zeros();
    if size_zeros >= 8 {
        return None;
    }
    let size_len = size_zeros as usize + 1;
    if size_len > 8 || size_pos + size_len > bytes.len() {
        return None;
    }
    let mut size_raw = 0u64;
    for byte in &bytes[size_pos..size_pos + size_len] {
        size_raw = (size_raw << 8) | u64::from(*byte);
    }
    // The size value is the low `data_bits` bits (everything after
    // the leading marker bit); all-ones means unknown size.
    let data_bits = size_len * 8 - 1 - size_zeros as usize;
    let value = size_raw & ((1u64 << data_bits) - 1);
    let unknown = value == (1u64 << data_bits) - 1;
    let size = if unknown { None } else { Some(value) };
    Some((raw, size, size_pos + size_len))
}

fn ebml_uint(bytes: &[u8]) -> Option<u64> {
    if bytes.is_empty() || bytes.len() > 8 {
        return None;
    }
    let mut value = 0u64;
    for byte in bytes {
        value = (value << 8) | u64::from(*byte);
    }
    Some(value)
}

fn probe_ebml_duration(path: &str) -> Option<f64> {
    const SEGMENT_ID: u64 = 0x1853_8067;
    const INFO_ID: u64 = 0x1549_A966;
    const TIMESTAMP_SCALE_ID: u64 = 0x2AD7_B1;
    const DURATION_ID: u64 = 0x4489;
    // The Info element precedes the clusters in muxed files, so a
    // bounded head read is enough and never pulls a whole movie in.
    const HEAD_CAP: u64 = 16 * 1024 * 1024;
    let mut file = std::fs::File::open(path).ok()?;
    let file_len = file.metadata().ok()?.len();
    let take = file_len.min(HEAD_CAP) as usize;
    let mut bytes = vec![0u8; take];
    file.read_exact(&mut bytes).ok()?;

    fn info_duration(bytes: &[u8], start: usize, end: usize) -> Option<f64> {
        let mut timestamp_scale: Option<u64> = None;
        let mut duration: Option<f64> = None;
        let mut pos = start;
        while pos < end {
            let (id, size, payload) = ebml_element_header(bytes, pos)?;
            let size = size?;
            let elem_end = payload.saturating_add(size as usize).min(end);
            if id == TIMESTAMP_SCALE_ID {
                timestamp_scale = ebml_uint(bytes.get(payload..elem_end)?);
            } else if id == DURATION_ID {
                duration = match elem_end - payload {
                    4 => {
                        let raw: [u8; 4] = bytes.get(payload..elem_end)?.try_into().ok()?;
                        Some(f64::from(f32::from_be_bytes(raw)))
                    }
                    8 => {
                        let raw: [u8; 8] = bytes.get(payload..elem_end)?.try_into().ok()?;
                        Some(f64::from_be_bytes(raw))
                    }
                    _ => None,
                };
            }
            if elem_end <= pos {
                return None;
            }
            pos = elem_end;
        }
        let duration = duration?;
        // TimestampScale is in nanoseconds per tick (default 1e6,
        // i.e. milliseconds) per the Matroska spec.
        let scale = f64::from(u32::try_from(timestamp_scale.unwrap_or(1_000_000)).ok()?);
        Some(duration * scale / 1_000_000_000.0)
    }

    let mut pos = 0;
    while pos < bytes.len() {
        let (id, size, payload) = ebml_element_header(&bytes, pos)?;
        let end = match size {
            Some(size) => payload.saturating_add(size as usize).min(bytes.len()),
            None => bytes.len(),
        };
        if id == SEGMENT_ID {
            let mut pos = payload;
            while pos < end {
                let (child_id, child_size, child_payload) = ebml_element_header(&bytes, pos)?;
                let child_end = match child_size {
                    Some(size) => child_payload.saturating_add(size as usize).min(end),
                    // An unknown-size element before Info cannot be
                    // skipped reliably; give up (fallback applies).
                    None => return None,
                };
                if child_id == INFO_ID {
                    return info_duration(&bytes, child_payload, child_end);
                }
                if child_end <= pos {
                    return None;
                }
                pos = child_end;
            }
            return None;
        }
        if size.is_none() || end <= pos {
            return None;
        }
        pos = end;
    }
    None
}

/// Human-readable form of an `add_video_region` diagnostic code, for
/// the transport feedback line.
pub(in crate::ameui) fn video_place_failure_text(code: &str) -> String {
    match code {
        "video_source_not_found" => "source file not found".to_owned(),
        "not_video_track" => "target track is not a Video track".to_owned(),
        "track_not_found" => "Video track not found".to_owned(),
        "engine_unavailable" => "engine unavailable".to_owned(),
        "invalid_video_request" => "invalid clip request".to_owned(),
        "video_track_create_failed" => "Video track could not be created".to_owned(),
        "" => "engine rejected the clip".to_owned(),
        other => other.to_owned(),
    }
}

/// Success feedback shared by the card button and the drop route.
pub(in crate::ameui) fn video_placed_feedback(
    path: &str,
    placed: &PlacedVideoClip,
    start_seconds: f64,
) -> String {
    let name = std::path::Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_owned());
    let mut message = format!(
        "Video clip placed: {name} · {:.1}s at {:.1}s",
        placed.duration_seconds, start_seconds
    );
    if placed.estimated_duration {
        message.push_str(" (duration estimated)");
    }
    if placed.created_track {
        message.push_str(" on a new Video track");
    }
    message
}

/// Finds the Video track a clip should land on: an explicit
/// preference (drop lane) first, then the selected track
/// (`piano_track`, the UI's current-track state), then the first
/// Video track in layout order. Reads the authoritative layout
/// JSON, not the mirrored track list.
fn existing_video_track_id(
    core: &HirariCore,
    preferred_track: Option<u32>,
    selected_track: u32,
) -> Option<u32> {
    let layout: serde_json::Value = serde_json::from_str(&core.get_project_layout_json()).ok()?;
    let tracks = layout.as_array()?;
    let is_video = |track: &serde_json::Value| {
        track.get("type").and_then(serde_json::Value::as_str) == Some("Video")
    };
    let id_of = |track: &serde_json::Value| {
        track
            .get("id")
            .and_then(serde_json::Value::as_u64)
            .and_then(|id| u32::try_from(id).ok())
    };
    let matches = |want: u32| {
        tracks
            .iter()
            .find(|track| is_video(track) && id_of(track) == Some(want))
            .map(|track| id_of(track).unwrap_or_default())
    };
    if let Some(preferred) = preferred_track {
        if let Some(id) = matches(preferred) {
            return Some(id);
        }
    }
    if selected_track != 0 {
        if let Some(id) = matches(selected_track) {
            return Some(id);
        }
    }
    tracks
        .iter()
        .find(|track| is_video(track))
        .and_then(id_of)
        .filter(|id| *id != 0)
}

/// Places `path` as a video clip at `start_seconds` on a Video
/// track (creating one when none exists), checking the core's
/// `add_video_region` diagnostic. The clip length is the probed
/// container duration, or [`FALLBACK_VIDEO_CLIP_SECONDS`] when the
/// container carries none.
pub(in crate::ameui) fn place_video_region(
    core: &HirariCore,
    path: &str,
    start_seconds: f64,
    preferred_track: Option<u32>,
    selected_track: u32,
) -> Result<PlacedVideoClip, String> {
    let (duration_seconds, estimated_duration) = match probe_video_duration_seconds(path) {
        Some(duration) => (duration, false),
        None => (FALLBACK_VIDEO_CLIP_SECONDS, true),
    };
    let (track_id, created_track) =
        match existing_video_track_id(core, preferred_track, selected_track) {
            Some(track_id) => (track_id, false),
            None => {
                let track_id = core.add_video_track();
                if track_id == 0 {
                    return Err("video_track_create_failed".to_owned());
                }
                (track_id, true)
            }
        };
    let diagnostic: serde_json::Value = serde_json::from_str(&core.add_video_region_json(
        track_id,
        path,
        start_seconds,
        duration_seconds,
    ))
    .unwrap_or_default();
    if diagnostic.get("ok").and_then(serde_json::Value::as_bool) != Some(true) {
        let code = diagnostic
            .get("code")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned();
        return Err(code);
    }
    let region_id = diagnostic
        .get("region_id")
        .and_then(serde_json::Value::as_u64)
        .and_then(|id| u32::try_from(id).ok())
        .unwrap_or_default();
    Ok(PlacedVideoClip {
        track_id,
        region_id,
        duration_seconds,
        estimated_duration,
        created_track,
    })
}

impl HirariAmeApp {
    /// Places `path` at `start_seconds` through
    /// [`place_video_region`], refreshes the arrange mirror and
    /// reports the outcome on the status + transport feedback
    /// lines. Returns whether the clip landed.
    pub(in crate::ameui) fn place_video_file_at(
        &self,
        path: &str,
        start_seconds: f64,
        preferred_track: Option<u32>,
    ) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let Some(core) = self.core.clone() else {
            self.set_transport_feedback("Video placement unavailable: engine offline".to_owned());
            return false;
        };
        match place_video_region(
            &core,
            path,
            start_seconds,
            preferred_track,
            self.piano_track.get(),
        ) {
            Ok(placed) => {
                if placed.created_track {
                    self.piano_track.set(placed.track_id);
                }
                self.refresh_arrange_state(&core);
                let name = std::path::Path::new(path)
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.to_owned());
                self.status.set(format!("VIDEO CLIP PLACED: {name}"));
                self.set_transport_feedback(video_placed_feedback(path, &placed, start_seconds));
                true
            }
            Err(code) => {
                self.set_transport_feedback(format!(
                    "Video clip could not be placed: {}",
                    video_place_failure_text(&code)
                ));
                false
            }
        }
    }

    /// Places the loaded preview asset ([`Self::video_asset`]) at
    /// the playhead, on the selected/first Video track (creating
    /// one when none exists).
    pub(in crate::ameui) fn place_loaded_video_at_playhead(&self) -> bool {
        let Some(path) = self.video_asset.get() else {
            self.set_transport_feedback("Load a video first".to_owned());
            return false;
        };
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let Some(core) = self.core.clone() else {
            self.set_transport_feedback("Video placement unavailable: engine offline".to_owned());
            return false;
        };
        let start_seconds = core.get_playhead() as f64 / core.get_sample_rate().max(1.0);
        self.place_video_file_at(&path, start_seconds, None)
    }

    pub(crate) fn video_card_view(&self) -> View {
        // Video card (media/video_monitor parity): toggle and load.
        // Frame display fans out through the video canvas; revision-tracked.
        let video_open = self.show_video.clone();
        let video_toggle = ButtonView::new(if self.show_video.get() {
            "HIDE VIDEO"
        } else {
            "SHOW VIDEO"
        })
        .action_id("video.toggle")
        .secondary()
        .on_press(move |_| {
            video_open.set(!video_open.get());
        });
        let video_pending = self.pending_video_load.clone();
        let video_busy = dialog_slot_pending(&video_pending);
        let video_save_dialog_open = self.save_dialog_open.clone();
        let video_status = self.status.clone();
        let video_load = ButtonView::new("LOAD VIDEO")
            .action_id("video.load")
            .secondary()
            .disabled(video_busy)
            .on_press(move |_| {
                if video_save_dialog_open.get() || dialog_slot_pending(&video_pending) {
                    video_status.set("LOAD VIDEO: ANOTHER FILE DIALOG IS OPEN".to_owned());
                    return;
                }
                let dialog = ame_ui::platform::NativeFileDialog::new()
                    .add_filter("Video file", &["mov", "mp4", "mkv", "webm", "avi"]);
                store_dialog_handle(&video_pending, dialog.pick_file_handle());
            });

        // PLACE AT PLAYHEAD: places the loaded asset as a clip on
        // the selected/first Video track (creating one when none
        // exists). Disabled until an asset is loaded; the press
        // guard re-checks so a stale click cannot place nothing.
        // The closure mirrors the note-import reporting idiom
        // (tracks mirror + status/feedback states), since view
        // closures capture states rather than `&self`.
        let place_asset = self.video_asset.clone();
        let place_core = self.core.clone();
        let place_piano_track = self.piano_track.clone();
        let place_locked = self.arrange_locked.clone();
        let place_tracks = self.tracks.clone();
        let place_status = self.status.clone();
        let place_feedback = self.transport_feedback.clone();
        let place_button = ButtonView::new("PLACE AT PLAYHEAD")
            .action_id("video.place_at_playhead")
            .secondary()
            .disabled(self.video_asset.get().is_none())
            .on_press(move |_| {
                let Some(path) = place_asset.get() else {
                    return;
                };
                if place_locked.get() {
                    place_feedback.set(Some("Arrange is locked".to_owned()));
                    return;
                }
                let Some(core) = &place_core else {
                    return;
                };
                let start_seconds = core.get_playhead() as f64 / core.get_sample_rate().max(1.0);
                match place_video_region(core, &path, start_seconds, None, place_piano_track.get())
                {
                    Ok(placed) => {
                        if placed.created_track {
                            place_piano_track.set(placed.track_id);
                        }
                        place_tracks.set(HirariAmeApp::read_arrange_tracks(core));
                        let name = std::path::Path::new(&path)
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_else(|| path.clone());
                        place_status.set(format!("VIDEO CLIP PLACED: {name}"));
                        place_feedback.set(Some(video_placed_feedback(
                            &path,
                            &placed,
                            start_seconds,
                        )));
                    }
                    Err(code) => {
                        place_feedback.set(Some(format!(
                            "Video clip could not be placed: {}",
                            video_place_failure_text(&code)
                        )));
                    }
                }
            });

        let video_card = View::Card(vec![View::HStack(vec![
            icon("video"),
            View::Text("VIDEO".to_owned()),
            video_load.into(),
            place_button.into(),
            video_toggle.into(),
        ])]);

        video_card
    }
}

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
