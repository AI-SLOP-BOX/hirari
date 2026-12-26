//! View cards for the AmeUI shell.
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

impl HirariAmeApp {
    /// Session pre-roll length in bars (see `preroll_bars_value`):
    /// the transport record starts read this, the settings selector
    /// paints it, and the selector writes it through
    /// `set_session_preroll_bars` after persisting.
    pub(in crate::ameui) fn session_preroll_bars(&self) -> u32 {
        preroll_bars_value()
    }

    /// Sets the session pre-roll length (clamped to 0..=4). Paired with
    /// a successful `save_preroll_bars` persist by the selector; tests
    /// set it directly to pin record starts deterministically.
    pub(in crate::ameui) fn set_session_preroll_bars(&self, bars: u32) {
        set_preroll_bars_value(bars);
    }

    pub(crate) fn audio_settings_view(&self) -> View {
        let sample_rate = self.sample_rate.get();
        // Audio settings (the audio settings parity): sample-rate and
        // buffer cyclers plus reconnect, read from the engine each poll.
        let audio_ready = self.audio_ready.get();
        let audio_devices = self.device_count.get();
        let audio_buffer = self.audio_buffer.get();
        let rate_core = self.core.clone();
        let rate_state = self.audio_buffer.clone();
        let rate_sample_rate = self.sample_rate.clone();
        let rate_status = self.status.clone();
        let rate_precount = self.precount_bars.clone();
        let jack_manages_device = cfg!(target_os = "linux") && audio_ready;
        let rate_button = ButtonView::new(format!("{:.1} kHz", sample_rate / 1000.0))
            .action_id("audio.sample_rate_cycle")
            .tooltip(if jack_manages_device {
                "Project rate follows the loaded session. JACK controls the device rate."
            } else {
                "Cycle the sample rate"
            })
            .secondary()
            .disabled(jack_manages_device)
            .on_press(move |_| {
                const RATES: [u32; 5] = [44_100, 48_000, 88_200, 96_000, 192_000];
                let Some(core) = &rate_core else { return };
                let current = rate_sample_rate.get() as u32;
                let next = RATES
                    .iter()
                    .copied()
                    .find(|rate| *rate > current)
                    .unwrap_or(RATES[0]);
                if core.apply_audio_config(next, rate_state.get()) {
                    rate_status.set(format!("AUDIO {} Hz", next));
                    let device_uid = crate::settings::load_audio()
                        .map(|stored| stored.device_uid)
                        .unwrap_or_default();
                    crate::settings::save_audio(&crate::settings::AudioSettings {
                        sample_rate: next,
                        buffer_size: rate_state.get(),
                        device_uid,
                        low_latency_mode: crate::settings::load_audio()
                            .is_some_and(|stored| stored.low_latency_mode),
                        precount_bars: preserved_precount_bars(&rate_precount),
                        preroll_bars: preserved_preroll_bars(),
                    });
                } else {
                    rate_status.set("AUDIO CONFIG FAILED".to_owned());
                }
            });
        let buffer_core = self.core.clone();
        let buffer_state = self.audio_buffer.clone();
        let buffer_sample_rate = self.sample_rate.clone();
        let buffer_status = self.status.clone();
        let buffer_precount = self.precount_bars.clone();
        let buffer_feedback = self.transport_feedback.clone();
        let buffer_button = ButtonView::new(format!("{audio_buffer} spl"))
            .action_id("audio.buffer_cycle")
            .secondary()
            .on_press(move |_| {
                const SIZES: [u32; 7] = [32, 64, 128, 256, 512, 1024, 2048];
                let Some(core) = &buffer_core else { return };
                let next = SIZES
                    .iter()
                    .copied()
                    .find(|size| *size > buffer_state.get())
                    .unwrap_or(SIZES[0]);
                let rate = buffer_sample_rate.get().max(1.0) as u32;
                if core.apply_audio_config(rate, next) {
                    buffer_state.set(next);
                    buffer_status.set(format!("AUDIO BUFFER {}", next));
                    let device_uid = crate::settings::load_audio()
                        .map(|stored| stored.device_uid)
                        .unwrap_or_default();
                    crate::settings::save_audio(&crate::settings::AudioSettings {
                        sample_rate: rate,
                        buffer_size: next,
                        device_uid,
                        low_latency_mode: crate::settings::load_audio()
                            .is_some_and(|stored| stored.low_latency_mode),
                        precount_bars: preserved_precount_bars(&buffer_precount),
                        preroll_bars: preserved_preroll_bars(),
                    });
                } else {
                    buffer_status.set("AUDIO CONFIG FAILED".to_owned());
                    buffer_feedback.set(Some("Audio buffer could not be changed".to_owned()));
                }
            });
        let reconnect_core = self.core.clone();
        let reconnect_status = self.status.clone();
        let reconnect_button = ButtonView::new("RECONNECT")
            .action_id("audio.reconnect")
            .secondary()
            .on_press(move |_| {
                if let Some(core) = &reconnect_core {
                    core.try_reconnect_audio_device();
                    reconnect_status.set(if core.is_audio_device_ready() {
                        "DEVICE RECONNECTED".to_owned()
                    } else {
                        "DEVICE RECONNECT FAILED".to_owned()
                    });
                }
            });
        // Device cycle + select (on_select_device): the cycle picks
        // a pending index, USE applies it at the current config values.
        let device_list = self.audio_devices.get();
        let pending_index = self
            .device_index
            .get()
            .min(device_list.len().saturating_sub(1) as u32);
        let device_name = device_list
            .get(pending_index as usize)
            .map(|device| device.name.clone())
            .unwrap_or_else(|| "no device".to_owned());
        let cycle_state = self.device_index.clone();
        let device_count_for_cycle = device_list.len() as u32;
        let device_button = ButtonView::new(format!("DEVICE: {device_name}"))
            .action_id("audio.device_cycle")
            .secondary()
            .on_press(move |_| {
                if device_count_for_cycle > 0 {
                    cycle_state.set((cycle_state.get() + 1) % device_count_for_cycle);
                }
            });
        let use_core = self.core.clone();
        let use_devices = self.audio_devices.clone();
        let use_index = self.device_index.clone();
        let use_buffer = self.audio_buffer.clone();
        let use_sample_rate = self.sample_rate.clone();
        let use_status = self.status.clone();
        let use_precount = self.precount_bars.clone();
        let use_button = ButtonView::new("USE")
            .action_id("audio.device_select")
            .secondary()
            .on_press(move |_| {
                let Some(core) = &use_core else { return };
                let devices = use_devices.get();
                let index = use_index.get().min(devices.len().saturating_sub(1) as u32) as usize;
                let Some(device) = devices.get(index) else {
                    return;
                };
                let sample_rate = match use_sample_rate.get().round() as u32 {
                    44_100 | 48_000 | 88_200 | 96_000 | 192_000 => {
                        use_sample_rate.get().round() as u32
                    }
                    _ => 48_000,
                };
                let buffer_size = match use_buffer.get() {
                    32 | 64 | 128 | 256 | 512 | 1024 | 2048 => use_buffer.get(),
                    _ => 256,
                };
                if core.select_audio_device(device.id, sample_rate, buffer_size) {
                    use_status.set(format!("AUDIO DEVICE SELECTED: {}", device.name));
                    crate::settings::save_audio(&crate::settings::AudioSettings {
                        sample_rate,
                        buffer_size,
                        device_uid: device.uid.clone(),
                        low_latency_mode: crate::settings::load_audio()
                            .is_some_and(|stored| stored.low_latency_mode),
                        precount_bars: preserved_precount_bars(&use_precount),
                        preroll_bars: preserved_preroll_bars(),
                    });
                } else {
                    use_status.set("DEVICE SELECTION FAILED".to_owned());
                }
            });
        let device_rate = self.device_sample_rate.get();
        let io_rate = if device_rate > 0.0 && (device_rate - sample_rate).abs() >= 1.0 {
            format!(" · {:.1} kHz I/O", device_rate / 1000.0)
        } else {
            String::new()
        };
        // Metronome count-in (pre-count) length for record starts.
        let precount_state = self.precount_bars.clone();
        let bars = self.precount_bars.get().min(4);
        let mut precount_options = vec![SelectOption::new("0", "No count-in")];
        for value in 1..=4u32 {
            precount_options.push(SelectOption::new(
                value.to_string(),
                format!("{value} bar{} click", if value == 1 { "" } else { "s" }),
            ));
        }
        let precount_selector = SelectView::new(bars.to_string(), precount_options)
            .action_id("audio.precount")
            .on_change(move |value| {
                let bars = value.parse::<u32>().unwrap_or(1).clamp(0, 4);
                precount_state.set(bars);
                // Persist alongside the other audio preferences so the
                // choice survives a restart (the transport adopts the
                // stored value at record start).
                crate::settings::save_precount_bars(bars);
            });
        // The selector is offered unconditionally, but clicks only
        // sound with the metronome on: say so when a count-in is armed
        // with the click off (the record start auto-enables it and
        // names it in the transport feedback).
        let click_auto_enable_note = bars > 0 && !self.metronome_enabled.get();

        // Transport pre-roll length for record starts: playback rolls
        // this many bars before the punch-in / record position while
        // capture stays disarmed until that anchor (the count-in, when
        // armed, clicks before the pre-roll span). Persist-first like
        // the undo-depth cycler below: the preference store runs first
        // and the session copy moves only on a successful store, so a
        // failed write leaves the painted/recorded value untouched.
        let preroll_bars_now = self.session_preroll_bars();
        let mut preroll_options = vec![SelectOption::new("0", "No pre-roll")];
        for value in 1..=4u32 {
            preroll_options.push(SelectOption::new(
                value.to_string(),
                format!("{value} bar{} roll", if value == 1 { "" } else { "s" }),
            ));
        }
        let preroll_feedback = self.transport_feedback.clone();
        let preroll_selector = SelectView::new(preroll_bars_now.to_string(), preroll_options)
            .action_id("audio.preroll")
            .on_change(move |value| {
                let bars = value.parse::<u32>().unwrap_or(0).clamp(0, 4);
                match crate::settings::save_preroll_bars(bars) {
                    true => set_preroll_bars_value(bars),
                    false => preroll_feedback.set(Some("Pre-roll could not be saved".to_owned())),
                }
            });

        let low_latency_core = self.core.clone();
        let low_latency_state = self.low_latency_mode.clone();
        let low_latency_sample_rate = self.sample_rate.clone();
        let low_latency_buffer = self.audio_buffer.clone();
        let low_latency_precount = self.precount_bars.clone();
        let low_latency_on = self.low_latency_mode.get();
        let low_latency_button = ButtonView::new("LOW LATENCY")
            .action_id("audio.low_latency_toggle")
            .tooltip("Constrain plugin delay compensation for lower monitoring latency")
            .on_press(move |_| {
                let Some(core) = &low_latency_core else {
                    return;
                };
                let next = !low_latency_state.get();
                if core.set_low_latency_mode(next) {
                    low_latency_state.set(core.low_latency_mode());
                    let sample_rate = match low_latency_sample_rate.get().round() as u32 {
                        44_100 | 48_000 | 88_200 | 96_000 | 192_000 => {
                            low_latency_sample_rate.get().round() as u32
                        }
                        _ => 48_000,
                    };
                    let buffer_size = match low_latency_buffer.get() {
                        32 | 64 | 128 | 256 | 512 | 1024 | 2048 => low_latency_buffer.get(),
                        _ => 256,
                    };
                    let device_uid = crate::settings::load_audio()
                        .map(|stored| stored.device_uid)
                        .unwrap_or_default();
                    crate::settings::save_audio(&crate::settings::AudioSettings {
                        sample_rate,
                        buffer_size,
                        device_uid,
                        low_latency_mode: next,
                        precount_bars: preserved_precount_bars(&low_latency_precount),
                        preroll_bars: preserved_preroll_bars(),
                    });
                }
            });
        let low_latency_button = if low_latency_on {
            low_latency_button.primary()
        } else {
            low_latency_button.secondary()
        };

        // External sync setup: protocol/source cyclers, the enable
        // toggle, and the project-FPS cycler, applied through the
        // prefs-aware configure route with the persisted sync
        // settings (and persisted on acceptance, restored at
        // startup). All labels mirror engine state each poll, so a
        // rejected combination (e.g. enabled Internal + MTC) never
        // sticks. An off-table stored source paints its raw label
        // from the readout (see `ext_sync_source_paint_label`), and
        // presses that only change other fields rebuild their
        // candidate from the engine re-read (`ext_sync_press_base`),
        // so it is never clobbered by the stale painted index.
        let sync_protocol_index = self.ext_sync_protocol.get().min(2) as usize;
        // Paint truth: the readout's raw source segment wins over the
        // cycler index for off-table sources (the index state keeps
        // its previous value there), so a stored `MidiPort(99)`
        // paints `SRC: MIDI 99`, never the stale table label.
        let sync_source_label = HirariAmeApp::ext_sync_source_paint_label(
            &self.ext_sync_readout.get(),
            &self.ext_sync_midi_endpoints.get(),
        );
        let sync_enabled_now = self.ext_sync_enabled.get();
        let sync_endpoints = self.ext_sync_midi_endpoints.clone();
        let sync_proto_core = self.core.clone();
        let sync_proto_state = self.ext_sync_protocol.clone();
        let sync_proto_source = self.ext_sync_source.clone();
        let sync_proto_enabled = self.ext_sync_enabled.clone();
        let sync_proto_status = self.status.clone();
        let sync_proto_feedback = self.transport_feedback.clone();
        let sync_proto_endpoints = sync_endpoints.clone();
        let sync_protocol_button = ButtonView::new(format!(
            "SYNC: {}",
            EXT_SYNC_PROTOCOLS[sync_protocol_index].1
        ))
        .action_id("audio.external_sync_protocol")
        .tooltip("Cycle external sync protocol: MIDI Clock, MTC, LTC")
        .secondary()
        .on_press(move |_| {
            let Some(core) = &sync_proto_core else {
                return;
            };
            // Only the protocol changes here: source/enabled come
            // from the engine re-read, so an off-table source is
            // preserved instead of overwritten by the painted index.
            let (engine_protocol, engine_source, engine_enabled) = ext_sync_press_base(
                core,
                &sync_proto_endpoints.get(),
                &sync_proto_state,
                &sync_proto_source,
                &sync_proto_enabled,
            );
            let next = (engine_protocol + 1) % 3;
            if apply_external_sync_with_source(
                core,
                next,
                engine_source,
                engine_enabled,
                &sync_proto_status,
                &sync_proto_feedback,
            ) {
                sync_proto_state.set(next);
            }
        });
        let sync_source_core = self.core.clone();
        let sync_source_state = self.ext_sync_source.clone();
        let sync_source_protocol = self.ext_sync_protocol.clone();
        let sync_source_enabled = self.ext_sync_enabled.clone();
        let sync_source_readout = self.ext_sync_readout.clone();
        let sync_source_status = self.status.clone();
        let sync_source_feedback = self.transport_feedback.clone();
        let sync_source_endpoints = sync_endpoints.clone();
        let sync_source_button = ButtonView::new(format!("SRC: {sync_source_label}"))
            .action_id("audio.external_sync_source")
            .tooltip("Cycle external sync source: internal, MIDI/audio port, network")
            .secondary()
            .on_press(move |_| {
                let Some(core) = &sync_source_core else {
                    return;
                };
                // The one press that deliberately CHANGES the
                // source. Protocol/enabled come from the engine
                // re-read; the next source advances one table
                // entry from the engine source's table position,
                // and an off-table source (no cycler position)
                // enters the table at its first entry, INTERNAL.
                let (engine_protocol, engine_source, engine_enabled) = ext_sync_press_base(
                    core,
                    &sync_source_endpoints.get(),
                    &sync_source_protocol,
                    &sync_source_state,
                    &sync_source_enabled,
                );
                let endpoints_now = sync_source_endpoints.get();
                let entries =
                    crate::ameui::shell::polling_engine::sync_source_entries(&endpoints_now);
                let (next_source, entered_from_off_table) =
                    sync_source_cycler_next(&entries, engine_source);
                if let Some(previous) = entered_from_off_table {
                    log::info!(
                        "external sync source cycler entered the table at INTERNAL \
                         from off-table source {previous:?}"
                    );
                }
                if apply_external_sync_with_source(
                    core,
                    engine_protocol,
                    next_source,
                    engine_enabled,
                    &sync_source_status,
                    &sync_source_feedback,
                ) {
                    if let Some(position) = entries.iter().position(|entry| *entry == next_source) {
                        sync_source_state.set(position as u32);
                    }
                    sync_source_readout
                        .set(readout_with_source(&sync_source_readout.get(), next_source));
                }
            });
        let sync_enable_core = self.core.clone();
        let sync_enable_state = self.ext_sync_enabled.clone();
        let sync_enable_protocol = self.ext_sync_protocol.clone();
        let sync_enable_source = self.ext_sync_source.clone();
        let sync_enable_status = self.status.clone();
        let sync_enable_feedback = self.transport_feedback.clone();
        let sync_enable_endpoints = sync_endpoints.clone();
        let sync_enable_button = ButtonView::new("EXTERNAL SYNC")
            .action_id("audio.external_sync_toggle")
            .tooltip("Enable external sync (MIDI Clock / MTC / LTC chase)")
            .on_press(move |_| {
                let Some(core) = &sync_enable_core else {
                    return;
                };
                // Only `enabled` flips here: protocol/source come from
                // the engine re-read, so toggling preserves an
                // off-table source instead of overwriting it with the
                // painted index.
                let (engine_protocol, engine_source, engine_enabled) = ext_sync_press_base(
                    core,
                    &sync_enable_endpoints.get(),
                    &sync_enable_protocol,
                    &sync_enable_source,
                    &sync_enable_state,
                );
                let next = !engine_enabled;
                if apply_external_sync_with_source(
                    core,
                    engine_protocol,
                    engine_source,
                    next,
                    &sync_enable_status,
                    &sync_enable_feedback,
                ) {
                    sync_enable_state.set(next);
                }
            });
        let sync_enable_button = if sync_enabled_now {
            sync_enable_button.primary()
        } else {
            sync_enable_button.secondary()
        };
        // Project frame-rate cycler, in the declared cycle order
        // 24 strict → 25 → 29 → 30 strict → AUTO → 24 …: picking a
        // strict rate stores it as an auto-detect-off `project_fps`
        // and re-applies the current protocol/source/enabled with
        // it, so the host follower locks against the real project
        // rate; picking AUTO stores auto-detect on with the current
        // `project_fps` preserved as the nominal (ignored) fallback,
        // restoring wire-rate adoption. With nothing stored the
        // label reads AUTO (the legacy default). The press always
        // re-reads the stored settings and computes the next
        // selection from that file value (adopting it as the paint
        // hint on the read), never from the painted hint.
        let (sync_fps_now, sync_fps_auto) = sync_fps_value();
        let sync_fps_label = if sync_fps_auto {
            "FPS: AUTO".to_owned()
        } else {
            format!("FPS: {sync_fps_now}")
        };
        let sync_fps_core = self.core.clone();
        let sync_fps_protocol = self.ext_sync_protocol.clone();
        let sync_fps_source = self.ext_sync_source.clone();
        let sync_fps_enabled = self.ext_sync_enabled.clone();
        let sync_fps_status = self.status.clone();
        let sync_fps_feedback = self.transport_feedback.clone();
        let sync_fps_endpoints = sync_endpoints.clone();
        let sync_fps_button = ButtonView::new(sync_fps_label)
            .action_id("audio.external_sync_fps")
            .tooltip(
                "Cycle external sync project frame rate: 24, 25, 29, 30 strict, then AUTO (adopts the wire rate), then 24",
            )
            .secondary()
            .on_press(move |_| {
                let Some(core) = &sync_fps_core else {
                    return;
                };
                let stored = reread_stored_external_sync_settings();
                // Only the frame rate changes here: protocol/source/
                // enabled come from the engine re-read (the stored
                // snapshot above still supplies the timecode/MMC/MIDI
                // preferences), so an off-table source survives the
                // FPS press in the engine and the file.
                let (engine_protocol, engine_source, engine_enabled) = ext_sync_press_base(
                    core,
                    &sync_fps_endpoints.get(),
                    &sync_fps_protocol,
                    &sync_fps_source,
                    &sync_fps_enabled,
                );
                let Some(mut candidate) = external_sync_candidate_with_source(
                    stored,
                    engine_protocol,
                    engine_source,
                    engine_enabled,
                ) else {
                    sync_fps_feedback.set(Some(
                        "External sync rejected: invalid_sync_configuration".to_owned(),
                    ));
                    return;
                };
                let (next_fps, next_auto) = next_sync_fps_preset(
                    candidate.timecode.project_fps,
                    candidate.timecode.auto_detect_frame_rate,
                );
                candidate.timecode.project_fps = next_fps;
                candidate.timecode.auto_detect_frame_rate = next_auto;
                if apply_external_sync_settings(
                    core,
                    &candidate,
                    &sync_fps_status,
                    &sync_fps_feedback,
                ) {
                    sync_fps_status.set(if next_auto {
                        "EXTERNAL SYNC FPS AUTO".to_owned()
                    } else {
                        format!("EXTERNAL SYNC FPS {next_fps}")
                    });
                }
            });

        // Undo depth + timed-autosave interval (round-15 P3-12),
        // persist-first like the focus/mixer toggles: the preference
        // store runs first and the State mirrors (and, for undo, the
        // live engine apply) move only on a successful store, so a
        // failed write leaves the painted values untouched and the
        // next restart still reads exactly what the card shows.
        let undo_depth_now = self.undo_max_depth.get();
        let undo_depth_core = self.core.clone();
        let undo_depth_state = self.undo_max_depth.clone();
        let undo_depth_status = self.status.clone();
        let undo_depth_feedback = self.transport_feedback.clone();
        let undo_depth_button = ButtonView::new(format!("{undo_depth_now} STEPS"))
            .action_id("audio.undo_depth_cycle")
            .tooltip(
                "Cycle undo history depth (applies immediately; shrinking trims the oldest steps)",
            )
            .secondary()
            .on_press(move |_| {
                let next = next_undo_depth_preset(undo_depth_state.get());
                match crate::ui_shared::preferences::store_undo_max_depth(next) {
                    Ok(clamped) => {
                        undo_depth_state.set(clamped);
                        let applied = undo_depth_core
                            .as_ref()
                            .is_some_and(|core| core.set_undo_max_depth(clamped));
                        undo_depth_status.set(if applied {
                            format!("UNDO DEPTH {clamped}")
                        } else {
                            format!("UNDO DEPTH {clamped} (APPLIES ON RESTART)")
                        });
                    }
                    Err(_) => {
                        undo_depth_status.set("UNDO DEPTH SAVE FAILED".to_owned());
                        undo_depth_feedback.set(Some("Undo depth could not be saved".to_owned()));
                    }
                }
            });
        let autosave_secs_now = self.autosave_interval_secs.get();
        let autosave_state = self.autosave_interval_secs.clone();
        let autosave_status = self.status.clone();
        let autosave_feedback = self.transport_feedback.clone();
        let autosave_button =
            ButtonView::new(format!("AUTOSAVE {}", autosave_interval_label(autosave_secs_now)))
                .action_id("audio.autosave_interval_cycle")
                .tooltip("Cycle timed autosave interval. Off stops crash-recovery writes for edits made while off.")
                .secondary()
                .on_press(move |_| {
                    let next = next_autosave_preset(autosave_state.get());
                    match crate::ui_shared::preferences::store_autosave_interval_secs(next) {
                        Ok(clamped) => {
                            autosave_state.set(clamped);
                            autosave_status.set(if clamped == 0 {
                                "AUTOSAVE OFF — NO CRASH RECOVERY FOR NEW EDITS".to_owned()
                            } else {
                                format!(
                                    "AUTOSAVE EVERY {}",
                                    autosave_interval_label(clamped)
                                )
                            });
                        }
                        Err(_) => {
                            autosave_status.set("AUTOSAVE INTERVAL SAVE FAILED".to_owned());
                            autosave_feedback
                                .set(Some("Autosave interval could not be saved".to_owned()));
                        }
                    }
                });
        let mut history_row = vec![
            View::Caption("UNDO DEPTH".to_owned()),
            undo_depth_button.into(),
            autosave_button.into(),
        ];
        if autosave_secs_now == 0 {
            // Honest disabled semantics beside the cycler: with the
            // timed write off, edits have no crash recovery (an older
            // autosave file from an enabled session still recovers at
            // startup, but nothing new is written while off).
            history_row.push(View::Caption("NO CRASH RECOVERY".to_owned()));
        }

        let mut countin_row = vec![
            View::Caption("RECORD COUNT-IN".to_owned()),
            View::from(precount_selector).frame(Some(160), Some(32)),
        ];
        if click_auto_enable_note {
            countin_row.push(View::Caption("CLICK AUTO-ENABLES".to_owned()));
        }
        countin_row.push(View::Caption("PRE-ROLL".to_owned()));
        countin_row.push(View::from(preroll_selector).frame(Some(160), Some(32)));
        countin_row.push(View::Caption("LOW LATENCY".to_owned()));
        countin_row.push(low_latency_button.into());

        let audio_card = View::Card(vec![
            View::HStack(vec![
                icon("audio"),
                View::Text("AUDIO".to_owned()),
                device_button.into(),
                use_button.into(),
                rate_button.into(),
                buffer_button.into(),
                reconnect_button.into(),
                View::Caption(format!(
                    "{} devices · {} · {:.1}ms{io_rate}",
                    audio_devices,
                    if audio_ready { "READY" } else { "NO DEVICE" },
                    self.io_latency_ms.get()
                )),
            ]),
            View::HStack(countin_row),
            View::HStack(history_row),
            View::HStack(vec![
                View::Caption("EXTERNAL SYNC".to_owned()),
                sync_protocol_button.into(),
                sync_source_button.into(),
                sync_enable_button.into(),
                View::Caption(self.ext_sync_readout.get()),
            ]),
            // The FPS cycler gets its own row: appended to the sync
            // row it paints past the card's clipped edge (no paint
            // bounds), while the readout caption after the toggle
            // is harmless when clipped.
            View::HStack(vec![
                View::Caption("PROJECT FPS".to_owned()),
                sync_fps_button.into(),
            ]),
        ]);

        audio_card
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preroll_select(tree: &ame_ui::view::ViewTree) -> Option<(ame_ui::view::ViewId, String)> {
        let mut nodes = vec![&tree.root];
        while let Some(node) = nodes.pop() {
            if let ame_ui::view::ViewKind::Select {
                action_id,
                selected,
                ..
            } = &node.kind
            {
                if action_id.as_deref() == Some("audio.preroll") {
                    return Some((node.id, selected.clone()));
                }
            }
            nodes.extend(&node.children);
        }
        None
    }

    #[test]
    fn preroll_session_value_clamps_to_the_selector_domain() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        app.set_session_preroll_bars(9);
        assert_eq!(app.session_preroll_bars(), 4);
        app.set_session_preroll_bars(0);
        assert_eq!(app.session_preroll_bars(), 0);
    }

    #[test]
    fn preroll_selector_paints_persists_and_restores() {
        let _env = crate::ui_shared::preferences::IsolatedConfigEnv::enter("audio-settings");
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        // Pin the session value so the painted selection is
        // deterministic regardless of the machine's stored preference.
        app.set_session_preroll_bars(0);
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        for _ in 0..12 {
            app.poll_engine();
        }
        let viewport = ame_ui::app::Viewport {
            width: 1586,
            height: 1050,
        };
        let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();

        let (input, selected) = preroll_select(harness.tree()).expect("pre-roll selector");
        assert_eq!(selected, "0", "no pre-roll until the user opts in");

        assert!(harness.choose_select_option(input, "2").unwrap());
        assert_eq!(
            harness.app().session_preroll_bars(),
            2,
            "a successful persist moves the session value"
        );
        assert_eq!(
            crate::settings::load_audio().map(|stored| stored.preroll_bars),
            Some(2),
            "the selector choice must be persisted"
        );
        harness.refresh().unwrap();
        let (_, selected) = preroll_select(harness.tree()).expect("pre-roll selector");
        assert_eq!(selected, "2", "the selector repaints the chosen value");

        // Restore zero so the shared settings file returns to the
        // no-pre-roll default for other tests (the low-latency
        // toggle test restores the same way).
        let (input, _) = preroll_select(harness.tree()).expect("pre-roll selector");
        assert!(harness.choose_select_option(input, "0").unwrap());
        assert_eq!(harness.app().session_preroll_bars(), 0);
        assert_eq!(
            crate::settings::load_audio().map(|stored| stored.preroll_bars),
            Some(0)
        );
    }

    #[test]
    fn sync_fps_preset_cycles_the_wire_rates_through_auto() {
        // Declared cycle order: 24 strict → 25 → 29 → 30 strict →
        // AUTO → 24 strict … Strict picks carry auto-detect off.
        assert_eq!(next_sync_fps_preset(24, false), (25, false));
        assert_eq!(next_sync_fps_preset(25, false), (29, false));
        assert_eq!(next_sync_fps_preset(29, false), (30, false));
        // 30 strict → AUTO: auto-detect on, nominal 30 preserved.
        assert_eq!(next_sync_fps_preset(30, false), (30, true));
        // AUTO → 24 strict, whatever nominal was preserved.
        assert_eq!(next_sync_fps_preset(30, true), (24, false));
        assert_eq!(next_sync_fps_preset(24, true), (24, false));
        // Hand-edited in-between strict values cycle to the next
        // strict preset above them.
        assert_eq!(next_sync_fps_preset(26, false), (29, false));
        // An out-of-domain strict value still lands on AUTO with the
        // nominal fallback (validation would refuse the raw value).
        assert_eq!(next_sync_fps_preset(31, false), (30, true));
    }

    #[test]
    fn external_sync_restores_stored_fps_and_fps_cycler_persists() {
        let _env = crate::ui_shared::preferences::IsolatedConfigEnv::enter("audio-settings");
        use hirari_core_bridge::sync_transport::{
            SyncProtocol, SyncSource, TimecodeLockPreferences,
        };
        let previous = crate::settings::load_external_sync();
        // Seed a stored strict-29, enabled MTC configuration: the
        // next app creation must restore it into the engine (and
        // the poll mirrors) instead of the legacy defaults.
        let mut seeded = crate::settings::default_external_sync_settings();
        seeded.source = SyncSource::MidiPort(1);
        seeded.protocol = SyncProtocol::Mtc;
        seeded.enabled = true;
        seeded.timecode = TimecodeLockPreferences {
            lock_frames: 3,
            drop_out_frames: 10,
            inhibit_restart_ms: 500,
            auto_detect_frame_rate: false,
            project_fps: 29,
        };
        seeded.mmc_device_id = 7;
        assert!(crate::settings::save_external_sync(&seeded));
        set_sync_fps_value(29, false);

        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        for _ in 0..25 {
            app.poll_engine();
        }
        assert!(
            app.ext_sync_enabled.get(),
            "stored enabled sync restores at startup"
        );
        assert_eq!(app.ext_sync_protocol.get(), 1);
        // Index is the position in the dynamic entry list (batch 423):
        // MidiPort(1) is only on-list when an endpoint enumerates it.
        let entries = crate::ameui::shell::polling_engine::sync_source_entries(
            &app.ext_sync_midi_endpoints.get(),
        );
        assert_eq!(
            app.ext_sync_source.get(),
            entries
                .iter()
                .position(|entry| *entry == SyncSource::MidiPort(1))
                .map(|position| position as u32)
                .unwrap_or(0),
            "stored source index mirrors its entry-list position"
        );
        assert_eq!(sync_fps_value(), (29, false));

        // Taller viewport than the pre-roll test: the sync row sits
        // low in the audio card, and the FPS row below it must
        // paint inside the harness viewport to be clickable.
        // (1500px: card growth in later batches pushed the button
        // to y=1403 in a 1400px viewport.)
        let viewport = ame_ui::app::Viewport {
            width: 1586,
            height: 1500,
        };
        let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();
        let fps_button = harness
            .find_button("FPS: 29")
            .expect("FPS cycler paints stored rate");
        let clicked = harness.click_button(fps_button).unwrap();
        assert!(
            clicked,
            "FPS cycler click must land (bounds {:?}, readout {:?})",
            harness.button_bounds(fps_button),
            harness.app().ext_sync_readout.get()
        );
        let stored = crate::settings::load_external_sync().expect("FPS cycle persists");
        assert_eq!(stored.timecode.project_fps, 30);
        assert!(
            !stored.timecode.auto_detect_frame_rate,
            "picked rate is strict"
        );
        assert!(stored.enabled, "FPS cycle re-applies current enabled state");
        assert_eq!(stored.mmc_device_id, 7, "stored MMC id preserved");
        assert_eq!(sync_fps_value(), (30, false));
        harness.refresh().unwrap();
        assert!(
            harness.find_button("FPS: 30").is_some(),
            "cycler repaints the picked rate"
        );

        // Toggling sync off persists disabled with the picked rate.
        let toggle = harness
            .find_button("EXTERNAL SYNC")
            .expect("sync toggle paints");
        assert!(harness.click_button(toggle).unwrap());
        let stored = crate::settings::load_external_sync().expect("toggle persists");
        assert!(!stored.enabled);
        assert_eq!(stored.timecode.project_fps, 30);

        // External-edit + AUTO steps: re-enable sync, pin a stale
        // paint hint, then write strict-29 to the shared file behind
        // the session's back (what a hand edit or another surface
        // would do). The paint hint must refresh from the file, and
        // the next FPS press must compute from the file value
        // (29 → 30), not from the stale hint (24 → 25).
        harness.refresh().unwrap();
        let toggle = harness
            .find_button("EXTERNAL SYNC")
            .expect("sync toggle paints");
        assert!(harness.click_button(toggle).unwrap());
        let stored = crate::settings::load_external_sync().expect("re-enable persists");
        assert!(stored.enabled);
        assert_eq!(stored.timecode.project_fps, 30);

        set_sync_fps_value(24, false);
        assert_eq!(
            sync_fps_value(),
            (24, false),
            "pinned hint paints until the file changes"
        );
        assert!(crate::settings::save_external_sync(&seeded));
        assert_eq!(
            sync_fps_value(),
            (29, false),
            "paint hint refreshes from the file after an external edit"
        );
        harness.refresh().unwrap();
        let fps_button = harness
            .find_button("FPS: 29")
            .expect("cycler repaints the externally edited rate");
        assert!(harness.click_button(fps_button).unwrap());
        let stored = crate::settings::load_external_sync().expect("FPS cycle persists");
        assert_eq!(
            stored.timecode.project_fps, 30,
            "press computed next from the file value 29, not the stale hint 24"
        );
        assert!(
            !stored.timecode.auto_detect_frame_rate,
            "picked rate is strict"
        );
        assert_eq!(sync_fps_value(), (30, false));

        // 30 strict → AUTO: persists auto-detect with the nominal
        // rate preserved, paints AUTO, and cycles on to 24 strict.
        harness.refresh().unwrap();
        let fps_button = harness
            .find_button("FPS: 30")
            .expect("cycler paints strict 30");
        assert!(harness.click_button(fps_button).unwrap());
        let stored = crate::settings::load_external_sync().expect("AUTO cycle persists");
        assert!(
            stored.timecode.auto_detect_frame_rate,
            "AUTO selection persists auto-detect on"
        );
        assert_eq!(
            stored.timecode.project_fps, 30,
            "AUTO preserves the nominal rate (ignored by the lock engine)"
        );
        assert!(
            stored.enabled,
            "AUTO cycle re-applies current enabled state"
        );
        assert_eq!(sync_fps_value(), (30, true));
        harness.refresh().unwrap();
        let fps_button = harness
            .find_button("FPS: AUTO")
            .expect("cycler paints AUTO");
        assert!(harness.click_button(fps_button).unwrap());
        let stored = crate::settings::load_external_sync().expect("post-AUTO cycle persists");
        assert_eq!(
            stored.timecode.project_fps, 24,
            "AUTO cycles on to 24 strict"
        );
        assert!(
            !stored.timecode.auto_detect_frame_rate,
            "post-AUTO pick is strict again"
        );
        assert_eq!(sync_fps_value(), (24, false));
        harness.refresh().unwrap();
        assert!(
            harness.find_button("FPS: 24").is_some(),
            "cycler repaints the post-AUTO rate"
        );

        // Restore the previously stored block (or the disabled
        // defaults when none was valid) so the shared settings file
        // returns to its prior behavior for other tests.
        match &previous {
            Some(previous) => {
                assert!(crate::settings::save_external_sync(previous));
                set_sync_fps_value(
                    previous.timecode.project_fps,
                    previous.timecode.auto_detect_frame_rate,
                );
            }
            None => {
                assert!(crate::settings::save_external_sync(
                    &crate::settings::default_external_sync_settings()
                ));
                set_sync_fps_value(30, true);
            }
        }
    }

    #[test]
    fn disabled_stored_external_sync_restores_paint_and_first_press_preserves() {
        let _env = crate::ui_shared::preferences::IsolatedConfigEnv::enter("audio-settings");
        use hirari_core_bridge::sync_transport::{
            SyncProtocol, SyncSource, TimecodeLockPreferences,
        };
        let previous = crate::settings::load_external_sync();
        // Seed a disabled stored block (MTC on MIDI port 2, strict
        // 25 fps): startup must still route it through the engine
        // so the poll mirrors the stored protocol/source into the
        // painted cyclers — the first press must not overwrite the
        // stored choices with the engine defaults.
        let mut seeded = crate::settings::default_external_sync_settings();
        seeded.source = SyncSource::MidiPort(2);
        seeded.protocol = SyncProtocol::Mtc;
        seeded.enabled = false;
        seeded.timecode = TimecodeLockPreferences {
            lock_frames: 3,
            drop_out_frames: 10,
            inhibit_restart_ms: 500,
            auto_detect_frame_rate: false,
            project_fps: 25,
        };
        seeded.mmc_device_id = 9;
        assert!(crate::settings::save_external_sync(&seeded));
        set_sync_fps_value(25, false);

        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        for _ in 0..25 {
            app.poll_engine();
        }
        assert!(
            !app.ext_sync_enabled.get(),
            "stored disabled sync stays disabled at startup"
        );
        assert_eq!(
            app.ext_sync_protocol.get(),
            1,
            "stored MTC paints after restart even while disabled"
        );
        let entries = crate::ameui::shell::polling_engine::sync_source_entries(
            &app.ext_sync_midi_endpoints.get(),
        );
        assert_eq!(
            app.ext_sync_source.get(),
            entries
                .iter()
                .position(|entry| *entry == SyncSource::MidiPort(2))
                .map(|position| position as u32)
                .unwrap_or(0),
            "stored MIDI 2 source index mirrors its entry-list position (0 when unenumerated)"
        );
        assert_eq!(sync_fps_value(), (25, false));

        let viewport = ame_ui::app::Viewport {
            width: 1586,
            height: 1800,
        };
        let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();
        assert!(
            harness.find_button("SYNC: MTC").is_some(),
            "protocol cycler paints the stored MTC choice"
        );
        assert!(
            harness.find_button("SRC: MIDI 2").is_some(),
            "source cycler paints the stored MIDI 2 choice"
        );
        assert!(
            harness.find_button("FPS: 25").is_some(),
            "FPS cycler paints the stored strict rate"
        );

        // First press (enable): the stored protocol/source/fps/MMC
        // id must survive, only `enabled` flips.
        let toggle = harness
            .find_button("EXTERNAL SYNC")
            .expect("sync toggle paints");
        assert!(harness.click_button(toggle).unwrap());
        let stored = crate::settings::load_external_sync().expect("enable persists");
        assert!(stored.enabled, "first press enables sync");
        assert_eq!(
            stored.protocol,
            SyncProtocol::Mtc,
            "first press preserves the stored protocol"
        );
        assert_eq!(
            stored.source,
            SyncSource::MidiPort(2),
            "first press preserves the stored source"
        );
        assert_eq!(stored.timecode.project_fps, 25);
        assert!(!stored.timecode.auto_detect_frame_rate);
        assert_eq!(stored.mmc_device_id, 9, "stored MMC id preserved");

        // Restore the previously stored block (or the disabled
        // defaults when none was valid), mirroring the enabled
        // restore test above.
        match &previous {
            Some(previous) => {
                assert!(crate::settings::save_external_sync(previous));
                set_sync_fps_value(
                    previous.timecode.project_fps,
                    previous.timecode.auto_detect_frame_rate,
                );
            }
            None => {
                assert!(crate::settings::save_external_sync(
                    &crate::settings::default_external_sync_settings()
                ));
                set_sync_fps_value(30, true);
            }
        }
    }

    #[test]
    fn sync_source_entries_place_enumerated_endpoints_after_internal() {
        use hirari_core_bridge::sync_transport::SyncSource;
        // Entries are Internal, then enumerated MIDI endpoints
        // (host unique ids) — no Audio/Network tail (removed from
        // the cycler; stored values are off-entry, see below).
        let endpoints = vec![
            (777u32, "LaunchKey 49".to_owned()),
            (258, "MPK mini".to_owned()),
        ];
        let entries = crate::ameui::shell::polling_engine::sync_source_entries(&endpoints);
        assert_eq!(
            entries,
            vec![
                SyncSource::Internal,
                SyncSource::MidiPort(777),
                SyncSource::MidiPort(258),
            ]
        );
        // Empty enumeration: Internal only (batch 425 removed the
        // dead AudioDevice/Network logical slots — stored values
        // still load/paint/preserve, they are just not selectable).
        let bare = crate::ameui::shell::polling_engine::sync_source_entries(&[]);
        assert_eq!(bare, vec![SyncSource::Internal]);
        // The readout source segment follows a source-cycler press
        // immediately (the paint derives off-table labels from it).
        assert_eq!(
            readout_with_source("MTC · MidiPort(99) · OFF · beat 0.0", SyncSource::Internal),
            "MTC · Internal · OFF · beat 0.0"
        );
        assert_eq!(
            readout_with_source("EXTERNAL SYNC OFF", SyncSource::MidiPort(1)),
            "EXTERNAL SYNC OFF",
            "segment-less default readouts pass through for the next poll"
        );
    }

    #[test]
    fn sync_press_fallback_warn_latches_once_per_episode() {
        // Batch 442: the press-fallback warning fires once per
        // failure episode and re-arms after a successful re-read.
        use std::sync::atomic::Ordering;
        EXT_SYNC_PRESS_WARNED.store(false, Ordering::SeqCst);
        assert!(
            !EXT_SYNC_PRESS_WARNED.swap(true, Ordering::SeqCst),
            "first press of the episode warns"
        );
        assert!(
            EXT_SYNC_PRESS_WARNED.swap(true, Ordering::SeqCst),
            "repeat presses in the same episode stay silent"
        );
        EXT_SYNC_PRESS_WARNED.store(false, Ordering::SeqCst);
        assert!(
            !EXT_SYNC_PRESS_WARNED.swap(true, Ordering::SeqCst),
            "a successful re-read re-arms the warning"
        );
        EXT_SYNC_PRESS_WARNED.store(false, Ordering::SeqCst);
    }

    #[test]
    fn sync_source_cycler_next_advances_entries_and_reports_off_entry() {
        use hirari_core_bridge::sync_transport::SyncSource;
        let endpoints = vec![(777u32, "LaunchKey 49".to_owned())];
        let entries = crate::ameui::shell::polling_engine::sync_source_entries(&endpoints);
        // On-list: advance one entry (wrapping), no entry reported.
        assert_eq!(
            sync_source_cycler_next(&entries, SyncSource::Internal),
            (SyncSource::MidiPort(777), None)
        );
        assert_eq!(
            sync_source_cycler_next(&entries, SyncSource::MidiPort(777)),
            (SyncSource::Internal, None),
            "last entry wraps to INTERNAL without an off-entry report"
        );
        assert_eq!(
            sync_source_cycler_next(&entries, SyncSource::Network(8000)),
            (SyncSource::Internal, Some(SyncSource::Network(8000))),
            "stored-but-unselectable sources enter at INTERNAL with a report"
        );
        // Unlisted: enter at the first entry (INTERNAL) and report
        // the source jumped from, so the handler logs it.
        assert_eq!(
            sync_source_cycler_next(&entries, SyncSource::MidiPort(99)),
            (SyncSource::Internal, Some(SyncSource::MidiPort(99)))
        );
        assert_eq!(
            sync_source_cycler_next(&entries, SyncSource::AudioDevice(3)),
            (SyncSource::Internal, Some(SyncSource::AudioDevice(3)))
        );
        assert_eq!(
            sync_source_cycler_next(&entries, SyncSource::Network(1234)),
            (SyncSource::Internal, Some(SyncSource::Network(1234)))
        );
    }

    #[test]
    fn off_table_stored_source_paints_raw_and_other_presses_preserve_it() {
        let _env = crate::ui_shared::preferences::IsolatedConfigEnv::enter("audio-settings");
        use hirari_core_bridge::sync_transport::{
            SyncProtocol, SyncSource, TimecodeLockPreferences,
        };
        let previous = crate::settings::load_external_sync();
        let timecode = |project_fps: u8| TimecodeLockPreferences {
            lock_frames: 3,
            drop_out_frames: 10,
            inhibit_restart_ms: 500,
            auto_detect_frame_rate: false,
            project_fps,
        };
        let viewport = ame_ui::app::Viewport {
            width: 1586,
            height: 1500,
        };
        let engine_status = |core: &hirari_core_bridge::HirariCore| {
            serde_json::from_str::<serde_json::Value>(&core.external_sync_status_json())
                .expect("sync status JSON")
        };

        // Seed a disabled stored block whose source is OFF the cycler
        // table (MidiPort(99)): startup restores it into the engine,
        // the poll keeps the previous (startup 0) index state, and
        // the readout honestly names MidiPort(99).
        let mut seeded = crate::settings::default_external_sync_settings();
        seeded.source = SyncSource::MidiPort(99);
        seeded.protocol = SyncProtocol::Mtc;
        seeded.enabled = false;
        seeded.timecode = timecode(25);
        seeded.mmc_device_id = 9;
        assert!(crate::settings::save_external_sync(&seeded));
        set_sync_fps_value(25, false);

        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        for _ in 0..25 {
            app.poll_engine();
        }
        assert!(!app.ext_sync_enabled.get(), "stored sync stays disabled");
        assert_eq!(app.ext_sync_protocol.get(), 1);
        assert!(
            app.ext_sync_readout.get().contains("MidiPort(99)"),
            "readout honestly names the off-table source: {}",
            app.ext_sync_readout.get()
        );
        let core = app.core.clone().expect("headless core must exist");

        let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();
        assert!(
            harness.find_button("SRC: MIDI 99").is_some(),
            "off-table source paints its raw label, not the stale index"
        );
        assert!(
            harness.find_button("SRC: INTERNAL").is_none(),
            "stale painted INTERNAL must not show for MidiPort(99)"
        );
        assert!(harness.find_button("SYNC: MTC").is_some());

        // FPS press: only the frame rate changes (25 strict → 29);
        // MidiPort(99) must survive in the engine AND the file.
        let fps_button = harness.find_button("FPS: 25").expect("FPS paints 25");
        assert!(harness.click_button(fps_button).unwrap());
        let stored = crate::settings::load_external_sync().expect("FPS press persists");
        assert_eq!(
            stored.source,
            SyncSource::MidiPort(99),
            "FPS press preserves source"
        );
        assert_eq!(stored.protocol, SyncProtocol::Mtc);
        assert!(!stored.enabled);
        assert_eq!(stored.timecode.project_fps, 29);
        assert_eq!(stored.mmc_device_id, 9, "stored MMC id preserved");
        assert_eq!(engine_status(&core)["source"], "MidiPort(99)");

        // Protocol press: MTC → LTC, source still MidiPort(99).
        harness.refresh().unwrap();
        let proto_button = harness
            .find_button("SYNC: MTC")
            .expect("protocol paints MTC");
        assert!(harness.click_button(proto_button).unwrap());
        let stored = crate::settings::load_external_sync().expect("protocol press persists");
        assert_eq!(stored.protocol, SyncProtocol::Ltc);
        assert_eq!(
            stored.source,
            SyncSource::MidiPort(99),
            "protocol press preserves off-table source"
        );
        assert!(!stored.enabled);
        assert_eq!(
            stored.timecode.project_fps, 29,
            "FPS prefs survive protocol press"
        );
        assert_eq!(engine_status(&core)["source"], "MidiPort(99)");

        // Enable press: only `enabled` flips, source preserved.
        harness.refresh().unwrap();
        let toggle = harness.find_button("EXTERNAL SYNC").expect("toggle paints");
        assert!(harness.click_button(toggle).unwrap());
        let stored = crate::settings::load_external_sync().expect("enable persists");
        assert!(stored.enabled);
        assert_eq!(
            stored.source,
            SyncSource::MidiPort(99),
            "enable preserves source"
        );
        assert_eq!(stored.protocol, SyncProtocol::Ltc);
        assert_eq!(engine_status(&core)["source"], "MidiPort(99)");
        assert_eq!(engine_status(&core)["enabled"], true);

        // Disable again, then the SRC press — the one handler that
        // deliberately changes the source — enters the table at its
        // first entry (INTERNAL) from the off-table value.
        harness.refresh().unwrap();
        let toggle = harness
            .find_button("EXTERNAL SYNC")
            .expect("toggle repaints");
        assert!(harness.click_button(toggle).unwrap());
        harness.refresh().unwrap();
        let src_button = harness
            .find_button("SRC: MIDI 99")
            .expect("SRC still paints raw");
        assert!(harness.click_button(src_button).unwrap());
        let stored = crate::settings::load_external_sync().expect("SRC press persists");
        assert_eq!(
            stored.source,
            SyncSource::Internal,
            "SRC press enters table at INTERNAL"
        );
        assert_eq!(engine_status(&core)["source"], "Internal");
        harness.refresh().unwrap();
        assert!(
            harness.find_button("SRC: INTERNAL").is_some(),
            "SRC paint follows the deliberate source change immediately"
        );
        drop(harness);

        // The other off-table variants paint raw and survive an FPS
        // press (30 strict → AUTO) in engine and file alike.
        for (source, label, raw) in [
            (SyncSource::AudioDevice(3), "SRC: AUDIO 3", "AudioDevice(3)"),
            (SyncSource::Network(1234), "SRC: NET 1234", "Network(1234)"),
        ] {
            seeded.source = source;
            seeded.protocol = SyncProtocol::MidiClock;
            seeded.enabled = false;
            seeded.timecode = timecode(30);
            seeded.mmc_device_id = 3;
            assert!(crate::settings::save_external_sync(&seeded));
            set_sync_fps_value(30, false);

            let context = ame_ui::app::StateContext::default();
            let mut app = create_app(&context, None, None);
            app.workspace_screen.set("PROJECT".to_owned());
            app.show_genesis.set(false);
            for _ in 0..25 {
                app.poll_engine();
            }
            assert!(
                app.ext_sync_readout.get().contains(raw),
                "readout names {raw}: {}",
                app.ext_sync_readout.get()
            );
            let core = app.core.clone().expect("headless core must exist");
            let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
            harness.set_full_bleed(true).unwrap();
            harness.resize(viewport).unwrap();
            assert!(
                harness.find_button(label).is_some(),
                "{label} must paint for the off-table source"
            );
            assert!(harness.find_button("SRC: INTERNAL").is_none());
            let fps_button = harness.find_button("FPS: 30").expect("FPS paints 30");
            assert!(harness.click_button(fps_button).unwrap());
            let stored = crate::settings::load_external_sync().expect("FPS press persists");
            assert_eq!(stored.source, source, "FPS press preserves {raw}");
            assert_eq!(stored.protocol, SyncProtocol::MidiClock);
            assert!(!stored.enabled);
            assert!(
                stored.timecode.auto_detect_frame_rate,
                "30 strict cycles to AUTO"
            );
            assert_eq!(engine_status(&core)["source"], raw);
            drop(harness);
        }

        // Restore the previously stored block (or the disabled
        // defaults when none was valid), mirroring the tests above.
        match &previous {
            Some(previous) => {
                assert!(crate::settings::save_external_sync(previous));
                set_sync_fps_value(
                    previous.timecode.project_fps,
                    previous.timecode.auto_detect_frame_rate,
                );
            }
            None => {
                assert!(crate::settings::save_external_sync(
                    &crate::settings::default_external_sync_settings()
                ));
                set_sync_fps_value(30, true);
            }
        }
    }
}
