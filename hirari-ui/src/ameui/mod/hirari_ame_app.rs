pub struct HirariAmeApp {
    core: Option<Rc<HirariCore>>,
    show_genesis: State<bool>,
    exit_requested: State<bool>,
    plots: PlotFrameStore,
    playing: State<bool>,
    transport_commands: Rc<RefCell<Vec<TransportCommand>>>,
    recording_routes: Option<Vec<(u32, Vec<u16>)>>,
    recording_inputs: State<Vec<hirari_core_bridge::project::TrackAudioInputAssignment>>,
    recording_active: State<bool>,
    recording_processing: State<bool>,
    ///Pending audio placement plus the MIDI notes already committed alongside it (mixed armed takes; 0 for audio-only takes), whether those notes were input-quantized at commit, and how many cycle passes they folded from.
    pending_recording: Option<(
        hirari_core_bridge::PendingRecordingBatch,
        usize,
        Option<String>,
        usize,
        bool,
        usize,
    )>,
    transport_feedback: State<Option<String>>,
    ///Last poll-mirror parse error per source, so a repeated failure is surfaced only once (see `note_poll_mirror_error`).
    poll_mirror_errors: RefCell<HashMap<&'static str, String>>,
    ///Transport readout mode: 0 bars/beat/tick, 1 minutes:seconds (tempo-map accurate), 2 samples. Clicking the readout cycles it.
    transport_time_mode: State<u32>,
    loop_enabled: State<bool>,
    ///Cycle range in beats, mirrored from the engine so the arrange ruler paints the loop brace from real transport state.
    arranger_sections: State<Vec<ArrangeSection>>,
    cycle_start_beats: State<f32>,
    cycle_end_beats: State<f32>,
    metronome_enabled: State<bool>,
    ///Bars of metronome count-in before a record start (0 disables it).
    precount_bars: State<u32>,
    ///Input quantize for transport MIDI recording: when on, the record commit quantizes captured note starts to the snap grid at the
    ///`quantize_strength` cycler's fraction, inside the same single undo step as the take itself.
    input_quantize_midi: State<bool>,
    tempo: State<f32>,
    playhead_beats: State<f64>,
    sample_rate: State<f64>,
    device_sample_rate: State<f64>,
    audio_buffer: State<u32>,
    audio_ready: State<bool>,
    io_latency_ms: State<f32>,
    device_count: State<u32>,
    audio_devices: State<Vec<AudioDevice>>,
    device_index: State<u32>,
    master_peak: State<f32>,
    mixer_peaks: State<Vec<f32>>,
    ///Peak-hold envelopes over the real engine peaks: one held amplitude per strip plus the age of the hold in poll frames. A display
    ///envelope (hold then fall) never invents level — it only remembers real peaks longer.
    mixer_peak_holds: State<Vec<f32>>,
    mixer_peak_hold_ages: State<Vec<u32>>,
    master_peak_holds: State<Vec<f32>>,
    master_peak_hold_ages: State<Vec<u32>>,
    ///VCA groups as (id, gain, member track ids), refreshed by the poll loop; the rack card renders these and edits gain in place.
    vca_groups: State<Vec<(u32, f32, Vec<u32>)>>,
    show_vca: State<bool>,
    ///Session-only mixer snapshots: (name, serialized Snapshot JSON).
    mixer_snapshots: State<Vec<(String, String)>>,
    ///Last snapshot index recalled by the Mixer keyboard shortcuts.
    mixer_snapshot_recall_index: State<Option<u32>>,
    show_snapshots: State<bool>,
    show_native_mixer_controls: State<bool>,
    master_gain: State<f32>,
    tracks: State<Vec<ArrangeTrack>>,
    markers: State<Vec<ArrangeMarker>>,
    ///Authored repeat sections mirror (batch 572).
    repeat_sections: State<Vec<ArrangeRepeatSection>>,
    ///Custom drum-lane name overrides mirror (batch 602).
    drum_lane_names: State<Vec<ArrangeDrumLaneName>>,
    measure_starts: State<Vec<MeasureStart>>,
    timeline_end_beats: State<f32>,
    arrange_zoom: State<f32>,
    arrange_scroll_beats: State<f32>,
    arrange_grid_visible: State<bool>,
    ///Active arrangement tool: select, draw, split, duplicate, or link clips.
    arrange_tool: State<u32>,
    ///First region awaiting a second click in the link tool.
    sync_link_source: State<Option<(u32, u32)>>,
    ///Snap division denominator (default 16); step is 4/division.
    arrange_snap_division: State<f32>,
    ///Edit lock (`is_locked`): while on, clip drags select only and never move or trim. Seek and pan still work.
    arrange_locked: State<bool>,
    ///Automation edit mode: lane gestures edit the active automation lane instead of seeking/moving. Lane 0 = volume, 1 = pan.
    auto_mode: State<bool>,
    auto_lane: State<u32>,
    ///Automation record mode wire value (0=Read .. 4=AutoPunch), mirrored after successful engine applies.
    auto_record_mode: State<u32>,
    ///Selected automation point index (primary) in the active lane. Kept as the single-index home so existing readers (toolbar curve
    ///cycler, keyboard Delete in `view.rs`) keep compiling/behaving; multi-selection mirrors are built beside it (piano/clip precedent),
    ///not by replacing it.
    auto_point: State<Option<usize>>,
    ///Additional selected automation points (Shift-marquee extras), excluding the primary `auto_point`. The effective selection is their
    ///union (see `effective_auto_points`). The keyboard Delete path in `view.rs` reads/clears only the primary, so it deletes just that
    ///point and leaves these extras stale — the toolbar DEL PT is the group-aware path.
    auto_points: State<Vec<usize>>,
    ///Track of the selected automation point (for DELETE).
    auto_track: State<u32>,
    ///Automation points copied with Ctrl+C in automation mode; pasted at the playhead on the active lane with Ctrl+V.
    auto_clipboard: State<Vec<AutoClipboardPoint>>,
    ///Earliest beat of the last copied automation selection, used by paste at original position.
    auto_clipboard_origin: State<f32>,
    ///Export format (engine native numbering: 0=PCM16, 1=Wave64, 2=Float32, 3=PCM24).
    export_format: State<u32>,
    ///Auto-split bounced WAV mixes into four classical stem files on single-export completion (batch 557, opt-in).
    export_auto_separate: State<bool>,
    ///Effect-tail preset index into `[0, 1, 2, 5, 10, 30]`f32 seconds.
    export_tail_index: State<u32>,
    ///Set while the stems queue is armed; the poll then watches for engine bounce completion and advances the batch, like the render
    ///telemetry.
    stem_export_active: State<bool>,
    ///Caption shown inside the export card (render state / progress / stem counts).
    render_caption: State<String>,
    ///Export-queue job count mirrored from the engine each refresh.
    export_queue_count: State<u32>,
    ///Export-queue readout line mirrored each refresh.
    export_queue_readout: State<String>,
    ///Folder picked for executing the export queue; the poll runs it.
    pending_export_queue: DialogSlot,
    ///Currently selected track-stack id for the STACKS card (0 = none).
    stack_selected_id: State<u32>,
    ///Gain in the persisted stack, mirrored from `track_stacks_json()`.
    stack_gain: State<f32>,
    ///Collapsed state mirrored from `track_stacks_json()`.
    stack_collapsed: State<bool>,
    ///Folder-track mute/solo state mirrored from `track_stacks_json()`.
    stack_muted: State<bool>,
    stack_solo: State<bool>,
    ///Label of the currently selected stack from `track_stacks_json()`.
    stack_name: State<String>,
    ///Sync-group input text for flex-pitch.
    flex_sync_group_text: State<String>,
    ///Strength for the quantize-region-sync-group operation (0..1).
    flex_quantize_strength: State<f32>,
    ///Grid index fed to the engine (index into the GRID_BEATS table).
    flex_quantize_grid: State<u32>,
    ///Swing ratio for the quantize call.
    flex_quantize_swing: State<f32>,
    ///The last comping snapshot, refreshed each poll tick.
    comping_takes: State<Vec<CompTake>>,
    ///Crossfade (0..1 normalized) applied by the COMPING card's slider.
    comp_crossfade: State<f32>,
    ///MIDI LEARN toggle; MIDI MONITOR filter (0 ALL,1 NOTES,2 CC,3 OTHER) and rows (8/16/32).
    show_midi: State<bool>,
    midi_monitor_filter: State<u32>,
    midi_monitor_rows: State<u32>,
    ///1..=8 = the matching engine macro is armed to learn the next CC; 0 = not armed.
    midi_armed_macro: State<u32>,
    ///Status line for the MIDI LEARN card.
    midi_status: State<String>,
    ///MPE voice router panel toggle on the MIDI page.
    show_mpe: State<bool>,
    ///Status line for the MPE card.
    mpe_status: State<String>,
    ///NOTE EXPRESSION card panel toggle on the MIDI page.
    show_note_expr: State<bool>,
    ///Status line for the NOTE EXPRESSION card.
    note_expr_status: State<String>,
    ///OpenUtau tuning values mirrored from the engine's vocal contract; all normalized 0..=1.
    openutau_scoop: State<f32>,
    openutau_vibrato: State<f32>,
    openutau_dynamics: State<f32>,
    openutau_consonants: State<f32>,
    ///Notated staff view (grand staff for the selected MIDI track).
    show_notation: State<bool>,
    ///Control-room panel toggle (monitor bus only).
    show_chords: State<bool>,
    show_control_room: State<bool>,
    ///Speaker names registered in the control room this session, in order.
    control_room_speakers: State<Vec<String>>,
    ///Selected speaker index within the session list.
    control_room_speaker_index: State<u32>,
    ///Speaker gains mirrored from the engine each refresh, parallel to `control_room_speakers`.
    control_room_speaker_gains: State<Vec<f32>>,
    ///Dim state mirrored from the engine each refresh.
    control_room_dim: State<bool>,
    ///Dim depth in dB.
    control_room_dim_db: State<f32>,
    ///Talkback state mirrored from the engine each refresh.
    talkback_enabled: State<bool>,
    ///Talkback gain (0..4).
    talkback_gain: State<f32>,
    ///Test-tone oscillator state mirrored from the engine each refresh.
    test_tone_enabled: State<bool>,
    ///Constrain-PDC low-latency mode mirrored from the engine each refresh and persisted in the audio settings.
    low_latency_mode: State<bool>,
    ///External-sync protocol index into `EXT_SYNC_PROTOCOLS`, mirrored from the engine each refresh.
    ext_sync_protocol: State<u32>,
    ///External-sync source index into the dynamic entry list (`sync_source_entries`), mirrored (known sources only) from the engine each
    ///refresh.
    ext_sync_source: State<u32>,
    ///External-sync enabled flag mirrored from the engine each refresh.
    ext_sync_enabled: State<bool>,
    ///Human-readable external-sync readout mirrored each refresh.
    ext_sync_readout: State<String>,
    ///Enumerated MIDI input endpoints `(unique_id, name)` mirrored on the poll cadence (batch 423): the sync source cycler binds
    ///`MidiPort(unique_id)` entries from this list.
    ext_sync_midi_endpoints: State<Vec<(u32, String)>>,
    ///Whether the endpoint enumeration has run at least once (batch 443): an empty result is a filled answer (no devices), not "never
    ///enumerated" — the 425 bootstrap gate keys on this instead of emptiness so headless/device-less environments do not re-open the host
    ///MIDI client every cadence tick.
    ext_sync_endpoints_filled: State<bool>,
    ///Control-room cue mixes mirrored from the engine each refresh.
    control_room_cues: State<Vec<hirari_core_bridge::control_room::ControlRoomCueState>>,
    ///Active (selected) cue id mirrored from the engine.
    control_room_active_cue: State<Option<u32>>,
    ///Step-sequencer panel toggle.
    show_step_seq: State<bool>,
    ///Key-signature timeline mirror (batch 477/478), refreshed from the core on the 10-tick poll cadence.
    key_signature_events:
        State<Vec<hirari_core_bridge::project_contracts::KeySignatureEventContract>>,
    ///Persisted step-sequencer patterns (from the engine each refresh).
    step_seq_patterns: State<Vec<hirari_core_bridge::project::StepSequencerPatternContract>>,
    ///Page index within the pattern (1..=8).
    step_page: State<u32>,
    ///Velocity for newly inserted step notes.
    step_velocity: State<f32>,
    ///Probability for newly inserted step notes (percent).
    step_probability: State<f32>,
    ///Gate percent for newly inserted step notes.
    step_gate: State<f32>,
    ///Scale-generator index for lane pitches (batch 474): 0 = off, 1.. = STEP_SEQ_SCALES index-1.
    step_seq_scale: State<u32>,
    ///Synth engine selector: 0=SYNTH, 1=WAVETABLE, 2=SAMPLER.
    synth_engine: State<u32>,
    ///Local echo of the 8 engine macro values (no engine getter exists).
    synth_macros: State<[f32; 8]>,
    ///Focus mode toggle: hide the editor dock and utilities, keeping the arrange surface. Mirrors the focus setting exactly. Spotlight
    ///palette: toggled with Cmd/Ctrl+K or the project-bar button.
    show_spotlight: State<bool>,
    spotlight_query: State<String>,
    spotlight_recent: State<Vec<String>>,
    ///Keys chosen in the AmeUI command palette, drained at the next describe so the host dispatch runs after the palette's callback.
    spotlight_pending: State<Vec<String>>,
    ///Bumped after every chosen palette command so the next open mounts a fresh AmeUI palette node with an empty query instead of appending
    ///to the previous search text.
    spotlight_generation: State<u32>,
    ///Workspace transition fade: a page switch fades the new page in from 0 to 1 over 160ms while the tick drive is active.
    screen_fade: State<f32>,
    screen_fade_from: State<String>,
    ///Active workspace page shown below the global transport.
    workspace_screen: State<String>,
    ///Current logical window height used to size the page scroller.
    viewport_height: State<u32>,
    ///Current logical window width used to size the arrange dock viewport.
    viewport_width: State<u32>,
    ///Measured arrange canvas dimensions shared with the separate timeline ruler so its zoom and left indent match the canvas after first
    ///layout.
    arrange_canvas_width: State<u32>,
    arrange_header_width: State<u32>,
    ///Write mirror of the selected track's monitor mode (track id, mode), updated only by successful inspector writes. Display truth is the
    ///engine runtime's stored mode, read live on every inspector build (`inspector_monitor_mode` in clip_inspector.rs); this tuple is only
    ///the no-core fallback, never the source when an engine is attached.
    monitor_mode: State<(u32, u32)>,
    focus_mode: State<bool>,
    ///Mixer visibility override (persisted in preferences): when true the desk also draws strips for hidden tracks; when false hidden
    ///tracks are excluded (Cubase default). Mirrored into `draw_mixer`'s column enumeration on every paint so the pointer mapping in
    ///`mixer_pointer` agrees with the drawn strips.
    mixer_show_hidden: State<bool>,
    ///Requested mixer scroll offset in logical strip units (63 per channel column), set by CENTER SELECTED. `scrollable_mixer_view`
    ///(cards/mixer_strips) passes it × scale as the framework HorizontalScrollView's `scroll_to` pixel command (AmeUI #121): the framework
    ///applies it on value change, clamped to [0, max_offset], and exposes no offset getter — so a manual pan does not update this cell, and
    ///repeated CENTER presses nudge it by ~1px to re-fire the command (see `on_mixer_header_action` in draw_mixer).
    mixer_scroll_offset: State<f64>,
    ///Preferred mixer strip width percent (persisted, 60..=180, default 100 = historical auto-fit). Applied in `scrollable_mixer_view`
    ///(cards/mixer_strips) as a multiplier on the fit scale and published to the paint as an effective scale percent, so canvas layout,
    ///hit-testing (via `mixer_canvas_scale_x`) and CENTER SELECTED scroll math all share the same effective scale.
    mixer_strip_width_percent: State<u32>,
    ///Gain-link set: track ids whose LK chip is lit. A fader drag on a linked track applies its delta to every other linked track (Cubase
    ///link-groups subset). Transient session state like the selection: not persisted, ids of deleted tracks are ignored
    ///(existence-filtered) at drag start.
    mixer_linked_tracks: State<Vec<u32>>,
    ///Core `load_generation` the link set above belongs to, stamped by the capture/toggle reconcile in `mixer_pointer` (round-34 P2-7):
    ///track ids restart per project, so a set built in project A must never drive project B's same-id strips. The generation bumps only at
    ///project-commit points (load, new project, backup restore, rollback), never on in-project edits, so within-project links are
    ///unaffected. A stale-generation set is cleared at the next capture or LK toggle; until then the paint may still light the chips (the
    ///paint reads the raw set).
    mixer_linked_generation: Cell<u64>,
    ///Arc-style vertical workspace rail: swaps the horizontal workspace tab strip for a slim left icon column.
    vertical_rail: State<bool>,
    ///Compact workspace sizing for shorter viewports.
    compact_layout: State<bool>,
    ///Narrow workspace sizing for transport/master controls.
    narrow_layout: State<bool>,
    ///System diagnostics panel toggle (diagnostics page).
    show_diagnostics: State<bool>,
    ///Accumulated AU watchdog trips (engine polls since connect).
    watchdog_trips: State<u32>,
    ///Moufu Hub current address typed in the link card; empty until configured. Persisted via ui_shared::moufu_connection.
    moufu_address: State<String>,
    moufu_status: State<String>,
    moufu_entity_labels: State<Vec<String>>,
    moufu_entity_ids: State<Vec<String>>,
    moufu_entity_selected: State<u32>,
    moufu_link_labels: State<Vec<String>>,
    moufu_link_ids: State<Vec<String>>,
    moufu_link_selected: State<u32>,
    moufu_preview: State<String>,
    moufu_remote_source: State<String>,
    ///Moufu connector; None in smoke/headless mode.
    moufu_publisher: Option<hirari_moufu_adapter::MoufuPublisher>,
    moufu_outbound_link_ids: std::sync::Mutex<std::collections::HashSet<String>>,
    moufu_last_revision: std::sync::Mutex<Option<u64>>,
    moufu_remote_versions: std::sync::Mutex<std::collections::HashMap<String, (u64, bool)>>,
    ///Outbound link gating the cadenced snapshot publication. Pending video load; set by the LOAD VIDEO dialog, drained by the poll via
    ///`core.load_video`.
    pending_video_load: DialogSlot,
    ///Path picked via LOAD VIDEO (or a dropped video file), kept regardless of whether the preview decoder accepted it: clip placement needs only the file plus a container-probed duration, and platforms without a decoder (Linux) fail the preview load while placement
    ///still works. Set by the dialog drain in `poll_engine` and the video drop route; consumed by the VIDEO card's PLACE AT PLAYHEAD
    ///button. (Round-15 P3-14 deviation: no existing state retained the picked path — the core service tracks only successful preview
    ///decodes.)
    video_asset: State<Option<String>>,
    moufu_has_outbound: std::sync::atomic::AtomicBool,
    ticker_started: std::sync::atomic::AtomicBool,
    ///Moufu card toggle.
    show_moufu: State<bool>,
    show_insights: State<bool>,
    workspace_layout_name: State<String>,
    audio_track_version_name: State<String>,
    ///Selected tempo-event index in the engine's tempo map.
    tempo_event_selected: State<u32>,
    ///Ramp mode for the next ADD EVT: true = linear ramp, false = step.
    tempo_event_ramp: State<bool>,
    ///Quantize strength cycler: 100/75/50/25% toward the grid; the engine applies the fraction so repeated presses walk notes in
    ///iteratively.
    quantize_strength: State<u32>,
    ///Groove templates mirrored from `grooves_json()` each refresh.
    groove_templates: State<Vec<hirari_core_bridge::project_contracts::GrooveMapContract>>,
    ///Selected groove template id (0 = none).
    groove_selected: State<u32>,
    ///Tempo-graph drag: the original event beat plus its bpm; the drag edits through the engine (upsert/remove), the paint mirrors the
    ///engine's own tempo list.
    tempo_drag: Option<(f64, f64)>,
    tempo_graph_click: Option<(f64, std::time::Instant)>,
    tempo_graph_bounds: Option<(f32, f32, f32, f32)>,
    ///Tap-tempo samples, newest last, capped at five.
    tempo_taps: std::rc::Rc<std::cell::RefCell<std::collections::VecDeque<std::time::Instant>>>,
    ///Loudness snapshots polled from the engine (mastering readouts).
    integrated_lufs: State<f32>,
    true_peak_l: State<f32>,
    true_peak_r: State<f32>,
    ///Selected clip as `(track_id, clip_id)`, mirroring the dock selection the later drag/trim slice will mutate through.
    selected_clip: State<Option<(u32, i32)>>,
    ///Additional clips in a multi-selection (Shift-click / Shift-drag marquee). `selected_clip` stays the primary clip; the effective
    ///selection is the union of the two.
    selected_clips: State<Vec<(u32, i32)>>,
    ///Arrange-clip clipboard snapshot (Ctrl+C/Ctrl+V in the arrangement).
    arrange_clip_clipboard: State<Option<ArrangeClipClipboard>>,
    ///Copied channel-strip settings ("Copy Strip Settings" in the track header menu / mixer strip), pasted by the sibling menu items.
    strip_settings_clipboard: State<Option<StripSettingsClipboard>>,
    selected_midi_onsets: Cell<Option<(u64, u64)>>,
    ///Decoded peak vectors per clip, keyed by `(track_id, clip_id)`. Filled asynchronously; see `poll_waveforms`.
    clip_peaks: State<HashMap<(u32, i32), Arc<[f32]>>>,
    ///Piano roll track (0 = unset; defaults to the first track with notes) and its parsed notes.
    piano_track: State<u32>,
    ///MIDI-page Sampler panel toggle, status line, envelope preset and filter mirrors (mode OFF=0/LP=1/HP=2/BP=3, normalized cutoff and
    ///resonance; the Core sampler state is authoritative).
    show_sampler: State<bool>,
    sampler_status: State<String>,
    sampler_env_preset: State<u32>,
    sampler_filter_mode: State<u32>,
    sampler_cutoff: State<f32>,
    sampler_resonance: State<f32>,
    sampler_start: State<f32>,
    sampler_end: State<f32>,
    sampler_reverse: State<bool>,
    sampler_round_robin: State<bool>,
    sampler_velocity: State<f32>,
    sampler_velocity_split: State<bool>,
    sampler_key_split: State<bool>,
    sampler_gain: State<f32>,
    sampler_tune: State<f32>,
    ///MIDI-page Arpeggiator panel toggle, status line and pattern settings.
    show_arpeggiator: State<bool>,
    arpeggiator_status: State<String>,
    arp_rate_index: State<u32>,
    arp_pattern_index: State<u32>,
    arp_gate_percent: State<u32>,
    ///MIDI-page Chord Pads panel toggle and status line.
    show_chord_pads: State<bool>,
    chord_pad_status: State<String>,
    chord_pad_voicing: State<u32>,
    ///MIDI-page MIDI modifiers panel toggle and status line.
    show_midi_modifiers: State<bool>,
    midi_modifier_status: State<String>,
    ///Spatial audio speaker layout cycler (stereo / quad / 5.1 / 7.1 / 7.1.4).
    spatial_layout: State<String>,
    ///Spatial card status line (position moves, HRTF install/clear).
    spatial_status: State<String>,
    ///Add-track footer kind cycler index: 0=Audio, 1=MIDI, 2=Instrument, 3=Vocal, 4=Bus, 5=Aux.
    add_track_kind: State<u32>,
    piano_notes: State<Vec<PianoNote>>,
    ///Piano-note clipboard (Ctrl+C/X/V in the roll): clones with beats relative to the copied selection's minimum start.
    piano_notes_clipboard: State<Vec<PianoNote>>,
    ///Earliest start beat of the last copied note selection, used by paste at original position.
    piano_notes_clipboard_origin: State<f32>,
    ///Drum mode: the roll shows GM drum lanes instead of pitch rows.
    drum_mode: State<bool>,
    ///Notation input voice (batch 459): voice 0..=3 stamped on notes added from the score. The piano roll always adds voice 1.
    notation_input_voice: State<u8>,
    ///Chord-insert settings (piano roll chord controls).
    chord_root: State<u32>,
    chord_quality: State<u32>,
    chord_length: State<f32>,
    chord_inversion: State<u32>,
    progression_preset: State<u32>,
    ///Arpeggio placement pattern (0=Up, 1=Down, 2=UpDown, 3=Random).
    arp_pattern: State<u32>,
    ///Arpeggio placement step count (4/8/12/16).
    arp_steps: State<u32>,
    ///Arpeggio placement octave span (1..=4).
    arp_octaves: State<u32>,
    ///Articulation-map id being edited (1..255).
    map_articulation_id: State<u32>,
    ///Plugin type the ADD button installs (built-in chain 0..=11).
    add_plugin_type: State<u32>,
    ///Plugin whose parameters are shown (index into the chain).
    selected_plugin: State<u32>,
    ///Native parent window handle for ARA/VST3 editor attach, resolved from AmeUI's registered window (0 = unavailable).
    ara_editor_parent: State<u64>,
    ///Whether the parent handle was already published to a sandbox plug-in slot this session (auto-publish on poll).
    ara_editor_parent_published: bool,
    ///Last window content scale published to a sandbox plug-in slot this session (0 = none yet); the poll republishes only on change,
    ///mirroring the parent-handle once-per-session gate.
    ara_editor_content_scale_published: f32,
    ///Latest primary-window content scale delivered by AmeUI (#128: the ScaleFactorChanged event + on_scale_factor_changed hook; 0 = not
    ///delivered yet — the poll seeds it once from the native window, after which the hook is authoritative and the window is no longer
    ///polled per tick).
    editor_content_scale: f64,
    window_manager: std::cell::RefCell<Option<ame_ui::app::WindowManager>>,
    ///Parameter page for the last explicitly paged track and insert.
    plugin_parameter_page: State<Option<(u32, u32, usize)>>,
    plugin_parameter_query: State<String>,
    ///Selected note index into `piano_notes` (for delete).
    selected_note: State<Option<usize>>,
    ///Additional notes in a multi-selection (Shift-click toggles, Shift-drag marquee adds). `selected_note` stays the primary note; the
    ///effective selection is the union of the two.
    selected_notes: State<Vec<usize>>,
    ///VariAudio segments of the selected audio clip, mirrored from the engine each refresh: `(start_seconds, end_seconds,
    ///detected_pitch_cents, pitch_offset_cents)`.
    variaudio_segments: State<Vec<(f64, f64, f64, f64)>>,
    ///VariAudio segment cycler position into `variaudio_segments`.
    variaudio_cursor: State<usize>,
    ///VariAudio ops apply to every segment while on; otherwise only the cycler segment.
    variaudio_all: State<bool>,
    ///Anchors of the cycler segment, mirrored each refresh: `(position_seconds, pitch_cents, formant_cents)`.
    variaudio_anchors: State<Vec<(f64, f64, f64)>>,
    ///Anchor cycler position into `variaudio_anchors`.
    variaudio_anchor_cursor: State<usize>,
    ///VariAudio pitch-target value (MIDI note number) for SET TGT.
    variaudio_target_pitch: State<f32>,
    ///VariAudio formant-target value (cents) for SET FTGT.
    variaudio_formant_target: State<f32>,
    status: State<String>,
    waveform_image: Option<CanvasTexture>,
    ///Persistent waveform upload texture (#105): created once at the plot size, rewritten in place each frame, and re-registered / updated
    ///by borrow so a failed upload keeps both the texture and the registered image for the next draw.
    waveform_texture: Option<wgpu::Texture>,
    spectrum_image: Option<CanvasTexture>,
    spectrum_texture: Option<wgpu::Texture>,
    ///Spectrum analyser toggle (FFT-derived, drawn on its own canvas).
    show_spectrum: State<bool>,
    ///MusicXML export pending path; the poll writes it via the engine and refreshes the status.
    pending_musicxml: DialogSlot,
    ///OpenUtau vocal score orchestration (P13). Source and render are picked independently because the engine's import flow requires both
    ///the score and the rendered stem; importing runs through the poll.
    openutau_caption: State<String>,
    openutau_source: DialogSlot,
    openutau_render: DialogSlot,
    pending_openutau: Rc<RefCell<Option<(std::path::PathBuf, std::path::PathBuf)>>>,
    ///Resolved score/render picks drained from the dialog handles by the poll; launch/import/tuning read these.
    openutau_source_path: State<Option<std::path::PathBuf>>,
    openutau_render_path: State<Option<std::path::PathBuf>>,
    ///Send matrix panel (aux sends / audio routing parity): source/bus selectors, gain, pre/post, enable.
    show_sends: State<bool>,
    send_source: State<u32>,
    send_dest: State<u32>,
    send_gain: State<f32>,
    send_pre: State<bool>,
    send_enabled: State<bool>,
    ///Sidechain key-source track index (into the full track list).
    sidechain_source: State<u32>,
    ///Sidechain destination track index (hosts the keyed plugin).
    sidechain_dest: State<u32>,
    ///Sidechain plugin slot index on the destination track.
    sidechain_plugin: State<u32>,
    ///Sidechain tap point: 0=PreFX, 1=PostFX, 2=PostFader.
    sidechain_tap: State<u32>,
    ///Video monitor (Z_VideoMonitor parity): raw RGBA frames from the engine, uploaded to a persistent canvas texture on the draw path (not
    ///on the poll), revision-tracked like the waveform upload.
    video_image: Option<CanvasTexture>,
    video_texture: Option<wgpu::Texture>,
    video_frame: Option<Vec<u8>>,
    video_size: Option<(u32, u32)>,
    video_revision: std::sync::Mutex<u64>,
    ///Last canvas draw error surfaced per canvas id (`Canvas {id} error: …`), so a repeating texture failure is surfaced once per distinct
    ///error per canvas until a successful upload of THAT canvas clears only its entry (see `on_canvas_draw_error`). Per-canvas (round-11
    ///B1): a shared single slot let a spectrum success clear a video error's dedupe, re-surfacing the video failure every cycle.
    canvas_draw_errors: HashMap<String, String>,
    show_video: State<bool>,
    ///Last drawn arrange layout, used to map pointer x back to a beat.
    arrange_geometry: ArrangeCanvasGeometry,
    ///Active mixer gesture keeps a stable engine target throughout drags.
    mixer_gesture: Option<crate::ameui::shell::mixer_pointer::MixerGesture>,
    ///Gain-link partners captured on fader press ((track id, press drag value) per linked track); empty outside a linked drag. A plain
    ///field, not on the `Copy` gesture enum: toggling links mid-drag must not change the running gesture's reach.
    mixer_active_linked: Vec<(u32, f32)>,
    ///EQ dock: the grabbed band/filter handle and the canvas frame the pointer gestures hit-test against (painted each frame).
    eq_dock_drag: Option<crate::ameui::shell::draw_eq::EqDockDrag>,
    eq_dock_bounds: Option<(f32, f32, f32, f32)>,
    ///Last EQ dock press (target + instant) for double-click detection.
    eq_dock_click: Option<(
        crate::ameui::shell::draw_eq::EqDockTarget,
        std::time::Instant,
    )>,
    ///Mixer-strip EQ thumbnail drag: the strip's mini curve is itself a direct-manipulation surface (nearest node wins; x sets frequency, y
    ///sets gain), separate state from the big dock drag.
    strip_eq_drag: Option<crate::ameui::shell::draw_eq::EqDockDrag>,
    strip_eq_click: Option<(
        crate::ameui::shell::draw_eq::EqDockTarget,
        std::time::Instant,
    )>,
    ///Warp tool drag state: working marker list plus the owned index.
    warp_working: Option<crate::ameui::shell::warp_pointer::WarpDrag>,
    ///The live arranger-lane gesture (create / move / resize); None when idle. Committed through `upsert_arranger_section` on release.
    arranger_lane_drag: Option<ArrangerLaneDrag>,
    mixer_canvas_height: f32,
    mixer_canvas_scale_x: f32,
    ///Effective mixer scale percent (fit x user strip width) the last `scrollable_mixer_view` build computed for this app; `0` until the
    ///mixer view first builds. A plain `Cell` (not a `State`): it is written during view build and read by the paint as a cap, with no
    ///reactivity of its own.
    mixer_effective_scale_percent: Cell<u32>,
    piano_geometry: PianoRollGeometry,
    piano_edit: Option<PianoEdit>,
    ///Velocity lane drag: (last pointer y, last lane x). Values get written to the mirrored note list live; one `replace_notes` commit on
    ///release.
    piano_velocity_drag: Option<(f64, f64)>,
    ///Live Shift-drag marquee on the piano roll: (down_x, down_y, current_x, current_y) in canvas-local pixels.
    piano_marquee: Option<(f64, f64, f64, f64)>,
    ///Live Shift-drag marquee on the notation canvas, same shape (batch 448; shares the piano mirrors, not the piano slot).
    notation_marquee: Option<(f64, f64, f64, f64)>,
    ///Live Shift-drag marquee on the arrange canvas, same shape.
    arrange_marquee: Option<(f64, f64, f64, f64)>,
    ///The roll canvas height the last paint used (pointer events are canvas-local; the lane membership test needs the painted height).
    piano_canvas_height: f32,
    auto_edit: Option<AutoEdit>,
    seeking: bool,
    panning: bool,
    ///Latched once a ruler press crosses the click threshold: the release must never seek after a pan (drag-out-and-back), and the crossing
    ///move pans the full travel from the press point.
    panning_crossed: bool,
    pan_last_x: f64,
    down_x: f64,
    down_y: f64,
    down_clip: Option<(u32, i32)>,
    down_mode: LaneDrag,
    ///Owner of the live arrange-canvas gesture (round-28 P3-5): `None` when no pointer owns one, `Some(Some(id))` for the tracked
    ///touch/stylus `pointer_id` that armed it, and `Some(None)` for a legacy mouse arm (`pointer_id: None` is always treated as the owner,
    ///single-pointer path). Claimed on the Down that enters the arrange handler; released by the owner's Up/Cancelled, or when no gesture
    ///state remains armed (instantaneous tool clicks, Escape-cancel). Other canvases are out of scope for this guard.
    arrange_active_pointer_id: Option<Option<u64>>,
    ///Clip being dragged, with its original start and snapped delta for the live preview; committed to the engine on release.
    move_clip: Option<(u32, i32)>,
    ///Ctrl/Cmd held at drag start: release duplicates instead of moving.
    move_copy: bool,
    move_start_beat: f32,
    move_midi_onsets: Option<(u64, u64)>,
    move_destination: Option<u32>,
    move_audio_across_tracks: bool,
    move_delta_beats: f32,
    ///Clip being trimmed, its edge, and the snapped beat delta for the live preview; committed on release like the move.
    trim_clip: Option<(u32, i32)>,
    trim_edge: TrimEdge,
    trim_delta_beats: f32,
    ///Alt-drag slip: the source media shifts inside a fixed timeline footprint. Preview shifts the waveform only; the engine call and undo
    ///entry land on release like the move/trim committers.
    slip_clip: Option<(u32, i32)>,
    slip_down_x: f64,
    slip_delta_beats: f32,
    ///Clip, edge, original fade pair, press x and clip width in pixels.
    clip_fade_drag: Option<(u32, i32, ClipFadeEdge, (f32, f32), f64, f32)>,
    clip_fade_preview: Option<(u32, i32, f32, f32)>,
    ///Clip, original gain, press y and the gain line's vertical range.
    clip_gain_drag: Option<(u32, i32, f32, f64, f32)>,
    clip_gain_preview: Option<(u32, i32, f32)>,
    ///In-flight decodes: request id -> (track, region, audio revision).
    waveform_requests: HashMap<u64, (u32, u32, u64)>,
    failed_waveforms: HashSet<(u32, u32, u64)>,
    waveform_sources: HashMap<(u32, i32), u64>,
    ///Last opened/saved project path, for save-without-dialog.
    project_path: Rc<RefCell<Option<String>>>,
    untitled_project_name: State<&'static str>,
    ///Paths chosen in async native dialogs, delivered to the UI thread by the poll (the engine is not `Send`, so dialogs never touch it).
    pending_open: DialogSlot,
    pending_save: DialogSlot,
    save_dialog_open: State<bool>,
    ///Score-PNG export dialog slot + open flag (batch 429): a dedicated channel so PNG picks never collide with project save/open sessions.
    pending_score_export: DialogSlot,
    score_export_dialog_open: State<bool>,
    ///Format chosen for the pending score-export dialog (batch 540): false = PNG, true = PDF. Written by the header buttons before the
    ///dialog opens and consumed by the poll drain.
    score_export_pdf: State<bool>,
    ///All-pages variant of the PDF export (batch 542): only consulted when `score_export_pdf` is set.
    score_export_all_pages: State<bool>,
    ///Vector variant of the PDF export (batch 544): geometry paths + image strips decoded from the vello encoding; only consulted when
    ///`score_export_pdf` is set.
    score_export_vector: State<bool>,
    ///Center-stem separation input dialog (batch 556): a WAV pick slot + open flag, drained in poll_project_dialogs.
    pending_center_stem: DialogSlot,
    center_stem_dialog_open: State<bool>,
    recovery_results: std::sync::mpsc::Receiver<RecordingRecoveryResult>,
    recovery_sender: std::sync::mpsc::Sender<RecordingRecoveryResult>,
    recovery_import: RefCell<Option<PendingRecordingRecovery>>,
    recovery_candidates: State<Vec<std::path::PathBuf>>,
    recovery_target: State<Option<u32>>,
    recovery_source: State<Option<usize>>,
    recovery_busy: State<bool>,
    recovery_initial_scan: Cell<bool>,
    recovery_caption: State<String>,
    ///In-flight preset dialogs in launch order: `(save, track_id, plugin_index, handle)` each; the poll pairs every outcome with the intent
    ///captured at its own launch.
    pending_preset: PendingPreset,
    ///Chosen library folder; the poll queues a worker-thread scan.
    pending_library: DialogSlot,
    ///Ranged-marker export folder; a pick-folder dialog drops its path here and the poll renders one WAV per ranged marker.
    pending_marker_export: DialogSlot,
    marker_export_dialog_open: State<bool>,
    ///Template snapshot destination; the Save-as-Template save dialog drops its path here and the poll writes an independent snapshot of
    ///the live project without changing the current project path.
    pending_template: DialogSlot,
    ///MIDI export path; a .mid save dialog drops its path here and the poll executes the engine export.
    pending_midi: DialogSlot,
    ///MIDI import path; a .mid/.midi pick-file dialog drops its path here and the poll runs the engine import.
    pending_midi_import: DialogSlot,
    ///MIDI monitor CSV destination; the save dialog drops its path here and the poll writes the captured monitor log.
    pending_midi_monitor_export: DialogSlot,
    ///MusicXML import path; a .musicxml/.xml/.mxl pick-file dialog drops its path here and the poll runs the engine import.
    pending_musicxml_import: DialogSlot,
    ///REAPER migration import path; a .rpp pick-file dialog drops its path here and the poll runs the core import + report overlay.
    pending_daw_import: DialogSlot,
    ///JSON report of the latest migration import shown in the completion overlay (empty when no report is open).
    migration_report: State<String>,
    ///Archive destination folder; a folder-pick dialog drops its path here and the poll runs the engine project archive into it.
    pending_archive: DialogSlot,
    audio_export_request: RefCell<Option<AudioExportRequest>>,
    render_in_place: RefCell<Option<shell::render_in_place::RenderInPlaceJob>>,
    freeze_track_name: State<Option<String>>,
    freeze_progress: State<u8>,
    freeze_cancelling: State<bool>,
    project_load_request: State<Option<(std::path::PathBuf, bool)>>,
    ///Async project save in flight (batch 490): the core save worker owns the thread; this records what completion must do on harvest
    ///(manual saves stamp path/clean/transition, autosaves only log).
    save_request: State<Option<crate::ameui::shell::close_guard::SaveRequest>>,
    ///Async project archive in flight (batch 491).
    archive_request: State<Option<crate::ameui::shell::close_guard::ArchiveRequest>>,
    ///Async MusicXML/MIDI file export in flight (batch 492).
    pending_export: State<Option<crate::ameui::shell::close_guard::PendingExport>>,
    ///Async MIDI/MusicXML import in flight (batch 493): the kind label ("MIDI"/"MusicXML") for the harvest report.
    note_import_request: State<Option<&'static str>>,
    project_load_progress: State<(u32, u32)>,
    project_load_cancelling: State<bool>,
    ///Backup generations of the open project, mirrored from the engine each refresh: (generation, bytes, modified_unix_seconds).
    backup_generations: State<Vec<(u32, u64, u64)>>,
    backup_restore_request: State<Option<(std::path::PathBuf, u32)>>,
    backup_restore_cancelling: State<bool>,
    backup_restore_progress: State<(u32, u32)>,
    audio_export_dialog_result: DialogSlot,
    audio_export_destination: State<Option<std::path::PathBuf>>,
    ///Scratch WAV of an in-flight single (non-queue) FLAC/AIFF/MP3/ AAC export: the bounce renders here, then the settle encodes it to
    ///`audio_export_destination`. Cleared at every settle.
    audio_export_scratch: State<Option<std::path::PathBuf>>,
    audio_export_active: State<bool>,
    audio_export_cancelling: State<bool>,
    ///In-flight single-WAV loudness settle (batch 439): (generation, result receiver). The settle (decode + measure
    ///+ remeasure + rewrite) runs on a worker thread instead of
    ///freezing the poll; completion is honoured only while its generation is current, and `audio_export_busy` stays true while the slot is
    ///occupied.
    single_loudness_settle: Rc<
        RefCell<
            Option<(
                u64,
                std::sync::mpsc::Receiver<
                    Result<hirari_core_bridge::export::LoudnessNormalizeOutcome, (bool, String)>,
                >,
            )>,
        >,
    >,
    single_loudness_generation: Cell<u64>,
    library_assets: State<Vec<LibraryAsset>>,
    library_query: State<String>,
    ///Last arrange canvas bounds, to map a file drop to lane/beat.
    arrange_bounds: (f32, f32, f32, f32),
    arrange_canvas_scrolls: bool,
    arrange_overview_width: f32,
    arrange_overview_grab: Option<f32>,
    ///Last drawn inputs for the dirty-canvas check (see `canvas_scene_dirty`). Bumped on layout refreshes and piano edits.
    dirty_playhead: Cell<f64>,
    dirty_zoom: Cell<f32>,
    dirty_scroll: Cell<f32>,
    dirty_selected: Cell<Option<(u32, i32)>>,
    dirty_piano: Cell<(u32, u64)>,
    // Rc-shared (batch 435): toolbar/spotlight closures clone this
    // cell to bump it; a plain Cell clone copied the value, so those
    // bumps never reached the app (latent lost-update).
    dirty_layout: Rc<Cell<u64>>,
    dirty_layout_seen: Cell<u64>,
    ///Seen-state cells for the extended poll snapshot (round 9 A3): drum mode, note selection (primary + len/first/last), cycle range,
    ///multi-selection (len + first clip id) and the arrange move/slip drag previews (`(clip, delta_beats * 1000)` rounded, delta zeroed
    ///while no drag is active).
    dirty_drum_mode: Cell<bool>,
    dirty_note_selection: Cell<(Option<usize>, usize, Option<usize>, Option<usize>)>,
    dirty_cycle: Cell<(f32, f32)>,
    dirty_selected_clips: Cell<(usize, Option<i32>)>,
    dirty_move_drag: Cell<(Option<(u32, i32)>, i32)>,
    dirty_slip_drag: Cell<(Option<(u32, i32)>, i32)>,
    ///Scene revisions for `canvas_scene_revision` (#111), bumped by the poll-time snapshot comparison (see
    ///`refresh_canvas_scene_revisions`).
    arrange_scene_revision: Cell<u64>,
    piano_scene_revision: Cell<u64>,
    ///Layout revision of the last published arrange state; an empty parse at this same revision keeps the last good tracks.
    arrange_layout_revision: Cell<u64>,
    ///In-flight dropped-file audio import: (ticket, path, track).
    pending_import: Option<(u64, String, u32)>,
    ///Library import ticket slot (dialog/async path shares the poll).
    library_ticket: std::sync::Arc<std::sync::Mutex<Option<(u64, String, u32)>>>,
    ///MIDI LEARN: true once `core.start_midi_input()` has succeeded; false after we deliberately stopped input or the device was
    ///unavailable.
    midi_input_started: bool,
    ///Per-source running-status byte for the CoreMIDI decoder.
    midi_running_status: HashMap<i32, Option<u8>>,
    ///Last ~30 s of Note On/Off events on the MIDI input, used by the "Insert buffered MIDI" path.
    midi_retrospective: Rc<std::cell::RefCell<VecDeque<midi_learn::BufferedMidiEvent>>>,
    ///Track id to run a retrospective insert for, requested by the MIDI LEARN card; the poll performs the insert so it can borrow `self`.
    midi_insert_pending: Rc<std::cell::RefCell<Option<u32>>>,
    tick: u64,
    ///Next wall-clock instant the poll should write the session autosave.
    autosave_due: Cell<std::time::Instant>,
    ///Persisted timed-autosave interval in seconds (0 = off), mirrored from `ui_shared::preferences` at startup like `focus_mode` /
    ///`mixer_show_hidden` and moved only by the settings card after a successful persist-first store (round-15 P3-12). The poll reads this
    ///mirror instead of touching the settings file per tick.
    autosave_interval_secs: State<u64>,
    ///Persisted undo history depth (entries), mirrored from `ui_shared::preferences` at startup and moved only by the settings card after a
    ///successful persist-first store plus live engine apply (round-15 P3-12). The engine also reads the same key at creation, so the mirror
    ///and a fresh engine agree.
    undo_max_depth: State<usize>,
    ///Path surfaced once when a previous session's autosave was preserved.
    recovery_notice: Option<std::path::PathBuf>,
    ///Newest crash report from previous sessions, surfaced once at startup.
    crash_notice: Option<std::path::PathBuf>,
    recovery_seen: Cell<bool>,
    ///A recovered copy has no explicit save baseline.
    dirty_baseline: Cell<Option<u64>>,
    project_transition: RefCell<Option<ProjectTransition>>,
    close_confirm: State<bool>,
    ///Keyboard shortcut cheatsheet overlay (`help.shortcuts`, Ctrl/Cmd+/).
    show_shortcut_help: State<bool>,
    ///Undo History overlay visibility (Edit menu / Ctrl+Alt+H).
    show_undo_history_overlay: State<bool>,
    ///Follow the playhead by scrolling the arrangement while playing.
    arrange_auto_scroll: State<bool>,
    ///Hovered arrange clip (track id, clip id; (0,0) none) and hovered lane header track id (0 none).
    arrange_hover_clip: State<(u32, i32)>,
    arrange_hover_track: State<u32>,
    ///Hovered arrange marker chip id (0 none).
    arrange_hover_marker: State<u32>,
    ///Hovered automation point on the active lane: (track id, point index + 1; (0,0) none).
    arrange_hover_auto: State<(u32, u32)>,
    ///Hovered tempo graph event index (-1 none).
    tempo_hover_event: State<i32>,
    ///Hovered notation note global index (None when none).
    notation_hover_note: State<Option<usize>>,
    ///Hovered clip handle: (track id, clip id, kind; 1 fade in, 2 fade out, 3 gain; (0,0,0) none).
    arrange_hover_handle: State<(u32, i32, u8)>,
    ///Hovered controller-lane (CC / pitch-bend) event index (None when none).
    piano_hover_controller: State<Option<usize>>,
    ///Hovered arranger section id (0 none).
    arrange_hover_section: State<u32>,
    ///Hovered mixer strip: track id, 0 none, `MIXER_HOVER_MASTER` master.
    mixer_hover_track: State<u32>,
    ///Hovered piano-roll note index (None when none).
    piano_hover_note: State<Option<usize>>,
    ///Entrance fade for the app's frosted modal overlays (0..1).
    modal_fade: State<f32>,
    modal_open_prev: State<bool>,
    ///Track rename overlay: target track id (0 = closed) and draft name.
    track_rename_target: State<u32>,
    track_rename_text: State<String>,
    ///Marker rename overlay: target marker id (0 = closed) and draft label.
    marker_rename_target: State<u32>,
    marker_rename_text: State<String>,
    ///Clip rename overlay: target (track id, clip id; clip id 0 = closed) and draft name.
    clip_rename_track: State<u32>,
    clip_rename_clip: State<i32>,
    clip_rename_text: State<String>,
    ///Go to Position modal: bar.beat.tick text field visibility and draft.
    goto_position_open: State<bool>,
    goto_position_text: State<String>,
    ///About modal visibility (`help.about`), separate from `close_confirm`.
    about_open: State<bool>,
}
