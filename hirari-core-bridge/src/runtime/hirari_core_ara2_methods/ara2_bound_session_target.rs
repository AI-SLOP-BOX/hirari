

impl HirariCore {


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
}
