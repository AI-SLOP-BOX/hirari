use crate::ameui::*;
use crate::ui_shared::arrange_model::try_parse_comping_takes;include!("auto_scroll_playhead.rs");
include!("poll_engine.rs");
include!("poll_cd_delivery.rs");
include!("poll_ddp_package.rs");
include!("refresh_canvas_scene_revisions.rs");


impl HirariAmeApp {
    /// One-time recovery/crash notice surfacing (UI-state only). Split
    /// from the timed autosave so `poll_engine` can run it before the
    /// load/backup/freeze early returns; the timed write itself stays
    /// behind those returns.
    fn poll_recovery_notice(&self) {
        if !self.recovery_seen.get() {
            if let Some(path) = self.recovery_notice.as_ref() {
                self.recovery_seen.set(true);
                self.status
                    .set(format!("AUTOSAVE RECOVERY AVAILABLE: {}", path.display()));
                log::warn!("recovery autosave surfaced to the UI: {}", path.display());
                // Opt-in for automation/dev runs: load the recovery
                // project immediately instead of waiting for the
                // Recover button (same transition the button starts).
                if std::env::var_os("HIRARI_AUTO_RECOVER").is_some() {
                    let path = path.clone();
                    self.request_project_transition(ProjectTransition::Recover(path));
                }
            } else if let Some(report) = self.crash_notice.as_ref() {
                self.recovery_seen.set(true);
                self.status
                    .set("LAST SESSION CRASHED — see the log directory".to_owned());
                log::warn!("crash report surfaced to the UI: {}", report.display());
            }
        }
    }

    /// Parses a VCA-group snapshot into the rack card's
    /// `(id, gain, member track ids)` tuples. An associated helper so
    /// the mixer-snapshot restore site (a closure without `&self`)
    /// can share the exact same fallible parse.
    pub(crate) fn try_parse_vca_groups(
        json: &str,
    ) -> Result<Vec<(u32, f32, Vec<u32>)>, serde_json::Error> {
        serde_json::from_str::<Vec<hirari_core_bridge::project_contracts::VcaGroupContract>>(json)
            .map(|groups| {
                groups
                    .into_iter()
                    .map(|group| (group.id, group.gain, group.track_ids))
                    .collect()
            })
    }
}

/// Whether a poll tick may attempt the timed autosave (round-15
/// P3-12): always false while the persisted interval is `0` (off),
/// otherwise true once `now` reaches the scheduled due instant.
/// Extracted as a pure function so the gating — including the
/// disabled case — is testable without an app or a clock race.
fn autosave_poll_due(interval_secs: u64, now: std::time::Instant, due: std::time::Instant) -> bool {
    interval_secs > 0 && now >= due
}

impl HirariAmeApp {
    /// Timed session autosave. The autosave targets a fixed file next
    /// to the crash/log directory, so after a crash the user has one
    /// known place to look and `diagnostics::rotate_previous_autosave`
    /// preserved the crashed session's copy on the next startup.
    /// The due instant only advances when a write is actually
    /// attempted; while an export is busy it is reset to now so the
    /// next tick retries instead of waiting a full interval.
    ///
    /// Round-15 P3-12: the interval is the persisted preference
    /// (`autosave_interval_secs`, mirrored into `autosave_interval`
    /// state at startup and by the settings card), replacing the
    /// hardcoded 300s. `0` disables the timed write entirely — no
    /// new autosave is produced, so edits made while disabled have
    /// no crash recovery (the card says so); an autosave file left
    /// by an earlier enabled session is still rotated/recovered at
    /// the next startup, untouched by this switch. A changed
    /// interval takes effect at the next scheduling point: the
    /// already-scheduled due instant stands, and the write after it
    /// schedules with the new interval (enabling from off writes on
    /// the next poll when dirty, since the due instant is past).
    fn poll_autosave(&self, core: &HirariCore) {
        let interval_secs = self.autosave_interval_secs.get();
        let now = std::time::Instant::now();
        if !autosave_poll_due(interval_secs, now, self.autosave_due.get()) {
            return;
        }
        if self.audio_export_busy() {
            self.autosave_due.set(now);
            return;
        }
        if self.project_dirty() {
            self.autosave_due
                .set(now + std::time::Duration::from_secs(interval_secs));
            self.write_autosave(core, &crate::diagnostics::autosave_path());
        }
    }
}

/// Live inputs the arrange/piano canvas scenes are drawn from, as
/// compared against the last seen snapshot (the old dirty-query cells).
/// The round-9 A3 fields are cheap tuples: the note selection is the
/// primary index plus the extras' len/XOR-fold, the multi-clip
/// selection is len + XOR-folded member ids, and each drag preview is
/// the dragged clip plus its beat delta rounded to 1e-3 (zeroed while
/// inactive, so a stale delta alone never bumps). Round 10 adds the
/// remaining arrange painter inputs in the same milli style: trim
/// drag, marquee rect (px * 1e3), automation edit, arranger-lane
/// drag, warp presence/mode, mixer-peak sum, piano track and the
/// playing flag.
#[derive(Clone)]
struct SceneSnapshot {
    playhead: f64,
    zoom: f32,
    scroll: f32,
    selected: Option<(u32, i32)>,
    piano: (u32, u64),
    layout: u64,
    drum_mode: bool,
    note_selection: (Option<usize>, usize, usize),
    cycle: (f32, f32),
    selected_clips: (usize, i32),
    move_drag: (Option<(u32, i32)>, i32, Option<u32>, bool),
    slip_drag: (Option<(u32, i32)>, i32),
    piano_track: u32,
    playing: bool,
    trim: (Option<(u32, i32)>, i32),
    marquee: Option<(i32, i32, i32, i32)>,
    auto_edit: (u32, u32, Option<usize>, i32, i32),
    arranger_drag: (u8, i32, i32),
    warp: (Option<(u32, i32)>, bool),
    mixer_peaks: (i64, usize),
}

/// Round-10 seen state for the dims that have no dedicated `dirty_*`
/// cell in `mod.rs` (the struct definition sits outside this change's
/// ownership): trim/marquee/auto-edit/arranger/warp drags, the move
/// destination/copy folded into `move_drag`, mixer peaks and
/// `playing`. Kept in a thread-local side table keyed by the app's
/// address and validated against its scene revisions (a reused
/// address starts at revision 0, below any stored post-poll pair, so
/// it reads as the sentinel and bumps on its first poll).
#[derive(Clone)]
struct FreshDims {
    trim: (Option<(u32, i32)>, i32),
    marquee: Option<(i32, i32, i32, i32)>,
    auto_edit: (u32, u32, Option<usize>, i32, i32),
    arranger_drag: (u8, i32, i32),
    warp: (Option<(u32, i32)>, bool),
    move_destination: Option<u32>,
    move_copy: bool,
    mixer_peaks: (i64, usize),
    playing: bool,
}

impl FreshDims {
    fn sentinel() -> Self {
        Self {
            trim: (Some((u32::MAX, i32::MAX)), i32::MAX),
            marquee: Some((i32::MAX, i32::MAX, i32::MAX, i32::MAX)),
            auto_edit: (u32::MAX, u32::MAX, Some(usize::MAX), i32::MAX, i32::MAX),
            arranger_drag: (u8::MAX, i32::MAX, i32::MAX),
            warp: (Some((u32::MAX, i32::MAX)), false),
            move_destination: Some(u32::MAX),
            move_copy: true,
            mixer_peaks: (i64::MAX, usize::MAX),
            playing: true,
        }
    }
}

thread_local! {
    static SCENE_SEEN_FRESH: std::cell::RefCell<
        std::collections::HashMap<usize, (u64, u64, FreshDims)>,
    > = std::cell::RefCell::new(std::collections::HashMap::new());
}

fn seen_fresh_dims(app: &HirariAmeApp) -> FreshDims {
    let key = app as *const HirariAmeApp as usize;
    SCENE_SEEN_FRESH.with(|cell| {
        let seen = cell.borrow();
        match seen.get(&key) {
            Some((arrange, piano, dims))
                if *arrange <= app.arrange_scene_revision.get()
                    && *piano <= app.piano_scene_revision.get() =>
            {
                dims.clone()
            }
            _ => FreshDims::sentinel(),
        }
    })
}

fn store_seen_fresh_dims(app: &HirariAmeApp, dims: &FreshDims) {
    let key = app as *const HirariAmeApp as usize;
    SCENE_SEEN_FRESH.with(|cell| {
        cell.borrow_mut().insert(
            key,
            (
                app.arrange_scene_revision.get(),
                app.piano_scene_revision.get(),
                dims.clone(),
            ),
        );
    });
}

/// Beat delta at 1e-3 resolution for drag-preview comparison.
fn beats_milli(beats: f32) -> i32 {
    (beats * 1000.0).round() as i32
}

/// Pixel coordinate at 1e-3 resolution for marquee comparison.
fn px_milli(px: f64) -> i32 {
    (px * 1000.0).round() as i32
}

/// Automation value delta at 1e-3 resolution for edit comparison.
fn value_milli(value: f32) -> i32 {
    (value * 1000.0).round() as i32
}

/// XOR fold of multi-selected clip ids (round 10 R11): the track id
/// rides in the high bits so the same clip id on another track still
/// folds differently, and a middle-member swap changes the fold even
/// when len and endpoints are unchanged.
fn xor_fold_clips(clips: &[(u32, i32)]) -> i32 {
    clips.iter().fold(0, |fold, &(track_id, clip_id)| {
        fold ^ clip_id ^ (track_id as i32).rotate_left(16)
    })
}

/// Which scene revisions must bump moving from `seen` to `current`. The
/// arrange scene depends on playhead/zoom/scroll/selection/layout plus
/// (round 9 A3) the cycle range, the multi-clip selection and the
/// move/slip drag previews, and (round 10) the trim/marquee/
/// auto-edit/arranger/warp drag previews, the move destination/copy
/// folded into `move_drag`, the mixer-peak sum (so the stopped meter
/// decay keeps bumping until it reaches zero), the piano track and
/// the playing flag; the piano scene (and notation, which shares its
/// revision cell even though it draws no playhead) on
/// playhead/track/note-counter/layout plus drum mode and the note
/// selection — layout included because notes are republished with
/// arrangement refreshes.
fn scene_revision_bumps(seen: &SceneSnapshot, current: &SceneSnapshot) -> (bool, bool) {
    let layout_changed = seen.layout != current.layout;
    let arrange_changed = seen.playhead != current.playhead
        || seen.zoom != current.zoom
        || seen.scroll != current.scroll
        || seen.selected != current.selected
        || seen.cycle != current.cycle
        || seen.selected_clips != current.selected_clips
        || seen.move_drag != current.move_drag
        || seen.slip_drag != current.slip_drag
        || seen.piano_track != current.piano_track
        || seen.playing != current.playing
        || seen.trim != current.trim
        || seen.marquee != current.marquee
        || seen.auto_edit != current.auto_edit
        || seen.arranger_drag != current.arranger_drag
        || seen.warp != current.warp
        || seen.mixer_peaks != current.mixer_peaks
        || layout_changed;
    let piano_changed = seen.playhead != current.playhead
        || seen.piano != current.piano
        || seen.drum_mode != current.drum_mode
        || seen.note_selection != current.note_selection
        || layout_changed;
    (arrange_changed, piano_changed)
}

/// One step of the Cubase-style peak-hold envelope: a new peak snaps the
/// hold and restarts its age; after `hold_frames` of quiet the hold falls
/// by `fall_per_frame` but never below the current level.
fn update_peak_hold(
    hold: f32,
    age: u32,
    current: f32,
    hold_frames: u32,
    fall_per_frame: f32,
) -> (f32, u32) {
    if current >= hold {
        (current, 0)
    } else {
        let age = age.saturating_add(1);
        let hold = if age >= hold_frames {
            (hold - fall_per_frame).max(current)
        } else {
            hold
        };
        (hold, age)
    }
}

/// Parses `audio_routes_json` into the route list the SENDS card
/// mirrors. A malformed payload or a non-array top level is an error
/// so the caller keeps its last good send state.
fn parse_audio_routes(json: &str) -> Result<Vec<serde_json::Value>, String> {
    let value: serde_json::Value = serde_json::from_str(json).map_err(|err| err.to_string())?;
    match value {
        serde_json::Value::Array(routes) => Ok(routes),
        _ => Err("audio routes payload is not an array".to_owned()),
    }
}

/// Parses `export_queue_snapshot_json` into the EXPORT card's queue
/// count plus readout line.
fn parse_export_queue_snapshot(json: &str) -> Option<(u32, String)> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    if value["ok"].as_bool() != Some(true) {
        return None;
    }
    let count = value["jobs"].as_array()?.len() as u32;
    let mut readout = format!("QUEUE · {count} JOB{}", if count == 1 { "" } else { "S" });
    if let Some(error) = value["last_error"].as_str() {
        readout.push_str(&format!(" · {error}"));
    }
    Some((count, readout))
}

impl HirariAmeApp {
    /// SRC-button paint label derived from the mirrored readout, not
    /// solely from the cycler index state. The index state only ever
    /// holds on-table positions: an off-table stored source (e.g.
    /// `MidiPort(99)` restored at startup) leaves it at its previous
    /// value, which would paint a stale table label such as INTERNAL.
    /// The readout carries the engine's raw source name as its second
    /// ` · `-separated segment, so an off-table source paints its raw
    /// label (`MIDI 99` / `AUDIO 3` / `NET 1234`) here; on-table
    /// sources (and the pre-first-poll default readout, which has no
    /// source segment) fall back to the table label for the index.
    pub(in crate::ameui) fn ext_sync_source_paint_label(
        readout: &str,
        endpoints: &[(u32, String)],
    ) -> String {
        let segment = readout.split(" · ").nth(1);
        if let Some(name) = segment {
            // Enumerated endpoint: paint its real device name.
            if let Some(hirari_core_bridge::sync_transport::SyncSource::MidiPort(id)) =
                parse_ext_sync_source(name)
            {
                if let Some((_, label)) = endpoints.iter().find(|(eid, _)| *eid == id) {
                    return label.clone();
                }
            }
            if let Some(label) = ext_sync_source_off_table_label(name) {
                return label;
            }
            if name == "Internal" {
                return "INTERNAL".to_owned();
            }
        }
        "INTERNAL".to_owned()
    }

    /// The engine's external-sync truth `(protocol index, source,
    /// enabled)` re-read right now from `external_sync_status_json`.
    /// Press handlers that change only OTHER fields (protocol, FPS,
    /// enable) rebuild their candidate from this instead of the
    /// painted cycler indexes, so an off-table source survives those
    /// presses in the engine and the settings file instead of being
    /// silently overwritten by the stale painted index.
    pub(in crate::ameui) fn engine_ext_sync_state(
        core: &HirariCore,
    ) -> Option<(u32, hirari_core_bridge::sync_transport::SyncSource, bool)> {
        parse_ext_sync_engine_state(&core.external_sync_status_json())
    }
}

/// Parses `external_sync_status_json` into the AUDIO card's cycler
/// indexes plus a readout line. Unknown (off-table) sources keep the
/// current cycler position (`None`) while still updating
/// protocol/enabled/readout; the readout's raw source segment is the
/// paint/press truth for those sources (see
/// `HirariAmeApp::ext_sync_source_paint_label` and
/// `HirariAmeApp::engine_ext_sync_state`).
fn parse_external_sync_status(
    json: &str,
) -> Option<(
    u32,
    Option<hirari_core_bridge::sync_transport::SyncSource>,
    bool,
    String,
)> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    if value["ok"].as_bool() != Some(true) {
        return None;
    }
    let protocol = match value["protocol"].as_str()? {
        "MidiClock" => 0,
        "Mtc" => 1,
        "Ltc" => 2,
        _ => return None,
    };
    let source_name = value["source"].as_str().unwrap_or_default();
    let enabled = value["enabled"].as_bool().unwrap_or(false);
    let running = value["running"].as_bool().unwrap_or(false);
    let beat = value["beat"].as_f64().unwrap_or(0.0);
    let mut readout = format!(
        "{} · {} · {} · beat {:.1}",
        EXT_SYNC_PROTOCOLS[protocol as usize].1,
        source_name,
        if running {
            "RUNNING"
        } else if enabled {
            "ARMED"
        } else {
            "OFF"
        },
        beat,
    );
    if let Some(timecode) = value["timecode"].as_object() {
        readout.push_str(&format!(
            " · {:02}:{:02}:{:02}:{:02}",
            timecode["hours"].as_u64().unwrap_or(0),
            timecode["minutes"].as_u64().unwrap_or(0),
            timecode["seconds"].as_u64().unwrap_or(0),
            timecode["frames"].as_u64().unwrap_or(0),
        ));
    }
    Some((
        protocol,
        parse_ext_sync_source(source_name),
        enabled,
        readout,
    ))
}

/// The AUDIO card's sync-source entry list (batch 423, trimmed in
/// 425): Internal, then one `MidiPort(unique_id)` per enumerated
/// MIDI input endpoint (in enumeration order). The legacy logical
/// AudioDevice/Network slots were removed from the cycler: no
/// ingestion path feeds audio/network-domain clocks (the follower
/// accepts every tag for those sources, so selecting one was a
/// dead label). Stored AudioDevice/Network settings still load,
/// paint raw, and are preserved by non-source presses (batch 383
/// machinery); they simply cannot be re-selected here until a real
/// ingestion path exists. Single builder shared by the poll mirror
/// (index derivation), the paint label, and every press handler so
/// indices can never drift between them.
pub(in crate::ameui) fn sync_source_entries(
    endpoints: &[(u32, String)],
) -> Vec<hirari_core_bridge::sync_transport::SyncSource> {
    use hirari_core_bridge::sync_transport::SyncSource;
    let mut entries = vec![SyncSource::Internal];
    entries.extend(endpoints.iter().map(|(id, _)| SyncSource::MidiPort(*id)));
    entries
}

/// Parses `list_midi_devices_json` into `(unique_id, name)` input
/// endpoints (batch 423): ids embed the host unique id as
/// `{prefix}:{unique_id}:input` on both platforms (CoreMIDI unique
/// id / ALSA `(client << 8) | port` — the exact u32 space the sync
/// follower's port filter compares against). Direction-filtered to
/// inputs, first occurrence per id wins (duplex ports list once per
/// direction).
pub(in crate::ameui) fn parse_midi_input_endpoints(json: &str) -> Vec<(u32, String)> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    let Some(items) = value.as_array() else {
        return Vec::new();
    };
    let mut out: Vec<(u32, String)> = Vec::new();
    for item in items {
        if item["direction"].as_str() != Some("input") {
            continue;
        }
        let Some(unique_id) = item["id"]
            .as_str()
            .and_then(|id| id.split(':').nth(1))
            .and_then(|raw| raw.parse::<u32>().ok())
        else {
            continue;
        };
        if out.iter().any(|(existing, _)| *existing == unique_id) {
            continue;
        }
        let name = item["name"].as_str().unwrap_or("MIDI device").to_owned();
        out.push((unique_id, name));
    }
    out
}

/// Parses an engine sync-source debug name (`Internal`,
/// `MidiPort(n)`, `AudioDevice(n)`, `Network(port)` — the
/// `format!("{:?}", source)` spelling in `external_sync_status_json`)
/// back into its `SyncSource` value, on- or off-table alike.
fn parse_ext_sync_source(name: &str) -> Option<hirari_core_bridge::sync_transport::SyncSource> {
    use hirari_core_bridge::sync_transport::SyncSource;
    if name == "Internal" {
        Some(SyncSource::Internal)
    } else if let Some(id) = name
        .strip_prefix("MidiPort(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        id.parse().ok().map(SyncSource::MidiPort)
    } else if let Some(id) = name
        .strip_prefix("AudioDevice(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        id.parse().ok().map(SyncSource::AudioDevice)
    } else if let Some(id) = name
        .strip_prefix("Network(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        id.parse().ok().map(SyncSource::Network)
    } else {
        None
    }
}

/// The raw button label for an off-table engine source name
/// (`MidiPort(99)` → `MIDI 99`, `AudioDevice(3)` → `AUDIO 3`,
/// `Network(1234)` → `NET 1234`), or `None` for on-table and
/// unparseable names (those paint from the cycler table).
fn ext_sync_source_off_table_label(name: &str) -> Option<String> {
    use hirari_core_bridge::sync_transport::SyncSource;
    match parse_ext_sync_source(name)? {
        SyncSource::MidiPort(id) => Some(format!("MIDI {id}")),
        SyncSource::AudioDevice(id) => Some(format!("AUDIO {id}")),
        SyncSource::Network(port) => Some(format!("NET {port}")),
        SyncSource::Internal => None,
    }
}

/// Parses `external_sync_status_json` into the engine truth
/// `(protocol index, source value, enabled)`, preserving off-table
/// source values the cycler index parse above cannot represent.
fn parse_ext_sync_engine_state(
    json: &str,
) -> Option<(u32, hirari_core_bridge::sync_transport::SyncSource, bool)> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    if value["ok"].as_bool() != Some(true) {
        return None;
    }
    let protocol = match value["protocol"].as_str()? {
        "MidiClock" => 0,
        "Mtc" => 1,
        "Ltc" => 2,
        _ => return None,
    };
    let source = parse_ext_sync_source(value["source"].as_str()?)?;
    let enabled = value["enabled"].as_bool().unwrap_or(false);
    Some((protocol, source, enabled))
}

#[cfg(test)]
mod peak_hold_tests {
    include!("hold_snaps_to_new_peaks_and_restarts_its_age.rs");
    include!("parse_audio_routes_rejects_non_arrays_and_malformed_payloads.rs");
}

#[cfg(test)]
mod autosave_gating_tests {
    use super::autosave_poll_due;
    use std::time::{Duration, Instant};

    #[test]
    fn disabled_interval_never_due_even_when_past_due() {
        // Round-15 P3-12: interval 0 (off) gates every poll tick,
        // regardless of how far past the due instant we are.
        let now = Instant::now();
        let past_due = now - Duration::from_secs(3600);
        assert!(!autosave_poll_due(0, now, past_due));
        assert!(!autosave_poll_due(0, now, now));
    }

    #[test]
    fn enabled_interval_is_due_only_at_or_after_due_instant() {
        let now = Instant::now();
        // Any enabled interval (floor 15s through the 3600s ceiling)
        // behaves identically at the gate; the value only schedules
        // the NEXT due after a write.
        for interval_secs in [15u64, 300, 3600] {
            assert!(autosave_poll_due(
                interval_secs,
                now,
                now - Duration::from_secs(1)
            ));
            assert!(autosave_poll_due(interval_secs, now, now));
            assert!(!autosave_poll_due(
                interval_secs,
                now,
                now + Duration::from_secs(1)
            ));
        }
    }
}

/// Test-visible hold envelope constants (must match the poll's 54 frames
/// at 30 Hz and the ~9.5 dB/s fall).
#[cfg(test)]
const HOLD_TEST_FRAMES: u32 = 54;
#[cfg(test)]
const HOLD_TEST_FALL: f32 = 0.30 * 0.033;
