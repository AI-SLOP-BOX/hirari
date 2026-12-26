use crate::ameui::*;

/// DSP load as a CPU percentage. Core semantics (see
/// `RuntimeHealthSnapshot::state`): `dsp_load` is a fraction of the
/// audio budget — 1.0 is a full budget and already a Fault, >0.8 is
/// Degraded — so percent is load × 100, clamped to the same 0..=4
/// display range the snapshot publishes. Non-finite loads display 0
/// rather than a fabricated percentage.
fn dsp_cpu_percent(dsp_load: f32) -> f32 {
    if dsp_load.is_finite() {
        dsp_load.clamp(0.0, 4.0) * 100.0
    } else {
        0.0
    }
}

/// Parses the `ok` field of a Core JSON result. Substring checks on
/// serialized JSON (`contains("\"ok\":true")`) are brittle against
/// key ordering/spacing, so every success decision goes through here.
fn json_result_ok(result: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(result)
        .ok()
        .and_then(|value| value["ok"].as_bool())
        .unwrap_or(false)
}

/// Renders the honest status line for an ARA CLOSE press from the
/// Core result JSON. Only a `detached: true` result (a live-attached
/// editor restarted away) may claim DETACHED; a slot that was never
/// attached says so (distinguishing a cleared saved open intent
/// from an already-closed slot), and any `ok: false` is a failure.
/// Round-31 P2-2: a failure whose close was rolled back
/// (`close_preserved: true` — stash identity and parent offer
/// restored after a failed detach restart) says the editor is kept
/// open instead of leaving the user to guess from raw JSON; a
/// restart failure that could not fully roll back
/// (`ara2_editor_close_restart_failed` without preservation) says
/// the rollback was incomplete while the stash intent was kept.
fn ara_editor_close_status(result: &str) -> String {
    let value: serde_json::Value = serde_json::from_str(result).unwrap_or_default();
    if value.get("ok").and_then(|value| value.as_bool()) != Some(true) {
        if value
            .get("close_preserved")
            .and_then(|value| value.as_bool())
            == Some(true)
        {
            // Trigger B (round-36): intent preserved but the failed
            // restart killed the worker — the editor is offline, not
            // "kept open". Absent editor_live (older core JSON) keeps
            // the historical wording.
            if value.get("editor_live").and_then(|value| value.as_bool()) == Some(false) {
                return format!(
                    "ARA EDITOR CLOSE FAILED · CLOSE PREVENTED · EDITOR OFFLINE \
                     (open intent kept; re-attaches on worker restart) · {result}"
                );
            }
            return format!(
                "ARA EDITOR CLOSE FAILED · CLOSE PREVENTED · EDITOR KEPT OPEN · {result}"
            );
        }
        if value.get("code").and_then(|value| value.as_str())
            == Some("ara2_editor_close_restart_failed")
        {
            return format!(
                "ARA EDITOR CLOSE FAILED · RESTART FAILED · ROLLBACK INCOMPLETE · OPEN INTENT KEPT · {result}"
            );
        }
        return format!("ARA EDITOR CLOSE FAILED · {result}");
    }
    if value.get("detached").and_then(|value| value.as_bool()) == Some(true) {
        format!("ARA EDITOR CLOSED · DETACHED · {result}")
    } else if value.get("stash_removed").and_then(|value| value.as_bool()) == Some(true) {
        format!("ARA EDITOR CLOSED · NOT ATTACHED · OPEN INTENT CLEARED · {result}")
    } else {
        format!("ARA EDITOR ALREADY CLOSED (NOT ATTACHED) · {result}")
    }
}

/// Parses `plugin_editor_open_slots_json` (`slots: [[track, slot],
/// …]`, the slots whose saved instance flags the editor open).
/// Malformed entries are skipped, never guessed.
fn parse_plugin_editor_open_slots(json: &str) -> Vec<(u32, u32)> {
    let value: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
    let Some(slots) = value.get("slots").and_then(serde_json::Value::as_array) else {
        return Vec::new();
    };
    slots
        .iter()
        .filter_map(|slot| {
            let pair = slot.as_array()?;
            let track_id = pair.first()?.as_u64()?;
            let plugin_index = pair.get(1)?.as_u64()?;
            Some((
                u32::try_from(track_id).ok()?,
                u32::try_from(plugin_index).ok()?,
            ))
        })
        .collect()
}

/// Parses the Core `load_generation` counter out of a
/// `plugin_editor_open_slots_json` envelope (round-34 P3-1). The
/// counter lives `pub(crate)` core-side and bumps only at project
/// commit points (load finalize, legacy load, backup restore, new
/// project, completed rollbacks) — never on in-project layout
/// edits — so it scopes the publish stamps/set to one loaded
/// project. This is the same read-only envelope precedent as the
/// mixer link scoping (`mixer_link_load_generation` in
/// `shell/mixer_pointer.rs`); the envelope is read fresh on every
/// `publish_ara_editor_parent` call, so the parse is never stale
/// across a load. `None` on a malformed/missing field: callers
/// then keep their previous stamps/set instead of guessing.
fn ara_editor_load_generation(slots_json: &str) -> Option<u64> {
    serde_json::from_str::<serde_json::Value>(slots_json)
        .ok()?
        .get("load_generation")?
        .as_u64()
}

/// Stored-open editor slots already re-attached this session,
/// keyed by core address + load generation + the raw slots
/// envelope: a load bumps the load generation (embedded in the
/// envelope, and recreates the workers), so the set resets even
/// when the slot list is identical — otherwise reloading the same
/// project in one session would never re-attach (round-25 P1-2).
/// Round-34 P3-1: the generation key is the envelope's
/// `load_generation`, NOT `project_generation()` (a layout hash —
/// any ordinary layout edit changed it and instantly cleared the
/// set, and with it the failure backoff). Ordinary edits now
/// leave the set (and the stamps) untouched; a load/rollback
/// commit clears both at once. Thread-local in the plugin-strip
/// idiom (the app struct stays untouched here).
/// A partial editor-close rollback (`parent_restored: false`, see
/// `ara_editor_apply_close_partial_rollback`) drops its slot from
/// the set so the next publish pass re-offers the parent (round-32
/// P2-1 residual).
type AraEditorOpenPublished = (
    usize,
    Option<u64>,
    String,
    std::collections::HashSet<(u32, u32)>,
);

thread_local! {
    static ARA_EDITOR_OPEN_PUBLISHED: std::cell::RefCell<AraEditorOpenPublished> =
        std::cell::RefCell::new((0, None, String::new(), std::collections::HashSet::new()));
}

/// The slot a partial editor-close rollback must re-offer its
/// parent for, parsed from the Core close result
/// (`ara2_close_editor_json`, post-round-31 transaction): the
/// detach restart failed (`ok: false`,
/// `code: ara2_editor_close_restart_failed`), the stash intent
/// was restored (`stash_restored: true` — the slot is back in the
/// editor-open stash), but the parent offer could NOT be
/// restored (`parent_restored: false` — it stays cleared at 0).
/// Every other verdict returns `None`: a full rollback
/// (`parent_restored: true`, offer back at the previous handle —
/// the still-attached worker is covered by the publish loop's
/// attached-skip), a setter failure that mutated nothing, and a
/// successful close all leave the published set untouched.
/// Malformed results (missing/non-`false` `parent_restored`,
/// missing slot ids) never guess.
fn ara_editor_close_partial_rollback_slot(result: &str) -> Option<(u32, u32)> {
    // Single source in the bridge (round-35 P3): the predicate lives
    // next to the close transaction that produces the verdict, so
    // stable-API embedders apply the identical invalidation instead
    // of re-deriving it from the JSON fields.
    HirariCore::ara2_close_partial_rollback_slot(result)
}

/// Drops a partial-rollback close's slot from the published set
/// (round-32 P2-1 residual): the stash restore makes the slots
/// envelope byte-identical to its pre-close text, so the
/// published-set keys (core, generation, envelope) are unchanged
/// and without this the slot would never pend again — the
/// still-attached worker masks the stranded parent-0 offer until
/// its next natural restart seeds 0, after which this envelope
/// never re-attaches the editor. Removing only this slot makes
/// the next publish pass re-offer the parent exactly once,
/// still gated by the slot's existing failure stamp (the stamps
/// are deliberately NOT cleared here, so a re-offer that fails
/// again backs off instead of storming) and leaving healthy
/// published slots untouched. Returns the dropped slot, or
/// `None` for every non-partial verdict (set untouched).
fn ara_editor_apply_close_partial_rollback(
    published: &mut AraEditorOpenPublished,
    result: &str,
) -> Option<(u32, u32)> {
    let slot = ara_editor_close_partial_rollback_slot(result)?;
    published.3.remove(&slot);
    Some(slot)
}

/// Thread-local side of `ara_editor_apply_close_partial_rollback`,
/// called by the ARA CLOSE button's status handling (the sole UI
/// caller of `ara2_close_editor_json`, on the same thread as the
/// publish poll that owns the set).
fn ara_editor_invalidate_published_after_close(result: &str) -> Option<(u32, u32)> {
    ARA_EDITOR_OPEN_PUBLISHED.with(|published| {
        ara_editor_apply_close_partial_rollback(&mut published.borrow_mut(), result)
    })
}

/// Syncs the published-set keys (core, load generation, envelope
/// — clearing the set on any change) and derives one poll's
/// pending slots: the envelope's slots not yet marked published.
/// An ordinary layout edit changes none of the keys (same core,
/// same load generation, byte-identical envelope), so published
/// slots stay published across edits (round-34 P3-1); a load bump
/// changes the generation (and the envelope text), clearing all.
fn ara_editor_pending_open_slots(
    published: &mut AraEditorOpenPublished,
    core_key: usize,
    generation: Option<u64>,
    slots_json: &str,
    slots: &[(u32, u32)],
) -> Vec<(u32, u32)> {
    if published.0 != core_key || published.1 != generation || published.2 != slots_json {
        published.0 = core_key;
        published.1 = generation;
        published.2 = slots_json.to_owned();
        published.3.clear();
    }
    slots
        .iter()
        .copied()
        .filter(|slot| !published.3.contains(slot))
        .collect()
}

/// Poll-counted retry window for a failed editor-parent publish
/// (round-28 P3-3): the attempt poll itself counts as the first poll
/// of the window, so a slot stamped at poll P is skipped on polls
/// P+1..=P+28 and retried at P+29 — the 30th publish call counting
/// the attempt (≈1s at the ~30 Hz poll). Without this, a slot whose
/// parent-set always fails consumed both failed attempts every poll
/// forever and starved every later pending slot.
const ARA_EDITOR_PARENT_FAILURE_BACKOFF_POLLS: u64 = 30;

/// True while `poll` is inside a failed slot's backoff window (see
/// `ARA_EDITOR_PARENT_FAILURE_BACKOFF_POLLS` for the exact counting:
/// stamped at poll P, in backoff through P+28, retried at P+29).
fn ara_editor_failure_in_backoff(last_fail_poll: u64, poll: u64) -> bool {
    // +1: the attempt poll is poll #1 of the 30-poll window. The
    // saturating subtraction keeps a (never-reset) counter edge in
    // backoff rather than retrying immediately.
    poll.saturating_sub(last_fail_poll).saturating_add(1) < ARA_EDITOR_PARENT_FAILURE_BACKOFF_POLLS
}

/// Whether an `ara2_set_editor_parent_json` result counts as a
/// successful publish for the publish loop. Core semantics
/// (`hirari_core_ara2_methods::ara2_set_editor_parent_json`):
/// `ok: true` means the handle was cached host-side and written to
/// the live mailbox (`set_ara_editor_parent_handle` always applies);
/// `restarted` is the subsequent `sandbox_restart(force: true)`
/// result. The attach itself happens when the worker binds at
/// load/next restart, so a running worker whose restart was refused
/// or failed (`restarted: false` — unhealthy worker, deferred
/// release, spawn/state-replay failure) does NOT rebind under the
/// new parent. Only `restarted: true` (the rebind was kicked off;
/// attach completes asynchronously) or an already-attached view
/// counts as published-class; `ok: true` + `restarted: false` +
/// unattached is a failure for backoff purposes, so the slot is
/// retried after the backoff instead of being marked published and
/// never re-attached. (`restarted` is always present on the Core
/// `ok: true` path; a missing/non-true field reads as not restarted.)
/// Round-34 P3-2: the publish loop consumes the finer
/// `ara_editor_parent_outcome` split instead — `restarted: true`
/// alone is tracked as restarted-but-unverified and only becomes
/// published once a later poll confirms the attachment (or a
/// stamped failure when the verification window expires).
fn ara_editor_parent_result_published(result: &str, attached: bool) -> bool {
    let value: serde_json::Value = serde_json::from_str(result).unwrap_or_default();
    if value.get("ok").and_then(|value| value.as_bool()) != Some(true) {
        return false;
    }
    value.get("restarted").and_then(|value| value.as_bool()) == Some(true) || attached
}

/// Three-way verdict for one parent-set attempt (round-34 P3-2).
/// `ara_editor_parent_result_published` conflates "the restart was
/// kicked off" with "the editor is attached": attach completes
/// asynchronously after the restart, and if editor creation then
/// fails in the worker the slot was nevertheless marked published
/// for the whole envelope and never retried. The publish loop now
/// splits the middle case out: a restarted-but-not-yet-attached
/// slot is tracked as unverified (see
/// `AraEditorPublishFailures::unverified_restart_poll`) and only
/// marked published once a later poll's attached read confirms
/// it, or converted to a stamped failure when the verification
/// window expires unattached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AraEditorParentOutcome {
    /// `ok: true` and the view is attached — verified published.
    Published,
    /// `ok: true`, restart kicked off, not (yet) attached.
    RestartedUnverified,
    /// Anything else: `ok: false`, or `ok: true` with neither a
    /// restart nor an attachment (the running worker never
    /// rebinds under the cached parent).
    Failed,
}

/// Classifies one parent-set result. `Published` requires the
/// attached read; a restart alone is only `RestartedUnverified`.
/// Built on `ara_editor_parent_result_published` so the two
/// helpers share one `ok`/`restarted` reading.
fn ara_editor_parent_outcome(result: &str, attached: bool) -> AraEditorParentOutcome {
    if !ara_editor_parent_result_published(result, attached) {
        AraEditorParentOutcome::Failed
    } else if attached {
        AraEditorParentOutcome::Published
    } else {
        // Published-classified without attachment can only be the
        // `restarted: true` arm of the helper above.
        AraEditorParentOutcome::RestartedUnverified
    }
}

/// Failure stamps + monotonic poll counter for the editor-parent
/// publish loop (round-28 P3-3 negative cache): slot → poll of its
/// last failed parent-set attempt, plus the per-call poll counter
/// (incremented once per `publish_ara_editor_parent` call). Keyed
/// by core + load generation (parsed from the slots envelope,
/// round-34 P3-1) like the published set: a load/rollback commit
/// clears the stamps at once, while ordinary layout edits (which
/// used to change the layout-hash `project_generation()` key and
/// wipe every stamp, defeating the backoff) leave them untouched.
/// Stamps deliberately survive envelope-only changes (they expire
/// within the backoff window anyway) and are cleared per-slot on
/// success or an attached-skip.
///
/// Round-34 P3-2: `unverified_restart_poll` tracks slots whose
/// parent-set restarted the worker (`ok: true`, `restarted: true`)
/// but whose editor view had not attached when the attempt
/// returned — slot → poll of that restart. Such slots are NOT
/// marked published; later polls re-check the attached read (the
/// existing attached-skip, before any re-attempt, so a completed
/// attach publishes with no double restart), and a slot still
/// unattached when the verification window (the same 30-poll
/// backoff window) expires is converted to a stamped failure at
/// the expiry poll, so the normal backoff then gates its retry.
/// Entries for slots that leave the envelope linger until the
/// next load-generation sync clears the whole map (bounded by the
/// slot count, consulted only for pending slots).
struct AraEditorPublishFailures {
    core_key: usize,
    generation: Option<u64>,
    poll: u64,
    last_fail_poll: std::collections::HashMap<(u32, u32), u64>,
    unverified_restart_poll: std::collections::HashMap<(u32, u32), u64>,
}

thread_local! {
    static ARA_EDITOR_PARENT_FAILURES: std::cell::RefCell<AraEditorPublishFailures> =
        std::cell::RefCell::new(AraEditorPublishFailures {
            core_key: 0,
            generation: None,
            poll: 0,
            last_fail_poll: std::collections::HashMap::new(),
            unverified_restart_poll: std::collections::HashMap::new(),
        });
}

/// Advances the publish poll counter and returns the new value.
/// Called once per `publish_ara_editor_parent` call; monotonic for
/// the session (never reset with the stamp map, whose entries are
/// cleared on generation change instead).
fn ara_editor_next_publish_poll() -> u64 {
    ARA_EDITOR_PARENT_FAILURES.with(|failures| {
        let mut failures = failures.borrow_mut();
        failures.poll = failures.poll.wrapping_add(1);
        failures.poll
    })
}

/// Resets the failure stamps (+ unverified restarts) when the
/// core or load generation changed (a load recreates the
/// workers, so a pre-load failure must not back off the reloaded
/// slot; round-34 P3-1 also makes a rollback reload — same layout
/// bytes, bumped load generation — clear at once instead of
/// riding out the ≤29-poll stamp remainder). The poll counter
/// itself is monotonic and survives the reset. A `None`
/// generation (unparseable envelope) syncs nothing: stamps keep
/// their existing identity rather than being cleared on a guess.
/// Ordinary layout edits never reach here with a changed
/// generation, so stamps and their attempt schedule survive them
/// (the old layout-hash key cleared every stamp on any edit).
fn ara_editor_sync_failure_stamps(
    failures: &mut AraEditorPublishFailures,
    core_key: usize,
    generation: Option<u64>,
) {
    let Some(generation) = generation else {
        return;
    };
    if failures.core_key != core_key || failures.generation != Some(generation) {
        failures.core_key = core_key;
        failures.generation = Some(generation);
        failures.last_fail_poll.clear();
        failures.unverified_restart_poll.clear();
    }
}

/// Thread-local side of `ara_editor_sync_failure_stamps`.
fn ara_editor_sync_publish_failures(core_key: usize, generation: Option<u64>) {
    ARA_EDITOR_PARENT_FAILURES.with(|failures| {
        ara_editor_sync_failure_stamps(&mut failures.borrow_mut(), core_key, generation);
    });
}

fn ara_editor_slot_in_backoff(slot: (u32, u32), poll: u64) -> bool {
    ARA_EDITOR_PARENT_FAILURES.with(|failures| {
        failures
            .borrow()
            .last_fail_poll
            .get(&slot)
            .is_some_and(|last_fail_poll| ara_editor_failure_in_backoff(*last_fail_poll, poll))
    })
}

fn ara_editor_stamp_failure(slot: (u32, u32), poll: u64) {
    ARA_EDITOR_PARENT_FAILURES.with(|failures| {
        failures.borrow_mut().last_fail_poll.insert(slot, poll);
    });
}

fn ara_editor_clear_failure(slot: (u32, u32)) {
    ARA_EDITOR_PARENT_FAILURES.with(|failures| {
        failures.borrow_mut().last_fail_poll.remove(&slot);
    });
}

/// Records a restarted-but-unverified slot at `poll` (round-34
/// P3-2; the legacy first-slot path's side of the tracking — the
/// publish loop writes its own map entries in the loop shell).
fn ara_editor_record_unverified(slot: (u32, u32), poll: u64) {
    ARA_EDITOR_PARENT_FAILURES.with(|failures| {
        failures
            .borrow_mut()
            .unverified_restart_poll
            .insert(slot, poll);
    });
}

fn ara_editor_clear_unverified(slot: (u32, u32)) {
    ARA_EDITOR_PARENT_FAILURES.with(|failures| {
        failures.borrow_mut().unverified_restart_poll.remove(&slot);
    });
}

/// One poll's editor-open publish pass over `pending` (round-28
/// P3-3): the loop shell kept pure of Core calls so the budget /
/// backoff / attached-skip ordering is unit-testable with synthetic
/// attached/attempt outcomes. Budget: at most one successful
/// (restarting) attempt and at most two failed attempts per poll,
/// counting only ATTEMPTED slots — the legacy first-slot skip and
/// already-attached skips never consume budget, and neither do
/// backoff skips (that is what lets later slots be reached in the
/// same poll while earlier failures sit out their backoff).
/// Attached slots are checked before the backoff gate so a slot
/// that attached on its own during backoff is marked published
/// (and unstamped) at once.
///
/// Round-34 P3-2: `attempt_publish` returns the three-way
/// `AraEditorParentOutcome`. A `Published` verdict (attached)
/// marks the slot and ends the poll's restart budget, as before.
/// A `RestartedUnverified` verdict (restart kicked off, attach
/// still pending) records the slot in `unverified_restart_poll`
/// at this poll and is NOT marked published — it likewise ends
/// the restart budget for this poll. On later polls the slot
/// stays pending, so the attached check above verifies it with
/// no second restart; while still unattached and inside the
/// verification window (the same 30-poll counting as the failure
/// backoff) the slot is skipped without budget; at expiry it is
/// converted here to a stamped failure (`failures[slot] = poll`,
/// unverified entry dropped, no attempt this poll), after which
/// the ordinary backoff gates its retry. `first_slot_verified`
/// is only ever `Some` for a legacy publish that was verified
/// attached — an unverified legacy restart passes `None`, so the
/// token can never suppress this loop's verification/retry for
/// the first slot.
fn run_ara_editor_open_publish_loop<A, T, M>(
    pending: &[(u32, u32)],
    poll: u64,
    first_slot_verified: Option<(u32, u32)>,
    failures: &mut std::collections::HashMap<(u32, u32), u64>,
    unverified_restart_poll: &mut std::collections::HashMap<(u32, u32), u64>,
    mut is_attached: A,
    mut attempt_publish: T,
    mut mark_published: M,
) where
    A: FnMut((u32, u32)) -> bool,
    T: FnMut((u32, u32)) -> AraEditorParentOutcome,
    M: FnMut((u32, u32)),
{
    let mut failed_attempts = 0u32;
    for &slot in pending {
        if first_slot_verified == Some(slot) {
            failures.remove(&slot);
            unverified_restart_poll.remove(&slot);
            mark_published(slot);
            continue;
        }
        if is_attached(slot) {
            failures.remove(&slot);
            unverified_restart_poll.remove(&slot);
            mark_published(slot);
            continue;
        }
        if let Some(restart_poll) = unverified_restart_poll.get(&slot).copied() {
            if ara_editor_failure_in_backoff(restart_poll, poll) {
                // Verification window running: wait for the
                // async attach, spend no budget, no re-restart.
                continue;
            }
            // Window expired still unattached: the kicked-off
            // restart never produced an editor. Treat as a
            // failure — stamp at this poll so the ordinary
            // backoff gates the retry attempt — and do not
            // attempt again this poll.
            unverified_restart_poll.remove(&slot);
            failures.insert(slot, poll);
            continue;
        }
        if failures
            .get(&slot)
            .is_some_and(|last_fail_poll| ara_editor_failure_in_backoff(*last_fail_poll, poll))
        {
            continue;
        }
        match attempt_publish(slot) {
            AraEditorParentOutcome::Published => {
                failures.remove(&slot);
                unverified_restart_poll.remove(&slot);
                mark_published(slot);
                break;
            }
            AraEditorParentOutcome::RestartedUnverified => {
                failures.remove(&slot);
                unverified_restart_poll.insert(slot, poll);
                break;
            }
            AraEditorParentOutcome::Failed => {
                failures.insert(slot, poll);
                failed_attempts += 1;
                if failed_attempts >= 2 {
                    break;
                }
            }
        }
    }
}

/// Resolves the host native parent window handle through AmeUI's
/// typed primary-platform handle (#107): X11 Window ID (or Wayland
/// surface) on Linux, NSView pointer on macOS, via
/// `WindowManager::primary_platform_handle().as_u64()`. Returns 0
/// when no native window is registered (the headless test harness)
/// or the platform has no mapping here.
fn native_editor_parent_handle() -> u64 {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        ame_ui::app::WindowManager::primary_platform_handle().map_or(0, |handle| handle.as_u64())
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        0
    }
}

/// Bootstrap seed for the editor content scale: the current
/// backing-scale factor of the primary native window — the same
/// winit `Window::scale_factor` AmeUI itself sanitizes
/// (`valid_scale_factor`: non-finite/non-positive reads as 1.0
/// there; here 0.0 = unknown so the Core setter can ignore it).
/// Returns 0.0 when no native window is registered (headless test
/// harness). Since #128 delivered ScaleFactorChanged to the app,
/// this is read ONCE to seed `editor_content_scale` (no event
/// fires for the startup scale); after that the hook/event stash
/// is authoritative and the window is not polled per tick. The
/// Core side re-validates to `0.25..=8.0` before publishing into
/// the worker mailbox, so this stays a raw read.
fn native_editor_content_scale() -> f64 {
    ame_ui::app::WindowManager::native_window(ame_ui::app::PRIMARY_WINDOW_KEY)
        .map_or(0.0, |window| window.scale_factor())
}
