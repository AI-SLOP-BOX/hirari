

#[cfg(test)]
mod dialog_slot_tests {
    use super::*;

    fn picked(name: &str) -> DialogOutcome {
        DialogOutcome::Picked(std::path::PathBuf::from(name))
    }

    #[test]
    fn fifo_drain_returns_outcomes_in_launch_order_and_drops_exhausted_handles() {
        let slot = new_dialog_slot();
        // A synthetic outcome creates the first handle; a later
        // launch appends BEHIND it instead of replacing it.
        push_dialog_outcome(&slot, picked("a.hirari"));
        let handle_b = FileDialogHandle::new();
        handle_b.push(picked("b.hirari"));
        store_dialog_handle(&slot, handle_b);

        assert_eq!(
            drain_dialog_outcomes(&slot),
            vec![picked("a.hirari"), picked("b.hirari")]
        );
        assert!(
            slot.borrow().is_empty(),
            "exhausted handles must be dropped, not kept for a replay"
        );
        assert!(drain_dialog_outcomes(&slot).is_empty());
    }

    #[test]
    fn pending_handle_survives_a_drain_until_its_outcome_arrives() {
        let slot = new_dialog_slot();
        let handle = FileDialogHandle::new();
        let completion = handle.clone();
        store_dialog_handle(&slot, handle);

        assert!(drain_dialog_outcomes(&slot).is_empty());
        assert_eq!(slot.borrow().len(), 1, "pending handle must be kept");

        completion.push(picked("late.hirari"));
        assert_eq!(drain_dialog_outcomes(&slot), vec![picked("late.hirari")]);
        assert!(slot.borrow().is_empty());
    }

    #[test]
    fn synthetic_push_gets_own_group_behind_a_pending_real_dialog() {
        let slot = new_dialog_slot();
        // A real dialog launch is still pending at the front.
        let real = FileDialogHandle::new();
        let real_completion = real.clone();
        store_dialog_handle(&slot, real);
        assert!(dialog_slot_pending(&slot));

        // The synthetic outcome must NOT land on the front handle:
        // it becomes its own group appended behind the pending one.
        push_dialog_outcome(&slot, picked("synthetic.hirari"));
        assert_eq!(slot.borrow().len(), 2);

        let groups = drain_dialog_outcome_groups(&slot);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].1, vec![picked("synthetic.hirari")]);
        assert_eq!(
            slot.borrow().len(),
            1,
            "the pending real handle keeps its launch position"
        );

        // The real completion still drains on its own handle.
        real_completion.push(picked("real.hirari"));
        assert_eq!(drain_dialog_outcomes(&slot), vec![picked("real.hirari")]);
        assert!(!dialog_slot_pending(&slot));
    }

    #[test]
    fn clear_dialog_slot_drops_pending_handles_for_good() {
        let slot = new_dialog_slot();
        assert!(!dialog_slot_pending(&slot));
        let orphan = FileDialogHandle::new();
        let completion = orphan.clone();
        store_dialog_handle(&slot, orphan);
        assert!(dialog_slot_pending(&slot));

        clear_dialog_slot(&slot);
        assert!(!dialog_slot_pending(&slot));

        // The orphaned dialog thread pushes into the dead handle;
        // nothing replays from it.
        completion.push(picked("orphan.hirari"));
        assert!(drain_dialog_outcomes(&slot).is_empty());
    }

    #[test]
    fn launch_guard_appends_one_handle_for_a_double_launch() {
        let slot = new_dialog_slot();
        // Mirror of every guarded launch site: a second launch while
        // a handle is queued is an early-return no-op.
        for _ in 0..2 {
            if dialog_slot_pending(&slot) {
                continue;
            }
            store_dialog_handle(&slot, FileDialogHandle::new());
        }
        assert_eq!(slot.borrow().len(), 1);
    }

    #[test]
    fn preset_pairing_survives_reverse_completion() {
        let pending: PendingPreset = Rc::new(RefCell::new(VecDeque::new()));
        let save_handle = FileDialogHandle::new();
        let load_handle = FileDialogHandle::new();
        pending
            .borrow_mut()
            .push_back((true, 7, 1, save_handle.clone()));
        pending
            .borrow_mut()
            .push_back((false, 9, 2, load_handle.clone()));

        // The load dialog completes first chronologically; each
        // outcome must still pair with its own launch intent, and
        // draining reports launch order (save, then load).
        load_handle.push(picked("load.aupreset"));
        save_handle.push(picked("save.aupreset"));

        assert_eq!(
            drain_pending_preset_outcomes(&pending),
            vec![
                (true, 7, 1, picked("save.aupreset")),
                (false, 9, 2, picked("load.aupreset")),
            ]
        );
        assert!(pending.borrow().is_empty());
    }
}

impl HirariAmeApp {
    /// The device sample rate the EQ response math should assume: the stored
    /// audio preference when one exists, otherwise the live engine rate (the
    /// headless audit never runs the poll thread that refreshes the state).
    pub(in crate::ameui) fn effective_sample_rate(&self) -> f64 {
        let stored = self.sample_rate.get();
        if stored > 0.0 {
            return stored;
        }
        self.core
            .as_ref()
            .map(|core| {
                let live = core.get_sample_rate();
                if live > 0.0 {
                    live
                } else {
                    48_000.0
                }
            })
            .unwrap_or(48_000.0)
    }
}

/// Republishes the engine's canonical authoring notes into the UI state
/// after an engine-side MIDI transform (quantize/humanize/swing), which
/// owns its own undo entry and needs no UI-side transaction.
pub(in crate::ameui) fn republish_notes_from_engine(
    core: &HirariCore,
    notes_state: &State<Vec<PianoNote>>,
) {
    notes_state.set(parse_midi_notes(&core.midi_notes_json(), |samples| {
        core.samples_to_beats(samples)
    }));
}

/// Re-alphas a theme color for canvas fills/strokes, so canvases follow
/// the active theme instead of hard-coded RGB values.
fn themed(color: vello::peniko::Color, alpha: u8) -> Color {
    let rgba = color.to_rgba8().to_u8_array();
    Color::from_rgba8(rgba[0], rgba[1], rgba[2], alpha)
}

/// Converts the parsed notes back to engine contracts for a full-list
/// replace, with the same field clamping as the commit path.
fn notes_to_contracts(core: &HirariCore, notes: &[PianoNote]) -> Vec<MidiNoteContract> {
    notes
        .iter()
        .map(|note| {
            let pitch = note.pitch.clamp(0, 127);
            let start = core.beats_to_samples(f64::from(note.start_beat.max(0.0)));
            let end = core.beats_to_samples(f64::from(
                note.start_beat.max(0.0) + note.length_beats.max(0.015625),
            ));
            let length = end.saturating_sub(start).max(1);
            // The UI mirror carries the note's own expression curves; only
            // points past a shortened note are dropped (an emptied curve is
            // removed from the contract).
            let note_expression: Vec<_> = note
                .note_expression
                .iter()
                .filter_map(|(parameter, points)| {
                    let kept: Vec<_> = points
                        .iter()
                        .copied()
                        .take_while(|point| point.offset_samples <= length)
                        .collect();
                    (!kept.is_empty()).then_some((*parameter, kept))
                })
                .collect();
            MidiNoteContract {
                track_id: note.track_id,
                region_id: note.region_id,
                pitch,
                midi_channel: note.midi_channel.clamp(0, 15),
                articulation: note.articulation.clamp(0, 127),
                velocity: note.velocity.clamp(1, 127),
                start_sample: start,
                length_samples: length,
                lyric: note.lyric.clone(),
                phoneme: note.phoneme.clone(),
                pitch_curve_cents: note.pitch_curve_cents.clone(),
                vibrato_depth_cents: note.vibrato_depth_cents,
                vibrato_rate_millihz: note.vibrato_rate_millihz.clamp(500, 20_000),
                portamento_samples: note
                    .portamento_samples
                    .min(length.min(u64::from(u32::MAX)) as u32),
                probability: note.probability.clamp(0, 100),
                repeat_count: note.repeat_count.max(1),
                take_id: note.take_id,
                voice: note.voice.min(3),
                grace: note.grace,
                muted: note.muted,
                stem_up: note.stem_up,
                fermata: note.fermata,
                volta: note.volta,
                slur_start: note.slur_start,
                slur_end: note.slur_end,
                hairpin: note.hairpin,
                breath: note.breath,
                ottava: note.ottava,
                ornament: note.ornament,
                arpeggio: note.arpeggio,
                tremolo: note.tremolo,
                gliss_start: note.gliss_start,
                gliss_end: note.gliss_end,
                cue: note.cue,
                harmonic: note.harmonic,
                fingering: note.fingering,
                let_ring: note.let_ring,
                slash_head: note.slash_head,
                string_number: note.string_number,
                parenthesized: note.parenthesized,
                note_expression,
            
                }
        })
        .collect()
}

enum RecordingRecoveryResult {
    Candidates {
        paths: Vec<std::path::PathBuf>,
        dropped_count: usize,
    },
    ScanError {
        paths: Vec<std::path::PathBuf>,
        error: String,
        dropped_count: usize,
    },
    Prepared {
        source: std::path::PathBuf,
        target: u32,
        layout_revision: u64,
        start_sample: u64,
        result: Result<hirari_core_bridge::PreparedRecordingRecovery, String>,
    },
}

struct PendingRecordingRecovery {
    source: std::path::PathBuf,
    layout_revision: u64,
    ticket: u64,
    prepared: hirari_core_bridge::PreparedRecordingRecovery,
    started: std::time::Instant,
}

#[derive(Clone, Copy)]
enum TransportCommand {
    TogglePlay,
    Stop,
    ToggleRecord,
}

/// Minimal arrange-clip clipboard snapshot (Ctrl+C in the arrangement):
/// just the source reference paste needs to duplicate from later — the
/// track, the clip/region id (a native region id for audio, the
/// synthesized negative id for MIDI), the MIDI flag and onset range,
/// and the clip's span for reporting. Paste re-resolves the clip from
/// the live arrangement by onset range (MIDI) or id (audio) before
/// duplicating, so a moved/deleted source fails instead of pasting
/// stale geometry.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ArrangeClipClipboardEntry {
    pub(crate) track_id: u32,
    pub(crate) clip_id: i32,
    pub(crate) is_midi: bool,
    pub(crate) midi_onsets: Option<(u64, u64)>,
    pub(crate) start_beat: f32,
    pub(crate) len_beats: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ArrangeClipClipboard {
    pub(crate) track_id: u32,
    pub(crate) clip_id: i32,
    pub(crate) is_midi: bool,
    pub(crate) midi_onsets: Option<(u64, u64)>,
    pub(crate) start_beat: f32,
    pub(crate) len_beats: f32,
    pub(crate) group: Vec<ArrangeClipClipboardEntry>,
}

/// Copied channel-strip settings (track-header "Copy Strip Settings"):
/// the in-memory track-preset JSON captured from the source track
/// (insert chain plus gain/pan/mute/solo) and the source facts the
/// paste feedback names. Paste re-validates the JSON through the core
/// preset machinery, so a stale snapshot fails by code instead of
/// applying half a chain.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct StripSettingsClipboard {
    pub(crate) source_track_id: u32,
    pub(crate) source_track_name: String,
    pub(crate) kind: String,
    pub(crate) plugin_count: usize,
    pub(crate) preset_json: String,
}
