//! View cards for the AmeUI shell.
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
            if value
                .get("editor_live")
                .and_then(|value| value.as_bool())
                == Some(false)
            {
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

impl HirariAmeApp {
    /// Refreshes the cached native parent handle for editor attach.
    pub(crate) fn refresh_ara_editor_parent(&self) {
        self.ara_editor_parent.set(native_editor_parent_handle());
    }

    /// Publishes the resolved native parent handle to the first
    /// sandbox plug-in slot, once per session. The Core side caches
    /// the handle and restarts that worker so it rebinds and attaches
    /// its native editor view under this window. Afterwards, every
    /// slot whose saved instance flags the editor open (the Core
    /// editor-open stash) gets the same publish once per distinct
    /// slot set, so a reloaded project re-attaches the editors it
    /// was saved with — beyond the first slot — without a manual
    /// ARA PARENT press per slot. A failed publish (including
    /// `ok: true` with `restarted: false` on an unattached view)
    /// stamps the slot (round-28 P3-3): it is skipped for the
    /// backoff window instead of consuming the per-poll failure
    /// budget every poll, so later slots keep being reached.
    /// Round-34 P3-2: a restarted-but-unattached publish is not
    /// marked published for either the legacy first slot or the
    /// loop slots — it is tracked as unverified and verified by
    /// later polls' attached reads (expiry converts it to a
    /// stamped failure), so an async editor-creation failure no
    /// longer strands the slot for the whole envelope. The
    /// once-per-session legacy offer (`ara_editor_parent_published`)
    /// is still set on a kicked-off restart; the loop path owns
    /// the verification/retry from there.
    pub(crate) fn publish_ara_editor_parent(&mut self, core: &hirari_core_bridge::HirariCore) {
        // Every call advances the backoff clock (round-28 P3-3),
        // including calls that bail on a missing native handle below.
        let poll = ara_editor_next_publish_poll();
        let handle = self.ara_editor_parent.get();
        if handle == 0 {
            return;
        }
        let core_key = core as *const hirari_core_bridge::HirariCore as usize;
        // Round-34 P3-1: the slots envelope is read fresh on every
        // publish call (before the legacy attempt below, whose
        // parent-set cannot change the editor-open stash) and its
        // embedded `load_generation` keys both the failure stamps
        // and the published set — replacing the layout-hash
        // `project_generation()`, which an ordinary layout edit
        // changed (wiping stamps/backoff) while a byte-identical
        // rollback reload left it unchanged (stamps lingering up
        // to 29 polls). Load/rollback commits bump the counter
        // and clear at once; in-project edits never bump it.
        let slots_json = core.plugin_editor_open_slots_json();
        let generation = ara_editor_load_generation(&slots_json);
        ara_editor_sync_publish_failures(core_key, generation);
        let mut first_slot_verified: Option<(u32, u32)> = None;
        if !self.ara_editor_parent_published {
            if let Some(snapshot) = core.sandbox_snapshots().into_iter().next() {
                let slot = (snapshot.track_id, snapshot.plugin_index);
                // A slot in failure backoff is not re-attempted (and
                // not double-attempted by the open-slot loop below,
                // which gates on the same stamp).
                if !ara_editor_slot_in_backoff(slot, poll) {
                    let result = core.ara2_set_editor_parent_json(slot.0, slot.1, handle);
                    match ara_editor_parent_outcome(&result, false) {
                        AraEditorParentOutcome::RestartedUnverified => {
                            // Restart kicked off, attach pending
                            // (round-34 P3-2): the once-per-session
                            // legacy offer is spent, but the slot is
                            // NOT handed to the loop as published —
                            // record it unverified so the loop
                            // verifies/retries it instead of
                            // stranding it for the envelope.
                            self.ara_editor_parent_published = true;
                            ara_editor_clear_failure(slot);
                            ara_editor_record_unverified(slot, poll);
                        }
                        AraEditorParentOutcome::Published => {
                            // Unreachable with `attached: false`
                            // (Published requires the attached read);
                            // kept exhaustive rather than assumed.
                            self.ara_editor_parent_published = true;
                            first_slot_verified = Some(slot);
                            ara_editor_clear_failure(slot);
                            ara_editor_clear_unverified(slot);
                        }
                        AraEditorParentOutcome::Failed => {
                            if json_result_ok(&result) {
                                // ok:true but not restarted: published
                                // only if the view is attached under
                                // the cached parent already (see the
                                // helper's doc).
                                let view_state: serde_json::Value = serde_json::from_str(
                                    &core.ara2_editor_view_state_json(slot.0, slot.1),
                                )
                                .unwrap_or_default();
                                let attached =
                                    view_state.get("attached").and_then(|value| value.as_bool())
                                        == Some(true);
                                if ara_editor_parent_outcome(&result, attached)
                                    == AraEditorParentOutcome::Published
                                {
                                    self.ara_editor_parent_published = true;
                                    first_slot_verified = Some(slot);
                                    ara_editor_clear_failure(slot);
                                    ara_editor_clear_unverified(slot);
                                } else {
                                    ara_editor_stamp_failure(slot, poll);
                                }
                            } else {
                                ara_editor_stamp_failure(slot, poll);
                            }
                        }
                    }
                }
            }
        }
        let slots = parse_plugin_editor_open_slots(&slots_json);
        if slots.is_empty() {
            return;
        }
        let pending: Vec<(u32, u32)> = ARA_EDITOR_OPEN_PUBLISHED.with(|published| {
            ara_editor_pending_open_slots(
                &mut published.borrow_mut(),
                core_key,
                generation,
                &slots_json,
                &slots,
            )
        });
        if pending.is_empty() {
            return;
        }
        // Bounded restart storm (round-25 P2-4/D3/D4/D5, round-28
        // P3-3): at most one successful (restarting) publish per
        // poll, and at most two failed attempts per poll — counting
        // only ATTEMPTED slots. A slot whose parent-set always fails
        // is stamped and skipped for the backoff window (without
        // consuming budget), so later slots are reached in the same
        // poll instead of starving behind the first two failures
        // forever. Already-attached slots (and a verified legacy
        // first-slot publish above) are marked published without
        // another restart and do not consume the success budget;
        // a restarted-but-unverified slot is likewise not
        // re-restarted while its verification window runs
        // (round-34 P3-2). The loop shell itself is
        // `run_ara_editor_open_publish_loop`.
        let is_attached = |slot: (u32, u32)| {
            let view_state: serde_json::Value =
                serde_json::from_str(&core.ara2_editor_view_state_json(slot.0, slot.1))
                    .unwrap_or_default();
            view_state.get("attached").and_then(|value| value.as_bool()) == Some(true)
        };
        let attempt_publish = |slot: (u32, u32)| {
            // Scale before parent, mirroring the ARA PARENT button:
            // the parent setter restarts the worker, and the fresh
            // mapping seeds the cached scale for the rebind attach.
            let scale = native_editor_content_scale();
            if scale.is_finite() && scale > 0.0 {
                let _ = core.ara2_set_editor_content_scale_json(slot.0, slot.1, scale);
            }
            let result = core.ara2_set_editor_parent_json(slot.0, slot.1, handle);
            let outcome = ara_editor_parent_outcome(&result, false);
            if outcome != AraEditorParentOutcome::Failed {
                // RestartedUnverified (Published is unreachable with
                // `attached: false`): the caller tracks/verifies it
                // instead of marking the slot published (P3-2).
                return outcome;
            }
            if !json_result_ok(&result) {
                return AraEditorParentOutcome::Failed;
            }
            // ok:true but restarted:false (restart refused/failed):
            // published only if the view attached under the cached
            // parent in the meantime; otherwise the caller stamps
            // the failure and backs this slot off.
            let view_state: serde_json::Value =
                serde_json::from_str(&core.ara2_editor_view_state_json(slot.0, slot.1))
                    .unwrap_or_default();
            let attached =
                view_state.get("attached").and_then(|value| value.as_bool()) == Some(true);
            ara_editor_parent_outcome(&result, attached)
        };
        let mark_published = |slot: (u32, u32)| {
            ARA_EDITOR_OPEN_PUBLISHED.with(|published| {
                published.borrow_mut().3.insert(slot);
            });
        };
        ARA_EDITOR_PARENT_FAILURES.with(|failures| {
            // Holding the failures borrow across the pass is safe:
            // neither closure touches this thread-local (stamps are
            // written by the loop shell itself), and Core calls
            // never re-enter the publish loop.
            // Reborrow through `&mut` so the two map fields can be
            // borrowed disjointly for the pass (field borrows
            // through the `RefMut` deref cannot split).
            let failures = &mut *failures.borrow_mut();
            run_ara_editor_open_publish_loop(
                &pending,
                poll,
                first_slot_verified,
                &mut failures.last_fail_poll,
                &mut failures.unverified_restart_poll,
                is_attached,
                attempt_publish,
                mark_published,
            );
        });
    }

    /// Publishes the current window content scale to the first
    /// sandbox plug-in slot whenever it changes (monitor move /
    /// DPI change), mirroring the parent auto-publish slot choice.
    /// Called from the poll beside `publish_ara_editor_parent`.
    /// The Core setter caches the sanitized scale and mirrors it
    /// into the live worker mailbox; it never restarts the worker
    /// and never resizes host windows (the plug-in owns child
    /// sizing and answers on its next attach).
    pub(crate) fn publish_ara_editor_content_scale(
        &mut self,
        core: &hirari_core_bridge::HirariCore,
    ) {
        // Seed once from the native window (no ScaleFactorChanged
        // fires for the startup scale); afterwards the #128
        // hook/event stash is authoritative.
        if self.editor_content_scale <= 0.0 {
            self.editor_content_scale = native_editor_content_scale();
        }
        let scale = self.editor_content_scale;
        // Unknown (no native window) or unchanged: nothing to send.
        // The Core range check (0.25..=8.0) is the authority; this
        // pre-check only avoids re-publishing a known value.
        if !scale.is_finite()
            || scale <= 0.0
            || (scale as f32) == self.ara_editor_content_scale_published
        {
            return;
        }
        let Some(snapshot) = core.sandbox_snapshots().into_iter().next() else {
            return;
        };
        let result = core.ara2_set_editor_content_scale_json(
            snapshot.track_id,
            snapshot.plugin_index,
            scale,
        );
        if json_result_ok(&result) {
            self.ara_editor_content_scale_published = scale as f32;
        }
    }

    pub(crate) fn diagnostics_card_view(&self) -> View {
        // Diagnostics card (diagnostics page parity): engine, audio
        // drops/overruns, plugin sandbox health and range overflow.
        // Aboutattribution is intentionally not ported.
        let diagnostics_card = if let Some(core) = &self.core {
            let health = core.runtime_health_snapshot();
            let state = core.runtime_health_status_text();
            let overruns: u32 = core
                .sandbox_snapshots()
                .iter()
                .map(|snapshot| snapshot.mailbox_overruns)
                .sum();
            let drops = core.get_dropped_input_blocks();
            let failures = health.sandbox_failures;
            let watchdog = self.watchdog_trips.get();
            let recover_core = self.core.clone();
            let recover_status = self.status.clone();
            let recover_button = ButtonView::new("RECOVER")
                .action_id("diagnostics.recover")
                .secondary()
                .on_press(move |_| {
                    if let Some(core) = &recover_core {
                        let recovered = core.recover_sandboxed_plugins();
                        recover_status.set(format!(
                            "RECOVERY REQUESTED · {recovered} PLUGIN(S) RECOVERED"
                        ));
                    }
                });
            let cpu = dsp_cpu_percent(health.dsp_load);
            let range_label = if health.audio_range_overflow {
                "RANGE OVERFLOW"
            } else {
                "RANGE OK"
            };
            let ara_info: serde_json::Value =
                serde_json::from_str(&core.ara2_sdk_info_json()).unwrap_or_default();
            let ara_label = if ara_info["vendored"].as_bool() == Some(true) {
                format!(
                    "ARA SDK {} · {} · headers linked · host layout {} ({})",
                    ara_info["api_version"].as_str().unwrap_or("?"),
                    ara_info["license"].as_str().unwrap_or("?"),
                    if ara_info["host_layout_ok"].as_bool() == Some(true) {
                        "OK"
                    } else {
                        "MISMATCH"
                    },
                    if ara_info["verified"].as_bool() == Some(true) {
                        "verified"
                    } else {
                        "unverified"
                    }
                )
            } else {
                "ARA SDK · not vendored (SDK-neutral contract)".to_owned()
            };
            let mut rows = vec![
                View::HStack(vec![
                    icon("cpu"),
                    icon("latency"),
                    View::Text(format!("SYSTEM · {state}")),
                ]),
                View::HStack(vec![
                    View::Caption(format!("CPU {cpu:.0}%")),
                    View::Caption(format!("DROP {drops}")),
                    View::Caption(format!("OVERRUN {overruns}")),
                    View::Caption(format!("FAIL {failures}")),
                    View::Caption(format!("WATCHDOG {watchdog}")),
                    View::Caption(range_label.to_owned()),
                    recover_button.into(),
                ]),
            ];
            rows.push(View::HStack(vec![icon("audio"), View::Caption(ara_label)]));
            let editor_parent = self.ara_editor_parent.get();
            let editor_track = self.piano_track.get();
            let editor_plugin = self.selected_plugin.get();
            let editor_state: serde_json::Value = if editor_track != 0 {
                serde_json::from_str(&core.ara2_editor_view_state_json(editor_track, editor_plugin))
                    .unwrap_or_default()
            } else {
                serde_json::json!({})
            };
            let editor_flag = |key: &str| {
                editor_state
                    .get(key)
                    .and_then(|value| value.as_bool())
                    .unwrap_or(false)
            };
            let editor_size = |key: &str| {
                editor_state
                    .get(key)
                    .and_then(|value| value.as_u64())
                    .unwrap_or(0)
            };
            let editor_scale = editor_state
                .get("content_scale")
                .and_then(|value| value.as_f64())
                .unwrap_or(0.0);
            let editor_label = format!(
                "ARA EDITOR · parent {editor_parent:#x} · avail {} created {} notified {} attached {} · pref {}x{} req {}x{} scale {:.2} dirty {}",
                editor_flag("available"),
                editor_flag("created"),
                editor_flag("selection_notified"),
                editor_flag("attached"),
                editor_size("preferred_width"),
                editor_size("preferred_height"),
                editor_size("requested_width"),
                editor_size("requested_height"),
                editor_scale,
                editor_flag("resize_requested"),
            );
            let parent_core = self.core.clone();
            let parent_status = self.status.clone();
            let parent_state = self.ara_editor_parent.clone();
            let parent_button = ButtonView::new("ARA PARENT")
                .action_id("diagnostics.ara_parent")
                .secondary()
                .on_press(move |_| {
                    let handle = native_editor_parent_handle();
                    parent_state.set(handle);
                    if handle == 0 {
                        parent_status
                            .set("ARA EDITOR PARENT UNAVAILABLE (NO NATIVE WINDOW)".to_owned());
                    } else if let Some(core) = &parent_core {
                        // Publish the scale BEFORE the parent: the
                        // parent setter restarts the worker, and the
                        // fresh mapping seeds the cached scale so the
                        // rebind's attach forwards it to the view.
                        let scale = native_editor_content_scale();
                        if scale.is_finite() && scale > 0.0 {
                            let _ = core.ara2_set_editor_content_scale_json(
                                editor_track,
                                editor_plugin,
                                scale,
                            );
                        }
                        let result =
                            core.ara2_set_editor_parent_json(editor_track, editor_plugin, handle);
                        if json_result_ok(&result) {
                            parent_status.set(format!("ARA EDITOR PARENT SET · {result}"));
                        } else {
                            parent_status.set(format!("ARA EDITOR PARENT FAILED · {result}"));
                        }
                    }
                });
            // ACK RESIZE only while the plug-in has an unacked
            // resizeView request outstanding (dirty flag). Acking
            // clears the dirty flag in the worker mailbox and keeps
            // the requested size as last-known; observing the row
            // never acks implicitly.
            // ARA CLOSE: the explicit counterpart to ARA PARENT.
            // Clears the slot's cached parent offer, detaches a
            // live-attached editor, and removes the slot from the
            // Core editor-open stash so the next save stamps it
            // closed and the publish loop does not immediately
            // re-attach it. Reopening is the ARA PARENT press.
            let close_core = self.core.clone();
            let close_status = self.status.clone();
            let close_button = ButtonView::new("ARA CLOSE")
                .tooltip("Close plug-in editor and clear its saved open state")
                .action_id("diagnostics.ara_close_editor")
                .secondary()
                .on_press(move |_| {
                    if let Some(core) = &close_core {
                        // Batch 480: persist the live document
                        // archive before the close transaction
                        // (best-effort; a failed store never blocks
                        // the close).
                        let _ = core.ara2_store_bound_session_archive_json();
                        let result = core.ara2_close_editor_json(editor_track, editor_plugin);
                        // Round-32 P2-1 residual: a partial rollback
                        // (stash restored, parent offer left at 0)
                        // must drop this slot from the published set
                        // so the next publish pass re-offers the
                        // parent; the restored stash makes the slots
                        // envelope byte-identical, so the set would
                        // otherwise never pend the slot again. A
                        // full rollback leaves the set untouched.
                        let _ = ara_editor_invalidate_published_after_close(&result);
                        close_status.set(ara_editor_close_status(&result));
                    }
                });
            let mut editor_row = vec![icon("audio"), View::Caption(editor_label)];
            if editor_flag("resize_requested") {
                let ack_core = self.core.clone();
                let ack_status = self.status.clone();
                let ack_button = ButtonView::new("ACK RESIZE")
                    .action_id("diagnostics.ara_ack_resize")
                    .secondary()
                    .on_press(move |_| {
                        if let Some(core) = &ack_core {
                            let result =
                                core.ara2_ack_editor_resize_json(editor_track, editor_plugin);
                            if json_result_ok(&result) {
                                ack_status.set(format!("ARA EDITOR RESIZE ACKED · {result}"));
                            } else {
                                ack_status.set(format!("ARA EDITOR RESIZE ACK FAILED · {result}"));
                            }
                        }
                    });
                editor_row.push(ack_button.into());
            }
            editor_row.push(close_button.into());
            editor_row.push(parent_button.into());
            rows.push(View::HStack(editor_row));
            if health.audio_silent_fallback
                || matches!(health.audio_driver_status, "start-failed" | "unavailable")
            {
                rows.push(View::Caption(
                    "No audio path — check device, sample rate, buffer, cable.".to_owned(),
                ));
            }
            View::Card(rows)
        } else {
            View::Card(vec![View::HStack(vec![
                icon("cpu"),
                View::Text("SYSTEM · no engine".to_owned()),
            ])])
        };

        diagnostics_card
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect_labels(node: &ame_ui::view::ViewNode, out: &mut Vec<String>) {
        match &node.kind {
            ame_ui::view::ViewKind::Text(text) | ame_ui::view::ViewKind::Caption(text) => {
                out.push(text.clone())
            }
            ame_ui::view::ViewKind::Button { label, .. } => out.push(label.clone()),
            _ => {}
        }
        for child in &node.children {
            collect_labels(child, out);
        }
    }

    #[test]
    fn json_result_ok_parses_structured_ok() {
        assert!(json_result_ok(r#"{"ok":true,"restarted":true}"#));
        assert!(json_result_ok(r#"{"restarted":true,"ok":true}"#));
        assert!(!json_result_ok(r#"{"ok":false,"code":"no_slot"}"#));
        assert!(!json_result_ok(r#"{"code":"no_slot"}"#));
        assert!(!json_result_ok("not json"));
        assert!(!json_result_ok(""));
    }

    #[test]
    fn ara_editor_parent_result_published_requires_restarted_or_attached() {
        // Core `ok: true` shape (ara2_methods parent setter): the
        // handle is cached either way; `restarted` is the restart
        // outcome for a running worker.
        let restarted = r#"{"ok":true,"operation":"ara2_set_editor_parent","track_id":3,"plugin_index":0,"parent_handle":1234,"restarted":true}"#;
        let not_restarted = r#"{"ok":true,"operation":"ara2_set_editor_parent","track_id":3,"plugin_index":0,"parent_handle":1234,"restarted":false}"#;
        // A kicked-off restart counts as published-class (attach is
        // async; the loop's unverified tracking verifies it later).
        assert!(ara_editor_parent_result_published(restarted, false));
        assert!(ara_editor_parent_result_published(restarted, true));
        // Restart refused/failed + unattached: NOT published — the
        // running worker never rebinds under the cached parent.
        assert!(!ara_editor_parent_result_published(not_restarted, false));
        // ...unless the view is attached under the cached parent.
        assert!(ara_editor_parent_result_published(not_restarted, true));
        // Missing `restarted` reads as not restarted (conservative).
        assert!(!ara_editor_parent_result_published(r#"{"ok":true}"#, false));
        assert!(ara_editor_parent_result_published(r#"{"ok":true}"#, true));
        // Failures never count as published, attached or not.
        for failed in [
            r#"{"ok":false,"code":"ara2_editor_parent_failed","restarted":false}"#,
            r#"{"ok":false,"code":"ara2_sandbox_slot_unavailable"}"#,
            "not json",
            "",
        ] {
            assert!(!ara_editor_parent_result_published(failed, false));
            assert!(!ara_editor_parent_result_published(failed, true));
        }
    }

    #[test]
    fn ara_editor_failure_backoff_window_counts_attempt_poll() {
        // Stamped at poll 1 (attempt poll = poll #1 of the 30-poll
        // window): in backoff on the same poll and polls 2..=29,
        // retried at poll 30.
        assert!(ara_editor_failure_in_backoff(1, 1));
        for poll in 2..=29 {
            assert!(ara_editor_failure_in_backoff(1, poll), "poll {poll}");
        }
        assert!(!ara_editor_failure_in_backoff(1, 30));
        assert!(!ara_editor_failure_in_backoff(1, 31));
        // Same window at a later stamp.
        assert!(ara_editor_failure_in_backoff(100, 128));
        assert!(!ara_editor_failure_in_backoff(100, 129));
    }

    #[test]
    fn ara_editor_open_publish_loop_backs_off_failing_slot_until_retry_poll() {
        let bad = (3, 0);
        let mut failures = std::collections::HashMap::new();
        let mut unverified = std::collections::HashMap::new();
        let mut attempt_polls = Vec::new();
        for poll in 1..=30u64 {
            let attempts = std::cell::RefCell::new(Vec::new());
            let marks = std::cell::RefCell::new(Vec::new());
            run_ara_editor_open_publish_loop(
                &[bad],
                poll,
                None,
                &mut failures,
                &mut unverified,
                |_| false,
                |slot| {
                    attempts.borrow_mut().push(slot);
                    AraEditorParentOutcome::Failed
                },
                |slot| marks.borrow_mut().push(slot),
            );
            let attempts = attempts.into_inner();
            let marks = marks.into_inner();
            assert!(marks.is_empty(), "failing slot must never publish");
            if !attempts.is_empty() {
                assert_eq!(attempts, vec![bad]);
                attempt_polls.push(poll);
            }
            if (2..=29).contains(&poll) {
                assert!(attempts.is_empty(), "poll {poll} must be backed off");
            }
        }
        // Attempted at poll 1, skipped polls 2..29, retried poll 30.
        assert_eq!(attempt_polls, vec![1, 30]);
        assert_eq!(failures.get(&bad), Some(&30));
        assert!(unverified.is_empty(), "plain failures never unverified");
    }

    #[test]
    fn ara_editor_open_publish_loop_reaches_later_slots_after_failures() {
        let bad1 = (3, 0);
        let bad2 = (4, 0);
        let later = (5, 0);
        let mut failures = std::collections::HashMap::new();
        let mut unverified = std::collections::HashMap::new();

        // Poll 1: both failures are attempted (budget of 2), the
        // later slot is not reached this poll.
        let attempts = std::cell::RefCell::new(Vec::new());
        let marks = std::cell::RefCell::new(Vec::new());
        run_ara_editor_open_publish_loop(
            &[bad1, bad2, later],
            1,
            None,
            &mut failures,
            &mut unverified,
            |_| false,
            |slot| {
                attempts.borrow_mut().push(slot);
                AraEditorParentOutcome::Failed
            },
            |slot| marks.borrow_mut().push(slot),
        );
        assert_eq!(attempts.into_inner(), vec![bad1, bad2]);
        assert!(marks.into_inner().is_empty());

        // Poll 2: bad1/bad2 sit in backoff and consume no budget, so
        // the later slot is attempted (and publishes) in the SAME
        // poll instead of starving behind the two failures forever.
        let attempts = std::cell::RefCell::new(Vec::new());
        let marks = std::cell::RefCell::new(Vec::new());
        run_ara_editor_open_publish_loop(
            &[bad1, bad2, later],
            2,
            None,
            &mut failures,
            &mut unverified,
            |_| false,
            |slot| {
                attempts.borrow_mut().push(slot);
                if slot == later {
                    AraEditorParentOutcome::Published
                } else {
                    AraEditorParentOutcome::Failed
                }
            },
            |slot| marks.borrow_mut().push(slot),
        );
        assert_eq!(attempts.into_inner(), vec![later]);
        assert_eq!(marks.into_inner(), vec![later]);
        assert_eq!(failures.get(&bad1), Some(&1));
        assert_eq!(failures.get(&bad2), Some(&1));
        assert!(!failures.contains_key(&later));

        // Same-poll reach after a single failure: one failed attempt
        // does not stop the pass — the next slot is attempted at once.
        let mut failures = std::collections::HashMap::new();
        let mut unverified = std::collections::HashMap::new();
        let attempts = std::cell::RefCell::new(Vec::new());
        let marks = std::cell::RefCell::new(Vec::new());
        run_ara_editor_open_publish_loop(
            &[bad1, later],
            7,
            None,
            &mut failures,
            &mut unverified,
            |_| false,
            |slot| {
                attempts.borrow_mut().push(slot);
                if slot == later {
                    AraEditorParentOutcome::Published
                } else {
                    AraEditorParentOutcome::Failed
                }
            },
            |slot| marks.borrow_mut().push(slot),
        );
        assert_eq!(attempts.into_inner(), vec![bad1, later]);
        assert_eq!(marks.into_inner(), vec![later]);
        assert_eq!(failures.get(&bad1), Some(&7));
    }

    #[test]
    fn ara_editor_open_publish_loop_attached_and_first_slot_skips_cost_no_budget() {
        // Attached slot: marked published without any parent-set
        // attempt, its failure stamp cleared, and no budget spent —
        // the two failures after it still both get attempted.
        let attached = (3, 0);
        let bad1 = (4, 0);
        let bad2 = (5, 0);
        let bad3 = (6, 0);
        let mut failures = std::collections::HashMap::from([(attached, 9)]);
        let mut unverified = std::collections::HashMap::new();
        let attempts = std::cell::RefCell::new(Vec::new());
        let marks = std::cell::RefCell::new(Vec::new());
        run_ara_editor_open_publish_loop(
            &[attached, bad1, bad2, bad3],
            10,
            None,
            &mut failures,
            &mut unverified,
            |slot| slot == attached,
            |slot| {
                attempts.borrow_mut().push(slot);
                AraEditorParentOutcome::Failed
            },
            |slot| marks.borrow_mut().push(slot),
        );
        assert_eq!(attempts.into_inner(), vec![bad1, bad2]);
        assert_eq!(marks.into_inner(), vec![attached]);
        assert!(!failures.contains_key(&attached));
        assert_eq!(failures.get(&bad1), Some(&10));
        assert_eq!(failures.get(&bad2), Some(&10));
        assert!(!failures.contains_key(&bad3));

        // Verified legacy first-slot token: marked published
        // without an attached check or attempt, stamp cleared,
        // pass continues to the next slot in the same poll. (An
        // unverified legacy restart passes no token — see the
        // P3-2 tests below.)
        let first = (7, 0);
        let other = (8, 0);
        let mut failures = std::collections::HashMap::from([(first, 20)]);
        let mut unverified = std::collections::HashMap::from([(first, 19)]);
        let attached_checks = std::cell::RefCell::new(Vec::new());
        let attempts = std::cell::RefCell::new(Vec::new());
        let marks = std::cell::RefCell::new(Vec::new());
        run_ara_editor_open_publish_loop(
            &[first, other],
            20,
            Some(first),
            &mut failures,
            &mut unverified,
            |slot| {
                attached_checks.borrow_mut().push(slot);
                false
            },
            |slot| {
                attempts.borrow_mut().push(slot);
                AraEditorParentOutcome::Published
            },
            |slot| marks.borrow_mut().push(slot),
        );
        assert_eq!(attached_checks.into_inner(), vec![other]);
        assert_eq!(attempts.into_inner(), vec![other]);
        assert_eq!(marks.into_inner(), vec![first, other]);
        assert!(failures.is_empty());
        assert!(unverified.is_empty(), "verified token clears unverified");
    }

    #[test]
    fn ara_editor_parent_outcome_splits_restarted_unverified_from_published() {
        let restarted = r#"{"ok":true,"restarted":true}"#;
        let not_restarted = r#"{"ok":true,"restarted":false}"#;
        // Restart kicked off but not yet attached: unverified, not
        // published (round-34 P3-2) — the loop tracks and verifies.
        assert_eq!(
            ara_editor_parent_outcome(restarted, false),
            AraEditorParentOutcome::RestartedUnverified
        );
        assert_eq!(
            ara_editor_parent_outcome(restarted, true),
            AraEditorParentOutcome::Published
        );
        assert_eq!(
            ara_editor_parent_outcome(not_restarted, true),
            AraEditorParentOutcome::Published
        );
        assert_eq!(
            ara_editor_parent_outcome(not_restarted, false),
            AraEditorParentOutcome::Failed
        );
        assert_eq!(
            ara_editor_parent_outcome(r#"{"ok":true}"#, false),
            AraEditorParentOutcome::Failed
        );
        for failed in [r#"{"ok":false,"restarted":true}"#, "not json", ""] {
            assert_eq!(
                ara_editor_parent_outcome(failed, true),
                AraEditorParentOutcome::Failed,
                "failures never publish: {failed:?}"
            );
        }
    }

    #[test]
    fn ara_editor_load_generation_parses_envelope_and_sync_survives_layout_edits() {
        // Envelope parse (the mixer-link precedent, round-34 P3-1).
        assert_eq!(
            ara_editor_load_generation(r#"{"ok":true,"slots":[[3,0]],"load_generation":7}"#),
            Some(7)
        );
        assert_eq!(ara_editor_load_generation(r#"{"ok":true}"#), None);
        assert_eq!(ara_editor_load_generation("not json"), None);
        assert_eq!(
            ara_editor_load_generation(r#"{"load_generation":"7"}"#),
            None
        );

        let slot = (3, 0);
        let mut failures = AraEditorPublishFailures {
            core_key: 42,
            generation: Some(7),
            poll: 30,
            last_fail_poll: std::collections::HashMap::from([(slot, 1)]),
            unverified_restart_poll: std::collections::HashMap::from([(slot, 1)]),
        };
        // Ordinary layout edits between polls: only the layout
        // hash changed (no longer consulted), the load generation
        // stays 7 — stamps and unverified entries survive, so the
        // attempt schedule (backed off through poll 29, retry at
        // poll 30 for a poll-1 stamp) is unchanged.
        for _ in 0..5 {
            ara_editor_sync_failure_stamps(&mut failures, 42, Some(7));
            assert_eq!(failures.last_fail_poll.get(&slot), Some(&1));
            assert_eq!(failures.unverified_restart_poll.get(&slot), Some(&1));
        }
        assert!(ara_editor_failure_in_backoff(1, 29));
        assert!(!ara_editor_failure_in_backoff(1, 30));
        // An unparseable envelope (None) syncs nothing.
        ara_editor_sync_failure_stamps(&mut failures, 42, None);
        assert_eq!(failures.last_fail_poll.get(&slot), Some(&1));
        // A load bump clears both maps at once (the monotonic
        // poll counter survives); a core change clears too.
        ara_editor_sync_failure_stamps(&mut failures, 42, Some(8));
        assert!(failures.last_fail_poll.is_empty());
        assert!(failures.unverified_restart_poll.is_empty());
        assert_eq!(failures.generation, Some(8));
        assert_eq!(failures.poll, 30);
        failures.last_fail_poll.insert(slot, 40);
        ara_editor_sync_failure_stamps(&mut failures, 43, Some(8));
        assert!(failures.last_fail_poll.is_empty());
        assert_eq!(failures.core_key, 43);
    }

    #[test]
    fn ara_editor_stamps_and_published_survive_layout_edit_clear_on_load_bump() {
        let slot = (3, 0);
        let healthy = (5, 0);
        let slots = vec![slot, healthy];
        let envelope7 = r#"{"ok":true,"operation":"plugin_editor_open_slots","slots":[[3,0],[5,0]],"load_generation":7}"#;
        let envelope8 = r#"{"ok":true,"operation":"plugin_editor_open_slots","slots":[[3,0],[5,0]],"load_generation":8}"#;
        let generation7 = ara_editor_load_generation(envelope7);
        let generation8 = ara_editor_load_generation(envelope8);
        assert_eq!(generation7, Some(7));
        assert_eq!(generation8, Some(8));

        // Poll 1 attempt failed and stamped the slot; the healthy
        // slot is already published under envelope 7.
        let mut published: AraEditorOpenPublished = (
            42,
            generation7,
            envelope7.to_owned(),
            std::collections::HashSet::from([healthy]),
        );
        let mut failures = AraEditorPublishFailures {
            core_key: 42,
            generation: generation7,
            poll: 1,
            last_fail_poll: std::collections::HashMap::from([(slot, 1)]),
            unverified_restart_poll: std::collections::HashMap::new(),
        };
        // Layout edits on polls 2..=29 (load generation unchanged,
        // envelope byte-identical): neither the stamp nor the
        // published set clears, and the slot is never attempted.
        for poll in 2..=29u64 {
            ara_editor_sync_failure_stamps(&mut failures, 42, generation7);
            let pending =
                ara_editor_pending_open_slots(&mut published, 42, generation7, envelope7, &slots);
            assert_eq!(pending, vec![slot], "poll {poll}: only the slot pends");
            let attempts = std::cell::RefCell::new(Vec::new());
            run_ara_editor_open_publish_loop(
                &pending,
                poll,
                None,
                &mut failures.last_fail_poll,
                &mut failures.unverified_restart_poll,
                |_| false,
                |attempted| {
                    attempts.borrow_mut().push(attempted);
                    AraEditorParentOutcome::Failed
                },
                |marked| {
                    published.3.insert(marked);
                },
            );
            assert!(
                attempts.into_inner().is_empty(),
                "poll {poll}: layout edit must not clear the backoff"
            );
        }
        assert_eq!(failures.last_fail_poll.get(&slot), Some(&1));
        assert_eq!(published.3, std::collections::HashSet::from([healthy]));

        // Poll 30: the unchanged schedule retries the slot.
        ara_editor_sync_failure_stamps(&mut failures, 42, generation7);
        let pending =
            ara_editor_pending_open_slots(&mut published, 42, generation7, envelope7, &slots);
        let attempts = std::cell::RefCell::new(Vec::new());
        run_ara_editor_open_publish_loop(
            &pending,
            30,
            None,
            &mut failures.last_fail_poll,
            &mut failures.unverified_restart_poll,
            |_| false,
            |attempted| {
                attempts.borrow_mut().push(attempted);
                AraEditorParentOutcome::Failed
            },
            |marked| {
                published.3.insert(marked);
            },
        );
        assert_eq!(
            attempts.into_inner(),
            vec![slot],
            "poll 30 retry on schedule"
        );
        assert_eq!(failures.last_fail_poll.get(&slot), Some(&30));

        // Poll 31: a load bump (same slot list, load_generation 8)
        // clears the stamps AND the published set at once — the
        // slot is attempted immediately (not backed off to poll
        // 59) and the healthy slot pends again.
        ara_editor_sync_failure_stamps(&mut failures, 42, generation8);
        assert!(failures.last_fail_poll.is_empty(), "load clears stamps");
        let pending =
            ara_editor_pending_open_slots(&mut published, 42, generation8, envelope8, &slots);
        assert_eq!(pending, vec![slot, healthy], "load clears published set");
        let attempts = std::cell::RefCell::new(Vec::new());
        run_ara_editor_open_publish_loop(
            &pending,
            31,
            None,
            &mut failures.last_fail_poll,
            &mut failures.unverified_restart_poll,
            |_| false,
            |attempted| {
                attempts.borrow_mut().push(attempted);
                AraEditorParentOutcome::Published
            },
            |marked| {
                published.3.insert(marked);
            },
        );
        assert_eq!(attempts.into_inner(), vec![slot]);
        assert_eq!(published.3, std::collections::HashSet::from([slot]));
        let pending =
            ara_editor_pending_open_slots(&mut published, 42, generation8, envelope8, &slots);
        assert_eq!(pending, vec![healthy]);
    }

    #[test]
    fn ara_editor_restarted_never_attached_slot_retries_after_verification_window() {
        // Round-34 P3-2: restart at poll 1, never attaches.
        // Verification window polls 1..=29 (no attempt, no mark);
        // poll 30 converts to a stamped failure (still no attempt
        // that poll); backoff gates polls 31..=58; the retry
        // attempt lands at poll 59. The slot is never marked
        // published in between.
        let slot = (3, 0);
        let mut failures = std::collections::HashMap::new();
        let mut unverified = std::collections::HashMap::new();
        let mut attempt_polls = Vec::new();
        for poll in 1..=59u64 {
            let attempts = std::cell::RefCell::new(Vec::new());
            let marks = std::cell::RefCell::new(Vec::new());
            run_ara_editor_open_publish_loop(
                &[slot],
                poll,
                None,
                &mut failures,
                &mut unverified,
                |_| false,
                |attempted| {
                    attempts.borrow_mut().push(attempted);
                    AraEditorParentOutcome::RestartedUnverified
                },
                |marked| marks.borrow_mut().push(marked),
            );
            assert!(
                marks.into_inner().is_empty(),
                "poll {poll}: never-attached slot must never publish"
            );
            if !attempts.into_inner().is_empty() {
                attempt_polls.push(poll);
            }
            match poll {
                1 => assert_eq!(unverified.get(&slot), Some(&1)),
                29 => assert_eq!(unverified.get(&slot), Some(&1)),
                30 => {
                    assert!(unverified.is_empty(), "poll 30: window expired");
                    assert_eq!(failures.get(&slot), Some(&30), "poll 30: stamped");
                }
                58 => assert_eq!(failures.get(&slot), Some(&30)),
                _ => {}
            }
        }
        assert_eq!(attempt_polls, vec![1, 59]);
        assert_eq!(unverified.get(&slot), Some(&59));
        assert!(failures.is_empty(), "second kickoff clears the stamp");
    }

    #[test]
    fn ara_editor_restarted_slot_attached_later_publishes_once_without_double_restart() {
        let slot = (3, 0);
        let mut failures = std::collections::HashMap::new();
        let mut unverified = std::collections::HashMap::new();
        let mut published = std::collections::HashSet::new();
        let mut attempt_polls = Vec::new();

        // Poll 1: restart kicked off, not attached — unverified.
        run_ara_editor_open_publish_loop(
            &[slot],
            1,
            None,
            &mut failures,
            &mut unverified,
            |_| false,
            |attempted| {
                assert_eq!(attempted, slot);
                attempt_polls.push(1);
                AraEditorParentOutcome::RestartedUnverified
            },
            |marked| {
                published.insert(marked);
            },
        );
        assert!(published.is_empty(), "unverified restart must not publish");
        assert_eq!(unverified.get(&slot), Some(&1));

        // Poll 2: the async attach completed — the attached read
        // publishes the slot with NO second parent-set attempt.
        run_ara_editor_open_publish_loop(
            &[slot],
            2,
            None,
            &mut failures,
            &mut unverified,
            |_| true,
            |_| {
                attempt_polls.push(2);
                AraEditorParentOutcome::Published
            },
            |marked| {
                published.insert(marked);
            },
        );
        assert_eq!(published, std::collections::HashSet::from([slot]));
        assert!(unverified.is_empty());
        assert!(failures.is_empty());
        assert_eq!(attempt_polls, vec![1], "exactly one restart, no double");
    }

    #[test]
    fn ara_editor_unverified_legacy_first_slot_verifies_in_loop_without_token() {
        // Round-34 P3-2: the legacy first-slot restart at poll 1
        // was restarted-but-unverified, so no verified token is
        // handed over (token: None). The loop must not suppress
        // the slot: same poll it waits out the verification
        // window (no attempt/mark for the first slot) while still
        // reaching the next slot; once attached, a later poll
        // publishes it with no re-restart.
        let first = (7, 0);
        let other = (8, 0);
        let mut failures = std::collections::HashMap::new();
        let mut unverified = std::collections::HashMap::from([(first, 1u64)]);
        let attempts = std::cell::RefCell::new(Vec::new());
        let marks = std::cell::RefCell::new(Vec::new());
        run_ara_editor_open_publish_loop(
            &[first, other],
            1,
            None,
            &mut failures,
            &mut unverified,
            |_| false,
            |slot| {
                attempts.borrow_mut().push(slot);
                AraEditorParentOutcome::Published
            },
            |slot| marks.borrow_mut().push(slot),
        );
        assert_eq!(
            attempts.into_inner(),
            vec![other],
            "first slot waits for verification, next slot still reached"
        );
        assert_eq!(marks.into_inner(), vec![other]);
        assert_eq!(unverified.get(&first), Some(&1));

        // Poll 2: the legacy slot's editor attached — verified by
        // the loop's attached read, no second restart.
        let attempts = std::cell::RefCell::new(Vec::new());
        let marks = std::cell::RefCell::new(Vec::new());
        run_ara_editor_open_publish_loop(
            &[first],
            2,
            None,
            &mut failures,
            &mut unverified,
            |slot| slot == first,
            |slot| {
                attempts.borrow_mut().push(slot);
                AraEditorParentOutcome::Published
            },
            |slot| marks.borrow_mut().push(slot),
        );
        assert!(attempts.into_inner().is_empty(), "no double restart");
        assert_eq!(marks.into_inner(), vec![first]);
        assert!(unverified.is_empty());
    }

    #[test]
    fn dsp_cpu_percent_matches_core_load_semantics() {
        // 1.0 is a full audio budget (the health Fault threshold), so
        // it must read 100% — the old x25 scaling showed overload as 25%.
        assert_eq!(dsp_cpu_percent(0.0), 0.0);
        assert_eq!(dsp_cpu_percent(0.5), 50.0);
        assert_eq!(dsp_cpu_percent(0.8), 80.0);
        assert_eq!(dsp_cpu_percent(1.0), 100.0);
        assert_eq!(dsp_cpu_percent(1.25), 125.0, "overload stays audible");
        // Display clamp and garbage guards.
        assert_eq!(dsp_cpu_percent(4.0), 400.0);
        assert_eq!(dsp_cpu_percent(99.0), 400.0);
        assert_eq!(dsp_cpu_percent(-0.5), 0.0);
        assert_eq!(dsp_cpu_percent(f32::NAN), 0.0);
        assert_eq!(dsp_cpu_percent(f32::INFINITY), 0.0);
    }

    #[test]
    fn parse_plugin_editor_open_slots_reads_pairs_and_skips_garbage() {
        assert_eq!(
            parse_plugin_editor_open_slots(r#"{"ok":true,"slots":[[3,0],[7,2]]}"#),
            vec![(3, 0), (7, 2)]
        );
        assert!(parse_plugin_editor_open_slots("not json").is_empty());
        assert!(parse_plugin_editor_open_slots(r#"{"ok":true}"#).is_empty());
        assert_eq!(
            parse_plugin_editor_open_slots(r#"{"slots":[[1],[2,"x"],[4,5],"junk",[6,7,8]]}"#),
            vec![(4, 5), (6, 7)]
        );
    }

    #[test]
    fn ara_editor_close_status_distinguishes_detached_not_attached_and_failed() {
        // Live-attached editor restarted away: the only outcome
        // allowed to claim DETACHED.
        let detached = ara_editor_close_status(
            r#"{"ok":true,"detached":true,"was_attached":true,"stash_removed":true}"#,
        );
        assert!(
            detached.contains("ARA EDITOR CLOSED · DETACHED"),
            "detached close status: {detached}"
        );
        // Slot never attached but its saved open intent was cleared.
        let intent_cleared = ara_editor_close_status(
            r#"{"ok":true,"detached":false,"was_attached":false,"stash_removed":true}"#,
        );
        assert!(
            intent_cleared.contains("NOT ATTACHED · OPEN INTENT CLEARED"),
            "not-attached close status: {intent_cleared}"
        );
        assert!(
            !intent_cleared.contains("DETACHED"),
            "a non-attach must never claim detached: {intent_cleared}"
        );
        // Already closed: nothing attached, nothing stashed.
        let already = ara_editor_close_status(
            r#"{"ok":true,"detached":false,"was_attached":false,"stash_removed":false}"#,
        );
        assert!(
            already.contains("ARA EDITOR ALREADY CLOSED (NOT ATTACHED)"),
            "already-closed status: {already}"
        );
        // Failures never read as a successful close.
        for failed in [
            r#"{"ok":false,"code":"ara2_sandbox_slot_unavailable"}"#,
            r#"{"ok":false,"code":"ara2_editor_close_restart_failed","detached":false}"#,
            "not json",
            "",
        ] {
            let status = ara_editor_close_status(failed);
            assert!(
                status.contains("ARA EDITOR CLOSE FAILED"),
                "failed close must read FAILED for {failed:?}: {status}"
            );
        }
        // Round-31 P2-2: a restart failure rolled back in full kept
        // the editor open (close prevented) — the status must say
        // so, not just dump FAILED + raw JSON.
        let prevented = ara_editor_close_status(
            r#"{"ok":false,"code":"ara2_editor_close_restart_failed","detached":false,"close_preserved":true,"parent_restored":true,"stash_restored":true}"#,
        );
        assert!(
            prevented.contains("CLOSE PREVENTED · EDITOR KEPT OPEN"),
            "preserved close status: {prevented}"
        );
        // Round-36 Trigger B: intent preserved but the failed
        // restart killed the worker — offline, not "kept open".
        let offline = ara_editor_close_status(
            r#"{"ok":false,"code":"ara2_editor_close_restart_failed","detached":false,"close_preserved":true,"parent_restored":true,"stash_restored":true,"editor_live":false}"#,
        );
        assert!(
            offline.contains("CLOSE PREVENTED · EDITOR OFFLINE"),
            "offline rollback status: {offline}"
        );
        assert!(
            !offline.contains("EDITOR KEPT OPEN"),
            "a dead editor must not claim kept-open: {offline}"
        );
        assert!(
            !prevented.contains("DETACHED"),
            "a prevented close must never claim detached: {prevented}"
        );
        // Restart failed and the parent rollback was incomplete:
        // intent kept, but the failure is named, not hidden.
        let partial = ara_editor_close_status(
            r#"{"ok":false,"code":"ara2_editor_close_restart_failed","detached":false,"close_preserved":false,"parent_restored":false}"#,
        );
        assert!(
            partial.contains("RESTART FAILED · ROLLBACK INCOMPLETE"),
            "partial rollback status: {partial}"
        );
        assert!(
            !partial.contains("CLOSE PREVENTED"),
            "an incomplete rollback must not claim prevented: {partial}"
        );
    }

    #[test]
    fn ara_editor_close_partial_rollback_reoffers_slot_exactly_once() {
        let slot = (3, 0);
        let healthy = (5, 0);
        let slots = vec![slot, healthy];
        let envelope = r#"{"ok":true,"operation":"plugin_editor_open_slots","slots":[[3,0],[5,0]],"load_generation":7}"#;
        // Synthetic partial-rollback verdict (Core post-376 shape):
        // detach restart failed, stash restored, parent offer left
        // cleared at 0 (`parent_restored: false`).
        let partial = r#"{"ok":false,"code":"ara2_editor_close_restart_failed","operation":"ara2_close_editor","track_id":3,"plugin_index":0,"parent_handle":0,"was_attached":true,"detached":false,"restarted":false,"stash_removed":false,"stash_restored":true,"parent_restored":false,"close_preserved":false}"#;
        assert_eq!(ara_editor_close_partial_rollback_slot(partial), Some(slot));

        // Pre-close: both slots already marked published under this
        // envelope. The rollback restores the stash, so the next
        // poll reads the byte-identical envelope with unchanged
        // (core, generation) keys — without invalidation the slot
        // would never pend again.
        let mut published: AraEditorOpenPublished = (
            42,
            Some(7),
            envelope.to_owned(),
            std::collections::HashSet::from([slot, healthy]),
        );
        assert!(
            ara_editor_pending_open_slots(&mut published, 42, Some(7), envelope, &slots).is_empty(),
            "both slots start published under the pre-close envelope"
        );
        assert_eq!(
            ara_editor_apply_close_partial_rollback(&mut published, partial),
            Some(slot)
        );
        // Only the rolled-back slot drops out; the healthy slot
        // stays published and untouched.
        assert_eq!(
            published.3,
            std::collections::HashSet::from([healthy]),
            "partial rollback must drop only its own slot"
        );

        // Next publish pass: exactly the rolled-back slot pends, and
        // one successful re-offer attempt marks it published again —
        // no second attempt, no attempt for the healthy slot.
        let pending = ara_editor_pending_open_slots(&mut published, 42, Some(7), envelope, &slots);
        assert_eq!(pending, vec![slot]);
        let mut failures = std::collections::HashMap::new();
        let mut unverified = std::collections::HashMap::new();
        let attempts = std::cell::RefCell::new(Vec::new());
        run_ara_editor_open_publish_loop(
            &pending,
            10,
            None,
            &mut failures,
            &mut unverified,
            |_| false,
            |attempted| {
                attempts.borrow_mut().push(attempted);
                AraEditorParentOutcome::Published
            },
            |marked| {
                published.3.insert(marked);
            },
        );
        assert_eq!(attempts.into_inner(), vec![slot], "exactly one re-offer");
        assert!(failures.is_empty(), "successful re-offer stamps nothing");
        assert!(
            ara_editor_pending_open_slots(&mut published, 42, Some(7), envelope, &slots).is_empty(),
            "re-offered slot is published again under the same envelope"
        );
    }

    #[test]
    fn ara_editor_close_partial_rollback_failed_reoffer_respects_backoff() {
        let slot = (3, 0);
        let healthy = (5, 0);
        let slots = vec![slot, healthy];
        let envelope = r#"{"ok":true,"operation":"plugin_editor_open_slots","slots":[[3,0],[5,0]],"load_generation":7}"#;
        let partial = r#"{"ok":false,"code":"ara2_editor_close_restart_failed","operation":"ara2_close_editor","track_id":3,"plugin_index":0,"parent_handle":0,"was_attached":true,"detached":false,"restarted":false,"stash_removed":false,"stash_restored":true,"parent_restored":false,"close_preserved":false}"#;
        let mut published: AraEditorOpenPublished = (
            42,
            Some(7),
            envelope.to_owned(),
            std::collections::HashSet::from([slot, healthy]),
        );
        assert_eq!(
            ara_editor_apply_close_partial_rollback(&mut published, partial),
            Some(slot)
        );
        // A failure stamp from before the close (poll 1: in backoff
        // through poll 29, retry at poll 30) survives the
        // invalidation — drops from the published set never clear
        // stamps, so the re-offer is still backoff-gated.
        let mut failures = std::collections::HashMap::from([(slot, 1u64)]);
        let mut unverified = std::collections::HashMap::new();
        let mut attempt_polls = Vec::new();
        for poll in 5..=59u64 {
            // Each poll re-derives pendency from the (unchanged)
            // envelope, exactly like `publish_ara_editor_parent`.
            let pending =
                ara_editor_pending_open_slots(&mut published, 42, Some(7), envelope, &slots);
            assert_eq!(pending, vec![slot], "poll {poll}: only the slot pends");
            let attempts = std::cell::RefCell::new(Vec::new());
            run_ara_editor_open_publish_loop(
                &pending,
                poll,
                None,
                &mut failures,
                &mut unverified,
                |_| false,
                |attempted| {
                    attempts.borrow_mut().push(attempted);
                    AraEditorParentOutcome::Failed
                },
                |marked| {
                    published.3.insert(marked);
                },
            );
            let attempts = attempts.into_inner();
            if !attempts.is_empty() {
                assert_eq!(
                    attempts,
                    vec![slot],
                    "poll {poll}: only the slot is attempted"
                );
                attempt_polls.push(poll);
            }
        }
        // Pre-close stamp gates polls 5..=29; the retry at poll 30
        // fails and re-stamps, gating polls 31..=58; next retry at
        // poll 59. No retry storm, and the healthy slot (never
        // pending, still published) is never attempted.
        assert_eq!(attempt_polls, vec![30, 59]);
        assert_eq!(failures.get(&slot), Some(&59));
        assert_eq!(published.3, std::collections::HashSet::from([healthy]));
    }

    #[test]
    fn ara_editor_close_other_verdicts_leave_published_set_untouched() {
        let slot = (3, 0);
        let healthy = (5, 0);
        let slots = vec![slot, healthy];
        let envelope = r#"{"ok":true,"operation":"plugin_editor_open_slots","slots":[[3,0],[5,0]],"load_generation":7}"#;
        let untouched = [
            // Full rollback: offer restored to the previous handle —
            // byte-identical behavior (attached-skip covers it).
            r#"{"ok":false,"code":"ara2_editor_close_restart_failed","operation":"ara2_close_editor","track_id":3,"plugin_index":0,"parent_handle":1234,"was_attached":true,"detached":false,"restarted":false,"stash_removed":false,"stash_restored":true,"parent_restored":true,"close_preserved":true}"#,
            // Setter failure before any mutation (no parent_restored).
            r#"{"ok":false,"code":"ara2_editor_parent_failed","operation":"ara2_close_editor","track_id":3,"plugin_index":0,"parent_handle":0,"was_attached":true,"detached":false,"restarted":false,"stash_removed":false,"close_preserved":true}"#,
            // Successful closes (detached and not-attached alike).
            r#"{"ok":true,"operation":"ara2_close_editor","track_id":3,"plugin_index":0,"parent_handle":0,"was_attached":true,"detached":true,"restarted":true,"stash_removed":true,"close_preserved":false}"#,
            r#"{"ok":true,"operation":"ara2_close_editor","track_id":3,"plugin_index":0,"parent_handle":0,"was_attached":false,"detached":false,"restarted":false,"stash_removed":true,"close_preserved":false}"#,
            // Partial shape but the stash was NOT restored: the slot
            // is not in the stash, so there is nothing to re-offer.
            r#"{"ok":false,"code":"ara2_editor_close_restart_failed","track_id":3,"plugin_index":0,"stash_restored":false,"parent_restored":false,"close_preserved":false}"#,
            // Partial shape but `parent_restored` missing.
            r#"{"ok":false,"code":"ara2_editor_close_restart_failed","track_id":3,"plugin_index":0,"stash_restored":true,"close_preserved":false}"#,
            // Partial shape but slot ids missing: never guess a slot.
            r#"{"ok":false,"code":"ara2_editor_close_restart_failed","stash_restored":true,"parent_restored":false,"close_preserved":false}"#,
            "not json",
            "",
        ];
        for result in untouched {
            let mut published: AraEditorOpenPublished = (
                42,
                Some(7),
                envelope.to_owned(),
                std::collections::HashSet::from([slot, healthy]),
            );
            assert_eq!(
                ara_editor_apply_close_partial_rollback(&mut published, result),
                None,
                "verdict must not invalidate: {result}"
            );
            assert_eq!(
                published.3,
                std::collections::HashSet::from([slot, healthy]),
                "published set untouched: {result}"
            );
            assert!(
                ara_editor_pending_open_slots(&mut published, 42, Some(7), envelope, &slots)
                    .is_empty(),
                "nothing pends after a non-partial verdict: {result}"
            );
        }
    }

    #[test]
    fn ara_editor_invalidate_published_after_close_drops_only_partial_slot() {
        // The exact thread-local entry point the ARA CLOSE button
        // calls: partial verdict drops only its slot, a full
        // rollback through the same entry point changes nothing.
        let slot = (3, 0);
        let healthy = (5, 0);
        let partial = r#"{"ok":false,"code":"ara2_editor_close_restart_failed","operation":"ara2_close_editor","track_id":3,"plugin_index":0,"parent_handle":0,"was_attached":true,"detached":false,"restarted":false,"stash_removed":false,"stash_restored":true,"parent_restored":false,"close_preserved":false}"#;
        let full = r#"{"ok":false,"code":"ara2_editor_close_restart_failed","operation":"ara2_close_editor","track_id":3,"plugin_index":0,"parent_handle":1234,"was_attached":true,"detached":false,"restarted":false,"stash_removed":false,"stash_restored":true,"parent_restored":true,"close_preserved":true}"#;
        ARA_EDITOR_OPEN_PUBLISHED.with(|published| {
            *published.borrow_mut() = (
                42,
                Some(7),
                "envelope".to_owned(),
                std::collections::HashSet::from([slot, healthy]),
            );
        });
        assert_eq!(
            ara_editor_invalidate_published_after_close(partial),
            Some(slot)
        );
        ARA_EDITOR_OPEN_PUBLISHED.with(|published| {
            assert_eq!(
                published.borrow().3,
                std::collections::HashSet::from([healthy]),
                "only the partial-rollback slot drops out"
            );
        });
        assert_eq!(ara_editor_invalidate_published_after_close(full), None);
        ARA_EDITOR_OPEN_PUBLISHED.with(|published| {
            assert_eq!(
                published.borrow().3,
                std::collections::HashSet::from([healthy]),
                "full rollback leaves the set untouched"
            );
            // Reset so this thread's set cannot leak into a later
            // test that reuses the thread.
            *published.borrow_mut() = (0, None, String::new(), std::collections::HashSet::new());
        });
    }

    #[test]
    fn diagnostics_card_shows_ara_editor_parent_row() {
        let context = ame_ui::app::StateContext::default();
        let mut app = crate::ameui::create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_diagnostics.set(true);
        let viewport = ame_ui::app::Viewport {
            width: 1240,
            height: 806,
        };
        let harness =
            ame_ui::testing::UiTestHarness::new(app, viewport).expect("harness must build");
        let tree = harness.tree();
        let mut texts = Vec::new();
        collect_labels(&tree.root, &mut texts);
        assert!(
            texts.iter().any(|text| text.contains("ARA EDITOR")),
            "editor lifecycle row missing from diagnostics card: {texts:?}"
        );
        assert!(
            texts.iter().any(|text| text == "ARA PARENT"),
            "editor parent button missing from diagnostics card: {texts:?}"
        );
        assert!(
            texts.iter().any(|text| text == "ARA CLOSE"),
            "editor close button missing from diagnostics card: {texts:?}"
        );
        // The editor row surfaces the resize-dirty flag, and the ACK
        // affordance stays hidden while no resize request is
        // outstanding (headless: no worker, dirty reads false).
        assert!(
            texts
                .iter()
                .any(|text| text.contains("ARA EDITOR") && text.contains("dirty false")),
            "editor row must surface the resize-dirty state: {texts:?}"
        );
        assert!(
            !texts.iter().any(|text| text == "ACK RESIZE"),
            "ACK RESIZE must stay hidden while not dirty: {texts:?}"
        );
    }
}
