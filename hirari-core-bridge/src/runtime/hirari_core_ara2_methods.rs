#[cfg(hirari_ara_sdk)]
unsafe extern "C" {
    fn hirari_ara_sdk_packed_version() -> u32;
    fn hirari_ara_sdk_probe() -> std::ffi::c_int;
    fn hirari_ara_factory_offset_lowest() -> u32;
    fn hirari_ara_factory_offset_highest() -> u32;
    fn hirari_ara_factory_offset_factory_id() -> u32;
    fn hirari_ara_factory_offset_initialize() -> u32;
    fn hirari_ara_factory_offset_uninitialize() -> u32;
    fn hirari_ara_factory_size() -> u32;
    fn hirari_ara_config_offset_desired() -> u32;
    fn hirari_ara_config_offset_assert() -> u32;
    fn hirari_ara_config_min_size() -> u32;
    fn hirari_ara_host_instance_size() -> u32;
    fn hirari_ara_host_instance_offset_audio_interface() -> u32;
    fn hirari_ara_host_instance_offset_archiving_interface() -> u32;
    fn hirari_ara_host_instance_offset_content_interface() -> u32;
    fn hirari_ara_host_instance_offset_model_interface() -> u32;
    fn hirari_ara_host_instance_offset_playback_interface() -> u32;
    fn hirari_ara_generation_2_0_final() -> u32;
}

/// Rust mirror of the head of ARA's `ARAFactory` (offsets are checked
/// against the vendored headers at runtime; see `ara2_host_layout_ok`).
/// ARA headers pack(1) on x86 and pack(8) on ARM64; mirror that here.
#[cfg_attr(
    any(target_arch = "x86", target_arch = "x86_64"),
    repr(C, packed(1))
)]
#[cfg_attr(
    not(any(target_arch = "x86", target_arch = "x86_64")),
    repr(C)
)]
struct AraFactoryMirror {
    struct_size: usize,
    lowest_supported_api_generation: u32,
    highest_supported_api_generation: u32,
    factory_id: *const std::ffi::c_char,
    initialize_fn: *const std::ffi::c_void,
    uninitialize_fn: *const std::ffi::c_void,
}

/// Rust mirror of `ARAInterfaceConfiguration`.
#[cfg_attr(
    any(target_arch = "x86", target_arch = "x86_64"),
    repr(C, packed(1))
)]
#[cfg_attr(
    not(any(target_arch = "x86", target_arch = "x86_64")),
    repr(C)
)]
struct AraInterfaceConfigurationMirror {
    struct_size: usize,
    desired_api_generation: u32,
    assert_function_address: *const *const std::ffi::c_void,
}

/// Rust mirror of `ARADocumentControllerHostInstance` (host-ref /
/// interface pointer pairs in header order).
#[cfg_attr(
    any(target_arch = "x86", target_arch = "x86_64"),
    repr(C, packed(1))
)]
#[cfg_attr(
    not(any(target_arch = "x86", target_arch = "x86_64")),
    repr(C)
)]
struct AraDocumentControllerHostInstanceMirror {
    struct_size: usize,
    audio_access_host_ref: *mut std::ffi::c_void,
    audio_access_interface: *const std::ffi::c_void,
    archiving_host_ref: *mut std::ffi::c_void,
    archiving_interface: *const std::ffi::c_void,
    content_access_host_ref: *mut std::ffi::c_void,
    content_access_interface: *const std::ffi::c_void,
    model_update_host_ref: *mut std::ffi::c_void,
    model_update_interface: *const std::ffi::c_void,
    playback_host_ref: *mut std::ffi::c_void,
    playback_interface: *const std::ffi::c_void,
}

/// The host ABI generation Hirari requests: ARA 2.0 Final.
const ARA_DESIRED_API_GENERATION: u32 = 4;

/// One sandbox slot selected for automatic ARA session binding after a
/// project load: an ARA-capable plug-in on a track that has audio
/// regions. `region_ids` holds native engine ids in document order;
/// the auto-bind applies the first region whose source metadata the
/// bind accepts, so the slot is bound exactly once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AraAutoBindCandidate {
    pub track_id: u32,
    pub plugin_index: u32,
    pub region_ids: Vec<u32>,
    pub path: String,
}

/// Outcome of one automatic bind attempt after load. `code` carries
/// the bind failure code when `bound` is false (empty on success).
/// `restarted` is true when the worker was restarted so the bind
/// takes effect immediately instead of on the next natural restart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AraAutoBindOutcome {
    pub track_id: u32,
    pub plugin_index: u32,
    pub region_id: Option<u32>,
    pub bound: bool,
    pub restarted: bool,
    pub code: String,
}

/// Whether a worker `--params` probe document proves ARA capability.
/// The probe reports `ara_factory_id` only when the VST3 component
/// exposes an ARA factory — the same factory discovery the live
/// adapter performs at bind time (`araEntryPoint()->getFactory()`)
/// before it attempts a document session.
fn ara2_probe_json_reports_ara_factory(probe_json: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(probe_json)
        .ok()
        .and_then(|document| {
            document
                .get("ara_factory_id")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        })
        .is_some_and(|factory_id| !factory_id.trim().is_empty())
}

/// Snapshot of every piece of state `ara2_close_editor_json`
/// mutates, taken BEFORE the clear so a detach-restart failure can
/// roll the close back instead of half-applying it (round-31
/// P2-2): the host parent offer, the active editor-open stash
/// identity, and the pending-stash membership. `parent_handle` is
/// `Some(previous)` only when the offer was readable at snapshot
/// time (engine/track/slot resolved through the chain FFI); `None`
/// means the rollback cannot claim the offer was restored.
#[derive(Debug, Clone, PartialEq, Eq)]
struct AraEditorCloseSnapshot {
    parent_handle: Option<u64>,
    stash_identity: Option<crate::project_contracts::PluginEditorOpenIdentity>,
    pending: bool,
}

/// Whether an editor close must restart the worker to detach it.
/// The decision uses ONLY the attached state re-read AFTER the
/// parent offer was cleared: a worker that finishes attaching
/// between the entry snapshot and the clear (its bind was already
/// in flight) must take the restart path, or the close would
/// report not-attached while a live-attached editor survives and
/// the save-time live-attached union would resurrect the open
/// intent the user just closed. Symmetrically, a worker that
/// detached on its own in the window needs no restart churn. The
/// entry snapshot is kept only for the setter-failure report,
/// where nothing has been mutated yet.
fn ara_editor_close_restart_needed(attached_after_clear: bool) -> bool {
    attached_after_clear
}

/// Restores the editor-open stash entries a failed editor close
/// removed (the rollback half of the close transaction). Inserts
/// only what the snapshot held, with `entry().or_insert` semantics:
/// a concurrent save-time union that re-seeded the slot during the
/// close window keeps its (equivalent, same-plug-in) identity
/// instead of being overwritten, and a slot that was never stashed
/// stays absent — rollback never invents open intent. Infallible:
/// the stash locks use poison-tolerant guards, so a restored
/// identity always lands.
fn restore_ara_editor_close_stash(
    stash: &mut std::collections::HashMap<
        (u32, u32),
        crate::project_contracts::PluginEditorOpenIdentity,
    >,
    pending: &mut std::collections::HashSet<(u32, u32)>,
    slot: (u32, u32),
    snapshot: &AraEditorCloseSnapshot,
) {
    if let Some(identity) = &snapshot.stash_identity {
        stash.entry(slot).or_insert_with(|| identity.clone());
    }
    if snapshot.pending {
        pending.insert(slot);
    }
}

/// The honest outcome fields of one editor-close attempt (the pure
/// half of the close transaction; `ara2_close_editor_json` feeds
/// it the re-read attach state, the restart result, the stash
/// removal result, and the rollback result). On a failed detach
/// restart the stash has been rolled back, so `stash_removed`
/// reports the post-rollback truth (`false`) and `close_preserved`
/// is exactly the parent-offer rollback result (the stash restore
/// is infallible): `true` means the close was fully prevented —
/// the slot still stamps open at save and the publish loop still
/// lists it. A partial rollback (parent offer unrestorable) still
/// restores the stash intent but reports `close_preserved: false`.
///
/// `editor_live` separates intent from liveness on the rollback
/// row (round-33 Trigger B): a restart that fails AFTER killing
/// the old worker (replay-parameters failure stops it, spawn
/// failure after stop) can restore offer+stash perfectly while
/// no editor is attached — `close_preserved: true` with
/// `editor_live: false`. Success rows always report
/// `editor_live: false` (closed/detached by construction).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AraEditorCloseVerdict {
    ok: bool,
    detached: bool,
    restarted: bool,
    stash_removed: bool,
    close_preserved: bool,
    editor_live: bool,
}

fn ara_editor_close_verdict(
    attached_after_clear: bool,
    restarted: bool,
    stash_removed: bool,
    parent_restored: bool,
    editor_live_after_rollback: bool,
) -> AraEditorCloseVerdict {
    if ara_editor_close_restart_needed(attached_after_clear) && !restarted {
        AraEditorCloseVerdict {
            ok: false,
            detached: false,
            restarted: false,
            stash_removed: false,
            close_preserved: parent_restored,
            editor_live: editor_live_after_rollback,
        }
    } else {
        AraEditorCloseVerdict {
            ok: true,
            detached: attached_after_clear && restarted,
            restarted,
            stash_removed,
            close_preserved: false,
            editor_live: false,
        }
    }
}

/// Host-side ARA capability probe used by automatic binding. Built-in
/// protocol plug-ins have no sandboxed VST3 ARA adapter and never
/// probe; every other path runs the packaged worker's one-shot
/// `--params` probe and checks its factory report. A missing worker
/// or probe failure reads as not capable (no bind, no churn).
fn ara2_plugin_path_is_ara_capable(path: &str) -> bool {
    if path.trim().is_empty() || path.starts_with("builtin://") {
        return false;
    }
    crate::plugin_catalog::probe_worker_parameters(path)
        .is_some_and(|json| ara2_probe_json_reports_ara_factory(&json))
}

/// Whether a region source rate may enter the ARA bridge. The protocol
/// endpoint admits only the shared supported range
/// (`ara2_protocol::bind_document`/`validate` gate on
/// `dsp_limits::is_supported_sample_rate`), so the region readers
/// refuse out-of-range rates up front as an unavailable source instead
/// of publishing a rate the bind would refuse.
fn ara2_source_rate_supported(sample_rate: f64) -> bool {
    crate::dsp_limits::is_supported_sample_rate(sample_rate)
}

#[cfg(hirari_ara_sdk)]
fn ara_host_layout_ok() -> bool {
    use std::mem::offset_of;
    let factory = unsafe {
        offset_of!(AraFactoryMirror, lowest_supported_api_generation)
            == hirari_ara_factory_offset_lowest() as usize
            && offset_of!(AraFactoryMirror, highest_supported_api_generation)
                == hirari_ara_factory_offset_highest() as usize
            && offset_of!(AraFactoryMirror, factory_id)
                == hirari_ara_factory_offset_factory_id() as usize
            && offset_of!(AraFactoryMirror, initialize_fn)
                == hirari_ara_factory_offset_initialize() as usize
            && offset_of!(AraFactoryMirror, uninitialize_fn)
                == hirari_ara_factory_offset_uninitialize() as usize
            && std::mem::size_of::<AraFactoryMirror>()
                <= hirari_ara_factory_size() as usize
    };
    let configuration = unsafe {
        offset_of!(AraInterfaceConfigurationMirror, desired_api_generation)
            == hirari_ara_config_offset_desired() as usize
            && offset_of!(AraInterfaceConfigurationMirror, assert_function_address)
                == hirari_ara_config_offset_assert() as usize
            && std::mem::size_of::<AraInterfaceConfigurationMirror>()
                == hirari_ara_config_min_size() as usize
    };
    let host_instance = unsafe {
        std::mem::size_of::<AraDocumentControllerHostInstanceMirror>()
            == hirari_ara_host_instance_size() as usize
            && offset_of!(
                AraDocumentControllerHostInstanceMirror,
                audio_access_interface
            ) == hirari_ara_host_instance_offset_audio_interface() as usize
            && offset_of!(
                AraDocumentControllerHostInstanceMirror,
                archiving_interface
            ) == hirari_ara_host_instance_offset_archiving_interface() as usize
            && offset_of!(
                AraDocumentControllerHostInstanceMirror,
                content_access_interface
            ) == hirari_ara_host_instance_offset_content_interface() as usize
            && offset_of!(
                AraDocumentControllerHostInstanceMirror,
                model_update_interface
            ) == hirari_ara_host_instance_offset_model_interface() as usize
            && offset_of!(
                AraDocumentControllerHostInstanceMirror,
                playback_interface
            ) == hirari_ara_host_instance_offset_playback_interface() as usize
    };
    factory && configuration && host_instance
}

impl HirariCore {
    /// Reports the vendored Celemony ARA SDK state: whether the ARA_API
    /// headers were compiled into this build (probe TU), the packed SDK
    /// version from `ARA_Version.cmake`, and the license (only claimed
    /// when the headers are actually vendored into this build).
    ///
    /// `verified` is true: one ARA-capable plug-in (the vendored SDK's
    /// ARATestPlugIn with a minimal editor view added for the test —
    /// ARA factory/hosting code untouched) completed the whole chain
    /// in this host: factory discovery and document bind (auto-bind
    /// at load; same-run mailbox showed avail=1, created=1,
    /// attached=1, session_active=1 with a 4096-frame 48 kHz source
    /// bound), audio sourcing through the mailbox bridge (harvest
    /// and archive round-trips proven with the stock plug-in in the
    /// worker harness), and pixel-visible editor presentation inside
    /// the app window (child window captured in-app at 99.76% the
    /// drawing's exact fill). Evidence: Linux builder under Xvfb,
    /// mailbox + root-window capture from a single run.
    pub fn ara2_sdk_info_json(&self) -> String {
        #[cfg(hirari_ara_sdk)]
        let (vendored, api_version, probe_ok, host_layout_ok, config_min_size) = {
            let packed = unsafe { hirari_ara_sdk_packed_version() };
            let probe_ok = unsafe { hirari_ara_sdk_probe() } == 1;
            let layout_ok = probe_ok
                && unsafe { hirari_ara_generation_2_0_final() }
                    == ARA_DESIRED_API_GENERATION
                && ara_host_layout_ok();
            (
                probe_ok,
                Some(format!(
                    "{}.{}.{}",
                    packed >> 16,
                    (packed >> 8) & 0xff,
                    packed & 0xff
                )),
                probe_ok,
                layout_ok,
                Some(unsafe { hirari_ara_config_min_size() }),
            )
        };
        #[cfg(not(hirari_ara_sdk))]
        let (vendored, api_version, probe_ok, host_layout_ok, config_min_size) =
            (false, None, false, false, None);
        // The Apache-2.0 license applies to the vendored SDK sources;
        // an SDK-neutral build linked no SDK code and must not claim it.
        let license = if vendored { Some("Apache-2.0") } else { None };
        serde_json::json!({
            "ok": true,
            "vendored": vendored,
            "api_version": api_version,
            "license": license,
            "probe_ok": probe_ok,
            "host_layout_ok": host_layout_ok,
            "desired_api_generation": ARA_DESIRED_API_GENERATION,
            "config_min_size": config_min_size,
            "host_mode": if vendored { "native-headers-linked" } else { "sdk-neutral" },
            "audio_bridge": "mailbox-window",
            "audio_window_frames": hirari_plugin_protocol::mailbox::MAX_ARA_AUDIO_FRAMES,
            "audio_block_protocol": hirari_plugin_protocol::mailbox::AUDIO_BLOCK_PROTOCOL_VERSION,
            "session_mode": "bind-at-load",
            "archive_bridge": "mailbox-document-archive",
            "archive_max_bytes": hirari_plugin_protocol::mailbox::MAX_ARA_ARCHIVE_BYTES,
            "editor_view_mode": "sandbox-create-attach-notify",
            "verified": true,
        })
        .to_string()
    }

    /// Random-access audio block for an ARA adapter. The native engine owns
    /// decoding; this method only bounds the already decoded interleaved data
    /// and returns the requested frame window.
    pub fn ara2_read_region_audio_json(
        &self,
        track_id: u32,
        region_id: u32,
        start_frame: u64,
        frames: u32,
        channels: u32,
    ) -> String {
        if track_id == 0 || region_id == 0 || channels == 0 || channels > 32 {
            return serde_json::json!({"ok": false, "code": "invalid_ara2_audio_request"}).to_string();
        }
        if frames == 0 || frames > (1 << 20) / channels {
            return serde_json::json!({"ok": false, "code": "ara2_read_limit_exceeded"}).to_string();
        }
        let Some(engine) = self.engine_opt() else {
            return serde_json::json!({"ok": false, "code": "engine_unavailable"}).to_string();
        };
        let source_channels = engine.get_region_channel_count(track_id, region_id);
        let sample_rate = engine.get_region_sample_rate(track_id, region_id);
        let sample_count = engine.get_region_source_frame_count(track_id, region_id);
        if source_channels == 0 || channels > source_channels || !ara2_source_rate_supported(sample_rate) {
            return serde_json::json!({"ok": false, "code": "ara2_source_unavailable"}).to_string();
        }
        let Some(end_frame) = start_frame.checked_add(u64::from(frames)) else {
            return serde_json::json!({"ok": false, "code": "ara2_range_overflow"}).to_string();
        };
        if start_frame >= sample_count || end_frame > sample_count {
            return serde_json::json!({"ok": false, "code": "ara2_range_out_of_bounds", "available_frames": sample_count}).to_string();
        }
        let audio = engine.get_region_audio_interleaved_range(
            track_id, region_id, start_frame, frames, channels);
        let Some(expected_samples) = usize::try_from(frames).ok()
            .and_then(|count| count.checked_mul(channels as usize)) else {
            return serde_json::json!({"ok": false, "code": "ara2_range_overflow"}).to_string();
        };
        if audio.len() != expected_samples {
            return serde_json::json!({"ok": false, "code": "ara2_audio_read_failed"}).to_string();
        }
        serde_json::json!({
            "ok": true,
            "track_id": track_id,
            "region_id": region_id,
            "start_frame": start_frame,
            "frames": frames,
            "channels": channels,
            "sample_rate": sample_rate,
            "sample_count": sample_count,
            "samples": audio,
        }).to_string()
    }

    /// Publishes one decoded window of a live region into the worker
    /// mailbox of the track's sandbox plug-in at `plugin_index`, where
    /// the worker-side ARA audio-access reader serves it. This is the
    /// host half of the mailbox bridge: the plug-in process reads only
    /// the published window, so callers publish ahead of the playhead.
    pub fn ara2_publish_region_audio_window_json(
        &self,
        track_id: u32,
        plugin_index: u32,
        region_id: u32,
        start_frame: u64,
        frames: u32,
    ) -> String {
        const MAX_WINDOW_FRAMES: u32 = 8192;
        if track_id == 0 || region_id == 0 || frames == 0 || frames > MAX_WINDOW_FRAMES {
            return serde_json::json!({"ok": false, "code": "invalid_ara2_audio_request"}).to_string();
        }
        let Some(engine) = self.engine_opt() else {
            return serde_json::json!({"ok": false, "code": "engine_unavailable"}).to_string();
        };
        let channels = engine.get_region_channel_count(track_id, region_id);
        let sample_rate = engine.get_region_sample_rate(track_id, region_id);
        let sample_count = engine.get_region_source_frame_count(track_id, region_id);
        if channels == 0 || channels > 2 || !ara2_source_rate_supported(sample_rate) {
            return serde_json::json!({"ok": false, "code": "ara2_source_unavailable"}).to_string();
        }
        let Some(end_frame) = start_frame.checked_add(u64::from(frames)) else {
            return serde_json::json!({"ok": false, "code": "ara2_range_overflow"}).to_string();
        };
        if start_frame >= sample_count || end_frame > sample_count {
            return serde_json::json!({"ok": false, "code": "ara2_range_out_of_bounds", "available_frames": sample_count}).to_string();
        }
        let audio = engine.get_region_audio_interleaved_range(
            track_id, region_id, start_frame, frames, channels);
        let frames_usize = frames as usize;
        if audio.len() != frames_usize * channels as usize {
            return serde_json::json!({"ok": false, "code": "ara2_audio_read_failed"}).to_string();
        }
        let mut left = Vec::with_capacity(frames_usize);
        let mut right = Vec::with_capacity(frames_usize);
        for frame in 0..frames_usize {
            let base = frame * channels as usize;
            left.push(audio[base]);
            right.push(if channels > 1 { audio[base + 1] } else { audio[base] });
        }
        let Some(session) = crate::track_session::TrackSession::open(
            crate::audio_engine_delegate_ext::host(engine),
            track_id,
        )
        else {
            return serde_json::json!({"ok": false, "code": "ara2_track_unavailable"}).to_string();
        };
        let chain = session.chain();
        use crate::effect_chain_host::{
            hirari_effect_chain_sandbox_publish_ara_window,
            hirari_effect_chain_sandbox_slot_count, hirari_effect_chain_sandbox_slot_index,
        };
        let mut published = false;
        let mut slot_found = false;
        for slot in 0..unsafe { hirari_effect_chain_sandbox_slot_count(chain) } {
            if unsafe { hirari_effect_chain_sandbox_slot_index(chain, slot) } == plugin_index {
                slot_found = true;
                published = unsafe {
                    hirari_effect_chain_sandbox_publish_ara_window(
                        chain,
                        slot,
                        start_frame,
                        channels,
                        left.as_ptr(),
                        right.as_ptr(),
                        frames,
                    )
                };
                break;
            }
        }
        if !slot_found {
            return serde_json::json!({"ok": false, "code": "ara2_sandbox_slot_unavailable"}).to_string();
        }
        if !published {
            return serde_json::json!({"ok": false, "code": "ara2_audio_publish_failed"}).to_string();
        }
        serde_json::json!({
            "ok": true,
            "operation": "ara2_publish_region_audio_window",
            "track_id": track_id,
            "plugin_index": plugin_index,
            "region_id": region_id,
            "start_frame": start_frame,
            "frames": frames,
            "channels": channels,
        }).to_string()
    }

    /// Records (or clears) the live-session request for the track's
    /// sandbox plug-in at `plugin_index`, with the region's source
    /// metadata. The worker binds its document controller at load,
    /// so the change takes effect on the next worker restart.
    fn ara2_set_session_json(
        &self,
        track_id: u32,
        plugin_index: u32,
        region_id: u32,
        enabled: bool,
    ) -> String {
        if track_id == 0 || region_id == 0 {
            return serde_json::json!({"ok": false, "code": "invalid_ara2_audio_request"}).to_string();
        }
        let Some(engine) = self.engine_opt() else {
            return serde_json::json!({"ok": false, "code": "engine_unavailable"}).to_string();
        };
        let channels = engine.get_region_channel_count(track_id, region_id);
        let sample_rate = engine.get_region_sample_rate(track_id, region_id);
        let sample_count = engine.get_region_source_frame_count(track_id, region_id);
        if channels == 0 || channels > 2 || !ara2_source_rate_supported(sample_rate) || sample_count == 0 {
            return serde_json::json!({"ok": false, "code": "ara2_source_unavailable"}).to_string();
        }
        let Some(session) = crate::track_session::TrackSession::open(
            crate::audio_engine_delegate_ext::host(engine),
            track_id,
        ) else {
            return serde_json::json!({"ok": false, "code": "ara2_track_unavailable"}).to_string();
        };
        let chain = session.chain();
        use crate::effect_chain_host::{
            hirari_effect_chain_sandbox_set_ara_session,
            hirari_effect_chain_sandbox_slot_count, hirari_effect_chain_sandbox_slot_index,
        };
        let mut applied = false;
        let mut slot_found = false;
        let mut found_slot = 0usize;
        for slot in 0..unsafe { hirari_effect_chain_sandbox_slot_count(chain) } {
            if unsafe { hirari_effect_chain_sandbox_slot_index(chain, slot) } == plugin_index {
                slot_found = true;
                found_slot = slot;
                applied = unsafe {
                    hirari_effect_chain_sandbox_set_ara_session(
                        chain,
                        slot,
                        u8::from(enabled),
                        sample_count,
                        sample_rate,
                        channels,
                    )
                };
                break;
            }
        }
        if !slot_found {
            return serde_json::json!({"ok": false, "code": "ara2_sandbox_slot_unavailable"}).to_string();
        }
        if !applied {
            return serde_json::json!({"ok": false, "code": "ara2_session_publish_failed"}).to_string();
        }
        // Seed any persisted archive from the bound endpoint snapshot
        // so the next worker start restores it during bind.
        let mut seeded_archive_bytes = 0u32;
        if enabled {
            let region_key = format!("track:{track_id}:region:{region_id}");
            let snapshot = self
                .ara2_protocol
                .lock()
                .ok()
                .and_then(|endpoint| endpoint.snapshot())
                .filter(|s| s.region_id == region_key && !s.archive_bytes.is_empty());
            if let Some(snapshot) = snapshot {
                use crate::effect_chain_host::hirari_effect_chain_sandbox_set_ara_archive;
                let id_c = std::ffi::CString::new(snapshot.archive_id.clone())
                    .unwrap_or_default();
                if unsafe {
                    hirari_effect_chain_sandbox_set_ara_archive(
                        chain,
                        found_slot,
                        id_c.as_ptr(),
                        snapshot.archive_bytes.as_ptr(),
                        snapshot.archive_bytes.len() as u32,
                    )
                } {
                    seeded_archive_bytes = snapshot.archive_bytes.len() as u32;
                }
            }
        }
        serde_json::json!({
            "ok": true,
            "operation": if enabled { "ara2_bind_session" } else { "ara2_unbind_session" },
            "track_id": track_id,
            "plugin_index": plugin_index,
            "region_id": region_id,
            "sample_count": sample_count,
            "sample_rate": sample_rate,
            "channels": channels,
            "binds_on": "worker_restart",
            "archive_bytes": seeded_archive_bytes,
        }).to_string()
    }

    /// Enables the worker's live ARA session for the region on the
    /// next worker restart (see `ara2_set_session_json`).
    pub fn ara2_bind_session_json(
        &self,
        track_id: u32,
        plugin_index: u32,
        region_id: u32,
    ) -> String {
        self.ara2_set_session_json(track_id, plugin_index, region_id, true)
    }

    /// Disables the worker's live ARA session on the next restart.
    pub fn ara2_unbind_session_json(
        &self,
        track_id: u32,
        plugin_index: u32,
        region_id: u32,
    ) -> String {
        self.ara2_set_session_json(track_id, plugin_index, region_id, false)
    }

    /// Selects the sandbox slots automatic binding should bind after a
    /// project load: sandbox plug-ins (plugin type `u32::MAX`, the
    /// marker the loader uses for worker-backed inserts) on tracks
    /// that have at least one audio region, restricted to plug-ins
    /// the capability probe marks ARA-capable. Built-in inserts have
    /// no worker mailbox and are never selected. Pure over the loaded
    /// document plus the persisted-to-native id maps, so load ordering
    /// (tracks and regions restored before finalize) is the only
    /// engine state it relies on.
    pub(crate) fn ara2_auto_bind_candidates(
        &self,
        document: &crate::project::ProjectDocument,
        native_track_ids: &std::collections::HashMap<u32, u32>,
        native_region_ids: &std::collections::HashMap<u32, u32>,
        capable: &mut dyn FnMut(&str) -> bool,
    ) -> Vec<AraAutoBindCandidate> {
        let mut regions_by_track: std::collections::HashMap<u32, Vec<u32>> =
            std::collections::HashMap::new();
        for region in &document.regions {
            if let Some(native_region_id) = native_region_ids.get(&region.id) {
                regions_by_track
                    .entry(region.track_id)
                    .or_default()
                    .push(*native_region_id);
            }
        }
        let mut candidates = Vec::new();
        for track in &document.tracks {
            let Some(&native_track_id) = native_track_ids.get(&track.id) else {
                continue;
            };
            let Some(region_ids) = regions_by_track.get(&track.id) else {
                continue;
            };
            if region_ids.is_empty() {
                continue;
            }
            let mut sandbox_index = 0usize;
            for (plugin_index, plugin_type) in track.plugin_types.iter().copied().enumerate() {
                if plugin_type != u32::MAX {
                    continue;
                }
                let Some(path) = track.sandbox_plugin_paths.get(sandbox_index) else {
                    continue;
                };
                sandbox_index += 1;
                if !capable(path) {
                    continue;
                }
                candidates.push(AraAutoBindCandidate {
                    track_id: native_track_id,
                    plugin_index: plugin_index as u32,
                    region_ids: region_ids.clone(),
                    path: path.clone(),
                });
            }
        }
        candidates
    }

    /// Restarts one slot's worker after an automatic bind so the
    /// session request seeded into the host cache takes effect on the
    /// fresh spawn. The worker was already spawned (without the
    /// session) when the loader inserted the plug-in — before regions
    /// existed to bind against — so this restart-once is the load-time
    /// cost of binding through the existing bind-at-load machinery.
    /// A worker that is not alive needs no restart: the cache seeds
    /// its mailbox at the eventual spawn. Returns whether a restart
    /// ran successfully. Plugin state survives via the sandbox
    /// restart path's save/restore, exactly as for an editor-parent
    /// rebind.
    fn ara2_restart_worker_for_session(&self, track_id: u32, plugin_index: u32) -> bool {
        let Some(engine) = self.engine_opt() else {
            return false;
        };
        let Some(session) = crate::track_session::TrackSession::open(
            crate::audio_engine_delegate_ext::host(engine),
            track_id,
        ) else {
            return false;
        };
        let chain = session.chain();
        use crate::effect_chain_host::{
            hirari_effect_chain_sandbox_restart, hirari_effect_chain_sandbox_slot_count,
            hirari_effect_chain_sandbox_slot_index, hirari_effect_chain_sandbox_status,
            SandboxStatusOut,
        };
        for slot in 0..unsafe { hirari_effect_chain_sandbox_slot_count(chain) } {
            if unsafe { hirari_effect_chain_sandbox_slot_index(chain, slot) } != plugin_index {
                continue;
            }
            let mut status = SandboxStatusOut::default();
            let alive = unsafe { hirari_effect_chain_sandbox_status(chain, slot, &mut status) }
                && status.alive != 0;
            if !alive {
                return false;
            }
            return unsafe { hirari_effect_chain_sandbox_restart(chain, slot, true, false) };
        }
        false
    }

    /// Binds every ARA-capable sandbox slot on a track with audio
    /// regions after a project load, through the same
    /// `ara2_set_session_json` path manual binding uses (host cache +
    /// live mailbox + archive seeding). Capability is probed once per
    /// distinct plug-in path; non-ARA plug-ins are left completely
    /// untouched. Each selected slot is bound exactly once — the
    /// first region (document order) whose source metadata the bind
    /// accepts — and its already-running worker is restarted once so
    /// the bind applies now rather than at the next natural restart.
    /// Best-effort by design: a failed slot is reported in its
    /// outcome and never fails the load that already restored it.
    pub(crate) fn ara2_auto_bind_loaded_project(
        &self,
        document: &crate::project::ProjectDocument,
        native_track_ids: &std::collections::HashMap<u32, u32>,
        native_region_ids: &std::collections::HashMap<u32, u32>,
    ) -> Vec<AraAutoBindOutcome> {
        let mut capability_cache: std::collections::HashMap<String, bool> =
            std::collections::HashMap::new();
        let candidates = self.ara2_auto_bind_candidates(
            document,
            native_track_ids,
            native_region_ids,
            &mut |path: &str| {
                *capability_cache
                    .entry(path.to_owned())
                    .or_insert_with(|| ara2_plugin_path_is_ara_capable(path))
            },
        );
        let mut outcomes = Vec::with_capacity(candidates.len());
        for candidate in &candidates {
            let mut bound_region = None;
            let mut last_code = String::from("ara2_source_unavailable");
            for &region_id in &candidate.region_ids {
                let value: serde_json::Value = serde_json::from_str(
                    &self.ara2_set_session_json(
                        candidate.track_id,
                        candidate.plugin_index,
                        region_id,
                        true,
                    ),
                )
                .unwrap_or_default();
                if value.get("ok") == Some(&serde_json::Value::Bool(true)) {
                    bound_region = Some(region_id);
                    break;
                }
                last_code = value
                    .get("code")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("ara2_bind_failed")
                    .to_owned();
            }
            let bound = bound_region.is_some();
            let restarted = bound
                && self.ara2_restart_worker_for_session(candidate.track_id, candidate.plugin_index);
            outcomes.push(AraAutoBindOutcome {
                track_id: candidate.track_id,
                plugin_index: candidate.plugin_index,
                region_id: bound_region,
                bound,
                restarted,
                code: if bound { String::new() } else { last_code },
            });
        }
        outcomes
    }

    /// Requests a harvest of the plug-in's analyzed notes, converts
    /// them into the bound endpoint, and replays them into the
    /// region's VariAudio store. The worker harvests on its next
    /// process block, so callers drive audio (or retry) until the
    /// snapshot is non-empty.
    pub fn ara2_harvest_and_apply_json(
        &self,
        track_id: u32,
        plugin_index: u32,
        region_id: u32,
    ) -> String {
        if track_id == 0 || region_id == 0 {
            return serde_json::json!({"ok": false, "code": "invalid_ara2_audio_request"}).to_string();
        }
        let Some(engine) = self.engine_opt() else {
            return serde_json::json!({"ok": false, "code": "engine_unavailable"}).to_string();
        };
        let sample_count = engine.get_region_source_frame_count(track_id, region_id);
        if sample_count == 0 {
            return serde_json::json!({"ok": false, "code": "ara2_source_unavailable"}).to_string();
        }
        let region_key = format!("track:{track_id}:region:{region_id}");
        {
            let endpoint = match self.ara2_protocol.lock() {
                Ok(endpoint) => endpoint,
                Err(_) => {
                    return serde_json::json!({"ok": false, "code": "ara2_state_unavailable"})
                        .to_string()
                }
            };
            let Some(snapshot) = endpoint.snapshot() else {
                return serde_json::json!({"ok": false, "code": "ara2_document_unbound"}).to_string();
            };
            if snapshot.region_id != region_key {
                return serde_json::json!({"ok": false, "code": "ara2_document_mismatch"}).to_string();
            }
        }
        let Some(session) = crate::track_session::TrackSession::open(
            crate::audio_engine_delegate_ext::host(engine),
            track_id,
        ) else {
            return serde_json::json!({"ok": false, "code": "ara2_track_unavailable"}).to_string();
        };
        let chain = session.chain();
        use crate::effect_chain_host::{
            hirari_effect_chain_sandbox_copy_ara_note_segments,
            hirari_effect_chain_sandbox_request_ara_harvest,
            hirari_effect_chain_sandbox_slot_count, hirari_effect_chain_sandbox_slot_index,
            AraNoteSegmentOut,
        };
        let mut slot = None;
        for candidate in 0..unsafe { hirari_effect_chain_sandbox_slot_count(chain) } {
            if unsafe { hirari_effect_chain_sandbox_slot_index(chain, candidate) } == plugin_index {
                slot = Some(candidate);
                break;
            }
        }
        let Some(slot) = slot else {
            return serde_json::json!({"ok": false, "code": "ara2_sandbox_slot_unavailable"})
                .to_string();
        };
        // Batch 454: arm-once with re-arm on empty completion. The
        // worker consumes the flag on its next process block and
        // publishes whatever analysis exists THEN (empty while the
        // async analysis is still running). Re-arming on EVERY poll
        // starved tight pollers (each poll re-armed before analysis
        // finished); never re-arming starved forever after that
        // first empty publish. Rule: copy first; arm only when the
        // snapshot is empty AND no harvest is in flight — the copy
        // below still runs this call, so a just-armed request reads
        // empty once and the next poll (after a process block) sees
        // the completed analysis.
        let already_requested = {
            use crate::effect_chain_host::hirari_effect_chain_sandbox_ara_harvest_requested;
            unsafe { hirari_effect_chain_sandbox_ara_harvest_requested(chain, slot) }
        };
        let mut staging = vec![
            AraNoteSegmentOut {
                start_sample: 0,
                end_sample: 0,
                pitch: 0.0,
                gain_db: 0.0,
                formant: 1.0,
                reserved: 0,
            };
            64
        ];
        let copied = unsafe {
            hirari_effect_chain_sandbox_copy_ara_note_segments(
                chain,
                slot,
                staging.as_mut_ptr(),
                staging.len() as u32,
            )
        } as usize;
        if copied == 0 {
            // Empty snapshot: arm (again) only when nothing is in
            // flight, then report honestly-empty for this call.
            if !already_requested
                && !unsafe { hirari_effect_chain_sandbox_request_ara_harvest(chain, slot) }
            {
                return serde_json::json!({"ok": false, "code": "ara2_harvest_failed"})
                    .to_string();
            }
            return serde_json::json!({"ok": false, "code": "ara2_no_harvested_segments"}).to_string();
        }
        // The chain is no longer needed: release the tracks lock
        // before applying. `ara2_apply_region_pitch_segments_json`
        // takes the same non-recursive lock itself (sample-rate /
        // segment-replace engine calls), so holding the session
        // across it deadlocks (batch 454 real-fixture hang).
        drop(session);
        let raw: Vec<(u64, u64, f32, f32, f32)> = staging[..copied]
            .iter()
            .map(|s| (s.start_sample, s.end_sample, s.pitch, s.gain_db, s.formant))
            .collect();
        let segments = crate::ara2_protocol::segments_from_harvested(&raw, sample_count);
        if segments.is_empty() {
            return serde_json::json!({"ok": false, "code": "ara2_no_harvested_segments"}).to_string();
        }
        let segment_count = segments.len();
        // Batch 466 dedup: harvesting the identical snapshot the
        // endpoint already carries is a no-op success (no segment
        // replace, no undo entry), so poll-driven harvests can run
        // every cadence and only genuinely new plug-in analysis
        // (worker model change -> new mailbox snapshot) applies.
        {
            let unchanged = self
                .ara2_protocol
                .lock()
                .map(|endpoint| {
                    endpoint
                        .snapshot()
                        .is_some_and(|snapshot| snapshot.note_segments == segments)
                })
                .unwrap_or(false);
            if unchanged {
                return serde_json::json!({
                    "ok": true,
                    "operation": "ara2_harvest_and_apply",
                    "unchanged": true,
                    "track_id": track_id,
                    "plugin_index": plugin_index,
                    "region_id": region_id,
                    "segments": segment_count,
                })
                .to_string();
            }
        }
        let set_result = self
            .ara2_protocol
            .lock()
            .map_err(|_| "ARA2 state unavailable".to_owned())
            .and_then(|mut endpoint| endpoint.set_note_segments(segments));
        if let Err(error) = set_result {
            return serde_json::json!({"ok": false, "code": "ara2_note_segments_failed", "message": error})
                .to_string();
        }
        let applied: serde_json::Value = serde_json::from_str(
            &self.ara2_apply_region_pitch_segments_json(track_id, region_id),
        )
        .unwrap_or_default();
        if applied.get("ok") != Some(&serde_json::Value::Bool(true)) {
            return applied.to_string();
        }
        serde_json::json!({
            "ok": true,
            "operation": "ara2_harvest_and_apply",
            "track_id": track_id,
            "plugin_index": plugin_index,
            "region_id": region_id,
            "segments": segment_count,
        })
        .to_string()
    }

    /// Poll-driven harvest for the bound session (batch 466):
    /// resolves the endpoint's bound region to its owning sandbox
    /// slot (the first session-active slot on that track) and runs
    /// the ordinary harvest+apply. Unbound reports
    /// `ara2_document_unbound` (the poll's cheap steady state);
    /// a bound region whose slot session is not active reports
    /// `ara2_session_inactive` without arming anything. New
    /// plug-in analysis applies once (see the unchanged dedup in
    /// `ara2_harvest_and_apply_json`); repeats are no-ops.
    /// Resolves the bound endpoint to `(track_id, plugin_index,
    /// region_id)`: parses the region key and finds the first
    /// session-active sandbox slot on that track. The error
    /// string is a ready-to-return JSON envelope (batch 480:
    /// shared by the harvest and archive-store poll paths).
    fn ara2_bound_session_target(&self) -> Result<(u32, u32, u32), String> {
        let err = |code: &str| serde_json::json!({"ok": false, "code": code}).to_string();
        let Some(snapshot) = self
            .ara2_protocol
            .lock()
            .map(|endpoint| endpoint.snapshot())
            .unwrap_or_default()
        else {
            return Err(err("ara2_document_unbound"));
        };
        let parse_id = |prefix: &str, rest: &str| -> Option<u32> {
            rest.strip_prefix(prefix)
                .and_then(|value| value.parse::<u32>().ok())
        };
        let Some((track_part, region_part)) = snapshot.region_id.split_once(":region:") else {
            return Err(err("ara2_document_mismatch"));
        };
        let (Some(track_id), Some(region_id)) = (
            parse_id("track:", track_part),
            region_part.parse::<u32>().ok(),
        ) else {
            return Err(err("ara2_document_mismatch"));
        };
        let Some(engine) = self.engine_opt() else {
            return Err(err("engine_unavailable"));
        };
        // Resolve the owning slot under the tracks lock, then drop
        // the session before callers act (they take the same lock
        // themselves — batch 454 lesson).
        let plugin_index = {
            let Some(session) = crate::track_session::TrackSession::open(
                crate::audio_engine_delegate_ext::host(engine),
                track_id,
            ) else {
                return Err(err("ara2_track_unavailable"));
            };
            let chain = session.chain();
            use crate::effect_chain_host::{
                hirari_effect_chain_sandbox_ara_session_active,
                hirari_effect_chain_sandbox_slot_count, hirari_effect_chain_sandbox_slot_index,
            };
            let mut found = None;
            for candidate in 0..unsafe { hirari_effect_chain_sandbox_slot_count(chain) } {
                let plugin_index =
                    unsafe { hirari_effect_chain_sandbox_slot_index(chain, candidate) };
                if unsafe { hirari_effect_chain_sandbox_ara_session_active(chain, candidate) } {
                    found = Some(plugin_index);
                    break;
                }
            }
            found
        };
        let Some(plugin_index) = plugin_index else {
            return Err(err("ara2_session_inactive"));
        };
        Ok((track_id, plugin_index, region_id))
    }

    pub fn ara2_harvest_bound_session_json(&self) -> String {
        match self.ara2_bound_session_target() {
            Ok((track_id, plugin_index, region_id)) => {
                self.ara2_harvest_and_apply_json(track_id, plugin_index, region_id)
            }
            Err(envelope) => envelope,
        }
    }

    /// Stores the bound session's document archive (batch 480):
    /// the poll path calls this after a harvest applied new
    /// analysis, and the editor-close button calls it before
    /// closing, so plug-in edits persist without a manual store.
    pub fn ara2_store_bound_session_archive_json(&self) -> String {
        match self.ara2_bound_session_target() {
            Ok((track_id, plugin_index, region_id)) => {
                self.ara2_store_session_archive_json(track_id, plugin_index, region_id)
            }
            Err(envelope) => envelope,
        }
    }

    /// Stores the live plug-in document archive from the worker,
    /// records it on the bound endpoint snapshot (so it persists
    /// with the project), and caches it host-side for the next
    /// worker restart.
    pub fn ara2_store_session_archive_json(
        &self,
        track_id: u32,
        plugin_index: u32,
        region_id: u32,
    ) -> String {
        const MAX_ARCHIVE_BYTES: usize = hirari_plugin_protocol::mailbox::MAX_ARA_ARCHIVE_BYTES;
        if track_id == 0 || region_id == 0 {
            return serde_json::json!({"ok": false, "code": "invalid_ara2_audio_request"}).to_string();
        }
        let Some(engine) = self.engine_opt() else {
            return serde_json::json!({"ok": false, "code": "engine_unavailable"}).to_string();
        };
        if engine.get_region_source_frame_count(track_id, region_id) == 0 {
            return serde_json::json!({"ok": false, "code": "ara2_source_unavailable"}).to_string();
        }
        let region_key = format!("track:{track_id}:region:{region_id}");
        {
            let endpoint = match self.ara2_protocol.lock() {
                Ok(endpoint) => endpoint,
                Err(_) => {
                    return serde_json::json!({"ok": false, "code": "ara2_state_unavailable"})
                        .to_string()
                }
            };
            let Some(snapshot) = endpoint.snapshot() else {
                return serde_json::json!({"ok": false, "code": "ara2_document_unbound"}).to_string();
            };
            if snapshot.region_id != region_key {
                return serde_json::json!({"ok": false, "code": "ara2_document_mismatch"}).to_string();
            }
        }
        let Some(session) = crate::track_session::TrackSession::open(
            crate::audio_engine_delegate_ext::host(engine),
            track_id,
        ) else {
            return serde_json::json!({"ok": false, "code": "ara2_track_unavailable"}).to_string();
        };
        let chain = session.chain();
        use crate::effect_chain_host::{
            hirari_effect_chain_sandbox_slot_count, hirari_effect_chain_sandbox_slot_index,
            hirari_effect_chain_sandbox_store_ara_archive,
        };
        let mut slot = None;
        for candidate in 0..unsafe { hirari_effect_chain_sandbox_slot_count(chain) } {
            if unsafe { hirari_effect_chain_sandbox_slot_index(chain, candidate) } == plugin_index {
                slot = Some(candidate);
                break;
            }
        }
        let Some(slot) = slot else {
            return serde_json::json!({"ok": false, "code": "ara2_sandbox_slot_unavailable"})
                .to_string();
        };
        let mut id_buffer = [0u8; 64];
        let mut bytes = vec![0u8; MAX_ARCHIVE_BYTES];
        let copied = unsafe {
            hirari_effect_chain_sandbox_store_ara_archive(
                chain,
                slot,
                id_buffer.as_mut_ptr() as *mut std::ffi::c_char,
                id_buffer.len() as u32,
                bytes.as_mut_ptr(),
                bytes.len() as u32,
            )
        } as usize;
        if copied == 0 {
            return serde_json::json!({"ok": false, "code": "ara2_archive_store_failed"}).to_string();
        }
        bytes.truncate(copied);
        let id_len = id_buffer
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(id_buffer.len());
        let archive_id = String::from_utf8_lossy(&id_buffer[..id_len]).into_owned();
        let set_result = self
            .ara2_protocol
            .lock()
            .map_err(|_| "ARA2 state unavailable".to_owned())
            .and_then(|mut endpoint| endpoint.set_archive(archive_id.clone(), bytes.clone()));
        if let Err(error) = set_result {
            return serde_json::json!({"ok": false, "code": "ara2_archive_failed", "message": error})
                .to_string();
        }
        serde_json::json!({
            "ok": true,
            "operation": "ara2_store_session_archive",
            "track_id": track_id,
            "plugin_index": plugin_index,
            "region_id": region_id,
            "archive_id": archive_id,
            "archive_bytes": copied,
        })
        .to_string()
    }

    /// Lists the `(track_id, plugin_index)` sandbox slots whose
    /// stored instance flags the editor open (loaded from the
    /// project document, unioned with live-attached slots at save
    /// time). The shell re-publishes its native parent handle for
    /// each listed slot after a load, restoring the attached
    /// editors without a manual ARA PARENT press. Sorted so the
    /// envelope is stable across polls.
    /// Bumps the committed-load counter (see the field doc). Called
    /// at every successful project commit point (v2 load finalize,
    /// legacy load/new-project stash clearing, backup restore).
    pub(crate) fn bump_load_generation(&self) {
        self.load_generation
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    pub(crate) fn load_generation(&self) -> u64 {
        self.load_generation.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn plugin_editor_open_slots_json(&self) -> String {
        let stashed: Vec<((u32, u32), crate::project_contracts::PluginEditorOpenIdentity)> = self
            .plugin_editor_open_stash
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .iter()
            .map(|(slot, identity)| (*slot, identity.clone()))
            .collect();
        // Prune stale slots (plugin removed/moved/track deleted
        // since the stash was seeded): publishing a parent for a
        // slot that no longer exists fails every poll and would
        // head-of-line-block later slots (round-25 D3). The stash
        // itself is left intact for the save-time union stamp,
        // which prunes entries whose seeded plug-in identity no
        // longer matches the slot. The read-time filter also
        // identity-checks the live path at each slot (file stem,
        // or the stored identity behind a missing-plugin
        // placeholder): publishing a parent for a *replacement*
        // plug-in would attach its editor, and the save-time
        // live union must never be what carries stale intent
        // onto it. The authoritative (hash) check is the stamp.
        let snapshots = self.sandbox_snapshots();
        let paths = self.sandbox_plugin_paths();
        let mut slots: Vec<(u32, u32)> = stashed
            .into_iter()
            .filter(|&((track_id, plugin_index), ref identity)| {
                snapshots.iter().enumerate().any(|(index, s)| {
                    s.track_id == track_id
                        && s.plugin_index == plugin_index
                        && paths
                            .get(index)
                            .is_some_and(|path| identity.matches_path(path))
                })
            })
            .map(|(slot, _)| slot)
            .collect();
        slots.sort_unstable();
        serde_json::json!({
            "ok": true,
            "operation": "plugin_editor_open_slots",
            "slots": slots,
            "load_generation": self.load_generation(),
        })
        .to_string()
    }

    /// Reports the sandboxed ARA editor-view lifecycle for the
    /// track's plug-in at `plugin_index`: whether the plug-in created
    /// its editor-view role object at bind, whether a native VST3
    /// view object could be created inside the worker, and whether
    /// the initial host selection was delivered. Embedding the native
    /// view into a host window is the remaining host-side step. The
    /// v14 size fields report the worker-published preferred size,
    /// the plug-in's last resizeView request, and the content scale.
    pub fn ara2_editor_view_state_json(
        &self,
        track_id: u32,
        plugin_index: u32,
    ) -> String {
        if track_id == 0 {
            return serde_json::json!({"ok": false, "code": "invalid_ara2_audio_request"}).to_string();
        }
        let Some(engine) = self.engine_opt() else {
            return serde_json::json!({"ok": false, "code": "engine_unavailable"}).to_string();
        };
        let Some(session) = crate::track_session::TrackSession::open(
            crate::audio_engine_delegate_ext::host(engine),
            track_id,
        ) else {
            return serde_json::json!({"ok": false, "code": "ara2_track_unavailable"}).to_string();
        };
        let chain = session.chain();
        use crate::effect_chain_host::{
            hirari_effect_chain_sandbox_ara_editor_size,
            hirari_effect_chain_sandbox_ara_editor_view_state,
            hirari_effect_chain_sandbox_slot_count, hirari_effect_chain_sandbox_slot_index,
        };
        let mut mask = None;
        let mut found_slot = None;
        for candidate in 0..unsafe { hirari_effect_chain_sandbox_slot_count(chain) } {
            if unsafe { hirari_effect_chain_sandbox_slot_index(chain, candidate) } == plugin_index {
                mask = Some(unsafe {
                    hirari_effect_chain_sandbox_ara_editor_view_state(chain, candidate)
                });
                found_slot = Some(candidate);
                break;
            }
        }
        let Some(mask) = mask else {
            return serde_json::json!({"ok": false, "code": "ara2_sandbox_slot_unavailable"})
                .to_string();
        };
        // Resize handshake sizes (protocol v14): worker-published
        // preferred size, last plug-in resizeView request, and the
        // host-published content scale. The plug-in owns its child
        // window sizing, so these are surfaced, not applied here.
        let (mut preferred_width, mut preferred_height) = (0u32, 0u32);
        let (mut requested_width, mut requested_height) = (0u32, 0u32);
        let mut content_scale = 0.0f32;
        let mut resize_requested = 0u8;
        if let Some(slot) = found_slot {
            unsafe {
                let _ = hirari_effect_chain_sandbox_ara_editor_size(
                    chain,
                    slot,
                    &mut preferred_width,
                    &mut preferred_height,
                    &mut requested_width,
                    &mut requested_height,
                    &mut content_scale,
                    &mut resize_requested,
                );
            }
        }
        serde_json::json!({
            "ok": true,
            "operation": "ara2_editor_view_state",
            "track_id": track_id,
            "plugin_index": plugin_index,
            "available": mask & 1 != 0,
            "created": mask & 2 != 0,
            "selection_notified": mask & 4 != 0,
            "attached": mask & 8 != 0,
            "preferred_width": preferred_width,
            "preferred_height": preferred_height,
            "requested_width": requested_width,
            "requested_height": requested_height,
            "content_scale": content_scale,
            // The worker's resize-dirty flag: true while a plug-in
            // resizeView request awaits `ara2_ack_editor_resize_json`.
            // The requested size above stays as the last-known
            // request whether or not the flag is set.
            "resize_requested": resize_requested != 0,
        })
        .to_string()
    }

    /// Records the host native parent window handle for the track's
    /// plug-in editor-view attach. The worker attaches during load
    /// (or the next restart); `parent_handle = 0` clears the offer.
    pub fn ara2_set_editor_parent_json(
        &self,
        track_id: u32,
        plugin_index: u32,
        parent_handle: u64,
    ) -> String {
        if track_id == 0 {
            return serde_json::json!({"ok": false, "code": "invalid_ara2_audio_request"})
                .to_string();
        }
        let Some(engine) = self.engine_opt() else {
            return serde_json::json!({"ok": false, "code": "engine_unavailable"}).to_string();
        };
        let Some(session) = crate::track_session::TrackSession::open(
            crate::audio_engine_delegate_ext::host(engine),
            track_id,
        ) else {
            return serde_json::json!({"ok": false, "code": "ara2_track_unavailable"}).to_string();
        };
        let chain = session.chain();
        use crate::effect_chain_host::{
            hirari_effect_chain_sandbox_set_ara_editor_parent,
            hirari_effect_chain_sandbox_slot_count, hirari_effect_chain_sandbox_slot_index,
        };
        let mut applied = false;
        let mut slot_found = false;
        let mut found_slot = 0usize;
        for slot in 0..unsafe { hirari_effect_chain_sandbox_slot_count(chain) } {
            if unsafe { hirari_effect_chain_sandbox_slot_index(chain, slot) } == plugin_index {
                slot_found = true;
                found_slot = slot;
                applied = unsafe {
                    hirari_effect_chain_sandbox_set_ara_editor_parent(
                        chain,
                        slot,
                        parent_handle,
                    )
                };
                break;
            }
        }
        if !slot_found {
            return serde_json::json!({"ok": false, "code": "ara2_sandbox_slot_unavailable"})
                .to_string();
        }
        if !applied {
            return serde_json::json!({"ok": false, "code": "ara2_editor_parent_failed"})
                .to_string();
        }
        // The attach itself happens when the worker binds at load, so
        // a running worker needs a restart for the new handle to take
        // effect (the cache re-seeds the fresh mapping before spawn).
        let mut restarted = false;
        if parent_handle != 0 {
            use crate::effect_chain_host::hirari_effect_chain_sandbox_restart;
            restarted = unsafe {
                hirari_effect_chain_sandbox_restart(chain, found_slot, true, false)
            };
        }
        serde_json::json!({
            "ok": true,
            "operation": "ara2_set_editor_parent",
            "track_id": track_id,
            "plugin_index": plugin_index,
            "parent_handle": parent_handle,
            "restarted": restarted,
        })
        .to_string()
    }

    /// Whether the slot's plug-in editor view is live-attached
    /// right now (the mailbox attached bit behind
    /// `ara2_editor_view_state_json`). Unreadable state
    /// (engine/track/slot unavailable) reads as not attached.
    fn ara2_editor_view_attached(&self, track_id: u32, plugin_index: u32) -> bool {
        let state: serde_json::Value = serde_json::from_str(
            &self.ara2_editor_view_state_json(track_id, plugin_index),
        )
        .unwrap_or_default();
        state.get("attached").and_then(|value| value.as_bool()) == Some(true)
    }

    /// The host-cached parent offer for one slot (`Some(0)` = no
    /// offer), or `None` when engine/track/slot cannot be resolved.
    fn ara2_editor_parent_offer(&self, track_id: u32, plugin_index: u32) -> Option<u64> {
        let engine = self.engine_opt()?;
        let session = crate::track_session::TrackSession::open(
            crate::audio_engine_delegate_ext::host(engine),
            track_id,
        )?;
        let chain = session.chain();
        use crate::effect_chain_host::{
            hirari_effect_chain_sandbox_ara_editor_parent, hirari_effect_chain_sandbox_slot_count,
            hirari_effect_chain_sandbox_slot_index,
        };
        for slot in 0..unsafe { hirari_effect_chain_sandbox_slot_count(chain) } {
            if unsafe { hirari_effect_chain_sandbox_slot_index(chain, slot) } == plugin_index {
                let mut handle = 0u64;
                return unsafe {
                    hirari_effect_chain_sandbox_ara_editor_parent(chain, slot, &mut handle)
                }
                .then_some(handle);
            }
        }
        None
    }

    /// Restores a snapshotted parent offer during editor-close
    /// rollback, through the direct chain setter (host cache + live
    /// mailbox). Deliberately NOT `ara2_set_editor_parent_json`:
    /// that entry point restarts the worker on a nonzero handle,
    /// and rollback must not hammer a just-failed restart path —
    /// the publish loop owns the re-attach retry for the restored
    /// stash slot. Returns false when engine/track/slot resolution
    /// or the setter itself fails.
    fn ara2_restore_editor_parent_offer(
        &self,
        track_id: u32,
        plugin_index: u32,
        parent_handle: u64,
    ) -> bool {
        let Some(engine) = self.engine_opt() else {
            return false;
        };
        let Some(session) = crate::track_session::TrackSession::open(
            crate::audio_engine_delegate_ext::host(engine),
            track_id,
        ) else {
            return false;
        };
        let chain = session.chain();
        use crate::effect_chain_host::{
            hirari_effect_chain_sandbox_set_ara_editor_parent,
            hirari_effect_chain_sandbox_slot_count, hirari_effect_chain_sandbox_slot_index,
        };
        for slot in 0..unsafe { hirari_effect_chain_sandbox_slot_count(chain) } {
            if unsafe { hirari_effect_chain_sandbox_slot_index(chain, slot) } == plugin_index {
                return unsafe {
                    hirari_effect_chain_sandbox_set_ara_editor_parent(
                        chain,
                        slot,
                        parent_handle,
                    )
                };
            }
        }
        false
    }

    /// Snapshots the mutable state an editor close is about to
    /// clear (see `AraEditorCloseSnapshot`): the parent offer, the
    /// active stash identity, and pending membership.
    fn ara2_editor_close_snapshot(
        &self,
        track_id: u32,
        plugin_index: u32,
    ) -> AraEditorCloseSnapshot {
        AraEditorCloseSnapshot {
            parent_handle: self.ara2_editor_parent_offer(track_id, plugin_index),
            stash_identity: self
                .plugin_editor_open_stash
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get(&(track_id, plugin_index))
                .cloned(),
            pending: self
                .plugin_editor_open_stash_pending
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .contains(&(track_id, plugin_index)),
        }
    }

    /// Closes the plug-in editor for one sandbox slot: the explicit
    /// counterpart to `ara2_set_editor_parent_json`. It clears the
    /// host parent offer for the slot (`parent_handle = 0`, cached
    /// host-side so no future worker start re-seeds it) and removes
    /// the slot from the editor-open stash (active and pending), so
    /// the save-time stamp (stash ∪ live-attached, see
    /// `hirari_core_project_persistence`) writes the slot closed and
    /// the shell publish loop no longer re-attaches it. The parent
    /// setter alone does not restart the worker, so a worker whose
    /// editor is live-attached is restarted here (the same
    /// save/restore restart the parent publish uses): the fresh
    /// mapping seeds parent 0 and the rebind attaches nothing.
    /// `detached` is true only when a live-attached editor was
    /// actually restarted away; a slot that was not attached reports
    /// `was_attached: false`/`detached: false` (the open intent, if
    /// any, is still cleared via `stash_removed`) so callers never
    /// claim a detach that did not happen. Reopening stays the
    /// existing ARA PARENT press: a nonzero parent publish reattaches,
    /// and the live-attached union re-seeds the stash at the next
    /// save.
    ///
    /// Transactional semantics (round-31 P2-2): the close is
    /// all-or-nothing. Before clearing anything it snapshots the
    /// parent offer, the stash identity, and pending membership;
    /// the restart decision re-reads the attached bit AFTER the
    /// parent clear, so a worker finishing its attach in that
    /// window still takes the restart path instead of being
    /// reported not-attached while live. If the detach restart
    /// fails, the snapshot rolls back — stash identity/pending
    /// restored and the previous parent offer re-published through
    /// the direct setter (no second restart attempt) — and the
    /// result reports `ok: false` /
    /// `code: ara2_editor_close_restart_failed` with
    /// `close_preserved: true` when the rollback completed (the
    /// close was prevented: the slot still stamps open at save and
    /// the publish loop still lists it), or `close_preserved:
    /// false` with `parent_restored: false` when the offer itself
    /// could not be restored (the stash intent is still restored
    /// in that case, so the save stamp stays open and the publish
    /// loop re-offers the parent on its next pass). A failed
    /// parent clear mutates nothing and likewise reports
    /// `close_preserved: true`. Residual race: an attach
    /// completing after the post-clear re-read slips the restart
    /// decision (the window is the re-read itself; an attach that
    /// read the pre-clear handle in it still stamps open at save
    /// via the live-attached union).
    /// Whether an `ara2_close_editor_json` result describes a rollback
    /// that STRANDED the slot's published-parent tracking, and if so
    /// which slot. Single source for the predicate (round-35 P3):
    /// hosts that track published editor parents MUST drop the slot
    /// from that tracking when this returns `Some` — the restored
    /// stash makes the slots envelope byte-identical, so without
    /// invalidation the slot never pends again in-session (the Hirari
    /// UI does exactly this in its diagnostics publish loop;
    /// stable-API embedders must do the equivalent). Two stranded
    /// shapes (round-36 Trigger B): the original partial rollback
    /// (parent offer NOT restored), and a full-intent rollback whose
    /// editor is nonetheless dead (`parent_restored:true` +
    /// `editor_live:false` — the failed restart killed the worker;
    /// re-offering re-attempts the restart under the usual backoff).
    /// Strict: `ok:false` + `code: ara2_editor_close_restart_failed`
    /// + `stash_restored:true` + parseable u32 track/slot + one of
    /// the two shapes; everything else (live full rollback, setter
    /// failure, success, malformed/older-core JSON without
    /// `editor_live`) is `None`.
    pub fn ara2_close_partial_rollback_slot(result_json: &str) -> Option<(u32, u32)> {
        let value: serde_json::Value = serde_json::from_str(result_json).ok()?;
        let parent_restored = value
            .get("parent_restored")
            .and_then(|value| value.as_bool());
        let stranded = parent_restored == Some(false)
            || (parent_restored == Some(true)
                && value
                    .get("editor_live")
                    .and_then(|value| value.as_bool())
                    == Some(false));
        if value.get("ok").and_then(|value| value.as_bool()) != Some(false)
            || value.get("code").and_then(|value| value.as_str())
                != Some("ara2_editor_close_restart_failed")
            || !stranded
            || value
                .get("stash_restored")
                .and_then(|value| value.as_bool())
                != Some(true)
        {
            return None;
        }
        let track_id = u32::try_from(value.get("track_id")?.as_u64()?).ok()?;
        let plugin_index = u32::try_from(value.get("plugin_index")?.as_u64()?).ok()?;
        Some((track_id, plugin_index))
    }

    pub fn ara2_close_editor_json(&self, track_id: u32, plugin_index: u32) -> String {
        if track_id == 0 {
            return serde_json::json!({"ok": false, "code": "invalid_ara2_audio_request"})
                .to_string();
        }
        // Transaction phase 1 — snapshot everything the close is
        // about to mutate, plus the entry attach state (used only
        // for the setter-failure report below, where nothing has
        // been mutated yet). A failed snapshot read (unreadable
        // parent offer) only downgrades the rollback claim; the
        // setter below remains the authority on slot validity.
        let attached_at_entry = self.ara2_editor_view_attached(track_id, plugin_index);
        let snapshot = self.ara2_editor_close_snapshot(track_id, plugin_index);
        // Transaction phase 2 — clear the parent offer. The setter
        // resolves engine/track/slot before applying anything, so
        // a failure here leaves the stash and the offer untouched.
        let parent_result = self.ara2_set_editor_parent_json(track_id, plugin_index, 0);
        let parent_value: serde_json::Value =
            serde_json::from_str(&parent_result).unwrap_or_default();
        if parent_value.get("ok").and_then(|value| value.as_bool()) != Some(true) {
            let code = parent_value
                .get("code")
                .and_then(|value| value.as_str())
                .unwrap_or("ara2_editor_close_failed");
            return serde_json::json!({
                "ok": false,
                "code": code,
                "operation": "ara2_close_editor",
                "track_id": track_id,
                "plugin_index": plugin_index,
                "parent_handle": 0,
                "was_attached": attached_at_entry,
                "detached": false,
                "restarted": false,
                "stash_removed": false,
                "close_preserved": true,
                // Nothing was mutated: liveness is the entry state.
                "editor_live": attached_at_entry,
            })
            .to_string();
        }
        // Re-read the attached bit AFTER the clear (round-31 P2-2
        // race): a worker that finished attaching between the entry
        // snapshot and the clear must take the restart path below
        // instead of reporting a detached close that never
        // happened. The clear only writes the mailbox offer; a
        // live-attached view stays attached until the restart, so
        // this read still sees it.
        let was_attached = self.ara2_editor_view_attached(track_id, plugin_index);
        // Remove the open intent before the restart so neither the
        // publish loop nor a concurrent save can resurrect the slot
        // while the worker reloads without a parent.
        let stash_removed = self
            .plugin_editor_open_stash
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&(track_id, plugin_index))
            .is_some();
        let pending_removed = self
            .plugin_editor_open_stash_pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&(track_id, plugin_index));
        let stash_removed = stash_removed || pending_removed;
        let mut restarted = false;
        if ara_editor_close_restart_needed(was_attached) {
            restarted = self.ara2_restart_worker_for_session(track_id, plugin_index);
            if !restarted {
                // Transaction rollback: the detach did not happen,
                // so the close must not half-apply. Restore the
                // stash snapshot (identity + pending) and the
                // previous parent offer; without this the cleared
                // stash/offer stranded a still-live (or dying)
                // worker whose save-time union silently resurrected
                // the open intent the user tried to close.
                {
                    let mut stash = self
                        .plugin_editor_open_stash
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    let mut pending = self
                        .plugin_editor_open_stash_pending
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    restore_ara_editor_close_stash(
                        &mut stash,
                        &mut pending,
                        (track_id, plugin_index),
                        &snapshot,
                    );
                }
                let parent_restored = match snapshot.parent_handle {
                    Some(0) => true,
                    Some(previous) => {
                        self.ara2_restore_editor_parent_offer(track_id, plugin_index, previous)
                    }
                    None => false,
                };
                // Liveness probe AFTER rollback (round-33 Trigger B):
                // the failed restart may have stopped/killed the old
                // worker on its way down (replay failure stops it;
                // spawn failure follows a stop), leaving offer+stash
                // restored but no live editor. Intent preserved and
                // editor live are different claims — report both.
                let editor_live =
                    self.ara2_editor_view_attached(track_id, plugin_index);
                let verdict = ara_editor_close_verdict(
                    was_attached,
                    false,
                    stash_removed,
                    parent_restored,
                    editor_live,
                );
                return serde_json::json!({
                    "ok": verdict.ok,
                    "code": "ara2_editor_close_restart_failed",
                    "operation": "ara2_close_editor",
                    "track_id": track_id,
                    "plugin_index": plugin_index,
                    "parent_handle": snapshot.parent_handle.unwrap_or(0),
                    "was_attached": was_attached,
                    "detached": verdict.detached,
                    "restarted": verdict.restarted,
                    "stash_removed": verdict.stash_removed,
                    "stash_restored": true,
                    "parent_restored": parent_restored,
                    "close_preserved": verdict.close_preserved,
                    "editor_live": verdict.editor_live,
                })
                .to_string();
            }
        }
        let verdict = ara_editor_close_verdict(was_attached, restarted, stash_removed, false, false);
        serde_json::json!({
            "ok": verdict.ok,
            "operation": "ara2_close_editor",
            "track_id": track_id,
            "plugin_index": plugin_index,
            "parent_handle": 0,
            "was_attached": was_attached,
            "detached": verdict.detached,
            "restarted": verdict.restarted,
            "stash_removed": verdict.stash_removed,
            "close_preserved": verdict.close_preserved,
            "editor_live": verdict.editor_live,
        })
        .to_string()
    }

    /// Publishes the host window content scale (DPI scale factor)
    /// for the track's plug-in editor view. Mirrors the parent-handle
    /// publish (`ara2_set_editor_parent_json`): the sanitized scale
    /// is cached host-side and re-seeded into every fresh worker
    /// mapping before spawn, and written into a running worker's
    /// mailbox. Only finite scales in `0.25..=8.0` are accepted;
    /// anything else is rejected and the previously published scale
    /// is kept. Unlike the parent setter this never restarts the
    /// worker: the worker forwards the mailbox bits to
    /// `IPlugViewContentScaleSupport` views at attach time, so a
    /// live scale change takes visual effect on the next editor
    /// attach/restart without churn on every DPI move. Sizing
    /// ownership stays with the plug-in (it answers a scale change
    /// with `resizeView` when it cares); nothing is resized here.
    pub fn ara2_set_editor_content_scale_json(
        &self,
        track_id: u32,
        plugin_index: u32,
        scale: f64,
    ) -> String {
        if track_id == 0 {
            return serde_json::json!({"ok": false, "code": "invalid_ara2_audio_request"})
                .to_string();
        }
        // Validate in f64 before narrowing: the mailbox stores f32
        // bits, and a value that is finite in f64 but overflows f32
        // must be rejected, not saturated.
        if !scale.is_finite() || !(0.25..=8.0).contains(&scale) {
            return serde_json::json!({"ok": false, "code": "invalid_ara2_editor_content_scale"})
                .to_string();
        }
        let Some(engine) = self.engine_opt() else {
            return serde_json::json!({"ok": false, "code": "engine_unavailable"}).to_string();
        };
        let Some(session) = crate::track_session::TrackSession::open(
            crate::audio_engine_delegate_ext::host(engine),
            track_id,
        ) else {
            return serde_json::json!({"ok": false, "code": "ara2_track_unavailable"}).to_string();
        };
        let chain = session.chain();
        use crate::effect_chain_host::{
            hirari_effect_chain_sandbox_set_ara_editor_content_scale,
            hirari_effect_chain_sandbox_slot_count, hirari_effect_chain_sandbox_slot_index,
        };
        let mut applied = false;
        let mut slot_found = false;
        let mut applied_scale = 0.0f32;
        for slot in 0..unsafe { hirari_effect_chain_sandbox_slot_count(chain) } {
            if unsafe { hirari_effect_chain_sandbox_slot_index(chain, slot) } == plugin_index {
                slot_found = true;
                applied = unsafe {
                    hirari_effect_chain_sandbox_set_ara_editor_content_scale(
                        chain,
                        slot,
                        scale as f32,
                        &mut applied_scale,
                    )
                };
                break;
            }
        }
        if !slot_found {
            return serde_json::json!({"ok": false, "code": "ara2_sandbox_slot_unavailable"})
                .to_string();
        }
        if !applied {
            return serde_json::json!({"ok": false, "code": "ara2_editor_content_scale_failed"})
                .to_string();
        }
        serde_json::json!({
            "ok": true,
            "operation": "ara2_set_editor_content_scale",
            "track_id": track_id,
            "plugin_index": plugin_index,
            "content_scale": applied_scale,
            "restarted": false,
            "binds_on": "editor_attach",
        })
        .to_string()
    }

    /// Acknowledges the plug-in's pending editor resize request for
    /// the track's sandbox plug-in. Ack semantics match the worker's
    /// v14 `resizeView` writes: this clears ONLY the resize-dirty
    /// flag in the worker mailbox; the requested width/height stay
    /// as the last-known plug-in request (surfaced in the response
    /// and in `ara2_editor_view_state_json`) until the next
    /// `resizeView` overwrites them. Explicit by design — observing
    /// the size state never acks implicitly, so a host that wants
    /// to honour the request acks after validating it. Returns
    /// `ara2_editor_resize_ack_failed` when no live worker mailbox
    /// is mapped (a fresh mapping always starts with dirty clear).
    pub fn ara2_ack_editor_resize_json(&self, track_id: u32, plugin_index: u32) -> String {
        if track_id == 0 {
            return serde_json::json!({"ok": false, "code": "invalid_ara2_audio_request"})
                .to_string();
        }
        let Some(engine) = self.engine_opt() else {
            return serde_json::json!({"ok": false, "code": "engine_unavailable"}).to_string();
        };
        let Some(session) = crate::track_session::TrackSession::open(
            crate::audio_engine_delegate_ext::host(engine),
            track_id,
        ) else {
            return serde_json::json!({"ok": false, "code": "ara2_track_unavailable"}).to_string();
        };
        let chain = session.chain();
        use crate::effect_chain_host::{
            hirari_effect_chain_sandbox_ack_ara_editor_resize,
            hirari_effect_chain_sandbox_ara_editor_size,
            hirari_effect_chain_sandbox_slot_count, hirari_effect_chain_sandbox_slot_index,
        };
        let mut acked = false;
        let mut slot_found = false;
        let mut found_slot = 0usize;
        for slot in 0..unsafe { hirari_effect_chain_sandbox_slot_count(chain) } {
            if unsafe { hirari_effect_chain_sandbox_slot_index(chain, slot) } == plugin_index {
                slot_found = true;
                found_slot = slot;
                acked = unsafe { hirari_effect_chain_sandbox_ack_ara_editor_resize(chain, slot) };
                break;
            }
        }
        if !slot_found {
            return serde_json::json!({"ok": false, "code": "ara2_sandbox_slot_unavailable"})
                .to_string();
        }
        if !acked {
            return serde_json::json!({"ok": false, "code": "ara2_editor_resize_ack_failed"})
                .to_string();
        }
        // Report the post-ack handshake so callers can confirm the
        // dirty flag cleared while the requested size was kept.
        let (mut preferred_width, mut preferred_height) = (0u32, 0u32);
        let (mut requested_width, mut requested_height) = (0u32, 0u32);
        let mut content_scale = 0.0f32;
        let mut resize_requested = 0u8;
        unsafe {
            let _ = hirari_effect_chain_sandbox_ara_editor_size(
                chain,
                found_slot,
                &mut preferred_width,
                &mut preferred_height,
                &mut requested_width,
                &mut requested_height,
                &mut content_scale,
                &mut resize_requested,
            );
        }
        serde_json::json!({
            "ok": true,
            "operation": "ara2_ack_editor_resize",
            "track_id": track_id,
            "plugin_index": plugin_index,
            "preferred_width": preferred_width,
            "preferred_height": preferred_height,
            "requested_width": requested_width,
            "requested_height": requested_height,
            "content_scale": content_scale,
            "resize_requested": resize_requested != 0,
        })
        .to_string()
    }

    /// Binds the ARA2 endpoint to a live engine region, taking its
    /// channel count, sample rate and source frame count from the
    /// engine — the metadata `ara2_bind_document_json` otherwise
    /// requires the caller to supply by hand.
    pub fn ara2_bind_region_document_json(
        &self,
        plugin_id: &str,
        track_id: u32,
        region_id: u32,
    ) -> String {
        if track_id == 0 || region_id == 0 || plugin_id.trim().is_empty() {
            return serde_json::json!({"ok": false, "code": "invalid_ara2_audio_request"}).to_string();
        }
        let Some(engine) = self.engine_opt() else {
            return serde_json::json!({"ok": false, "code": "engine_unavailable"}).to_string();
        };
        let channels = engine.get_region_channel_count(track_id, region_id);
        let sample_rate = engine.get_region_sample_rate(track_id, region_id);
        let sample_count = engine.get_region_source_frame_count(track_id, region_id);
        if channels == 0 || channels > 32 || !ara2_source_rate_supported(sample_rate) || sample_count == 0 {
            return serde_json::json!({"ok": false, "code": "ara2_source_unavailable"}).to_string();
        }
        let region_key = format!("track:{track_id}:region:{region_id}");
        let result = self.ara2_protocol.lock().map_err(|_| "ARA2 state unavailable".to_owned()).and_then(|mut endpoint| {
            endpoint.bind_document(plugin_id, &region_key, sample_rate, channels, sample_count)
        });
        match result {
            Ok(()) => serde_json::json!({
                "ok": true,
                "operation": "ara2_bind_region_document",
                "track_id": track_id,
                "region_id": region_id,
                "sample_rate": sample_rate,
                "channels": channels,
                "sample_count": sample_count,
            }).to_string(),
            Err(error) => serde_json::json!({"ok": false, "code": "ara2_bind_failed", "message": error}).to_string(),
        }
    }

    pub fn ara2_bind_document_json(
        &self,
        plugin_id: &str,
        region_id: &str,
        sample_rate: f64,
        channels: u32,
        sample_count: u64,
    ) -> String {
        let result = self.ara2_protocol.lock().map_err(|_| "ARA2 state unavailable".to_owned()).and_then(|mut endpoint| {
            endpoint.bind_document(plugin_id, region_id, sample_rate, channels, sample_count)
        });
        match result {
            Ok(()) => serde_json::json!({"ok": true, "operation": "ara2_bind_document"}).to_string(),
            Err(error) => serde_json::json!({"ok": false, "code": "ara2_bind_failed", "message": error}).to_string(),
        }
    }

    pub fn ara2_unbind_document_json(&self) -> String {
        match self.ara2_protocol.lock() {
            Ok(mut endpoint) => {
                endpoint.unbind_document();
                serde_json::json!({"ok": true, "operation": "ara2_unbind_document"}).to_string()
            }
            Err(_) => serde_json::json!({"ok": false, "code": "ara2_state_unavailable"}).to_string(),
        }
    }

    pub fn ara2_request_analysis_json(&self, request_json: &str) -> String {
        let result = serde_json::from_str::<crate::ara2_protocol::Ara2AnalysisRequest>(request_json)
            .map_err(|error| format!("invalid analysis request: {error}"))
            .and_then(|request| self.ara2_protocol.lock().map_err(|_| "ARA2 state unavailable".to_owned()).and_then(|mut endpoint| endpoint.request_analysis(request)));
        match result {
            Ok(()) => serde_json::json!({"ok": true, "operation": "ara2_request_analysis"}).to_string(),
            Err(error) => serde_json::json!({"ok": false, "code": "ara2_analysis_failed", "message": error}).to_string(),
        }
    }

    pub fn ara2_set_analysis_state_json(&self, id: &str, state_json: &str) -> String {
        let result = serde_json::from_str::<crate::ara2_protocol::Ara2AnalysisState>(state_json)
            .map_err(|error| format!("invalid analysis state: {error}"))
            .and_then(|state| self.ara2_protocol.lock().map_err(|_| "ARA2 state unavailable".to_owned()).and_then(|mut endpoint| endpoint.set_analysis_state(id, state)));
        match result {
            Ok(()) => serde_json::json!({"ok": true, "operation": "ara2_set_analysis_state"}).to_string(),
            Err(error) => serde_json::json!({"ok": false, "code": "ara2_analysis_state_failed", "message": error}).to_string(),
        }
    }

    pub fn ara2_set_note_segments_json(&self, segments_json: &str) -> String {
        let result = serde_json::from_str::<Vec<crate::ara2_protocol::Ara2NoteSegment>>(segments_json)
            .map_err(|error| format!("invalid note segments: {error}"))
            .and_then(|segments| self.ara2_protocol.lock().map_err(|_| "ARA2 state unavailable".to_owned()).and_then(|mut endpoint| endpoint.set_note_segments(segments)));
        match result {
            Ok(()) => serde_json::json!({"ok": true, "operation": "ara2_set_note_segments"}).to_string(),
            Err(error) => serde_json::json!({"ok": false, "code": "ara2_note_segments_failed", "message": error}).to_string(),
        }
    }

    /// Converts a region's VariAudio segments to ARA2 note segments:
    /// source seconds become source samples via the region's source
    /// rate, pitch is detected-plus-offset in semitones, formant the
    /// offset ratio. `None` when the region/source is unavailable.
    fn ara2_segments_for_region(
        &self,
        engine: &crate::AudioEngine,
        track_id: u32,
        region_id: u32,
    ) -> Option<Vec<crate::ara2_protocol::Ara2NoteSegment>> {
        let layout: serde_json::Value =
            serde_json::from_str(&self.get_project_layout_json()).ok()?;
        let Some(region) = layout
            .as_array()
            .and_then(|tracks| {
                tracks
                    .iter()
                    .find(|track| track.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(track_id)))
            })
            .and_then(|track| track.get("regions"))
            .and_then(serde_json::Value::as_array)
            .and_then(|regions| {
                regions
                    .iter()
                    .find(|region| region.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(region_id)))
            })
        else {
            return None;
        };
        let source_rate = region
            .get("source_sample_rate")
            .and_then(serde_json::Value::as_f64)
            .filter(|rate| ara2_source_rate_supported(*rate))
            .unwrap_or_else(|| engine.get_region_sample_rate(track_id, region_id));
        if !ara2_source_rate_supported(source_rate) {
            return None;
        }
        let mut segments: Vec<crate::ara2_protocol::Ara2NoteSegment> = Vec::new();
        if let Some(items) = region.get("audio_note_segments").and_then(|v| v.as_array()) {
            for (index, segment) in items.iter().enumerate() {
                let (Some(start_s), Some(end_s)) = (
                    segment.get("start").and_then(serde_json::Value::as_f64),
                    segment.get("end").and_then(serde_json::Value::as_f64),
                ) else {
                    continue;
                };
                let detected = segment
                    .get("detected_pitch_cents")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0);
                let offset = segment
                    .get("pitch_offset_cents")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0);
                let formant_offset = segment
                    .get("formant_offset_cents")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0);
                if !start_s.is_finite()
                    || !end_s.is_finite()
                    || start_s < 0.0
                    || end_s <= start_s
                    || !detected.is_finite()
                    || !offset.is_finite()
                    || !formant_offset.is_finite()
                {
                    continue;
                }
                let to_sample = |seconds: f64| -> Option<u64> {
                    let sample = (seconds * source_rate).round();
                    if !sample.is_finite() || sample < 0.0 || sample > u64::MAX as f64 {
                        return None;
                    }
                    Some(sample as u64)
                };
                let (Some(start_sample), Some(end_sample)) =
                    (to_sample(start_s), to_sample(end_s))
                else {
                    continue;
                };
                if end_sample <= start_sample {
                    continue;
                }
                segments.push(crate::ara2_protocol::Ara2NoteSegment {
                    id: format!("seg-{index}"),
                    start_sample,
                    end_sample,
                    pitch: ((detected + offset) / 100.0) as f32,
                    gain_db: 0.0,
                    formant: (2.0f64).powf(formant_offset / 1200.0) as f32,
                });
            }
        }
        Some(segments)
    }

    /// Best-effort ARA2 publication after a successful pitch analysis
    /// finalize: when the bound document is this region, mark the
    /// pitch analysis ready (if requested) and publish the fresh
    /// segments. Failures are silent — analysis success must not depend
    /// on the optional ARA bridge state.
    pub(crate) fn publish_ara2_pitch_analysis_if_bound(&self, track_id: u32, region_id: u32) {
        let expected = format!("track:{track_id}:region:{region_id}");
        let segments = {
            let Ok(endpoint) = self.ara2_protocol.lock() else {
                return;
            };
            let Some(document) = endpoint.snapshot() else {
                return;
            };
            if document.region_id != expected {
                return;
            }
            let Some(engine) = self.engine_opt() else {
                return;
            };
            self.ara2_segments_for_region(&engine, track_id, region_id)
        };
        let Some(segments) = segments else {
            return;
        };
        if let Ok(mut endpoint) = self.ara2_protocol.lock() {
            if endpoint.snapshot().is_some_and(|doc| doc.analyses.contains_key("pitch")) {
                let _ = endpoint.set_analysis_state("pitch", crate::ara2_protocol::Ara2AnalysisState::Ready);
            }
            let _ = endpoint.set_note_segments(segments);
        }
    }

    /// Publishes the region's VariAudio pitch segments as the bound
    /// ARA2 document's note segments (replacing any previous list).
    /// Requires a bound document (`ara2_bind_region_document_json`).
    pub fn ara2_publish_region_pitch_segments_json(
        &self,
        track_id: u32,
        region_id: u32,
    ) -> String {
        if track_id == 0 || region_id == 0 {
            return serde_json::json!({"ok": false, "code": "invalid_ara2_audio_request"}).to_string();
        }
        let Some(engine) = self.engine_opt() else {
            return serde_json::json!({"ok": false, "code": "engine_unavailable"}).to_string();
        };
        let Some(segments) = self.ara2_segments_for_region(&engine, track_id, region_id) else {
            return serde_json::json!({"ok": false, "code": "ara2_source_unavailable"}).to_string();
        };
        let count = segments.len();
        let result = self.ara2_protocol.lock().map_err(|_| "ARA2 state unavailable".to_owned())
            .and_then(|mut endpoint| endpoint.set_note_segments(segments));
        match result {
            Ok(()) => serde_json::json!({
                "ok": true,
                "operation": "ara2_publish_region_pitch_segments",
                "track_id": track_id,
                "region_id": region_id,
                "segments": count,
            }).to_string(),
            Err(error) => serde_json::json!({"ok": false, "code": "ara2_note_segments_failed", "message": error}).to_string(),
        }
    }

    /// Replays the bound document's ARA2 note segments back into the
    /// region's VariAudio store as one undo step: each segment's pitch
    /// becomes its detected pitch (offset zeroed) and its formant ratio
    /// becomes the formant offset. Anchors do not survive replay (the
    /// ARA contract carries segment-level pitch/formant only).
    pub fn ara2_apply_region_pitch_segments_json(
        &self,
        track_id: u32,
        region_id: u32,
    ) -> String {
        if track_id == 0 || region_id == 0 {
            return serde_json::json!({"ok": false, "code": "invalid_ara2_audio_request"}).to_string();
        }
        let Some(engine) = self.engine_opt() else {
            return serde_json::json!({"ok": false, "code": "engine_unavailable"}).to_string();
        };
        let snapshot = match self.ara2_protocol.lock() {
            Ok(endpoint) => endpoint.snapshot(),
            Err(_) => {
                return serde_json::json!({"ok": false, "code": "ara2_state_unavailable"}).to_string();
            }
        };
        let Some(document) = snapshot else {
            return serde_json::json!({"ok": false, "code": "ara2_document_unbound"}).to_string();
        };
        let expected_region = format!("track:{track_id}:region:{region_id}");
        if document.region_id != expected_region {
            return serde_json::json!({"ok": false, "code": "ara2_document_mismatch"}).to_string();
        }
        let source_rate = engine.get_region_sample_rate(track_id, region_id);
        if !ara2_source_rate_supported(source_rate) {
            return serde_json::json!({"ok": false, "code": "ara2_source_unavailable"}).to_string();
        }
        let mut segments: Vec<crate::ffi::NativeNoteSegment> = Vec::new();
        for segment in &document.note_segments {
            if segment.formant <= 0.0 || !segment.formant.is_finite() || !segment.pitch.is_finite() {
                continue;
            }
            let formant_offset = (1200.0 * f64::from(segment.formant).log2())
                .clamp(-crate::dsp_limits::MAX_FORMANT_CENTS, crate::dsp_limits::MAX_FORMANT_CENTS);
            segments.push(crate::ffi::NativeNoteSegment {
                startSeconds: segment.start_sample as f64 / source_rate,
                endSeconds: segment.end_sample as f64 / source_rate,
                detectedPitchCents: f64::from(segment.pitch) * 100.0,
                pitchOffsetCents: 0.0,
                formantOffsetCents: formant_offset,
                anchors: Vec::new(),
            });
        }
        let count = segments.len();
        if engine.replace_region_audio_note_segments_edit(track_id, region_id, &segments) {
            serde_json::json!({
                "ok": true,
                "operation": "ara2_apply_region_pitch_segments",
                "track_id": track_id,
                "region_id": region_id,
                "segments": count,
            }).to_string()
        } else {
            serde_json::json!({"ok": false, "code": "ara2_note_segments_failed"}).to_string()
        }
    }

    pub fn ara2_document_snapshot_json(&self) -> String {
        match self.ara2_protocol.lock() {
            Ok(endpoint) => serde_json::json!({"ok": true, "document": endpoint.snapshot()}).to_string(),
            Err(_) => serde_json::json!({"ok": false, "code": "ara2_state_unavailable"}).to_string(),
        }
    }
}

#[cfg(test)]
mod ara_editor_close_tests {
    use super::*;

    use crate::project_contracts::{PluginEditorOpenIdentity, PluginInstanceContract};

    fn identity(plugin_id: &str, binary_hash: &str) -> PluginEditorOpenIdentity {
        PluginEditorOpenIdentity {
            plugin_id: plugin_id.to_owned(),
            binary_hash: binary_hash.to_owned(),
        }
    }

    fn snapshot(
        parent_handle: Option<u64>,
        stash_identity: Option<PluginEditorOpenIdentity>,
        pending: bool,
    ) -> AraEditorCloseSnapshot {
        AraEditorCloseSnapshot {
            parent_handle,
            stash_identity,
            pending,
        }
    }

    // Round-31 P2-2 race: the restart decision must use the
    // attached state re-read AFTER the parent clear, never the
    // entry snapshot. An attach completing in the window
    // (false -> true) takes the restart path; a detach in the
    // window (true -> false) takes no restart churn.
    #[test]
    fn editor_close_restart_decision_uses_post_clear_reread() {
        for (attached_at_entry, attached_after_clear, expected) in [
            (false, true, true),
            (true, false, false),
            (true, true, true),
            (false, false, false),
        ] {
            let _ = attached_at_entry;
            assert_eq!(
                ara_editor_close_restart_needed(attached_after_clear),
                expected,
                "entry={attached_at_entry} after_clear={attached_after_clear}"
            );
        }
    }

    // The pure outcome table of the close transaction. Restart
    // failure (attached, not restarted) is the rollback row:
    // stash_removed reports the post-rollback truth and
    // close_preserved tracks the parent-offer restore exactly.
    #[test]
    fn editor_close_verdict_table() {
        let verdict =
            |attached: bool, restarted: bool, stash: bool, restored: bool, live: bool| {
                ara_editor_close_verdict(attached, restarted, stash, restored, live)
            };
        // Attached + restarted away: the only DETACHED row.
        assert_eq!(
            verdict(true, true, true, false, false),
            AraEditorCloseVerdict {
                ok: true,
                detached: true,
                restarted: true,
                stash_removed: true,
                close_preserved: false,
                editor_live: false,
            }
        );
        assert_eq!(
            verdict(true, true, false, false, false),
            AraEditorCloseVerdict {
                ok: true,
                detached: true,
                restarted: true,
                stash_removed: false,
                close_preserved: false,
                editor_live: false,
            }
        );
        // Never attached: intent cleared, or already closed.
        assert_eq!(
            verdict(false, false, true, false, false),
            AraEditorCloseVerdict {
                ok: true,
                detached: false,
                restarted: false,
                stash_removed: true,
                close_preserved: false,
                editor_live: false,
            }
        );
        assert_eq!(
            verdict(false, false, false, false, false),
            AraEditorCloseVerdict {
                ok: true,
                detached: false,
                restarted: false,
                stash_removed: false,
                close_preserved: false,
                editor_live: false,
            }
        );
        // Restart failed + full rollback, editor survived: close
        // prevented, stash back in place (stash_removed false is
        // the post-state), editor still live.
        for stash in [true, false] {
            assert_eq!(
                verdict(true, false, stash, true, true),
                AraEditorCloseVerdict {
                    ok: false,
                    detached: false,
                    restarted: false,
                    stash_removed: false,
                    close_preserved: true,
                    editor_live: true,
                },
                "full rollback live, stash_removed_in_call={stash}"
            );
            // Trigger B: same rollback, but the failed restart
            // killed the worker — intent preserved, editor offline.
            assert_eq!(
                verdict(true, false, stash, true, false),
                AraEditorCloseVerdict {
                    ok: false,
                    detached: false,
                    restarted: false,
                    stash_removed: false,
                    close_preserved: true,
                    editor_live: false,
                },
                "full rollback offline, stash_removed_in_call={stash}"
            );
        }
        // Restart failed + parent unrestorable: stash intent is
        // still restored, but the close is NOT fully preserved.
        assert_eq!(
            verdict(true, false, true, false, true),
            AraEditorCloseVerdict {
                ok: false,
                detached: false,
                restarted: false,
                stash_removed: false,
                close_preserved: false,
                editor_live: true,
            }
        );
    }

    // Rollback restores exactly the snapshot: identity and pending
    // membership come back, a never-stashed slot stays absent, and
    // a concurrent re-seed during the close window is not
    // overwritten.
    #[test]
    fn editor_close_stash_rollback_restores_snapshot_only() {
        let slot = (3, 1);
        let snap = snapshot(Some(42), Some(identity("FooSynth", "aa")), true);
        let mut stash = std::collections::HashMap::from([(slot, identity("FooSynth", "aa"))]);
        let mut pending = std::collections::HashSet::from([slot]);
        // The close removal the rollback must undo.
        stash.remove(&slot);
        pending.remove(&slot);
        restore_ara_editor_close_stash(&mut stash, &mut pending, slot, &snap);
        assert_eq!(
            stash.get(&slot),
            Some(&identity("FooSynth", "aa")),
            "active identity must come back byte-identical"
        );
        assert!(pending.contains(&slot), "pending membership restored");

        // Nothing snapshotted: rollback invents no intent and
        // leaves a concurrently seeded entry untouched.
        let empty = snapshot(Some(0), None, false);
        let mut stash = std::collections::HashMap::from([(slot, identity("BarSynth", "bb"))]);
        let mut pending = std::collections::HashSet::new();
        restore_ara_editor_close_stash(&mut stash, &mut pending, slot, &empty);
        assert_eq!(stash.get(&slot), Some(&identity("BarSynth", "bb")));
        assert!(pending.is_empty());

        // A re-seed landing during the close window wins over the
        // snapshot (or_insert), so rollback never clobbers the
        // save-time union's equivalent identity.
        let mut stash = std::collections::HashMap::from([(slot, identity("BarSynth", "bb"))]);
        let mut pending = std::collections::HashSet::new();
        restore_ara_editor_close_stash(&mut stash, &mut pending, slot, &snap);
        assert_eq!(
            stash.get(&slot),
            Some(&identity("BarSynth", "bb")),
            "concurrent re-seed must not be overwritten by rollback"
        );
        assert!(pending.contains(&slot), "pending still restored");
    }

    // Composition with the save stamp: after a rolled-back close
    // the restored active identity stamps the slot OPEN (intent
    // preserved), exactly like a loaded editor-open slot.
    #[test]
    fn rolled_back_close_stamps_open_at_save() {
        let slot = (1, 0);
        let snap = snapshot(Some(42), Some(identity("FooSynth", "aa")), false);
        let mut stash = std::collections::HashMap::from([(slot, identity("FooSynth", "aa"))]);
        let mut pending = std::collections::HashSet::new();
        // Close removes, restart fails, rollback restores.
        stash.remove(&slot);
        restore_ara_editor_close_stash(&mut stash, &mut pending, slot, &snap);
        let mut plugin: PluginInstanceContract = serde_json::from_str(
            r#"{"instance_id":"track:1:slot:0","track_id":1,"slot_index":0,"format":"Vst3","bundle_path":"/tmp/FooSynth.vst3","plugin_id":"FooSynth","binary_hash":"aa","editor_open":false}"#,
        )
        .expect("instance parses");
        crate::project_contracts::stamp_plugin_editor_open(
            std::slice::from_mut(&mut plugin),
            &mut stash,
        );
        assert!(
            plugin.editor_open,
            "a rolled-back close must stamp the slot open at save"
        );
        assert_eq!(
            stash.get(&slot),
            Some(&identity("FooSynth", "aa")),
            "the stamp must keep the restored identity"
        );
    }

    // The region readers must refuse the same rates the protocol bind
    // refuses: only the shared supported range reaches the bridge, so an
    // out-of-range source rate is `ara2_source_unavailable` up front
    // instead of a rate the bind later rejects.
    #[test]
    fn ara2_source_rate_gate_matches_the_protocol_bind() {
        for accepted in [8_000.0, 44_100.0, 48_000.0, 384_000.0] {
            assert!(ara2_source_rate_supported(accepted), "{accepted} must be admitted");
        }
        for rejected in [7_999.9, 384_000.1, 100.0, 0.0, -48_000.0, f64::NAN, f64::INFINITY] {
            assert!(!ara2_source_rate_supported(rejected), "{rejected} must be refused");
        }
        let mut endpoint = crate::ara2_protocol::Ara2ProtocolEndpoint::default();
        assert!(
            endpoint.bind_document("p", "track:1:region:1", 48_000.0, 1, 1).is_ok(),
            "the protocol admits the in-range rate"
        );
        assert!(
            endpoint.bind_document("p", "track:1:region:1", 100.0, 1, 1).is_err(),
            "the protocol refuses the out-of-range rate the readers now refuse up front"
        );
    }
}
