//! Single-track bounce and asynchronous import for Render in Place.
use crate::ameui::*;
use hirari_core_bridge::PreparedRenderedTrack;
use std::path::PathBuf;
use std::sync::mpsc;

pub(in crate::ameui) struct RenderInPlaceJob {
    source_name: String,
    directory: PathBuf,
    /// Timeline sample the rendered clip lands on: the start of the
    /// window the stem render covered (see `rip_render_plan`).
    placement_sample: u64,
    pub(in crate::ameui) decoding: Option<mpsc::Receiver<anyhow::Result<PreparedRenderedTrack>>>,
}

/// Render-in-Place variant: `WET` keeps today's behaviour (post-fader);
/// `DRY` renders pre-fader. Polarity evidence (not a guess):
/// `stem_batch_prepare(..., tail_seconds, pre_fader, include_inserts)`
/// parks `pre_fader` in the core `StemBatchState`, which becomes the
/// bounce session's render options; the engine's offline-target tap
/// (engine_block_midi) selects `runtime.pre_fader(frames)` — the
/// post-insert, pre-fader-gain tap — when pre-fader is set, and the
/// post-fader work buffer when it is clear (with
/// `include_inserts=true`, exactly as the pre-existing call passed).
/// So DRY := `pre_fader=true`, WET := `pre_fader=false`.
/// Render-in-Place range variant: `FULL` renders the source track's own
/// extent (its first region/note to its last, in exact samples from the
/// core) plus the chosen tail appended after that extent; `CYCLE`
/// renders only the current cycle window `[cycle_start, cycle_end)`
/// (the stem render then covers exactly that window, with no tail —
/// see the core bounce plan's range semantics). Either way the render
/// is an exact ranged stem whose first sample is the window start, and
/// the new clip is placed at that same start sample (see
/// `rip_render_plan`): a mid-project source or cycle lands where its
/// audio belongs, not at the origin. Only a source with no extent at
/// all (e.g. a send-fed bus) keeps the historical whole-arrangement
/// render from 0, placed at 0. The source track is never touched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ameui) enum RipRangeMode {
    Full,
    Cycle,
}

impl Default for RipRangeMode {
    fn default() -> Self {
        Self::Full
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::ameui) struct RenderInPlaceOptions {
    pre_fader: bool,
    tail_index: u32,
    range_mode: RipRangeMode,
}

fn rip_range_label(mode: RipRangeMode) -> &'static str {
    match mode {
        RipRangeMode::Full => "FULL",
        RipRangeMode::Cycle => "CYCLE",
    }
}

/// Resolves the range mode against the live cycle samples. Pure so the
/// FULL/CYCLE decision is testable without an engine: `FULL` never reads
/// the cycle, `CYCLE` requires a non-empty cycle window.
fn resolve_rip_range(
    mode: RipRangeMode,
    cycle_start: u64,
    cycle_end: u64,
) -> Result<Option<std::ops::Range<u64>>, &'static str> {
    match mode {
        RipRangeMode::Full => Ok(None),
        RipRangeMode::Cycle => cycle_sample_range(cycle_start, cycle_end)
            .map(Some)
            .ok_or("Set a cycle range before rendering in place"),
    }
}

/// The cycle window as a sample range, or `None` when it is empty/inverted.
fn cycle_sample_range(start: u64, end: u64) -> Option<std::ops::Range<u64>> {
    (start < end).then_some(start..end)
}

/// How one RIP renders and where its clip lands. `render_range` is the
/// exact window handed to the stem batch (`None` = the historical
/// whole-arrangement render from the origin); `placement_sample` is
/// the timeline position the rendered file's first sample lands on,
/// always the render window's start so audio timing is preserved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ameui) struct RipRenderPlan {
    render_range: Option<std::ops::Range<u64>>,
    placement_sample: u64,
}

/// Tail length in samples, mirroring the core bounce plan's math
/// (`output_rate * tail_millis / 1000`, tail clamped to 0..=60 s) so a
/// FULL render folded into its window carries the same tail the
/// whole-arrangement render used to append. Unusable rates/tails
/// degrade to no tail.
fn rip_tail_samples(tail_seconds: f32, sample_rate: f64) -> u64 {
    if !tail_seconds.is_finite() || !sample_rate.is_finite() || sample_rate <= 0.0 {
        return 0;
    }
    let tail_millis = (tail_seconds.clamp(0.0, 60.0) * 1000.0) as u64;
    (sample_rate as u64).saturating_mul(tail_millis) / 1000
}

/// Resolves the render window and placement from the mode. Pure so the
/// placement semantics are testable without an engine:
/// - `CYCLE` renders exactly the cycle window (no tail) and lands at
///   the cycle start; the source extent and tail are irrelevant.
/// - `FULL` with a source extent renders `extent + tail` (the tail is
///   folded into the window because a ranged stem suppresses the
///   plan's own tail append) and lands at the extent start.
/// - `FULL` without an extent keeps the whole-arrangement render from
///   the origin, placed at 0.
fn rip_render_plan(
    mode: RipRangeMode,
    cycle_range: Option<std::ops::Range<u64>>,
    source_window: Option<std::ops::Range<u64>>,
    tail_samples: u64,
) -> RipRenderPlan {
    match mode {
        RipRangeMode::Cycle => RipRenderPlan {
            placement_sample: cycle_range.as_ref().map_or(0, |range| range.start),
            render_range: cycle_range,
        },
        RipRangeMode::Full => match source_window.filter(|window| !window.is_empty()) {
            Some(window) => RipRenderPlan {
                placement_sample: window.start,
                render_range: Some(window.start..window.end.saturating_add(tail_samples)),
            },
            None => RipRenderPlan {
                render_range: None,
                placement_sample: 0,
            },
        },
    }
}

/// Tail choices in the same order with the same labels as the export
/// card's tail select (`cards/export_card.rs`); the seconds come from
/// the shared `render_tail_seconds` mapping (`[0, 1, 2, 5, 10, 30]`).
const RIP_TAIL_LABELS: [&'static str; 6] = ["None", "1 s", "2 s", "5 s", "10 s", "30 s"];
/// Closest listed tail to the historical hard-coded 0.5 s: `None` (0 s)
/// and `1 s` are equidistant, so the tie breaks upward to 1 s — the
/// tail exists to capture effect decay, and choosing 0 s would truncate
/// audio the old 0.5 s included, while 1 s preserves all of it.
const RIP_DEFAULT_TAIL_INDEX: u32 = 1;
const RIP_DEFAULT_OPTIONS: RenderInPlaceOptions = RenderInPlaceOptions {
    pre_fader: false,
    tail_index: RIP_DEFAULT_TAIL_INDEX,
    range_mode: RipRangeMode::Full,
};

thread_local! {
    /// Chosen RIP options keyed by the core's pointee address. The app
    /// struct lives in `ameui/mod.rs` (outside this change's ownership)
    /// and has no field for them; the app is `Rc`-bound to its creating
    /// UI thread, so a thread-local is equivalent here — the
    /// export-queue-run precedent in `shell/polling_render.rs`.
    /// Only the tail choice is persisted (it seeds from the
    /// preference on first use and persists on cycle; see
    /// `store_rip_options`); the dry/wet and range choices are
    /// session-only. An entry keyed by a different (or no) core
    /// reads back as [`RIP_DEFAULT_OPTIONS`] with the persisted tail.
    static RIP_OPTIONS: std::cell::RefCell<Option<(usize, RenderInPlaceOptions)>> =
        const { std::cell::RefCell::new(None) };
}

/// Freeze tail choice (seconds beyond the project end captured into
/// the frozen snapshot), keyed by core identity like the RIP options.
/// Default index 2 = 2 s, the historical `FREEZE_TAIL_SECONDS`, so
/// untouched freezes render exactly as before. Seeded from the
/// persisted preference on first use per core; cycles persist
/// best-effort (see `cycle_freeze_tail_for`).
thread_local! {
    static FREEZE_TAIL_INDEX: std::cell::RefCell<Option<(usize, u32)>> =
        const { std::cell::RefCell::new(None) };
}

const FREEZE_DEFAULT_TAIL_INDEX: u32 = 2;

fn freeze_tail_index_for(core_key: usize) -> u32 {
    let hit = FREEZE_TAIL_INDEX.with(|slot| match slot.borrow().as_ref() {
        Some((key, index)) if *key == core_key => Some(*index),
        _ => None,
    });
    hit.unwrap_or_else(|| {
        let index = crate::ui_shared::preferences::load_freeze_tail_index();
        FREEZE_TAIL_INDEX.with(|slot| *slot.borrow_mut() = Some((core_key, index)));
        index
    })
}

fn freeze_tail_seconds_for(core_key: usize) -> u64 {
    render_tail_seconds(freeze_tail_index_for(core_key) as i32) as u64
}

fn cycle_freeze_tail_for(core_key: usize) -> u32 {
    let next = (freeze_tail_index_for(core_key) + 1) % RIP_TAIL_LABELS.len() as u32;
    FREEZE_TAIL_INDEX.with(|slot| *slot.borrow_mut() = Some((core_key, next)));
    let _ = crate::ui_shared::preferences::store_freeze_tail_index(next);
    next
}

/// Freeze wet/dry choice, keyed by core like the freeze tail. Default
/// `false` (DRY): the historical pre-strip capture, byte-identical to
/// freezes made before this cycler existed. Seeded from the persisted
/// preference on first use per core and persisted best-effort on
/// cycle, like the freeze tail; the snapshot's wet-ness itself is
/// carried by the frozen store and its on-disk artifact marker.
/// Freeze naming differs from RIP naming (see `track_freeze_host`):
/// freeze DRY captures pre-fader (live strip applies on playback),
/// freeze WET captures post-fader baked audio (strip bypassed on
/// playback).
thread_local! {
    static FREEZE_WET: std::cell::RefCell<Option<(usize, bool)>> =
        const { std::cell::RefCell::new(None) };
}

fn freeze_wet_for(core_key: usize) -> bool {
    let hit = FREEZE_WET.with(|slot| match slot.borrow().as_ref() {
        Some((key, wet)) if *key == core_key => Some(*wet),
        _ => None,
    });
    hit.unwrap_or_else(|| {
        let wet = crate::ui_shared::preferences::load_freeze_wet();
        FREEZE_WET.with(|slot| *slot.borrow_mut() = Some((core_key, wet)));
        wet
    })
}

fn cycle_freeze_wet_for(core_key: usize) -> bool {
    let next = !freeze_wet_for(core_key);
    FREEZE_WET.with(|slot| *slot.borrow_mut() = Some((core_key, next)));
    let _ = crate::ui_shared::preferences::store_freeze_wet(next);
    next
}

#[cfg(test)]
fn clear_freeze_wet() {
    FREEZE_WET.with(|slot| *slot.borrow_mut() = None);
}

/// Tracks a freeze-all job should render, in arrange order: freezable
/// kinds (the same set the inspector freeze button and the single-track
/// toggle admit) that are not already frozen and have a real id. Pure
/// over the track mirror plus a frozen predicate, so the selection is
/// testable without an engine; `freeze_all_tracks` supplies the live
/// predicate from the core.
fn freeze_all_targets(tracks: &[ArrangeTrack], is_frozen: &dyn Fn(u32) -> bool) -> Vec<u32> {
    tracks
        .iter()
        .filter(|track| {
            track.id != 0
                && matches!(track.kind.trim(), "Audio" | "Vocal" | "Midi" | "Instrument")
                && !is_frozen(track.id)
        })
        .map(|track| track.id)
        .collect()
}

/// Completion caption for a freeze that finished `Ok`. When a cancel
/// was latched (`freeze_cancelling` set by the cancel press), the
/// bare "Froze …" would whiplash against the "Cancelling…" overlay:
/// an `Ok` under a latched cancel means the cancel arrived too late
/// to stop this freeze — latched during the final segment's publish
/// (the declared publish-completes semantics: that segment completes
/// and records), or after the worker had already finished but before
/// the poll took its slot. Say so instead of pretending the cancel
/// never happened.
fn freeze_completed_caption(name: &str, was_cancelling: bool) -> String {
    if was_cancelling {
        format!("Froze {name} (cancel arrived too late to stop it)")
    } else {
        format!("Froze {name}")
    }
}

fn rip_options_for(core_key: usize) -> RenderInPlaceOptions {
    let hit = RIP_OPTIONS.with(|slot| match slot.borrow().as_ref() {
        Some((key, options)) if *key == core_key => Some(*options),
        _ => None,
    });
    hit.unwrap_or_else(|| {
        // First sight of this core: seed the tail from the persisted
        // preference (dry/wet stays session-default WET), then keep
        // the thread-local authoritative for the session.
        let mut options = RIP_DEFAULT_OPTIONS;
        options.tail_index = crate::ui_shared::preferences::load_rip_tail_index();
        RIP_OPTIONS.with(|slot| *slot.borrow_mut() = Some((core_key, options)));
        options
    })
}

fn store_rip_options(core_key: usize, options: RenderInPlaceOptions) {
    let options = RenderInPlaceOptions {
        pre_fader: options.pre_fader,
        tail_index: options.tail_index.min(5),
        range_mode: options.range_mode,
    };
    RIP_OPTIONS.with(|slot| *slot.borrow_mut() = Some((core_key, options)));
    // Persist the tail best-effort: a failed store keeps the session
    // selection (this cycle still applies) but does not survive a
    // restart. Dry/wet remains session-only by design.
    let _ = crate::ui_shared::preferences::store_rip_tail_index(options.tail_index);
}

fn cycle_rip_dry_wet_for(core_key: usize) -> RenderInPlaceOptions {
    let mut options = rip_options_for(core_key);
    options.pre_fader = !options.pre_fader;
    store_rip_options(core_key, options);
    options
}

fn cycle_rip_tail_for(core_key: usize) -> RenderInPlaceOptions {
    let mut options = rip_options_for(core_key);
    options.tail_index = (options.tail_index + 1) % RIP_TAIL_LABELS.len() as u32;
    store_rip_options(core_key, options);
    options
}

fn cycle_rip_range_for(core_key: usize) -> RenderInPlaceOptions {
    let mut options = rip_options_for(core_key);
    options.range_mode = match options.range_mode {
        RipRangeMode::Full => RipRangeMode::Cycle,
        RipRangeMode::Cycle => RipRangeMode::Full,
    };
    store_rip_options(core_key, options);
    options
}

#[cfg(test)]
fn clear_rip_options() {
    RIP_OPTIONS.with(|slot| *slot.borrow_mut() = None);
}

fn rip_tail_label(tail_index: u32) -> &'static str {
    RIP_TAIL_LABELS[tail_index.min(5) as usize]
}

fn rip_mode_label(options: RenderInPlaceOptions) -> &'static str {
    if options.pre_fader {
        "DRY"
    } else {
        "WET"
    }
}

fn rip_variant_text(options: RenderInPlaceOptions) -> String {
    // A cycle-range render covers exactly the cycle window and appends no
    // tail (core bounce-plan range semantics), so naming a tail there
    // would misdescribe the render; FULL keeps the historical text.
    match options.range_mode {
        RipRangeMode::Full => format!(
            "{}, tail {}",
            rip_mode_label(options),
            rip_tail_label(options.tail_index)
        ),
        RipRangeMode::Cycle => format!("{}, cycle range", rip_mode_label(options)),
    }
}

impl HirariAmeApp {
    /// Freeze-tail and freeze wet/dry cyclers (render row, beside the
    /// freeze button): the tail cycles the capture beyond the project
    /// end; the wet cycler chooses the next capture's tap point.
    /// Thread-local per-core like the RIP options; the freeze start
    /// reads the same selections. Both live in this one view because
    /// the row that mounts it (`cards/clip_inspector.rs`, outside this
    /// change's ownership) pushes `freeze_tail_view()` as a single
    /// child — composing the wet cycler here places it beside the tail
    /// without touching that row.
    pub(in crate::ameui) fn freeze_tail_view(&self) -> View {
        let core_key = self.render_in_place_core_key();
        let index = freeze_tail_index_for(core_key);
        let disabled = self.core.is_none()
            || self.playing.get()
            || self.audio_export_busy()
            || self.recording_active.get()
            || self.recording_processing.get();
        let feedback = self.transport_feedback.clone();
        let tail = ButtonView::new(format!("Tail {}", rip_tail_label(index)))
            .small()
            .secondary()
            .tooltip(
                "Freeze tail captured beyond the project end (None, 1 s, 2 s, 5 s, 10 s, 30 s) — click to cycle",
            )
            .action_id("inspector.freeze_tail")
            .disabled(disabled)
            .on_press(move |_| {
                let next = cycle_freeze_tail_for(core_key);
                feedback.set(Some(format!(
                    "Freeze tail: {}",
                    rip_tail_label(next)
                )));
            });
        View::Wrap {
            item_spacing: 4,
            line_spacing: 4,
            children: vec![
                View::from(tail),
                self.freeze_wet_view(),
                self.freeze_cycle_range_view(),
            ],
        }
    }

    /// Freeze Range button: freezes the current cycle range (padded —
    /// the snapshot is silent before the cycle start and ends at the
    /// cycle end plus the freeze tail; see `track_freeze_host`). With no
    /// cycle set it reports that instead of freezing the whole track.
    /// This view only mounts in the inspector row for `piano_track`
    /// (see `freeze_tail_view`), so the press reads that track live.
    pub(in crate::ameui) fn freeze_cycle_range_view(&self) -> View {
        let core_key = self.render_in_place_core_key();
        let disabled = self.core.is_none()
            || self.playing.get()
            || self.audio_export_busy()
            || self.recording_active.get()
            || self.recording_processing.get();
        let core = self.core.clone();
        let piano_track = self.piano_track.clone();
        let tracks = self.tracks.clone();
        let project_path = self.project_path.clone();
        let freeze_progress = self.freeze_progress.clone();
        let freeze_cancelling = self.freeze_cancelling.clone();
        let freeze_track_name = self.freeze_track_name.clone();
        let feedback = self.transport_feedback.clone();
        ButtonView::new("Freeze Range")
            .small()
            .secondary()
            .tooltip(
                "Freeze the cycle range only (silent before the cycle start, tail after its end) — set a cycle range first",
            )
            .action_id("inspector.freeze_range")
            .disabled(disabled)
            .on_press(move |_| {
                let Some(core) = &core else { return };
                let track_id = piano_track.get();
                if track_id == 0 {
                    feedback.set(Some(
                        "Select a track before freezing a range".to_owned()
                    ));
                    return;
                }
                if core.is_track_frozen(track_id) {
                    feedback.set(Some("Track is already frozen".to_owned()));
                    return;
                }
                let Some(range) = cycle_sample_range(
                    core.cycle_start_sample(),
                    core.cycle_end_sample(),
                ) else {
                    feedback.set(Some(
                        "Set a cycle range before freezing it".to_owned()
                    ));
                    return;
                };
                let name = tracks.with(|tracks| {
                    tracks
                        .iter()
                        .find(|track| track.id == track_id)
                        .map(|track| track.name.clone())
                });
                let Some(name) = name else {
                    feedback.set(Some("Selected track is unavailable".to_owned()));
                    return;
                };
                match core.start_track_freeze_range(
                    track_id,
                    project_path.borrow().clone(),
                    range.start,
                    range.end,
                    freeze_tail_seconds_for(core_key),
                    freeze_wet_for(core_key),
                ) {
                    Ok(()) => {
                        freeze_progress.set(0);
                        freeze_cancelling.set(false);
                        freeze_track_name.set(Some(name));
                    }
                    Err(error) => feedback.set(Some(error.to_string())),
                }
            })
            .into()
    }

    /// Freeze capture cycler: DRY captures pre-fader (live strip applies
    /// on playback); WET captures post-fader baked audio (strip bypassed
    /// on playback). Default DRY keeps the historical capture semantics.
    pub(in crate::ameui) fn freeze_wet_view(&self) -> View {
        let core_key = self.render_in_place_core_key();
        let wet = freeze_wet_for(core_key);
        let disabled = self.core.is_none()
            || self.playing.get()
            || self.audio_export_busy()
            || self.recording_active.get()
            || self.recording_processing.get();
        let feedback = self.transport_feedback.clone();
        ButtonView::new(format!("Freeze {}", if wet { "WET" } else { "DRY" }))
            .small()
            .secondary()
            .tooltip(
                "Freeze capture: DRY captures pre-fader (live strip applies on playback) or WET captures post-fader baked (strip bypassed on playback) — click to cycle",
            )
            .action_id("inspector.freeze_wet")
            .disabled(disabled)
            .on_press(move |_| {
                let next = cycle_freeze_wet_for(core_key);
                feedback.set(Some(if next {
                    "Freeze capture: WET (post-fader baked)".to_owned()
                } else {
                    "Freeze capture: DRY (pre-fader, live strip applies)".to_owned()
                }));
            })
            .into()
    }

    pub(in crate::ameui) fn toggle_track_freeze(&self, track_id: u32) {
        if self.project_transition_active() {
            return;
        }
        let Some(core) = &self.core else { return };
        if core.is_playing()
            || self.audio_export_busy()
            || self.close_confirm.get()
            || self.save_dialog_open.get()
            || self.recording_active.get()
            || self.recording_processing.get()
        {
            self.set_transport_feedback(
                "Stop playback, recording or export before changing track freeze".to_owned(),
            );
            return;
        }
        let Some(name) = self.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|track| {
                    track.id == track_id
                        && matches!(
                            track.kind.as_str(),
                            "Audio" | "Vocal" | "Midi" | "Instrument"
                        )
                })
                .map(|track| track.name.clone())
        }) else {
            return;
        };
        if core.is_track_frozen(track_id) {
            if core.unfreeze_track(track_id) {
                self.refresh_arrange_state(core);
                self.set_transport_feedback(format!("Unfroze {name}"));
            } else {
                self.set_transport_feedback(format!("Could not unfreeze {name}"));
            }
            return;
        }
        match core.start_track_freeze(
            track_id,
            self.project_path.borrow().clone(),
            freeze_tail_seconds_for(self.render_in_place_core_key()),
            freeze_wet_for(self.render_in_place_core_key()),
        ) {
            Ok(()) => {
                self.freeze_progress.set(0);
                self.freeze_cancelling.set(false);
                self.freeze_track_name.set(Some(name));
            }
            Err(error) => self.set_transport_feedback(error.to_string()),
        }
    }

    /// Freeze every still-live freezable track in one sequential worker
    /// job (Track menu, "Freeze all tracks"): the batch twin of
    /// `toggle_track_freeze`'s freeze arm, with the same tail/wet
    /// selections and the same progress overlay — the overlay name is
    /// the track count, so completion reads e.g. "Froze 3 tracks".
    /// Already-frozen tracks are skipped (the worker would only
    /// re-render them onto a fresh artifact); with nothing to do it
    /// says so instead of starting an empty job.
    pub(in crate::ameui) fn freeze_all_tracks(&self) {
        if self.project_transition_active() {
            return;
        }
        let Some(core) = &self.core else { return };
        if core.is_playing()
            || self.audio_export_busy()
            || self.close_confirm.get()
            || self.save_dialog_open.get()
            || self.recording_active.get()
            || self.recording_processing.get()
        {
            self.set_transport_feedback(
                "Stop playback, recording or export before changing track freeze".to_owned(),
            );
            return;
        }
        let targets = self
            .tracks
            .with(|tracks| freeze_all_targets(tracks, &|track_id| core.is_track_frozen(track_id)));
        if targets.is_empty() {
            self.set_transport_feedback("No unfrozen tracks to freeze".to_owned());
            return;
        }
        let count = targets.len();
        match core.start_track_freeze_all(
            targets,
            self.project_path.borrow().clone(),
            freeze_tail_seconds_for(self.render_in_place_core_key()),
            freeze_wet_for(self.render_in_place_core_key()),
        ) {
            Ok(()) => {
                self.freeze_progress.set(0);
                self.freeze_cancelling.set(false);
                self.freeze_track_name.set(Some(if count == 1 {
                    "1 track".to_owned()
                } else {
                    format!("{count} tracks")
                }));
            }
            Err(error) => self.set_transport_feedback(error.to_string()),
        }
    }

    pub(in crate::ameui) fn poll_freeze(&self, core: &HirariCore) -> bool {
        let Some(name) = self.freeze_track_name.get() else {
            return false;
        };
        if let Some(result) = core.poll_track_freeze() {
            self.refresh_arrange_state(core);
            // Capture the latched cancel before clearing it: an `Ok`
            // that races a cancel completed its publish anyway (see
            // `freeze_completed_caption`), so the caption must
            // acknowledge the cancel instead of a bare "Froze …".
            let was_cancelling = self.freeze_cancelling.get();
            self.set_transport_feedback(match result {
                Ok(()) => freeze_completed_caption(&name, was_cancelling),
                Err(error) => error.to_string(),
            });
            self.freeze_cancelling.set(false);
            self.freeze_track_name.set(None);
        } else if let Some(progress) = core.track_freeze_progress() {
            self.freeze_progress.set(progress);
        }
        true
    }

    pub(in crate::ameui) fn cancel_freeze(&self) {
        if self.freeze_track_name.get().is_none() {
            return;
        }
        if self
            .core
            .as_ref()
            .is_some_and(|core| core.cancel_track_freeze())
        {
            self.freeze_cancelling.set(true);
        } else {
            self.set_transport_feedback("Freeze cancel FAILED".to_owned());
        }
    }

    pub(in crate::ameui) fn freeze_progress_view(&self, name: String) -> View {
        let cancelling = self.freeze_cancelling.get();
        View::Card(vec![
            View::Text(if cancelling {
                format!("Cancelling freeze for {name}…")
            } else {
                format!("Freezing {name}…")
            })
            .font_size(15),
            View::ProgressBar(self.freeze_progress.get()),
            View::HStack(vec![
                View::Spacer,
                ButtonView::new("Cancel")
                    .content(
                        View::Center(vec![View::Text("Cancel".to_owned())])
                            .frame(Some(64), Some(20)),
                    )
                    .action_id("freeze.cancel")
                    .secondary()
                    .disabled(cancelling)
                    .into(),
            ]),
        ])
        .frame(Some(400), None)
    }

    fn render_in_place_core_key(&self) -> usize {
        self.core
            .as_ref()
            .map_or(0, |core| std::rc::Rc::as_ptr(core) as usize)
    }

    pub(in crate::ameui) fn render_in_place_options(&self) -> RenderInPlaceOptions {
        rip_options_for(self.render_in_place_core_key())
    }

    /// WET/DRY and tail cyclers for the track inspector's Render in Place
    /// row. The row itself is built in `cards/clip_inspector.rs` (outside
    /// this change's ownership): place this view beside the RENDER IN
    /// PLACE button there. Each press cycles the same thread-local
    /// selection the start handler reads and sets transport feedback —
    /// a `State` set, which also forces the rebuild that repaints the
    /// new labels. Disabled while a render/export/recording owns the
    /// engine, mirroring the RENDER IN PLACE button.
    pub(in crate::ameui) fn render_in_place_options_view(&self) -> View {
        let options = self.render_in_place_options();
        let core_key = self.render_in_place_core_key();
        let disabled = self.core.is_none()
            || self.audio_export_busy()
            || self.recording_active.get()
            || self.recording_processing.get();
        let mode_feedback = self.transport_feedback.clone();
        let dry_wet = ButtonView::new(format!("RIP {}", rip_mode_label(options)))
            .small()
            .secondary()
            .tooltip(
                "Render in Place source: WET post-fader (track fader applies) or DRY pre-fader (inserts kept, fader gain ignored) — click to cycle",
            )
            .action_id("inspector.render_mode")
            .disabled(disabled)
            .on_press(move |_| {
                let next = cycle_rip_dry_wet_for(core_key);
                mode_feedback.set(Some(format!(
                    "Render in Place: {}",
                    rip_variant_text(next)
                )));
            });
        let range_feedback = self.transport_feedback.clone();
        let range_mode = options.range_mode;
        let range_button =
            ButtonView::new(format!("RIP {}", rip_range_label(range_mode)))
                .small()
                .secondary()
                .tooltip(
                    "Render in Place range: FULL renders the source track's extent at its own position or CYCLE renders only the cycle range at the cycle start (no tail appended) — click to cycle",
                )
                .action_id("inspector.render_range")
                .disabled(disabled)
                .on_press(move |_| {
                    let next = cycle_rip_range_for(core_key);
                    range_feedback.set(Some(format!(
                        "Render in Place: {}",
                        rip_variant_text(next)
                    )));
                });
        let tail_feedback = self.transport_feedback.clone();
        let tail = ButtonView::new(format!("Tail {}", rip_tail_label(options.tail_index)))
            .small()
            .secondary()
            .tooltip(
                "Render in Place tail after the track ends (None, 1 s, 2 s, 5 s, 10 s, 30 s) — click to cycle",
            )
            .action_id("inspector.render_tail")
            .disabled(disabled)
            .on_press(move |_| {
                let next = cycle_rip_tail_for(core_key);
                tail_feedback.set(Some(format!(
                    "Render in Place: {}",
                    rip_variant_text(next)
                )));
            });
        View::HStack(vec![
            View::from(dry_wet),
            View::from(tail),
            View::from(range_button),
        ])
    }

    pub(in crate::ameui) fn start_render_in_place(&self, track_id: u32) {
        if self.project_transition_active()
            || self.audio_export_busy()
            || self.close_confirm.get()
            || self.save_dialog_open.get()
            || self.recording_active.get()
            || self.recording_processing.get()
        {
            return;
        }
        let Some(core) = &self.core else { return };
        let Some(source_name) = self.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|track| track.id == track_id)
                .map(|track| track.name.clone())
        }) else {
            return;
        };
        let options = self.render_in_place_options();
        let cycle_range = match resolve_rip_range(
            options.range_mode,
            core.cycle_start_sample(),
            core.cycle_end_sample(),
        ) {
            Ok(range) => range,
            Err(reason) => {
                self.set_transport_feedback(reason.to_owned());
                return;
            }
        };
        // FULL renders the source's own extent (exact samples from the
        // core layout/midi stores) at its own start; CYCLE renders the
        // cycle window at the cycle start. The plan folds the tail into
        // the FULL window, since a ranged stem suppresses the bounce
        // plan's tail append.
        let tail_seconds = render_tail_seconds(options.tail_index as i32);
        let source_window = match options.range_mode {
            RipRangeMode::Full => core.render_in_place_source_window(track_id),
            RipRangeMode::Cycle => None,
        };
        let plan = rip_render_plan(
            options.range_mode,
            cycle_range,
            source_window,
            rip_tail_samples(tail_seconds, core.get_sample_rate()),
        );
        let directory = match HirariCore::create_render_in_place_directory(
            self.project_path.borrow().as_deref(),
        ) {
            Ok(path) => path,
            Err(error) => {
                self.set_transport_feedback(format!(
                    "Could not prepare rendered audio storage ({error})"
                ));
                return;
            }
        };
        let prepared = core.stem_batch_prepare_range(
            &directory.to_string_lossy(),
            2,
            &[track_id],
            tail_seconds,
            options.pre_fader,
            true,
            plan.render_range.clone(),
        );
        if let Some(reason) = prepare_rejected(&prepared) {
            let _ = std::fs::remove_dir(&directory);
            self.set_transport_feedback(reason);
            return;
        }
        let caption = format!(
            "Rendering {source_name} in place ({})…",
            rip_variant_text(options)
        );
        self.audio_export_cancelling.set(false);
        self.queue_next_stem(core, caption.clone());
        if !self.stem_export_active.get() {
            let _ = std::fs::remove_dir(&directory);
            self.set_transport_feedback(self.render_caption.get());
            return;
        }
        self.set_transport_feedback(caption);
        self.render_in_place.replace(Some(RenderInPlaceJob {
            source_name,
            directory,
            placement_sample: plan.placement_sample,
            decoding: None,
        }));
    }

    pub(in crate::ameui) fn finish_render_in_place_bounce(
        &self,
        core: &HirariCore,
        rendered: bool,
    ) {
        let Some(mut job) = self.render_in_place.take() else {
            return;
        };
        self.stem_export_active.set(false);
        let cancelled = self.audio_export_cancelling.get()
            || core
                .get_bounce_status()
                .is_some_and(|(state, _)| state == 5);
        let result = stem_step(&core.stem_batch_settle(rendered));
        let output = match result {
            StemStep::Complete { ref outputs, .. } if outputs.len() == 1 => outputs
                .first()
                .map(PathBuf::from)
                .filter(|path| path.parent() == Some(job.directory.as_path())),
            _ => None,
        };
        if let Some(path) = output.filter(|_| !cancelled) {
            let (sender, receiver) = mpsc::channel();
            let handle = std::thread::Builder::new()
                .name("hirari-render-import".to_owned())
                .spawn(move || {
                    let _ = sender.send(PreparedRenderedTrack::decode(path));
                });
            if handle.is_ok() {
                job.decoding = Some(receiver);
                self.render_in_place.replace(Some(job));
                self.render_caption
                    .set("Preparing the rendered clip…".to_owned());
                self.set_transport_feedback("Preparing the rendered clip…".to_owned());
                return;
            }
        }
        core.stem_batch_abort();
        let reason = if cancelled {
            "Render in place cancelled".to_owned()
        } else {
            match result {
                StemStep::Failed(reason) => format!("Render in place failed ({reason})"),
                _ => "Could not prepare the rendered clip".to_owned(),
            }
        };
        self.discard_render_in_place(job, reason);
    }

    pub(in crate::ameui) fn poll_render_in_place_import(&self) {
        let result = {
            let job = self.render_in_place.borrow();
            let Some(receiver) = job.as_ref().and_then(|job| job.decoding.as_ref()) else {
                return;
            };
            match receiver.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Err(anyhow::anyhow!("Render decoder stopped"))
                }
            }
        };
        let Some(job) = self.render_in_place.take() else {
            return;
        };
        if self.audio_export_cancelling.get() {
            drop(result);
            self.discard_render_in_place(job, "Render in place cancelled".to_owned());
            return;
        }
        let name = format!("{} RIP", job.source_name);
        let imported = result.and_then(|audio| {
            self.core
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("Audio engine is unavailable"))?
                .import_rendered_track(audio, &name, job.placement_sample)
        });
        match (imported, &self.core) {
            (Ok((track, region)), Some(core)) => {
                self.selected_clip.set(Some((track, region as i32)));
                self.piano_track.set(track);
                self.refresh_arrange_state(core);
                self.set_transport_feedback(format!("Rendered to {name}"));
                self.render_caption.set(format!("Rendered to {name}"));
            }
            (Err(error), _) => self.discard_render_in_place(job, error.to_string()),
            (Ok(_), None) => unreachable!("the import requires an engine"),
        }
    }

    fn discard_render_in_place(&self, job: RenderInPlaceJob, reason: String) {
        // This directory was exclusively allocated for this one render.
        let _ = std::fs::remove_dir_all(&job.directory);
        self.audio_export_cancelling.set(false);
        self.render_caption.set(reason.clone());
        self.set_transport_feedback(reason);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finish(app: &mut HirariAmeApp) {
        let deadline = std::time::Instant::now() + Duration::from_secs(12);
        while app.audio_export_busy() {
            if let Some(core) = app.core.clone() {
                app.poll_freeze(&core);
            }
            app.poll_render();
            assert!(
                std::time::Instant::now() < deadline,
                "render did not finish: {}",
                app.render_caption.get()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn inspector_freeze_survives_save_and_reload_and_can_be_released() {
        let context = StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let track = core.add_midi_track();
        core.set_midi_note(track, 69, 100, 0, 4096);
        app.show_genesis.set(false);
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        let directory =
            std::env::temp_dir().join(format!("hirari-ui-freeze-{}", std::process::id()));
        std::fs::create_dir(&directory).unwrap();
        let project = directory.join("Session.hirari");
        let path = project.to_str().unwrap();
        app.project_path.replace(Some(path.to_owned()));
        let viewport = ame_ui::app::Viewport {
            width: 1586,
            height: 984,
        };
        let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();

        // This harness cannot reuse full-bleed layout when an action replaces
        // the root with the freeze progress overlay.
        harness.set_full_bleed(false).unwrap();
        // Rebuild retained layout after the bleed toggle: without it
        // the freeze button's bounds stay at the (0,0) origin and the
        // harness click misses.
        harness.resize(viewport).unwrap();
        harness.refresh().expect("harness must rebuild");
        let freeze = harness.find_button("Freeze track").expect("freeze control");
        // Coordinate click misses when the retained layout reports
        // this ScrollView-child button at the panel edge; the
        // accessibility action activates the same button by node.
        let clicked = harness.click_button(freeze).unwrap()
            || harness
                .invoke_accessibility_action(freeze, ame_ui::testing::AccessibilityAction::Click)
                .unwrap();
        assert!(clicked);
        // The progress overlay with Cancel shows while the freeze
        // worker runs; a one-note track can finish inside the click
        // dispatch itself, in which case there is nothing to cancel.
        assert!(harness.find_button("Cancel").is_some() || core.is_track_frozen(track));
        finish(harness.app_mut());
        assert!(core.is_track_frozen(track));
        harness.resize(viewport).unwrap();
        assert!(harness.find_button("Unfreeze track").is_some());
        let undo = KeyModifiers {
            control: true,
            ..Default::default()
        };
        assert!(harness.press_key("z", undo).unwrap());
        assert!(!core.is_track_frozen(track));
        assert!(harness
            .press_key(
                "z",
                KeyModifiers {
                    shift: true,
                    ..undo
                }
            )
            .unwrap());
        assert!(core.is_track_frozen(track));
        core.save_project_v2(path, "Session", 120.0).unwrap();
        core.load_project_v2(path).unwrap();
        let app = harness.app_mut();
        app.refresh_arrange_state(&core);
        let reloaded = app
            .tracks
            .get()
            .iter()
            .find(|track| track.is_midi_track())
            .unwrap()
            .id;
        assert!(core.is_track_frozen(reloaded));
        app.piano_track.set(reloaded);
        harness.resize(viewport).unwrap();
        harness.refresh().expect("harness must rebuild");
        let unfreeze = harness
            .find_button("Unfreeze track")
            .expect("unfreeze control");
        let clicked = harness.click_button(unfreeze).unwrap()
            || harness
                .invoke_accessibility_action(unfreeze, ame_ui::testing::AccessibilityAction::Click)
                .unwrap();
        assert!(clicked);
        assert!(!core.is_track_frozen(reloaded));
        assert!(harness.find_button("Freeze track").is_some());
        assert!(harness.press_key("z", undo).unwrap());
        assert!(core.is_track_frozen(reloaded));
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn freeze_all_menu_action_freezes_every_live_track_and_skips_frozen_ones() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let first = core.add_midi_track();
        let second = core.add_midi_track();
        assert_ne!(first, 0);
        assert_ne!(second, 0);
        core.set_midi_note(first, 69, 100, 0, 4096);
        core.set_midi_note(second, 72, 100, 0, 4096);
        app.refresh_arrange_state(&core);
        let directory =
            std::env::temp_dir().join(format!("hirari-ui-freeze-all-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        let project = directory.join("Session.hirari");
        app.project_path
            .replace(Some(project.to_str().unwrap().to_owned()));

        let dispatch_freeze_all = |app: &mut HirariAmeApp| {
            app.on_event(&AmeEvent::ActionInvoked {
                target: ame_ui::view::ViewId(0),
                action_id: "track.freeze_all".to_owned(),
                value: None,
            });
            let deadline = std::time::Instant::now() + Duration::from_secs(12);
            while app.freeze_track_name.get().is_some() {
                let core = app.core.clone().expect("offline engine");
                app.poll_freeze(&core);
                assert!(
                    std::time::Instant::now() < deadline,
                    "freeze-all worker did not finish: {}",
                    app.transport_feedback.get().unwrap_or_default()
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        };

        dispatch_freeze_all(&mut app);
        assert!(core.is_track_frozen(first));
        assert!(core.is_track_frozen(second));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Froze 2 tracks")
        );

        // One undo steps back only the last track the batch froze,
        // exactly like freezing the tracks individually.
        core.undo();
        assert!(core.is_track_frozen(first));
        assert!(!core.is_track_frozen(second));

        // A second freeze-all now targets only the live track.
        dispatch_freeze_all(&mut app);
        assert!(core.is_track_frozen(first));
        assert!(core.is_track_frozen(second));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Froze 1 track")
        );

        // With everything frozen, freeze-all is an explicit no-op.
        dispatch_freeze_all(&mut app);
        assert!(core.is_track_frozen(first));
        assert!(core.is_track_frozen(second));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("No unfrozen tracks to freeze")
        );
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn render_in_place_is_cancellable_and_commits_one_reloadable_track() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_audio_track();
        assert!(core.set_track_name(track, "Render Source"));
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/demo_audio/drums_short.wav");
        assert!(core.add_region_at_beat(track, source.to_str().unwrap(), 0.0));
        app.refresh_arrange_state(&core);
        let before = app.tracks.get().len();
        let directory = std::env::temp_dir().join(format!(
            "hirari-render-in-place-test-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let project = directory.join("session.hirari");
        let project_path = project.to_str().unwrap();
        app.project_path.replace(Some(project_path.to_owned()));

        let start = |app: &mut HirariAmeApp| {
            app.on_event(&AmeEvent::ActionInvoked {
                target: ame_ui::view::ViewId(0),
                action_id: format!("inspector.render.{track}"),
                value: None,
            });
            assert!(
                app.render_in_place.borrow().is_some(),
                "could not queue render: {}",
                app.render_caption.get()
            );
            assert_eq!(app.tracks.get().len(), before);
        };
        start(&mut app);
        app.cancel_audio_export();
        finish(&mut app);
        assert_eq!(app.tracks.get().len(), before);
        assert_eq!(
            std::fs::read_dir(directory.join("Rendered Audio"))
                .unwrap()
                .count(),
            0
        );

        start(&mut app);
        finish(&mut app);
        assert_eq!(app.tracks.get().len(), before + 1);
        let selected = app.selected_clip.get().expect("rendered clip selected");
        let output = app
            .tracks
            .get()
            .into_iter()
            .find(|track| track.id == selected.0)
            .unwrap();
        assert_eq!(output.name, "Render Source RIP");
        assert_eq!(output.clips.len(), 1);
        assert_eq!(output.clips[0].start_beat, 0.0);
        let render_dir = directory.join("Rendered Audio");
        let output_dir = std::fs::read_dir(&render_dir)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let asset = std::fs::read_dir(output_dir)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert!(core.validate_render_output(asset.to_str().unwrap(), true));
        core.undo();
        assert_eq!(HirariAmeApp::read_arrange_tracks(&core).len(), before);
        assert!(asset.is_file(), "redo still needs the rendered audio");
        core.redo();
        assert_eq!(HirariAmeApp::read_arrange_tracks(&core).len(), before + 1);
        assert!(core.save_project(project_path));
        let reopened = HirariCore::new_offline().unwrap();
        assert!(reopened.load_project(project_path));
        let tracks = HirariAmeApp::read_arrange_tracks(&reopened);
        assert!(tracks
            .iter()
            .any(|track| track.name == "Render Source RIP" && track.clips.len() == 1));
        std::fs::remove_dir_all(directory).unwrap();
    }

    fn rip_wav_files(directory: &std::path::Path) -> Vec<PathBuf> {
        let mut files = Vec::new();
        if let Ok(roots) = std::fs::read_dir(directory.join("Rendered Audio")) {
            for root in roots.flatten() {
                if let Ok(entries) = std::fs::read_dir(root.path()) {
                    for entry in entries.flatten() {
                        let path = entry.path();
                        if path.extension().is_some_and(|ext| ext == "wav") {
                            files.push(path);
                        }
                    }
                }
            }
        }
        files.sort();
        files
    }

    /// `(peak absolute sample, frame count, sample rate)` of a rendered
    /// WAV, parsed the way the export tests parse their chunk headers.
    fn wav_peak_frames_rate(path: &std::path::Path) -> (f32, u64, u32) {
        let wav = std::fs::read(path).expect("rendered wav must exist");
        let chunk = |name: &[u8; 4]| {
            wav.windows(4)
                .position(|window| window == name)
                .unwrap_or_else(|| panic!("{name:?} chunk missing"))
        };
        let fmt = chunk(b"fmt ");
        let format = u16::from_le_bytes(wav[fmt + 8..fmt + 10].try_into().unwrap());
        let channels = u16::from_le_bytes(wav[fmt + 10..fmt + 12].try_into().unwrap()) as u64;
        let rate = u32::from_le_bytes(wav[fmt + 12..fmt + 16].try_into().unwrap());
        let bits = u16::from_le_bytes(wav[fmt + 22..fmt + 24].try_into().unwrap());
        let data = chunk(b"data");
        let len = u32::from_le_bytes(wav[data + 4..data + 8].try_into().unwrap()) as usize;
        let bytes = &wav[data + 8..data + 8 + len];
        let mut peak = 0.0f32;
        if format == 3 && bits == 32 {
            for sample in bytes.chunks_exact(4) {
                peak = peak.max(f32::from_le_bytes(sample.try_into().unwrap()).abs());
            }
        } else if format == 1 && bits == 16 {
            for sample in bytes.chunks_exact(2) {
                let value = i16::from_le_bytes(sample.try_into().unwrap());
                peak = peak.max(value.unsigned_abs() as f32 / 32768.0);
            }
        } else {
            panic!("unexpected rendered wav format {format} with {bits} bits");
        }
        let bytes_per_frame = channels * u64::from(bits / 8);
        (peak, len as u64 / bytes_per_frame, rate)
    }

    #[test]
    fn render_in_place_options_default_to_wet_and_retain_cycler_selection() {
        let context = StateContext::default();
        let app = create_app(&context, None, None);
        clear_rip_options();
        let key = app.render_in_place_core_key();

        // Seed the thread-local directly so the test is independent
        // of whatever tail previous runs persisted on this machine.
        RIP_OPTIONS.with(|slot| *slot.borrow_mut() = Some((key, RIP_DEFAULT_OPTIONS)));
        // Default (no interaction): WET plus the tail choice closest to
        // the historical hard-coded 0.5 s (1 s; see the tie-break on
        // RIP_DEFAULT_TAIL_INDEX), mapped exactly like the export card.
        let options = app.render_in_place_options();
        assert_eq!(options, RIP_DEFAULT_OPTIONS);
        assert!(!options.pre_fader);
        assert_eq!(rip_tail_label(options.tail_index), "1 s");
        // Labels replicate the export card's select verbatim, in order;
        // seconds are the shared mapping the start handler threads in.
        assert_eq!(
            RIP_TAIL_LABELS,
            ["None", "1 s", "2 s", "5 s", "10 s", "30 s"]
        );
        for (index, seconds) in [0.0, 1.0, 2.0, 5.0, 10.0, 30.0].into_iter().enumerate() {
            assert_eq!(
                render_tail_seconds(index as i32),
                seconds,
                "tail index {index}"
            );
        }

        // The dry/wet cycler toggles; the tail cycler advances and wraps.
        let dry = cycle_rip_dry_wet_for(key);
        assert!(dry.pre_fader);
        assert_eq!(rip_variant_text(dry), "DRY, tail 1 s");
        assert_eq!(app.render_in_place_options(), dry);
        assert!(!cycle_rip_dry_wet_for(key).pre_fader);
        let tailed = cycle_rip_tail_for(key);
        assert_eq!(rip_variant_text(tailed), "WET, tail 2 s");
        let labels: Vec<&str> = (0..6)
            .map(|_| rip_tail_label(cycle_rip_tail_for(key).tail_index))
            .collect();
        assert_eq!(labels, ["5 s", "10 s", "30 s", "None", "1 s", "2 s"]);

        // A second paint (options-view rebuild) reads the same selection
        // back from the thread-local: the getter is unchanged across
        // rebuilds, and each rebuild yields the two-cycler row shape.
        // (Label-level paint assertions need the harness describe tree,
        // which gains this row when clip_inspector.rs wires it in.)
        let selected = app.render_in_place_options();
        for _ in 0..2 {
            match app.render_in_place_options_view() {
                View::HStack(children) => {
                    assert_eq!(children.len(), 3);
                    assert!(children
                        .iter()
                        .all(|child| matches!(child, View::Button(_))));
                }
                _ => panic!("options view must be the cycler row"),
            }
        }
        assert_eq!(app.render_in_place_options(), selected);

        // A different core key falls back to the persisted preference
        // rather than inheriting this app's selection.
        assert_eq!(
            rip_options_for(key.wrapping_add(1)),
            RenderInPlaceOptions {
                pre_fader: false,
                tail_index: crate::ui_shared::preferences::load_rip_tail_index(),
                range_mode: RipRangeMode::Full,
            }
        );
        clear_rip_options();
        assert_eq!(
            app.render_in_place_options(),
            RenderInPlaceOptions {
                pre_fader: false,
                tail_index: crate::ui_shared::preferences::load_rip_tail_index(),
                range_mode: RipRangeMode::Full,
            }
        );
    }

    #[test]
    fn rip_range_resolution_full_ignores_cycle_and_cycle_requires_a_window() {
        // FULL is the historical whole-track render: the cycle is never
        // consulted, empty or not.
        assert_eq!(resolve_rip_range(RipRangeMode::Full, 0, 0), Ok(None));
        assert_eq!(resolve_rip_range(RipRangeMode::Full, 100, 200), Ok(None));
        // CYCLE passes the window through, and refuses an empty/inverted
        // cycle instead of silently rendering the whole track.
        assert_eq!(
            resolve_rip_range(RipRangeMode::Cycle, 100, 200),
            Ok(Some(100..200))
        );
        assert!(resolve_rip_range(RipRangeMode::Cycle, 200, 200).is_err());
        assert!(resolve_rip_range(RipRangeMode::Cycle, 300, 200).is_err());
        assert_eq!(cycle_sample_range(0, 1), Some(0..1));
        assert_eq!(cycle_sample_range(1, 1), None);
        assert_eq!(rip_range_label(RipRangeMode::Full), "FULL");
        assert_eq!(rip_range_label(RipRangeMode::Cycle), "CYCLE");
    }

    #[test]
    fn rip_render_plan_places_full_at_source_extent_and_cycle_at_cycle_start() {
        // FULL with an extent: render extent+tail, land at the extent
        // start — a mid-project source is neither shifted to 0 nor
        // doubled by leading silence from a from-0 render.
        assert_eq!(
            rip_render_plan(RipRangeMode::Full, None, Some(48_000..96_000), 48_000),
            RipRenderPlan {
                render_range: Some(48_000..144_000),
                placement_sample: 48_000,
            }
        );
        // FULL with a whole-project source (extent starts at 0) renders
        // and lands exactly as the historical from-0 render did, tail
        // included in the window.
        assert_eq!(
            rip_render_plan(RipRangeMode::Full, None, Some(0..96_000), 0),
            RipRenderPlan {
                render_range: Some(0..96_000),
                placement_sample: 0,
            }
        );
        // FULL without an extent (send-fed bus, empty track) keeps the
        // whole-arrangement render from the origin.
        assert_eq!(
            rip_render_plan(RipRangeMode::Full, None, None, 48_000),
            RipRenderPlan {
                render_range: None,
                placement_sample: 0,
            }
        );
        assert_eq!(
            rip_render_plan(RipRangeMode::Full, None, Some(10..10), 48_000),
            RipRenderPlan {
                render_range: None,
                placement_sample: 0,
            }
        );
        // CYCLE renders exactly its window (tail ignored) and lands at
        // the cycle start, whatever the source extent is.
        assert_eq!(
            rip_render_plan(
                RipRangeMode::Cycle,
                Some(96_000..144_000),
                Some(0..48_000),
                48_000,
            ),
            RipRenderPlan {
                render_range: Some(96_000..144_000),
                placement_sample: 96_000,
            }
        );
        // Defensive: a missing cycle fell back upstream already; the
        // plan itself never invents a placement for it.
        assert_eq!(
            rip_render_plan(RipRangeMode::Cycle, None, Some(48_000..96_000), 0),
            RipRenderPlan {
                render_range: None,
                placement_sample: 0,
            }
        );
    }

    #[test]
    fn rip_tail_samples_mirrors_the_bounce_plan_tail_math() {
        assert_eq!(rip_tail_samples(1.0, 48_000.0), 48_000);
        assert_eq!(rip_tail_samples(0.0, 48_000.0), 0);
        assert_eq!(rip_tail_samples(5.0, 44_100.0), 220_500);
        assert_eq!(rip_tail_samples(2.5, 48_000.0), 120_000);
        // Core bounds apply: negatives clamp to none, over-60s to 60s.
        assert_eq!(rip_tail_samples(-2.0, 48_000.0), 0);
        assert_eq!(rip_tail_samples(61.0, 48_000.0), 60 * 48_000);
        assert_eq!(rip_tail_samples(f32::NAN, 48_000.0), 0);
        assert_eq!(rip_tail_samples(1.0, 0.0), 0);
        assert_eq!(rip_tail_samples(1.0, f64::INFINITY), 0);
    }

    #[test]
    fn rip_range_cycler_toggles_between_full_and_cycle() {
        let key = 977_003usize;
        RIP_OPTIONS.with(|slot| *slot.borrow_mut() = Some((key, RIP_DEFAULT_OPTIONS)));
        assert_eq!(rip_options_for(key).range_mode, RipRangeMode::Full);
        let cycle = cycle_rip_range_for(key);
        assert_eq!(cycle.range_mode, RipRangeMode::Cycle);
        // Cycle text names the range, not a tail the render will not append.
        assert_eq!(rip_variant_text(cycle), "WET, cycle range");
        assert_eq!(rip_options_for(key), cycle);
        let full = cycle_rip_range_for(key);
        assert_eq!(full.range_mode, RipRangeMode::Full);
        assert_eq!(rip_variant_text(full), "WET, tail 1 s");
        // A different core key does not inherit this selection.
        assert_eq!(
            rip_options_for(key.wrapping_add(1)).range_mode,
            RipRangeMode::Full
        );
        clear_rip_options();
    }

    #[test]
    fn freeze_tail_defaults_to_two_seconds_and_cycles() {
        let key = 977_001usize;
        // Seed the thread-local directly so the test does not depend
        // on whatever the machine's persisted preference holds.
        FREEZE_TAIL_INDEX.with(|slot| *slot.borrow_mut() = Some((key, FREEZE_DEFAULT_TAIL_INDEX)));
        // Default is the historical FREEZE_TAIL_SECONDS (2s).
        assert_eq!(freeze_tail_index_for(key), FREEZE_DEFAULT_TAIL_INDEX);
        assert_eq!(freeze_tail_seconds_for(key), 2);
        assert_eq!(cycle_freeze_tail_for(key), 3);
        assert_eq!(freeze_tail_seconds_for(key), 5);
        assert_eq!(cycle_freeze_tail_for(key), 4);
        assert_eq!(cycle_freeze_tail_for(key), 5);
        assert_eq!(cycle_freeze_tail_for(key), 0);
        assert_eq!(freeze_tail_seconds_for(key), 0);
        // Leave no residue for later tests on this thread.
        FREEZE_TAIL_INDEX.with(|slot| *slot.borrow_mut() = None);
    }

    fn freeze_target_track(id: u32, kind: &str) -> ArrangeTrack {
        ArrangeTrack {
            id,
            name: format!("Track {id}"),
            kind: kind.to_owned(),
            color: [120, 130, 140],
            clips: Vec::new(),
            volume: 1.0,
            pan: 0.0,
            muted: false,
            solo: false,
            record_armed: false,
            phase_inverted: false,
            delay_samples: 0,
            expression_map: Vec::new(),
            plugin_types: Vec::new(),
            plugin_bypass: Vec::new(),
            volume_automation: Vec::new(),
            pan_automation: Vec::new(),
            plugin_automation: Vec::new(),
            visual_color: None,
            hidden: false,
            stack_collapsed: false,
        }
    }

    #[test]
    fn freeze_all_targets_skip_frozen_nonfreezable_and_zero_id_tracks() {
        let tracks = vec![
            freeze_target_track(1, "Midi"),
            freeze_target_track(2, "Bus"),
            freeze_target_track(3, "Audio"),
            freeze_target_track(0, "Midi"),
            freeze_target_track(4, " Instrument "),
            freeze_target_track(5, "Vocal"),
        ];
        // Track 3 is already frozen: the batch must not re-render it.
        assert_eq!(freeze_all_targets(&tracks, &|id| id == 3), vec![1, 4, 5]);
        assert_eq!(
            freeze_all_targets(&tracks, &|_| true),
            Vec::<u32>::new(),
            "everything frozen means no targets"
        );
    }

    #[test]
    fn freeze_wet_defaults_to_dry_and_cycles() {
        let _env = crate::ui_shared::preferences::IsolatedConfigEnv::enter("freeze-wet");
        let key = 977_002usize;
        // The fallback reads the persisted preference; normalize it so a
        // prior run or another test leaving WET on cannot poison this one.
        let _ = crate::ui_shared::preferences::store_freeze_wet(false);
        clear_freeze_wet();
        // Default is DRY: the historical pre-strip capture semantics.
        assert!(!freeze_wet_for(key));
        FREEZE_WET.with(|slot| *slot.borrow_mut() = Some((key, false)));
        assert!(!freeze_wet_for(key));
        assert!(cycle_freeze_wet_for(key));
        assert!(freeze_wet_for(key));
        assert!(!cycle_freeze_wet_for(key));
        assert!(!freeze_wet_for(key));
        // A different core key does not inherit this selection.
        assert!(!freeze_wet_for(key.wrapping_add(1)));
        // Leave no residue for later tests on this thread.
        let _ = crate::ui_shared::preferences::store_freeze_wet(false);
        clear_freeze_wet();
    }

    #[test]
    fn freeze_completed_caption_acknowledges_a_late_cancel() {
        // No cancel: the historical bare caption, byte-identical.
        assert_eq!(freeze_completed_caption("Track 1", false), "Froze Track 1");
        // Cancel latched but the freeze still completed (publish
        // in flight, or worker already finished before the poll):
        // the caption acknowledges the cancel arrived too late
        // instead of whiplashing "Cancelling…" into a bare "Froze …".
        assert_eq!(
            freeze_completed_caption("Track 1", true),
            "Froze Track 1 (cancel arrived too late to stop it)"
        );
    }

    #[test]
    fn freeze_cancel_with_no_job_still_reports_failed() {
        let context = StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        // No freeze was started: the slot is empty, so the core
        // honestly refuses and the UI takes its FAILED path.
        assert!(!core.cancel_track_freeze());
        app.freeze_track_name.set(Some("No Job".to_owned()));
        app.cancel_freeze();
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Freeze cancel FAILED")
        );
        assert!(!app.freeze_cancelling.get());
    }

    #[test]
    fn freeze_cancel_after_finish_before_poll_is_noop_success_not_failed() {
        let context = StateContext::default();
        let app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        core.set_midi_note(track, 69, 100, 0, 4096);
        let directory =
            std::env::temp_dir().join(format!("hirari-ui-freeze-cancel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        let project = directory.join("Session.hirari");
        let project_path = project.to_str().unwrap().to_owned();

        core.start_track_freeze(track, Some(project_path), 2, false)
            .unwrap();
        // Mirror the UI start arm (toggle's freeze branch).
        app.freeze_progress.set(0);
        app.freeze_cancelling.set(false);
        app.freeze_track_name.set(Some("Cancel Race".to_owned()));

        // Wait for publication WITHOUT polling the freeze result:
        // polling is what takes the worker slot, and leaving the
        // finished job in the slot is the state under test.
        let deadline = std::time::Instant::now() + Duration::from_secs(12);
        while !core.is_track_frozen(track) {
            assert!(
                std::time::Instant::now() < deadline,
                "freeze did not publish"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        // Publication precedes thread exit by a small tail (history
        // record + return); give the worker time to actually finish
        // while its job stays unpolled in the slot.
        std::thread::sleep(Duration::from_millis(250));
        assert!(
            core.track_freeze_progress().is_some(),
            "finished job must still occupy the slot until polled"
        );

        // Cancel on the finished-but-unpolled worker: success-noop,
        // never the FAILED caption, and the next poll surfaces the
        // real (completed) result with the late cancel acknowledged.
        app.cancel_freeze();
        assert!(app.freeze_cancelling.get());
        assert_ne!(
            app.transport_feedback.get().as_deref(),
            Some("Freeze cancel FAILED")
        );
        app.poll_freeze(&core);
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Froze Cancel Race (cancel arrived too late to stop it)")
        );
        assert!(app.freeze_track_name.get().is_none());
        assert!(
            !app.freeze_cancelling.get(),
            "completion consumes the latched cancel"
        );
        assert!(core.is_track_frozen(track));
        // Poll took the slot, so a further cancel is honestly refused.
        assert!(!core.cancel_track_freeze());
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn render_in_place_dry_ignores_fader_gain_and_tail_reaches_the_render() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_audio_track();
        assert!(core.set_track_name(track, "Render Source"));
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/demo_audio/drums_short.wav");
        assert!(core.add_region_at_beat(track, source.to_str().unwrap(), 0.0));
        // Fader at 0.25: a wet (post-fader) render is quarter amplitude,
        // while a dry (pre-fader) render ignores the fader gain.
        assert!(core.set_volume(track, 0.25));
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            let layout: serde_json::Value =
                serde_json::from_str(&core.get_project_layout_json()).unwrap_or_default();
            let volume = layout
                .as_array()
                .and_then(|tracks| {
                    tracks.iter().find(|candidate| {
                        candidate.get("id").and_then(serde_json::Value::as_u64)
                            == Some(u64::from(track))
                    })
                })
                .and_then(|candidate| candidate.get("volume"))
                .and_then(serde_json::Value::as_f64);
            if volume.is_some_and(|value| (value - 0.25).abs() < 0.0001) {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "fader gain never reached the engine"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        app.refresh_arrange_state(&core);
        let before = app.tracks.get().len();
        let directory =
            std::env::temp_dir().join(format!("hirari-rip-options-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        app.project_path.replace(Some(
            directory
                .join("session.hirari")
                .to_str()
                .unwrap()
                .to_owned(),
        ));

        clear_rip_options();
        let key = app.render_in_place_core_key();
        // Seed directly: persisted tails from earlier runs must not
        // shift this test's WET-1s baseline.
        RIP_OPTIONS.with(|slot| *slot.borrow_mut() = Some((key, RIP_DEFAULT_OPTIONS)));
        assert_eq!(app.render_in_place_options(), RIP_DEFAULT_OPTIONS);
        let start = |app: &mut HirariAmeApp| {
            app.on_event(&AmeEvent::ActionInvoked {
                target: ame_ui::view::ViewId(0),
                action_id: format!("inspector.render.{track}"),
                value: None,
            });
            assert!(
                app.render_in_place.borrow().is_some(),
                "could not queue render: {}",
                app.render_caption.get()
            );
        };
        let new_wav = |known: &[PathBuf]| {
            let fresh: Vec<PathBuf> = rip_wav_files(&directory)
                .into_iter()
                .filter(|path| !known.contains(path))
                .collect();
            assert_eq!(fresh.len(), 1, "expected one new rendered wav: {fresh:?}");
            fresh.into_iter().next().unwrap()
        };

        // Default render: WET with the 1 s tail closest to the old 0.5 s.
        let known = rip_wav_files(&directory);
        start(&mut app);
        let started = app.transport_feedback.get().unwrap_or_default();
        assert!(
            started.contains("WET") && started.contains("tail 1 s"),
            "{started}"
        );
        finish(&mut app);
        let (wet_peak, wet_frames, rate) = wav_peak_frames_rate(&new_wav(&known));
        assert!(wet_peak > 0.0, "wet render must contain the source audio");
        // Undo the wet RIP so both renders share identical project
        // content (its clip would otherwise extend the second render).
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(app.tracks.get().len(), before);

        // DRY + 5 s tail through the same helpers the cycler presses call.
        assert!(cycle_rip_dry_wet_for(key).pre_fader);
        cycle_rip_tail_for(key);
        assert_eq!(rip_variant_text(cycle_rip_tail_for(key)), "DRY, tail 5 s");
        let known = rip_wav_files(&directory);
        start(&mut app);
        let started = app.transport_feedback.get().unwrap_or_default();
        assert!(
            started.contains("DRY") && started.contains("tail 5 s"),
            "{started}"
        );
        finish(&mut app);
        let (dry_peak, dry_frames, dry_rate) = wav_peak_frames_rate(&new_wav(&known));
        assert_eq!(dry_rate, rate);

        // Polarity, behaviourally: dry excludes the 0.25 fader gain.
        // The wet path additionally applies its constant-power pan stage
        // (~0.707 per channel), so the ratio lands at 4 / 0.707 ≈ 5.66
        // rather than exactly 4.
        let ratio = dry_peak / wet_peak;
        assert!(
            (5.0..=6.3).contains(&ratio),
            "dry/wet peak ratio {ratio} (wet {wet_peak}, dry {dry_peak})"
        );
        // The 5 s tail adds four seconds over the default 1 s tail.
        let extra = i64::try_from(dry_frames).unwrap() - i64::try_from(wet_frames).unwrap();
        let expected = 4 * i64::from(rate);
        assert!(
            (extra - expected).abs() <= 8192,
            "tail frame diff {extra}, expected ~{expected} (wet {wet_frames}, dry {dry_frames} frames @ {rate} Hz)"
        );
        // Only the dry RIP remains committed (the wet one was undone).
        assert_eq!(app.tracks.get().len(), before + 1);
        clear_rip_options();
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn render_in_place_cycle_range_renders_exactly_the_cycle_window() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_audio_track();
        assert!(core.set_track_name(track, "Cycle Source"));
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/demo_audio/drums_short.wav");
        assert!(core.add_region_at_beat(track, source.to_str().unwrap(), 0.0));
        app.refresh_arrange_state(&core);
        let before = app.tracks.get().len();
        let directory =
            std::env::temp_dir().join(format!("hirari-rip-cycle-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        app.project_path.replace(Some(
            directory
                .join("session.hirari")
                .to_str()
                .unwrap()
                .to_owned(),
        ));

        clear_rip_options();
        let key = app.render_in_place_core_key();
        RIP_OPTIONS.with(|slot| *slot.borrow_mut() = Some((key, RIP_DEFAULT_OPTIONS)));
        // One-beat cycle from the origin. The FULL render would cover the
        // whole region plus the 1 s tail; CYCLE must cover exactly this
        // window (no tail appended).
        let cycle_start = core.beats_to_samples(0.0);
        let cycle_end = core.beats_to_samples(1.0);
        assert!(cycle_start < cycle_end);
        assert!(core.set_cycle_range(cycle_start, cycle_end, true));
        assert_eq!(cycle_rip_range_for(key).range_mode, RipRangeMode::Cycle);

        let known = rip_wav_files(&directory);
        app.on_event(&AmeEvent::ActionInvoked {
            target: ame_ui::view::ViewId(0),
            action_id: format!("inspector.render.{track}"),
            value: None,
        });
        assert!(
            app.render_in_place.borrow().is_some(),
            "could not queue render: {}",
            app.render_caption.get()
        );
        let started = app.transport_feedback.get().unwrap_or_default();
        assert!(started.contains("cycle range"), "{started}");
        finish(&mut app);

        let fresh: Vec<PathBuf> = rip_wav_files(&directory)
            .into_iter()
            .filter(|path| !known.contains(path))
            .collect();
        assert_eq!(fresh.len(), 1, "expected one new rendered wav: {fresh:?}");
        let (peak, frames, _rate) = wav_peak_frames_rate(&fresh[0]);
        assert!(peak > 0.0, "cycle render must contain the source audio");
        assert_eq!(
            frames,
            cycle_end - cycle_start,
            "cycle RIP must cover exactly the cycle window"
        );
        assert_eq!(app.tracks.get().len(), before + 1);
        clear_rip_options();
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn render_in_place_of_mid_project_region_lands_at_its_start_with_source_length() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_audio_track();
        assert!(core.set_track_name(track, "Late Source"));
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/demo_audio/drums_short.wav");
        // The only clip sits mid-project, at beat 4. A from-0
        // whole-project render placed at 0 (the old behaviour) also
        // passed here only because every fixture started at 0.
        assert!(core.add_region_at_beat(track, source.to_str().unwrap(), 4.0));
        app.refresh_arrange_state(&core);
        let before = app.tracks.get().len();
        let (source_start_beat, source_length_beats) = app
            .tracks
            .get()
            .iter()
            .find(|candidate| candidate.id == track)
            .and_then(|candidate| candidate.clips.first())
            .map(|clip| (clip.start_beat, clip.length_beats))
            .expect("source clip");
        assert_eq!(source_start_beat, 4.0);
        // The core extent is in exact samples: it starts where the
        // region was placed and spans the region's timeline length.
        let window = core
            .render_in_place_source_window(track)
            .expect("placed region has an extent");
        assert_eq!(window.start, core.beats_to_samples(4.0));
        assert!(window.end > window.start);

        let directory =
            std::env::temp_dir().join(format!("hirari-rip-mid-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        app.project_path.replace(Some(
            directory
                .join("session.hirari")
                .to_str()
                .unwrap()
                .to_owned(),
        ));
        clear_rip_options();
        let key = app.render_in_place_core_key();
        RIP_OPTIONS.with(|slot| *slot.borrow_mut() = Some((key, RIP_DEFAULT_OPTIONS)));

        let known = rip_wav_files(&directory);
        app.on_event(&AmeEvent::ActionInvoked {
            target: ame_ui::view::ViewId(0),
            action_id: format!("inspector.render.{track}"),
            value: None,
        });
        assert!(
            app.render_in_place.borrow().is_some(),
            "could not queue render: {}",
            app.render_caption.get()
        );
        assert_eq!(
            app.render_in_place
                .borrow()
                .as_ref()
                .unwrap()
                .placement_sample,
            window.start,
            "the job must carry the source extent start as its placement"
        );
        finish(&mut app);

        assert_eq!(app.tracks.get().len(), before + 1);
        let output = app
            .tracks
            .get()
            .into_iter()
            .find(|candidate| candidate.name == "Late Source RIP")
            .expect("rendered track");
        assert_eq!(output.clips.len(), 1);
        let clip = &output.clips[0];
        assert!(
            (clip.start_beat - 4.0).abs() < 0.001,
            "RIP clip must land at the source start (beat 4), got {}",
            clip.start_beat
        );
        // The rendered file covers the source extent plus the default
        // 1 s tail — not the whole project from 0 (which would add the
        // four silent beats before the region).
        let fresh: Vec<PathBuf> = rip_wav_files(&directory)
            .into_iter()
            .filter(|path| !known.contains(path))
            .collect();
        assert_eq!(fresh.len(), 1, "expected one new rendered wav: {fresh:?}");
        let (peak, frames, rate) = wav_peak_frames_rate(&fresh[0]);
        assert!(peak > 0.0, "mid-project RIP must contain the source audio");
        let extent = window.end - window.start;
        let expected = extent + u64::from(rate);
        assert!(
            (i64::try_from(frames).unwrap() - i64::try_from(expected).unwrap()).abs() <= 1024,
            "RIP frames {frames}, expected extent+tail {expected} (extent {extent} @ {rate} Hz)"
        );
        assert!(
            frames < window.start + expected,
            "frames {frames} must not cover the whole project from 0"
        );
        // The committed clip matches that window in beat space: source
        // length plus one second of tail beats.
        let tail_beats = core.samples_to_beats(u64::from(rate));
        let expected_length = f64::from(source_length_beats) + tail_beats;
        assert!(
            (f64::from(clip.length_beats) - expected_length).abs() < 0.05,
            "clip length {} beats, expected ~{expected_length}",
            clip.length_beats
        );

        // Single-step undo removes only the RIP track; the source and
        // its clip at beat 4 survive untouched (non-destructive).
        core.undo();
        let tracks = HirariAmeApp::read_arrange_tracks(&core);
        assert_eq!(tracks.len(), before);
        let source_after = tracks
            .iter()
            .find(|candidate| candidate.id == track)
            .expect("source track survives undo");
        assert_eq!(source_after.clips.len(), 1);
        assert_eq!(source_after.clips[0].start_beat, 4.0);
        clear_rip_options();
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn render_in_place_cycle_range_lands_at_the_cycle_start() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_audio_track();
        assert!(core.set_track_name(track, "Cycle Late"));
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/demo_audio/drums_short.wav");
        assert!(core.add_region_at_beat(track, source.to_str().unwrap(), 4.0));
        app.refresh_arrange_state(&core);
        let before = app.tracks.get().len();
        let directory =
            std::env::temp_dir().join(format!("hirari-rip-cycle-late-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        app.project_path.replace(Some(
            directory
                .join("session.hirari")
                .to_str()
                .unwrap()
                .to_owned(),
        ));

        clear_rip_options();
        let key = app.render_in_place_core_key();
        RIP_OPTIONS.with(|slot| *slot.borrow_mut() = Some((key, RIP_DEFAULT_OPTIONS)));
        // A one-beat cycle away from the origin, inside the source clip.
        // The old placement dropped this audio at beat 0.
        let cycle_start = core.beats_to_samples(5.0);
        let cycle_end = core.beats_to_samples(6.0);
        assert!(cycle_start < cycle_end);
        assert!(core.set_cycle_range(cycle_start, cycle_end, true));
        assert_eq!(cycle_rip_range_for(key).range_mode, RipRangeMode::Cycle);

        let known = rip_wav_files(&directory);
        app.on_event(&AmeEvent::ActionInvoked {
            target: ame_ui::view::ViewId(0),
            action_id: format!("inspector.render.{track}"),
            value: None,
        });
        assert!(
            app.render_in_place.borrow().is_some(),
            "could not queue render: {}",
            app.render_caption.get()
        );
        assert_eq!(
            app.render_in_place
                .borrow()
                .as_ref()
                .unwrap()
                .placement_sample,
            cycle_start,
            "cycle RIP must land at the cycle start, not the origin"
        );
        finish(&mut app);

        let fresh: Vec<PathBuf> = rip_wav_files(&directory)
            .into_iter()
            .filter(|path| !known.contains(path))
            .collect();
        assert_eq!(fresh.len(), 1, "expected one new rendered wav: {fresh:?}");
        let (peak, frames, _rate) = wav_peak_frames_rate(&fresh[0]);
        assert!(peak > 0.0, "cycle render must contain the source audio");
        assert_eq!(
            frames,
            cycle_end - cycle_start,
            "cycle RIP must cover exactly the cycle window"
        );
        assert_eq!(app.tracks.get().len(), before + 1);
        let output = app
            .tracks
            .get()
            .into_iter()
            .find(|candidate| candidate.name == "Cycle Late RIP")
            .expect("rendered track");
        assert_eq!(output.clips.len(), 1);
        let clip = &output.clips[0];
        assert!(
            (clip.start_beat - 5.0).abs() < 0.001,
            "cycle RIP clip must land at the cycle start (beat 5), got {}",
            clip.start_beat
        );
        assert!(
            (clip.length_beats - 1.0).abs() < 0.01,
            "cycle RIP clip must span the one-beat cycle, got {}",
            clip.length_beats
        );

        // Undo removes the result track cleanly in one step.
        core.undo();
        assert_eq!(HirariAmeApp::read_arrange_tracks(&core).len(), before);
        clear_rip_options();
        std::fs::remove_dir_all(directory).unwrap();
    }
}
