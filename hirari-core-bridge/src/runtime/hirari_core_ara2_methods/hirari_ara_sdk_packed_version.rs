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
}include!("ara2_sdk_info_json.rs");
include!("ara2_bound_session_target.rs");
include!("ara2_close_editor_json.rs");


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
