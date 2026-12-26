use crate::ameui::*;

/// Applies one external-sync configuration through the engine. Local UI
/// state only advances on an accepted (`ok:true`) response; rejections
/// surface as transport feedback and the next poll re-mirrors the
/// engine's unchanged state.
/// The stored count-in length, for save constructions that rewrite the
/// whole audio-settings block: those must preserve the persisted
/// preference (like the low-latency flag beside them) instead of
/// resetting it to the struct default. Falls back to the live
/// session state when nothing valid is stored yet.
fn preserved_precount_bars(precount_state: &ame_ui::app::State<u32>) -> u32 {
    crate::settings::load_audio().map_or_else(
        || precount_state.get().min(4),
        |stored| stored.precount_bars.min(4),
    )
}

/// The stored pre-roll length, for save constructions that rewrite the
/// whole audio-settings block: those must preserve the persisted
/// preference instead of resetting it. Falls back to the session value
/// when nothing valid is stored yet.
fn preserved_preroll_bars() -> u32 {
    crate::settings::load_audio()
        .map_or_else(|| preroll_bars_value(), |stored| stored.preroll_bars.min(4))
}

// Session pre-roll length in bars. Unlike the count-in there is no app
// `State` field for it (that field lives outside this card's owned
// files), so the session copy rides a thread-local cell like the live
// audition target in `transport_recording.rs`: it adopts the persisted
// preference on first use (the batch-254 count-in adoption precedent,
// here at first paint or record start), and the pre-roll selector
// below moves it only after a successful persist, so the painted and
// recorded values always match what is stored. Zero (the adopted
// default when nothing is stored) is the historical no-pre-roll
// behavior.
thread_local! {
    static PREROLL_BARS_SESSION: std::cell::RefCell<Option<u32>> =
        const { std::cell::RefCell::new(None) };
}

/// The session pre-roll length, adopting the persisted preference
/// (clamped to the selector's 0..=4 domain) on first use.
fn preroll_bars_value() -> u32 {
    PREROLL_BARS_SESSION.with(|cell| {
        let mut slot = cell.borrow_mut();
        let bars = slot.unwrap_or_else(|| {
            crate::settings::load_audio().map_or(0, |stored| stored.preroll_bars.min(4))
        });
        *slot = Some(bars);
        bars
    })
}

fn set_preroll_bars_value(bars: u32) {
    PREROLL_BARS_SESSION.with(|cell| *cell.borrow_mut() = Some(bars.min(4)));
}

/// Next undo-depth cycler preset above `current` (round-15 P3-12),
/// wrapping to the smallest preset. Presets stay inside the persisted
/// preference's clamped range (8..=1024); a hand-edited in-between
/// value simply cycles to the next preset above it.
fn next_undo_depth_preset(current: usize) -> usize {
    const PRESETS: [usize; 7] = [16, 32, 64, 128, 256, 512, 1024];
    PRESETS
        .iter()
        .copied()
        .find(|preset| *preset > current)
        .unwrap_or(PRESETS[0])
}

/// Next autosave-interval cycler preset above `current` seconds
/// (round-15 P3-12): 0 (off) → 1m → 5m → 15m → 30m → 1h → off. Only
/// preset values are offered by the cycler; the persisted clamp
/// (0 = off, else 15..=3600) still guards hand-edited values.
fn next_autosave_preset(current: u64) -> u64 {
    const PRESETS: [u64; 6] = [0, 60, 300, 900, 1800, 3600];
    PRESETS
        .iter()
        .copied()
        .find(|preset| *preset > current)
        .unwrap_or(PRESETS[0])
}

/// Compact label for the autosave cycler button (round-15 P3-12):
/// presets read as durations, a hand-edited off-preset value reads as
/// whole minutes/seconds instead of pretending to be a preset.
fn autosave_interval_label(secs: u64) -> String {
    match secs {
        0 => "OFF".to_owned(),
        60 => "1m".to_owned(),
        300 => "5m".to_owned(),
        900 => "15m".to_owned(),
        1800 => "30m".to_owned(),
        3600 => "1h".to_owned(),
        value if value % 60 == 0 => format!("{}m", value / 60),
        value => format!("{value}s"),
    }
}

/// The persisted external-sync settings shape (the core
/// `SyncProjectSettings` document stored in the shared UI
/// preferences file by `crate::settings`).
type SyncSettings = hirari_core_bridge::sync_transport::SyncProjectSettings;

/// The stored external-sync settings, or the defaults when nothing
/// valid is stored (absent settings keep the legacy auto-detect
/// behavior: the default candidate's timecode preferences are the
/// host auto-detect set).
fn stored_external_sync_settings() -> SyncSettings {
    crate::settings::load_external_sync()
        .unwrap_or_else(crate::settings::default_external_sync_settings)
}

/// The next sync source for a source-cycler press over the dynamic
/// entry list (Internal, then enumerated MIDI endpoints — the
/// legacy Audio/Network slots were removed from the cycler, so a
/// stored AudioDevice/Network value is off-entry here, never
/// selectable), plus the off-entry source it entered from when
/// there is one: listed sources advance one entry (wrapping); an
/// unlisted source (no entry — e.g. a stored hand-edited
/// `MidiPort(99)` with no matching enumerated endpoint)
/// deliberately enters at the first entry (INTERNAL), returned as
/// `Some(previous)` so the handler can log the jump (round-35 P3).
fn sync_source_cycler_next(
    entries: &[hirari_core_bridge::sync_transport::SyncSource],
    source: hirari_core_bridge::sync_transport::SyncSource,
) -> (
    hirari_core_bridge::sync_transport::SyncSource,
    Option<hirari_core_bridge::sync_transport::SyncSource>,
) {
    use hirari_core_bridge::sync_transport::SyncSource;
    match entries.iter().position(|entry| *entry == source) {
        Some(index) => (entries[(index + 1) % entries.len()], None),
        None => (
            entries.first().copied().unwrap_or(SyncSource::Internal),
            Some(source),
        ),
    }
}

/// Builds a candidate from a source VALUE. Press handlers that change
/// only protocol/FPS/enabled build their candidate from the engine
/// truth re-read at press time (see `ext_sync_press_base`), so an
/// off-table stored source (e.g. `MidiPort(99)`) is preserved
/// verbatim instead of being overwritten by the stale painted index
/// the poll keeps for sources outside the cycler table.
fn external_sync_candidate_with_source(
    stored: SyncSettings,
    protocol: u32,
    source: hirari_core_bridge::sync_transport::SyncSource,
    enabled: bool,
) -> Option<SyncSettings> {
    use hirari_core_bridge::sync_transport::SyncProtocol;
    let mut settings = stored;
    settings.protocol = match protocol {
        0 => SyncProtocol::MidiClock,
        1 => SyncProtocol::Mtc,
        2 => SyncProtocol::Ltc,
        _ => return None,
    };
    settings.source = source;
    settings.enabled = enabled;
    // The settings' own validation is the candidate gate, so an
    // invalid combination never reaches the engine or the store.
    settings.to_json().ok()?;
    Some(settings)
}

/// One-episode press-fallback warning latch (batch 442): the
/// engine re-read failure warns once until a successful re-read
/// clears it (mirrors the poll-mirror once-per-episode contract).
static EXT_SYNC_PRESS_WARNED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// The `(protocol index, source value, enabled)` a press handler
/// other than the source cycler builds from: the engine truth
/// re-read right now (`external_sync_status_json` via
/// `HirariAmeApp::engine_ext_sync_state`), falling back to the
/// painted cycler states only when the engine read fails. Re-reading
/// the engine — not the painted index, which keeps its previous
/// value for off-table sources — is what preserves an off-table
/// stored source across protocol/FPS/enable presses.
fn ext_sync_press_base(
    core: &HirariCore,
    endpoints: &[(u32, String)],
    protocol_state: &ame_ui::app::State<u32>,
    source_state: &ame_ui::app::State<u32>,
    enabled_state: &ame_ui::app::State<bool>,
) -> (u32, hirari_core_bridge::sync_transport::SyncSource, bool) {
    use hirari_core_bridge::sync_transport::SyncSource;
    if let Some(state) = HirariAmeApp::engine_ext_sync_state(core) {
        EXT_SYNC_PRESS_WARNED.store(false, std::sync::atomic::Ordering::SeqCst);
        return state;
    }
    // Fallback path (round-35 P3): the engine read failed, so the
    // candidate will be built from painted indexes — for an off-table
    // stored source that means Internal-family values can overwrite
    // the real routing (the batch-383 clobber). Today the status JSON
    // always parses, so this is defense-in-depth: warn once per
    // failure episode (batch 442) instead of per press.
    let entries = crate::ameui::shell::polling_engine::sync_source_entries(endpoints);
    let painted = (
        protocol_state.get(),
        entries
            .get(source_state.get() as usize)
            .copied()
            .unwrap_or(SyncSource::Internal),
        enabled_state.get(),
    );
    if !EXT_SYNC_PRESS_WARNED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        log::warn!(
            "external sync engine re-read failed at press time; building candidate \
             from painted cycler state (protocol={}, source={:?}, enabled={}) — \
             an off-table stored source may be overwritten",
            painted.0,
            painted.1,
            painted.2
        );
    }
    painted
}

/// Replaces the source segment of a mirrored readout line with a new
/// source's engine spelling, so the SRC paint (which derives its
/// label from the readout for off-table sources) stays truthful
/// immediately after a source-cycler press, before the next poll
/// re-mirrors the readout. Malformed readouts pass through unchanged
/// (the next poll rewrites them).
fn readout_with_source(
    readout: &str,
    source: hirari_core_bridge::sync_transport::SyncSource,
) -> String {
    let mut parts: Vec<String> = readout.split(" · ").map(str::to_owned).collect();
    if parts.len() >= 2 {
        parts[1] = format!("{source:?}");
        parts.join(" · ")
    } else {
        readout.to_owned()
    }
}

/// Applies one candidate settings document through the prefs-aware
/// configure route (stored `project_fps`/auto-detect/MMC id thread
/// to the host follower instead of the legacy auto-detect fallback)
/// and, on an accepted (`ok:true`) response, persists the candidate
/// so the next restart restores exactly what was applied. A failed
/// persist surfaces as feedback but the applied engine state stands
/// (the next poll mirrors the engine, never the failed write).
fn apply_external_sync_settings(
    core: &HirariCore,
    candidate: &SyncSettings,
    status: &ame_ui::app::State<String>,
    feedback: &ame_ui::app::State<Option<String>>,
) -> bool {
    use hirari_core_bridge::sync_transport::{SyncProtocol, SyncSource};
    let protocol_str = match candidate.protocol {
        SyncProtocol::MidiClock => "midi_clock",
        SyncProtocol::Mtc => "mtc",
        SyncProtocol::Ltc => "ltc",
    };
    let source_str = match candidate.source {
        SyncSource::Internal => "internal".to_owned(),
        SyncSource::MidiPort(id) => format!("midi:{id}"),
        SyncSource::AudioDevice(id) => format!("audio:{id}"),
        SyncSource::Network(port) => format!("network:{port}"),
    };
    let Ok(preferences_json) = candidate.to_json() else {
        feedback.set(Some(
            "External sync rejected: invalid_sync_configuration".to_owned(),
        ));
        return false;
    };
    let response = core.configure_external_sync_with_prefs_json(
        protocol_str,
        &source_str,
        candidate.enabled,
        Some(&preferences_json),
    );
    let value: serde_json::Value = serde_json::from_str(&response).unwrap_or_default();
    if value["ok"].as_bool().unwrap_or(false) {
        if crate::settings::save_external_sync(candidate) {
            set_sync_fps_value(
                candidate.timecode.project_fps,
                candidate.timecode.auto_detect_frame_rate,
            );
        } else {
            feedback.set(Some("External sync could not be saved".to_owned()));
        }
        status.set(format!(
            "EXTERNAL SYNC {}",
            if candidate.enabled { "ON" } else { "OFF" }
        ));
        true
    } else {
        let code = value["code"].as_str().unwrap_or("rejected");
        feedback.set(Some(format!("External sync rejected: {code}")));
        false
    }
}

/// Applies a candidate built from an explicit source VALUE (see
/// [`external_sync_candidate_with_source`]) instead of a cycler
/// index, so presses that only change protocol/FPS/enabled preserve
/// an off-table source in the engine and the settings file.
fn apply_external_sync_with_source(
    core: &HirariCore,
    protocol: u32,
    source: hirari_core_bridge::sync_transport::SyncSource,
    enabled: bool,
    status: &ame_ui::app::State<String>,
    feedback: &ame_ui::app::State<Option<String>>,
) -> bool {
    let candidate = external_sync_candidate_with_source(
        stored_external_sync_settings(),
        protocol,
        source,
        enabled,
    );
    let Some(candidate) = candidate else {
        feedback.set(Some(
            "External sync rejected: invalid_sync_configuration".to_owned(),
        ));
        return false;
    };
    apply_external_sync_settings(core, &candidate, status, feedback)
}

// Session paint hint for the sync project frame rate, mirroring
// the pre-roll session cell above with one honesty difference: the
// hint is refreshed from the settings file whenever the file's
// signature changes, and the FPS press (below) always re-reads the
// file and computes its next preset from the FILE value. The cache
// therefore only ever paints what a restart would configure — an
// external edit mid-session is adopted on the next paint, and after
// a failed persist the hint stays at the file's (unchanged) value
// while the feedback reports the save failure.
struct SyncFpsSessionCache {
    value: (u8, bool),
    signature: Option<(std::time::SystemTime, u64)>,
}

thread_local! {
    static SYNC_FPS_SESSION: std::cell::RefCell<Option<SyncFpsSessionCache>> =
        const { std::cell::RefCell::new(None) };
}

fn store_sync_fps_cache(value: (u8, bool), signature: Option<(std::time::SystemTime, u64)>) {
    SYNC_FPS_SESSION.with(|cell| {
        *cell.borrow_mut() = Some(SyncFpsSessionCache { value, signature });
    });
}

/// The stored-file `(project_fps, auto_detect_frame_rate)` right
/// now: an unconditional read (defaults when nothing valid is
/// stored: nominal 30 with auto-detect on).
fn file_sync_fps_value() -> (u8, bool) {
    let stored = stored_external_sync_settings();
    (
        stored.timecode.project_fps,
        stored.timecode.auto_detect_frame_rate,
    )
}

/// The paint hint `(project_fps, auto_detect_frame_rate)`: returns
/// the cached value while the settings file's signature is
/// unchanged, and re-reads the file (adopting the file value as the
/// new hint) when it has changed — including on first use and
/// after an external edit. The signature is captured before the
/// read, so an edit landing mid-read invalidates the hint and the
/// next paint re-reads again rather than pinning a stale pairing.
pub(super) fn sync_fps_value() -> (u8, bool) {
    let signature = crate::settings::external_sync_file_signature();
    SYNC_FPS_SESSION.with(|cell| {
        let mut slot = cell.borrow_mut();
        if let Some(cache) = slot.as_ref() {
            if cache.signature == signature {
                return cache.value;
            }
        }
        let value = file_sync_fps_value();
        *slot = Some(SyncFpsSessionCache { value, signature });
        value
    })
}

/// Pins the paint hint to a value just persisted by this session
/// (used after a successful save, where the hint must not fall
/// behind the file it just wrote). The file signature is captured
/// now, after the write, so the next paint sees a match and keeps
/// the hint without re-reading.
fn set_sync_fps_value(project_fps: u8, auto_detect: bool) {
    let signature = crate::settings::external_sync_file_signature();
    store_sync_fps_cache((project_fps, auto_detect), signature);
}

/// Re-reads the stored external-sync settings and adopts their
/// frame-rate selection as the paint hint, returning the snapshot
/// the caller computes from. This is the FPS cycler press path:
/// the next preset is always computed from the file value just
/// read, never from the (possibly stale) painted hint, and the
/// hint is updated on this read so a paint after a failed persist
/// still mirrors the file. The signature is captured before the
/// read for the same self-healing reason as [`sync_fps_value`].
fn reread_stored_external_sync_settings() -> SyncSettings {
    let signature = crate::settings::external_sync_file_signature();
    let stored = stored_external_sync_settings();
    store_sync_fps_cache(
        (
            stored.timecode.project_fps,
            stored.timecode.auto_detect_frame_rate,
        ),
        signature,
    );
    stored
}

/// Next FPS cycler selection `(project_fps, auto_detect)`.
///
/// Cycle order: 24 strict → 25 strict → 29 strict → 30 strict →
/// AUTO → 24 strict … Strict picks turn auto-detection off, so the
/// chosen rate is the rate the follower locks against. AUTO picks
/// preserve the current `project_fps` as the nominal fallback
/// label with auto-detection on: per the lock preferences'
/// host auto-detect semantics the engine ignores the nominal rate
/// and adopts the first valid wire rate, so cycling back to AUTO
/// restores wire-rate adoption (the preserved value stays inside
/// the validated 24/25/29/30 domain; an out-of-domain hand value
/// falls back to the nominal 30). A hand-edited in-between strict
/// value cycles to the next strict preset above it; any current
/// AUTO selection cycles to 24 strict.
fn next_sync_fps_preset(current_fps: u8, auto_detect: bool) -> (u8, bool) {
    const STRICT_PRESETS: [u8; 4] = [24, 25, 29, 30];
    if auto_detect {
        return (STRICT_PRESETS[0], false);
    }
    STRICT_PRESETS
        .iter()
        .copied()
        .find(|preset| *preset > current_fps)
        .map_or_else(
            || {
                let preserved = if STRICT_PRESETS.contains(&current_fps) {
                    current_fps
                } else {
                    STRICT_PRESETS[3]
                };
                (preserved, true)
            },
            |preset| (preset, false),
        )
}
