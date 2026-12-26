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
