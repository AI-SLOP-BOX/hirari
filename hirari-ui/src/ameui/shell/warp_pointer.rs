//! The arrange warp tool (tool 8): audio warp markers are edited directly
//! on the clip. One geometry drives the paint and the hit test, the drag
//! rewrites the marker's timeline position through the engine's
//! `set_region_warp_markers` (which normalizes, refuses locked regions and
//! records undo), and the release wraps the gesture as one undo entry the
//! same way the fade/gain drags do.
include!("warp_pointer/warp_drag.rs");
include!("warp_pointer/warp_up_with_bogus_clip_reports_failure.rs");
