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
include!("video_card/fallback_video_clip_seconds.rs");
include!("video_card/probes_mp4_mvhd_durations.rs");
