//! Native command execution kept behind the validated command boundary.
//!
//! This module is intentionally small and explicit.  Adding a new command
//! requires adding it to validation, the capability catalogue, and this
//! executor; an unknown action can never silently become a no-op.

use crate::bridge_error::BridgeError;
use crate::command_api::{CommandAction, MutationClass, ValidatedCommand};
use crate::HirariCore;
use serde_json::{json, Value};
#[path = "command_executor_dispatch.rs"]
mod dispatch;
use self::dispatch::execute_action;

#[derive(Debug, serde::Serialize)]
pub struct ExecutionReport {
    pub transaction: String,
    pub applied: usize,
    pub results: Vec<Value>,
    pub rolled_back: bool,
}

fn native_result(raw: String) -> Result<Value, BridgeError> {
    let value: Value = serde_json::from_str(&raw)
        .map_err(|error| BridgeError::new("invalid_native_result", error.to_string()))?;
    if value.get("ok").and_then(Value::as_bool) == Some(true) {
        return Ok(value);
    }
    if let Some(error) = value.get("error") {
        if let Ok(error) = serde_json::from_value::<BridgeError>(error.clone()) {
            return Err(error);
        }
    }
    Err(BridgeError::new(
        value
            .get("code")
            .and_then(Value::as_str)
            .unwrap_or("native_command_rejected"),
        value
            .get("message")
            .or_else(|| value.get("error"))
            .and_then(Value::as_str)
            .unwrap_or("native command was rejected"),
    ))
}

/// Clone one marker/chord snapshot-history stack for rollback capture.
/// Full clones (mirroring project-load rollback capture), not lengths:
/// recording during an attempt can clear the redo stack and trim the
/// oldest history entries at the undo-depth cap, so a length alone
/// cannot reconstruct the pre-command stacks.
fn capture_history<T: Clone>(stack: &std::sync::Mutex<Vec<T>>) -> Option<Vec<T>> {
    stack.lock().ok().map(|history| history.clone())
}

fn restore_history<T: Clone>(stack: &std::sync::Mutex<Vec<T>>, captured: &Option<Vec<T>>) -> bool {
    let Some(entries) = captured else {
        return false;
    };
    match stack.lock() {
        Ok(mut history) => {
            *history = entries.clone();
            true
        }
        Err(_) => false,
    }
}

/// Restore the chord table from the `chord_track_json` snapshot taken at
/// command start. There is no `restore_chord_track_json` on the core, so
/// the parsed snapshot is installed directly, like the project-load
/// rollback installs its captured chord table.
fn restore_chord_track(core: &HirariCore, snapshot: &str) -> bool {
    let Ok(candidate) = serde_json::from_str::<Vec<crate::harmonic::ChordEvent>>(snapshot) else {
        return false;
    };
    match core.chord_track.lock() {
        Ok(mut track) => {
            *track = candidate;
            true
        }
        Err(_) => false,
    }
}

fn search_snapshot(value: &Value, needle: &str, path: &str, hits: &mut Vec<Value>) {
    if hits.len() >= 512 {
        return;
    }
    match value {
        Value::String(text) if text.to_ascii_lowercase().contains(needle) => {
            hits.push(json!({"path": path, "value": text}));
        }
        Value::Object(map) => {
            for (key, child) in map {
                let child_path = format!("{path}/{key}");
                if key.to_ascii_lowercase().contains(needle) && hits.len() < 512 {
                    hits.push(json!({"path": child_path, "field": key, "value": child}));
                }
                search_snapshot(child, needle, &child_path, hits);
                if hits.len() >= 512 {
                    break;
                }
            }
        }
        Value::Array(items) => {
            for (index, child) in items.iter().enumerate() {
                search_snapshot(child, needle, &format!("{path}/{index}"), hits);
                if hits.len() >= 512 {
                    break;
                }
            }
        }
        _ => {}
    }
}

/// Apply a validated batch to an already-open native core.
///
/// The caller owns the project-wide transaction lock, request ledger, and
/// live-generation check.  This function only performs the native part and
/// compensates reversible mutations with the engine's undo stack if a later
/// action fails.  External side effects are intentionally accepted only as a
/// single-action transaction because they cannot be rolled back reliably.
/// On rollback the track-stack, marker, chord-track, comping and
/// arranger tables are restored from the snapshots taken at entry, and
/// the marker/chord/comping snapshot-history stacks (history and redo)
/// are restored verbatim from full clones captured at entry — after the
/// compensating native-undo loop, which itself moves marker-history
/// groups onto the redo stack — so no entry recorded during the failed
/// attempt survives to be replayed (and resurrect the attempt's table)
/// by a later undo/redo. (The comping pair completed the batch-402
/// declared residual.)
pub fn execute(
    core: &HirariCore,
    command: &ValidatedCommand,
) -> Result<ExecutionReport, BridgeError> {
    if command.mutation_class == MutationClass::ExternalSideEffect && command.actions.len() != 1 {
        return Err(BridgeError::new(
            "external_action_must_be_isolated",
            "save and render side effects must be submitted as a single-action transaction",
        ));
    }

    let undo_before = core.undo_depth();
    let stack_snapshot_before = core.track_stacks_json();
    let marker_snapshot_before = core.markers_json();
    let chord_snapshot_before = core.chord_track_json();
    let arranger_snapshot_before = core.arranger_sections_json();
    let marker_history_before = capture_history(&core.marker_history);
    let marker_redo_before = capture_history(&core.marker_redo_history);
    let key_event_snapshot_before = core.key_signature_events_json();
    let key_event_history_before = capture_history(&core.key_event_history);
    let key_event_redo_before = capture_history(&core.key_event_redo_history);
    let chord_history_before = capture_history(&core.chord_history);
    let chord_redo_before = capture_history(&core.chord_redo_history);
    let comping_snapshot_before = core.comping_snapshot_json();
    let comping_history_before = capture_history(&core.comping_history);
    let comping_redo_before = capture_history(&core.comping_redo_history);
    let extension_activation_before = command
        .actions
        .iter()
        .filter_map(|action| match action {
            CommandAction::ExtensionSetEnabled {
                root, extension_id, ..
            } => crate::extensions::enabled_state(root, extension_id)
                .map(|enabled| (root.clone(), extension_id.clone(), enabled)),
            _ => None,
        })
        .collect::<Vec<_>>();
    let mut results = Vec::with_capacity(command.actions.len());
    for action in &command.actions {
        let result = execute_action(core, action);
        match result {
            Ok(value) => results.push(value),
            Err(error) => {
                let mut rolled_back = false;
                while core.undo_depth() > undo_before {
                    core.undo();
                    rolled_back = true;
                }
                let stack_rolled_back = core.restore_track_stacks_json(&stack_snapshot_before);
                let markers_rolled_back = core.restore_markers_json(&marker_snapshot_before);
                let key_events_rolled_back =
                    core.restore_key_signature_events_json(&key_event_snapshot_before);
                let chords_rolled_back = restore_chord_track(core, &chord_snapshot_before);
                let comping_rolled_back =
                    core.restore_comping_snapshot_json(&comping_snapshot_before);
                let arranger_rolled_back =
                    core.restore_arranger_sections_json(&arranger_snapshot_before);
                // Restored last, after the undo loop above: the loop's
                // `core.undo()` calls consume/move marker-history groups
                // (and an Undo/Redo action inside the failed attempt may
                // have moved entries too), and recording during the
                // attempt may have trimmed history heads and cleared the
                // redo stacks. Verbatim clones of the entry-time stacks
                // supersede all of that.
                let marker_history_restored =
                    restore_history(&core.marker_history, &marker_history_before);
                let marker_redo_restored =
                    restore_history(&core.marker_redo_history, &marker_redo_before);
                let key_event_history_restored =
                    restore_history(&core.key_event_history, &key_event_history_before);
                let key_event_redo_restored =
                    restore_history(&core.key_event_redo_history, &key_event_redo_before);
                let chord_history_restored =
                    restore_history(&core.chord_history, &chord_history_before);
                let chord_redo_restored =
                    restore_history(&core.chord_redo_history, &chord_redo_before);
                let comping_history_restored =
                    restore_history(&core.comping_history, &comping_history_before);
                let comping_redo_restored =
                    restore_history(&core.comping_redo_history, &comping_redo_before);
                let histories_rolled_back = marker_history_restored
                    && marker_redo_restored
                    && key_events_rolled_back
                    && key_event_history_restored
                    && key_event_redo_restored
                    && chord_history_restored
                    && chord_redo_restored
                    && comping_history_restored
                    && comping_redo_restored;
                let mut extensions_rolled_back = true;
                for (root, extension_id, enabled) in &extension_activation_before {
                    if crate::extensions::set_enabled(root, extension_id, *enabled).is_err() {
                        extensions_rolled_back = false;
                    }
                }
                return Err(BridgeError::new(
                    "transaction_apply_failed",
                    format!("{}; compensating rollback attempted={} stack_restore={stack_rolled_back} marker_restore={markers_rolled_back} arranger_restore={arranger_rolled_back} extension_restore={extensions_rolled_back} chord_restore={chords_rolled_back} history_restore={histories_rolled_back} comping_restore={comping_rolled_back}", error.message, rolled_back),
                ));
            }
        }
    }
    Ok(ExecutionReport {
        transaction: command.transaction.clone(),
        applied: results.len(),
        results,
        rolled_back: false,
    })
}
#[cfg(test)]
#[path = "command_executor_tests.rs"]
mod tests;
