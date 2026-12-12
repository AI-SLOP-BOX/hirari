//! Versioned, UI-independent entry points for external Hirari clients.
//!
//! GUI, CLI, language bindings, and automation should depend on this module
//! instead of reaching into the native engine bridge directly.

use crate::production_events::{EventBatch, EventCursor, EventHub, ProductionEvent};
use crate::{bridge_error::BridgeError, HirariCore};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

pub const CORE_API_VERSION: &str = "hirari.core.v1";

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WaveContainer {
    /// RIFF/RF64 WAVE with signed 16-bit PCM samples.
    Wav,
    /// RIFF/RF64 WAVE with signed 24-bit PCM samples.
    WavPcm24,
    /// WAVE64 with IEEE float32 samples.
    Wave64,
    /// RIFF/RF64 WAVE with unclipped IEEE float32 samples.
    WavFloat32,
}

impl WaveContainer {
    /// The engine's numbering for this container, consumed by
    /// `HirariUnifiedEngine::bounce_project` as its `format` parameter
    /// (0=Pcm16, 1=Wave64, 2=Float32, 3=Pcm24). Kept public so every caller
    /// that reaches the engine — `render mix`, `render stems`, the UI's export
    /// path — maps through this one table instead of restating the numbers,
    /// which is how the two already disagreed once.
    pub fn native_format(self) -> u32 {
        match self {
            Self::Wav => 0,
            Self::Wave64 => 1,
            Self::WavFloat32 => 2,
            Self::WavPcm24 => 3,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct MixRenderRequest {
    pub project_path: PathBuf,
    pub output_path: PathBuf,
    pub container: WaveContainer,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct MixRenderResult {
    pub api_version: &'static str,
    pub project_path: PathBuf,
    pub output_path: PathBuf,
    pub container: WaveContainer,
    pub bytes_written: u64,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct LoadedMixRenderRequest {
    pub output_path: PathBuf,
    pub container: WaveContainer,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct PluginParameterValue {
    pub parameter_id: u32,
    pub value: f32,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct AudioPluginSpec {
    /// Catalog alias such as `Hirari Compressor`, `MyPlugin@clap`, or an exact
    /// catalog id. External formats use the same sandbox admission path as Hirari.
    pub alias: String,
    #[serde(default)]
    pub parameters: Vec<PluginParameterValue>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct AudioProcessRequest {
    pub input_path: PathBuf,
    pub output_path: PathBuf,
    #[serde(default)]
    pub plugins: Vec<AudioPluginSpec>,
    #[serde(default)]
    pub gain_db: f32,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AudioProcessResult {
    pub api_version: &'static str,
    pub output_path: PathBuf,
    pub track_id: u32,
    pub plugin_count: usize,
    pub bytes_written: u64,
}

/// The stable, headless Core API surface for v1 clients.
pub struct CoreApiV1 {
    core: Rc<HirariCore>,
    events: Arc<Mutex<EventHub>>,
}

impl CoreApiV1 {
    /// SDK-neutral ARA2 document lifecycle. The external provider still owns
    /// the official ARA2 ABI; this stable contract is what adapters bind to.
    pub fn ara2_bind_document_json(
        &self,
        plugin_id: &str,
        region_id: &str,
        sample_rate: f64,
        channels: u32,
        sample_count: u64,
    ) -> String {
        self.core
            .ara2_bind_document_json(plugin_id, region_id, sample_rate, channels, sample_count)
    }

    pub fn ara2_unbind_document_json(&self) -> String {
        self.core.ara2_unbind_document_json()
    }

    pub fn ara2_request_analysis_json(&self, request_json: &str) -> String {
        self.core.ara2_request_analysis_json(request_json)
    }

    pub fn ara2_set_analysis_state_json(&self, id: &str, state_json: &str) -> String {
        self.core.ara2_set_analysis_state_json(id, state_json)
    }

    pub fn ara2_set_note_segments_json(&self, segments_json: &str) -> String {
        self.core.ara2_set_note_segments_json(segments_json)
    }

    pub fn ara2_document_snapshot_json(&self) -> String {
        self.core.ara2_document_snapshot_json()
    }

    pub fn ara2_read_region_audio_json(
        &self,
        track_id: u32,
        region_id: u32,
        start_frame: u64,
        frames: u32,
        channels: u32,
    ) -> String {
        self.core
            .ara2_read_region_audio_json(track_id, region_id, start_frame, frames, channels)
    }

    pub fn ara2_publish_region_audio_window_json(
        &self,
        track_id: u32,
        plugin_index: u32,
        region_id: u32,
        start_frame: u64,
        frames: u32,
    ) -> String {
        self.core.ara2_publish_region_audio_window_json(
            track_id,
            plugin_index,
            region_id,
            start_frame,
            frames,
        )
    }

    pub fn ara2_bind_session_json(
        &self,
        track_id: u32,
        plugin_index: u32,
        region_id: u32,
    ) -> String {
        self.core
            .ara2_bind_session_json(track_id, plugin_index, region_id)
    }

    pub fn ara2_harvest_and_apply_json(
        &self,
        track_id: u32,
        plugin_index: u32,
        region_id: u32,
    ) -> String {
        self.core
            .ara2_harvest_and_apply_json(track_id, plugin_index, region_id)
    }

    pub fn ara2_store_session_archive_json(
        &self,
        track_id: u32,
        plugin_index: u32,
        region_id: u32,
    ) -> String {
        self.core
            .ara2_store_session_archive_json(track_id, plugin_index, region_id)
    }

    pub fn ara2_editor_view_state_json(&self, track_id: u32, plugin_index: u32) -> String {
        self.core
            .ara2_editor_view_state_json(track_id, plugin_index)
    }

    pub fn plugin_editor_open_slots_json(&self) -> String {
        self.core.plugin_editor_open_slots_json()
    }

    pub fn ara2_set_editor_parent_json(
        &self,
        track_id: u32,
        plugin_index: u32,
        parent_handle: u64,
    ) -> String {
        self.core
            .ara2_set_editor_parent_json(track_id, plugin_index, parent_handle)
    }

    /// Closes (detaches) the ARA editor for one slot; see the core
    /// method for the transactional semantics.
    ///
    /// Embedder obligation (round-35 P3): when the returned JSON
    /// describes a PARTIAL rollback — `HirariCore::ara2_close_partial_rollback_slot`
    /// returns `Some((track_id, plugin_index))` — the embedder MUST
    /// drop that slot from any published-parent tracking it keeps:
    /// the rolled-back stash makes the slots envelope byte-identical,
    /// so without invalidation the slot never re-pends and its editor
    /// never re-attaches in-session. The Hirari UI does this in its
    /// diagnostics publish loop; the predicate is single-sourced in
    /// the bridge so embedders cannot drift from it.
    pub fn ara2_close_editor_json(&self, track_id: u32, plugin_index: u32) -> String {
        self.core.ara2_close_editor_json(track_id, plugin_index)
    }

    pub fn ara2_set_editor_content_scale_json(
        &self,
        track_id: u32,
        plugin_index: u32,
        scale: f64,
    ) -> String {
        self.core
            .ara2_set_editor_content_scale_json(track_id, plugin_index, scale)
    }

    pub fn ara2_ack_editor_resize_json(&self, track_id: u32, plugin_index: u32) -> String {
        self.core
            .ara2_ack_editor_resize_json(track_id, plugin_index)
    }

    pub fn detect_region_tempo_json(&self, track_id: u32, region_id: u32, apply: bool) -> String {
        self.core
            .detect_region_tempo_json(track_id, region_id, apply)
    }

    pub fn video_clip_at_json(&self, seconds: f64) -> String {
        self.core.video_clip_at_json(seconds)
    }

    pub fn sync_video_preview_json(&self, seconds: f64) -> String {
        self.core.sync_video_preview_json(seconds)
    }

    pub fn add_video_region_json(
        &self,
        track_id: u32,
        path: &str,
        start_seconds: f64,
        duration_seconds: f64,
    ) -> String {
        self.core
            .add_video_region_json(track_id, path, start_seconds, duration_seconds)
    }

    pub fn ara2_unbind_session_json(
        &self,
        track_id: u32,
        plugin_index: u32,
        region_id: u32,
    ) -> String {
        self.core
            .ara2_unbind_session_json(track_id, plugin_index, region_id)
    }

    pub fn ara2_bind_region_document_json(
        &self,
        plugin_id: &str,
        track_id: u32,
        region_id: u32,
    ) -> String {
        self.core
            .ara2_bind_region_document_json(plugin_id, track_id, region_id)
    }

    pub fn ara2_publish_region_pitch_segments_json(&self, track_id: u32, region_id: u32) -> String {
        self.core
            .ara2_publish_region_pitch_segments_json(track_id, region_id)
    }

    pub fn ara2_apply_region_pitch_segments_json(&self, track_id: u32, region_id: u32) -> String {
        self.core
            .ara2_apply_region_pitch_segments_json(track_id, region_id)
    }

    /// Score a rendered UTAU/vocal take against its intended note plan.
    /// Returns per-note issues suitable for the editor's red/yellow/green UI.
    pub fn analyze_vocal_quality_json(
        targets_json: &str,
        frames_json: &str,
        sample_rate: f32,
    ) -> Result<String, BridgeError> {
        let targets: Vec<crate::vocal_quality::VocalNoteTarget> =
            serde_json::from_str(targets_json)
                .map_err(|error| BridgeError::new("invalid_vocal_targets", error.to_string()))?;
        let frames: Vec<crate::vocal_quality::VocalPitchFrame> = serde_json::from_str(frames_json)
            .map_err(|error| BridgeError::new("invalid_vocal_frames", error.to_string()))?;
        serde_json::to_string(&crate::vocal_quality::analyze_vocal_quality(
            &targets,
            &frames,
            sample_rate,
        ))
        .map_err(|error| BridgeError::new("vocal_quality_serialization_failed", error.to_string()))
    }

    pub fn waveform_integrated_lufs_json(
        left: &[f32],
        right: &[f32],
        sample_rate: f32,
        window: usize,
    ) -> String {
        let invalid_waveform = || {
            serde_json::json!({
                "ok": false,
                "code": "invalid_waveform",
                "message": "waveform must be non-empty with finite samples, a positive finite sample rate, and a non-zero window",
                "retryable": false,
            })
            .to_string()
        };
        let paired_len = left.len().min(right.len());
        if paired_len == 0
            || window == 0
            || !sample_rate.is_finite()
            || sample_rate <= 0.0
            || !left
                .iter()
                .chain(right.iter())
                .all(|sample| sample.is_finite())
        {
            return invalid_waveform();
        }
        let n = paired_len as f64;
        let sum = left
            .iter()
            .zip(right)
            .map(|(l, r)| (f64::from(*l).powi(2) + f64::from(*r).powi(2)) * 0.5)
            .sum::<f64>();
        // All-zero (silent) finite input legitimately reaches the -120.691
        // floor below; only empty/non-finite input is rejected above.
        let lufs = (10.0 * (sum / n).max(1.0e-12).log10() - 0.691) as f32;
        if !lufs.is_finite() {
            return invalid_waveform();
        }
        serde_json::json!({"ok": true, "integrated_lufs_estimate": lufs}).to_string()
    }

    pub fn new_headless() -> Result<Self, BridgeError> {
        HirariCore::new_offline()
            .map(|core| {
                let core = Rc::new(core);
                let events = core.production_event_hub();
                Self { core, events }
            })
            .map_err(|error| BridgeError::new("core_initialization_failed", error.to_string()))
    }

    /// Adapt an existing application Core without creating a second engine.
    pub fn from_shared_core(core: Rc<HirariCore>) -> Self {
        let events = core.production_event_hub();
        Self { core, events }
    }

    /// Share one event stream between multiple adapters in the same process.
    pub fn with_event_hub(core: Rc<HirariCore>, events: Arc<Mutex<EventHub>>) -> Self {
        Self { core, events }
    }

    pub fn subscribe_events(
        &self,
        cursor: EventCursor,
        limit: usize,
    ) -> Result<EventBatch, BridgeError> {
        self.events
            .lock()
            .map(|hub| hub.subscribe_from(cursor, limit))
            .map_err(|_| BridgeError::new("event_hub_unavailable", "event stream lock is poisoned"))
    }

    /// Adapters call this only after a state mutation has been accepted.
    pub fn publish_event(
        &self,
        generation: u64,
        event: ProductionEvent,
    ) -> Result<u64, BridgeError> {
        self.events
            .lock()
            .map(|mut hub| hub.publish(generation, event).sequence)
            .map_err(|_| BridgeError::new("event_hub_unavailable", "event stream lock is poisoned"))
    }

    pub fn open_project(&self, path: impl AsRef<Path>) -> Result<(), BridgeError> {
        let path = path.as_ref();
        let path_text = valid_path(path, "invalid_project_path")?;
        self.core
            .load_project_v2(path_text)
            .map_err(|error| BridgeError::new("project_load_failed", error.to_string()))
    }

    pub fn render_mix(&self, request: MixRenderRequest) -> Result<MixRenderResult, BridgeError> {
        let project_text = valid_path(&request.project_path, "invalid_project_path")?;
        let output_text = valid_path(&request.output_path, "invalid_render_path")?;
        self.core
            .load_project_v2(project_text)
            .map_err(|error| BridgeError::new("project_load_failed", error.to_string()))?;

        let diagnostic = self
            .core
            .bounce_project_diagnostic_json(output_text, request.container.native_format());
        let value: serde_json::Value = serde_json::from_str(&diagnostic).map_err(|error| {
            BridgeError::new(
                "invalid_engine_response",
                format!("native render returned invalid JSON: {error}"),
            )
        })?;
        if value.get("ok").and_then(serde_json::Value::as_bool) != Some(true) {
            let code = value
                .get("code")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("bounce_failed");
            return Err(BridgeError::new(code, "native mix render failed"));
        }
        let bytes_written = std::fs::metadata(&request.output_path)
            .map_err(|error| BridgeError::new("render_output_missing", error.to_string()))?
            .len();
        if bytes_written == 0 {
            return Err(BridgeError::new(
                "render_output_empty",
                "native mix render produced an empty file",
            ));
        }
        Ok(MixRenderResult {
            api_version: CORE_API_VERSION,
            project_path: request.project_path,
            output_path: request.output_path,
            container: request.container,
            bytes_written,
        })
    }

    /// Queue a render of the currently loaded project through the same native
    /// render graph used by synchronous CLI/API renders.
    pub fn queue_loaded_mix(&self, request: LoadedMixRenderRequest) -> Result<(), BridgeError> {
        let output_text = valid_path(&request.output_path, "invalid_render_path")?;
        if !output_text.ends_with(".wav") {
            return Err(BridgeError::new(
                "invalid_render_path",
                "audio render output must end with .wav",
            ));
        }
        self.core
            .start_render_async_to_format(output_text, request.container.native_format())
            .then_some(())
            .ok_or_else(|| {
                BridgeError::new(
                    "render_queue_rejected",
                    "engine is busy or the render could not be queued",
                )
            })
    }

    /// Adds a validated batch-delivery job to the shared Core queue.
    pub fn enqueue_export_job_json(&self, job_json: &str) -> Result<usize, BridgeError> {
        let value = require_ok(
            self.core.enqueue_export_job_json(job_json),
            "export_job_rejected",
        )?;
        value
            .get("queued")
            .and_then(serde_json::Value::as_u64)
            .map(|count| count as usize)
            .ok_or_else(|| BridgeError::new("invalid_export_response", "queued count missing"))
    }

    /// Executes the shared queue through the native bounce graph and returns
    /// the published output paths.
    pub fn execute_export_queue(
        &self,
        output_dir: impl AsRef<Path>,
    ) -> Result<Vec<PathBuf>, BridgeError> {
        let output = valid_path(output_dir.as_ref(), "invalid_export_directory")?;
        let value = require_ok(
            self.core.execute_export_queue_json(output),
            "export_queue_failed",
        )?;
        let paths = completed_export_paths(&value)?;
        Ok(paths)
    }

    /// Installs a measured HRTF pair supplied by the host's SOFA/database
    /// adapter. The core keeps only the bounded realtime kernel.
    pub fn set_hrtf_kernel(&self, track_id: u32, payload_json: &str) -> Result<usize, BridgeError> {
        let value = require_ok(
            self.core.set_hrtf_kernel_json(track_id, payload_json),
            "hrtf_kernel_rejected",
        )?;
        value
            .get("taps")
            .and_then(serde_json::Value::as_u64)
            .map(|taps| taps as usize)
            .ok_or_else(|| BridgeError::new("invalid_hrtf_response", "tap count missing"))
    }

    pub fn clear_hrtf_kernel(&self, track_id: u32) -> Result<(), BridgeError> {
        if self.core.clear_hrtf_kernel(track_id) {
            Ok(())
        } else {
            Err(BridgeError::new(
                "hrtf_kernel_clear_rejected",
                "track or HRTF kernel not available",
            ))
        }
    }

    /// Build a temporary graph from an audio file, process it, and render it.
    /// This API has no dependency on Hirari's project document or GUI concepts.
    ///
    /// The temporary graph is built and bounced on a scratch offline core
    /// created for this call alone; `self.core` is never read or mutated, so
    /// an embedder sharing a core via `from_shared_core` keeps its loaded
    /// project intact whether processing succeeds or fails. Pure request
    /// validation (paths, gain, plugin aliases and parameters) runs before
    /// any core is constructed, so invalid requests fail without doing work.
    pub fn process_audio(
        &self,
        request: AudioProcessRequest,
    ) -> Result<AudioProcessResult, BridgeError> {
        let input_text = valid_path(&request.input_path, "invalid_audio_input_path")?;
        let output_text = valid_path(&request.output_path, "invalid_render_path")?;
        if !request.input_path.is_file() {
            return Err(BridgeError::new(
                "audio_input_not_found",
                "input must be a readable audio file",
            ));
        }
        if !output_text.ends_with(".wav") {
            return Err(BridgeError::new(
                "invalid_render_path",
                "processed output must end with .wav",
            ));
        }
        if !request.gain_db.is_finite() || !(-96.0..=24.0).contains(&request.gain_db) {
            return Err(BridgeError::new(
                "invalid_gain",
                "gain_db must be finite and within -96..=24 dB",
            ));
        }
        // The native volume accepts a linear gain of at most 2.0, so a
        // request above ~+6.02 dB must be rejected here rather than silently
        // clamped to that ceiling while reporting success.
        let linear_gain = 10.0_f32.powf(request.gain_db / 20.0);
        if !linear_gain.is_finite() || !(0.0..=2.0).contains(&linear_gain) {
            return Err(BridgeError::new(
                "invalid_gain",
                "gain_db linear gain must be within 0..=2.0 (approximately -96..=6.02 dB)",
            ));
        }
        if request.plugins.len() > 64 {
            return Err(BridgeError::new(
                "plugin_chain_too_large",
                "a processing chain may contain at most 64 plugins",
            ));
        }
        // Pure validation of every plugin spec happens before any core is
        // constructed, so a malformed chain fails without touching shared
        // state or paying for a scratch engine.
        for plugin in &request.plugins {
            if plugin.alias.trim().is_empty() || plugin.alias.len() > 512 {
                return Err(BridgeError::new(
                    "invalid_plugin_alias",
                    "plugin alias must be 1..=512 characters",
                ));
            }
            for parameter in &plugin.parameters {
                if !parameter.value.is_finite() || !(0.0..=1.0).contains(&parameter.value) {
                    return Err(BridgeError::new(
                        "invalid_plugin_parameter",
                        "plugin parameter values must be normalized to 0..=1",
                    ));
                }
            }
        }

        // The entire build and bounce runs on a per-call scratch offline
        // core. The shared core (possibly embedder-owned via
        // `from_shared_core`) is never mutated, so its project survives
        // both successful processing and every failure below.
        let scratch = HirariCore::new_offline()
            .map_err(|error| BridgeError::new("core_initialization_failed", error.to_string()))?;
        scratch.new_project();
        let track_id = scratch.add_track(0);
        if track_id == 0 {
            return Err(BridgeError::new(
                "track_create_failed",
                "native graph rejected the audio node",
            ));
        }
        require_ok(
            scratch.add_region_diagnostic_json(track_id, input_text, 0.0),
            "audio_input_rejected",
        )?;

        require_ok(
            scratch.set_volume_diagnostic_json(track_id, linear_gain),
            "gain_rejected",
        )?;

        for (plugin_index, plugin) in request.plugins.iter().enumerate() {
            require_nested_ok(
                scratch.add_named_sandboxed_plugin_diagnostic_json(track_id, &plugin.alias),
                "plugin_insert_rejected",
            )?;
            for parameter in &plugin.parameters {
                require_ok(
                    scratch.set_plugin_parameter_diagnostic_json(
                        track_id,
                        plugin_index as u32,
                        parameter.parameter_id,
                        parameter.value,
                    ),
                    "plugin_parameter_rejected",
                )?;
            }
        }

        require_ok(
            scratch.bounce_project_diagnostic_json(output_text, 0),
            "audio_process_failed",
        )?;
        let bytes_written = validated_output_bytes(&request.output_path)?;
        Ok(AudioProcessResult {
            api_version: CORE_API_VERSION,
            output_path: request.output_path,
            track_id,
            plugin_count: request.plugins.len(),
            bytes_written,
        })
    }

    pub fn core(&self) -> &HirariCore {
        &self.core
    }

    /// Returns the versioned capability contract for alternate UIs and AI
    /// clients. Consumers can gate controls without probing private structs.
    pub fn engine_capabilities_json(&self) -> String {
        self.core.engine_capabilities_json()
    }
}

fn valid_path<'a>(path: &'a Path, code: &str) -> Result<&'a str, BridgeError> {
    let text = path
        .to_str()
        .ok_or_else(|| BridgeError::new(code, "path must be valid UTF-8"))?;
    if text.trim().is_empty() || text.len() > 4096 {
        return Err(BridgeError::new(code, "path must be 1..=4096 characters"));
    }
    Ok(text)
}

fn completed_export_paths(value: &serde_json::Value) -> Result<Vec<PathBuf>, BridgeError> {
    let completed = value
        .get("completed")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| BridgeError::new("invalid_export_response", "completed outputs missing"))?;
    completed
        .iter()
        .map(|entry| {
            entry.as_str().map(PathBuf::from).ok_or_else(|| {
                BridgeError::new(
                    "invalid_export_response",
                    "completed outputs must be strings",
                )
            })
        })
        .collect()
}

fn validated_output_bytes(path: &Path) -> Result<u64, BridgeError> {
    let bytes_written = std::fs::metadata(path)
        .map_err(|error| BridgeError::new("render_output_missing", error.to_string()))?
        .len();
    if bytes_written == 0 {
        return Err(BridgeError::new(
            "render_output_empty",
            "processed audio render produced an empty file",
        ));
    }
    Ok(bytes_written)
}

fn require_ok(raw: String, fallback_code: &str) -> Result<serde_json::Value, BridgeError> {
    let value: serde_json::Value = serde_json::from_str(&raw).map_err(|error| {
        BridgeError::new(
            "invalid_engine_response",
            format!("native engine returned invalid JSON: {error}"),
        )
    })?;
    if value.get("ok").and_then(serde_json::Value::as_bool) == Some(true) {
        return Ok(value);
    }
    Err(diagnostic_error(&value, fallback_code))
}

fn require_nested_ok(raw: String, fallback_code: &str) -> Result<serde_json::Value, BridgeError> {
    let value: serde_json::Value = serde_json::from_str(&raw).map_err(|error| {
        BridgeError::new(
            "invalid_engine_response",
            format!("native engine returned invalid JSON: {error}"),
        )
    })?;
    let result = value.get("result").unwrap_or(&value);
    // An explicit outer `ok:false` hard-fails even when the nested
    // result claims success: the envelope as a whole rejected the call.
    if value.get("ok").and_then(serde_json::Value::as_bool) == Some(false) {
        let source = if value
            .get("code")
            .and_then(serde_json::Value::as_str)
            .is_some()
        {
            &value
        } else {
            result
        };
        return Err(diagnostic_error(source, fallback_code));
    }
    if result.get("ok").and_then(serde_json::Value::as_bool) == Some(true) {
        return Ok(value);
    }
    Err(diagnostic_error(result, fallback_code))
}

fn diagnostic_error(value: &serde_json::Value, fallback_code: &str) -> BridgeError {
    BridgeError::new(
        value
            .get("code")
            .and_then(serde_json::Value::as_str)
            .unwrap_or(fallback_code),
        value
            .get("message")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("native engine rejected the operation"),
    )
    .retryable(
        value
            .get("retryable")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
    )
}

#[cfg(test)]
#[path = "stable_api_tests.rs"]
mod stable_api_tests;
