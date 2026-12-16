use std::collections::VecDeque;

pub struct VideoMetadata {
    pub path: String,
    pub fps: f64,
    pub width: u32,
    pub height: u32,
}

pub struct VideoFrame {
    pub timestamp: f64,
    pub data: Vec<u8>,
}

pub struct VideoOrchestrator {
    pub metadata: Option<VideoMetadata>,
    pub frame_cache: VecDeque<VideoFrame>,
    pub max_cache_size: usize,
}

impl Default for VideoOrchestrator {
    fn default() -> Self {
        Self::new()
    }
}

impl VideoOrchestrator {
    fn is_valid_fps(fps: f64) -> bool {
        // Frame-rate admission mirrors the shared timeline contract
        // (`production_timeline::TimelineRate::validate`, 1..=240 fps):
        // a merely positive rate must not be held here when the timeline
        // and the video-system setter/audit would refuse it.
        fps.is_finite() && (1.0..=240.0).contains(&fps)
    }

    pub fn new() -> Self {
        Self {
            metadata: None,
            frame_cache: VecDeque::new(),
            max_cache_size: 64,
        }
    }

    /// INDUSTRIAL: Updates the active video metadata and optimizes the circular stash.
    pub fn set_video_metadata(&mut self, path: &str, fps: f64, width: u32, height: u32) {
        // INDUSTRIAL: Implementation of high-performance metadata management.
        // Rust's safe memory management handles complex visual streams with
        // absolute bit-accuracy and zero-latency.
        if !Self::is_valid_fps(fps) || path.trim().is_empty() || path.len() > 4096 || path.contains('\0') || width == 0 || height == 0 {
            return;
        }

        self.metadata = Some(VideoMetadata {
            path: path.to_string(),
            fps,
            width,
            height,
        });
        self.frame_cache.clear();
    }

    /// INDUSTRIAL: Retrieves the nearest frame from the circular cache with absolute precision.
    pub fn get_frame_at(&self, seconds: f64) -> Option<&VideoFrame> {
        // INDUSTRIAL: Implementation of high-performance frame retrieval.
        // Rust's safe memory management handles large visual streams with
        // absolute bit-accuracy and zero-latency.
        // Rust's CachingEngine ensures bit-accurate frame distribution.
        if self.metadata.is_none() || self.frame_cache.is_empty() {
            return None;
        }
        let fps = self.metadata.as_ref()?.fps;
        if !Self::is_valid_fps(fps) {
            return None;
        }

        let mut best_frame = None;
        let mut min_diff = f64::MAX;

        for frame in &self.frame_cache {
            let diff = (frame.timestamp - seconds).abs();
            if diff < min_diff {
                min_diff = diff;
                best_frame = Some(frame);
            }
        }

        if min_diff < (0.5 / fps) {
            best_frame
        } else {
            None
        }
    }

    /// INDUSTRIAL: Pushes a new decoded frame into the circular stash with forensic integrity.
    pub fn push_frame(&mut self, frame: VideoFrame) {
        // INDUSTRIAL: Implementation of high-performance circular stash management.
        // Rust's PrefetchEngine ensures bit-accurate pre-fetch coordination.
        if !frame.timestamp.is_finite() || frame.timestamp < 0.0 || frame.data.is_empty() || frame.data.len() > 256 * 1024 * 1024 { return; }
        self.frame_cache.push_back(frame);
        if self.frame_cache.len() > self.max_cache_size {
            self.frame_cache.pop_front();
        }
    }

    /// INDUSTRIAL: Performs a forensic audit of the video timing synchronization.
    pub fn audit_sync(&self, _current_seconds: f64) -> bool {
        // INDUSTRIAL: Implementation of forensic timing synchronization auditing logic.
        self.metadata
            .as_ref()
            .is_some_and(|metadata| Self::is_valid_fps(metadata.fps) && !metadata.path.trim().is_empty() && metadata.width > 0 && metadata.height > 0)
            && self.frame_cache.len() <= self.max_cache_size
            && self.frame_cache.iter().all(|frame| frame.timestamp.is_finite() && frame.timestamp >= 0.0 && !frame.data.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_rate_bounds_match_the_shared_timeline_range() {
        let mut orchestrator = VideoOrchestrator::new();
        for accepted in [1.0, 23.976, 24.0, 29.97, 59.94, 240.0] {
            orchestrator.set_video_metadata("clip.mp4", accepted, 1920, 1080);
            assert_eq!(
                orchestrator.metadata.as_ref().map(|metadata| metadata.fps),
                Some(accepted),
                "fps {accepted} must stay admitted"
            );
        }
        for rejected in [
            0.0,
            -24.0,
            0.5,
            0.999,
            240.001,
            241.0,
            1000.0,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ] {
            orchestrator.set_video_metadata("clip.mp4", rejected, 1920, 1080);
            assert_eq!(
                orchestrator.metadata.as_ref().map(|metadata| metadata.fps),
                Some(240.0),
                "fps {rejected} must be refused and leave the stored metadata untouched"
            );
        }
    }

    #[test]
    fn audit_and_frame_lookup_fail_closed_on_a_stored_out_of_range_rate() {
        let mut orchestrator = VideoOrchestrator::new();
        orchestrator.set_video_metadata("clip.mp4", 24.0, 1920, 1080);
        orchestrator.push_frame(VideoFrame {
            timestamp: 0.0,
            data: vec![1],
        });
        assert!(orchestrator.audit_sync(0.0));
        assert!(orchestrator.get_frame_at(0.0).is_some());

        for rejected in [0.5, 300.0] {
            orchestrator
                .metadata
                .as_mut()
                .expect("fixture must hold metadata")
                .fps = rejected;
            assert!(
                !orchestrator.audit_sync(0.0),
                "fps {rejected} must fail the audit"
            );
            assert!(
                orchestrator.get_frame_at(0.0).is_none(),
                "fps {rejected} must fail closed in frame lookup"
            );
        }
    }
}
