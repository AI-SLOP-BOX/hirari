//! The shared-memory mailbox between the engine process and the plugin worker.
//!
//! Both sides map the same `MAP_SHARED` object, so exactly one definition may
//! describe it: this module. The worker addresses its fields directly and the
//! host publishes requests into them, while C++ keeps only the numeric bounds
//! it validates before crossing into Rust.

use core::sync::atomic::{AtomicU32, AtomicU64, AtomicU8, Ordering};

pub const MAX_FRAMES: usize = 8192;
pub const MAX_CHANNELS: usize = 2;
pub const MAX_MIDI_EVENTS: usize = 1024;
pub const MAX_PARAMETER_CHANGES: usize = 4096;
pub const MAX_MIDI_PAYLOAD_BYTES: usize = 256;
pub const MAX_STATE_BYTES: usize = crate::MAX_STATE_BYTES;
/// Fixed widths for the parameter-discovery probe payload.
pub const PARAMETER_NAME_BYTES: usize = 64;
pub const PARAMETER_UNIT_BYTES: usize = 32;

/// One discovered plugin parameter, filled by a format adapter's
/// enumeration entry points and serialized by the `--params` probe.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PluginParameterInfo {
    pub id: u32,
    /// bit 0: automatable; bit 1: read-only.
    pub flags: u32,
    pub min_value: f64,
    pub max_value: f64,
    pub default_value: f64,
    pub name: [u8; PARAMETER_NAME_BYTES],
    pub unit: [u8; PARAMETER_UNIT_BYTES],
}

impl Default for PluginParameterInfo {
    fn default() -> Self {
        Self {
            id: 0,
            flags: 0,
            min_value: 0.0,
            max_value: 0.0,
            default_value: 0.0,
            name: [0; PARAMETER_NAME_BYTES],
            unit: [0; PARAMETER_UNIT_BYTES],
        }
    }
}
/// Bounded ring for completed SysEx/MIDI 2.0 messages that cannot fit in the
/// legacy 256-byte event slot.
pub const EXTENDED_RING_BYTES: usize = crate::RING_STORAGE_BYTES;
pub const AUDIO_BLOCK_PROTOCOL_VERSION: u32 = 15;
/// Extra stereo output buses carried beside the main `output` block
/// (protocol v15): plugin output buses 1..=4 map to planes 0..4 in
/// order. Only stereo-configured buses are copied; a non-stereo bus
/// leaves its plane zero-filled so no stale audio can leak.
pub const MAX_AUX_OUTPUT_BUSES: usize = 4;

/// Frames in one host-published ARA audio window (see
/// [`SharedAudioBlock::publish_ara_audio_window`]).
pub const MAX_ARA_AUDIO_FRAMES: usize = MAX_FRAMES;
/// Note segments harvested from the plug-in's analysis into one
/// staging snapshot (protocol v10).
pub const MAX_ARA_NOTE_SEGMENTS: usize = 64;
/// Bound for one ARA document archive snapshot (protocol v11): the
/// host publishes these bytes before spawn for restore and copies
/// them back after a store, so plug-in session state survives a
/// worker restart.
pub const MAX_ARA_ARCHIVE_BYTES: usize = 4 * 1024 * 1024;
/// Width of the published document-archive ID field.
pub const ARA_ARCHIVE_ID_BYTES: usize = 64;

/// One harvested note segment in source-sample coordinates. Mirrored
/// byte-for-byte by the VST3 adapter's layout header.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AraNoteSegmentStaging {
    pub start_sample: u64,
    pub end_sample: u64,
    pub pitch: f32,
    pub gain_db: f32,
    pub formant: f32,
    pub reserved: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct WireMidiEvent {
    pub sample_offset: u64,
    pub size: u32,
    pub data: [u8; MAX_MIDI_PAYLOAD_BYTES],
    pub articulation_id: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct WireParameterChange {
    pub parameter_id: u32,
    pub sample_offset: u32,
    pub value: f64,
}

#[repr(C, align(64))]
pub struct ExtendedRingStorage {
    pub bytes: [u8; EXTENDED_RING_BYTES],
}

#[repr(C, align(64))]
pub struct StereoBlock {
    pub samples: [[f32; MAX_FRAMES]; MAX_CHANNELS],
}

#[repr(C)]
pub struct SharedAudioBlock {
    pub protocol_version: AtomicU32,
    pub request_sequence: AtomicU64,
    pub completed_sequence: AtomicU64,
    pub heartbeat: AtomicU64,
    pub frames: AtomicU32,
    pub channels: AtomicU32,
    pub active_sample_rate: AtomicU32,
    pub active_channels: AtomicU32,
    pub midi_events: AtomicU32,
    pub parameter_changes: AtomicU32,
    pub output_midi_events: AtomicU32,
    pub output_midi_dropped: AtomicU32,
    pub mailbox_overruns: AtomicU32,
    pub input_midi_truncations: AtomicU32,
    pub process_errors: AtomicU32,
    pub midi_instrument: AtomicU8,
    pub state_request_sequence: AtomicU64,
    pub state_completed_sequence: AtomicU64,
    pub state_project_generation: AtomicU64,
    pub state_plugin_generation: AtomicU64,
    pub state_audio_generation: AtomicU64,
    pub state_generation: AtomicU64,
    pub state_size: AtomicU32,
    pub state_checksum: AtomicU64,
    pub state_version: AtomicU32,
    pub state_mode: AtomicU8,
    pub state_result: AtomicU8,
    pub state_error: AtomicU8,
    pub extended_midi: ExtendedRingStorage,
    pub input: StereoBlock,
    pub output: StereoBlock,
    pub midi: [WireMidiEvent; MAX_MIDI_EVENTS],
    pub parameter_change: [WireParameterChange; MAX_PARAMETER_CHANGES],
    pub output_midi: [WireMidiEvent; MAX_MIDI_EVENTS],
    pub state: [u8; MAX_STATE_BYTES],
    /// Processor latency in samples, as reported by the format adapter at
    /// load time. The host reads it once after READY and feeds it into PDC.
    pub plugin_latency_samples: AtomicU32,
    /// Sidechain input for the current block: stereo source audio published
    /// by the engine gate for this (track, plugin) link. Zero frames means
    /// no link; adapters feed it into their sidechain bus when present.
    pub sidechain_left: [f32; MAX_FRAMES],
    pub sidechain_right: [f32; MAX_FRAMES],
    pub sidechain_frames: AtomicU32,
    /// ARA host audio window (protocol v8): one host-published slice of
    /// the bound region's samples that the worker's ARA audio-access
    /// reader serves to the plug-in. `ara_audio_sequence` is bumped
    /// (Release) after each publish; `ara_audio_frames == 0` means no
    /// window is bound and reads fall back to the adapter default.
    /// The sample planes live in an `UnsafeCell` because the host
    /// publishes through a shared reference while the worker reads its
    /// current window inside `process`.
    pub ara_audio_sequence: AtomicU64,
    pub ara_audio_start_frame: AtomicU64,
    pub ara_audio_frames: AtomicU32,
    pub ara_audio_channels: AtomicU32,
    pub ara_audio_samples: core::cell::UnsafeCell<[[f32; MAX_FRAMES]; MAX_CHANNELS]>,
    /// Live ARA session request (protocol v9): the host describes the
    /// bound region's source here and the worker binds a document
    /// controller at load when `ara_session_enabled` is set. Binding
    /// happens once at load, so changes apply on the next restart;
    /// `ara_session_active` is published by the worker after load.
    pub ara_source_sample_count: AtomicU64,
    pub ara_source_sample_rate_bits: AtomicU64,
    pub ara_source_channels: AtomicU32,
    pub ara_session_enabled: AtomicU32,
    pub ara_session_active: AtomicU32,
    /// Harvested note segments (protocol v10): the worker copies the
    /// plug-in's analyzed notes here when `ara_harvest_requested` is
    /// set (or its model-change callbacks fire) during a process
    /// block, then publishes `ara_note_segment_count`.
    pub ara_note_segment_count: AtomicU32,
    pub ara_harvest_requested: AtomicU32,
    pub ara_note_segments: [AraNoteSegmentStaging; MAX_ARA_NOTE_SEGMENTS],
    /// ARA document archive (protocol v11): the host publishes the
    /// persisted archive before spawn and the worker restores it
    /// during bind; on request the worker stores a fresh archive
    /// here through the archiving callbacks. Request/completed
    /// sequences frame the store handshake; the size/id publish with
    /// Release ordering after the bytes land. Cells give both sides
    /// shared-reference access matching the audio-window pattern.
    pub ara_archive_request_sequence: AtomicU64,
    pub ara_archive_completed_sequence: AtomicU64,
    pub ara_archive_size: AtomicU32,
    pub ara_archive_id_len: AtomicU32,
    pub ara_archive_restore_ok: AtomicU32,
    pub ara_archive_store_ok: AtomicU32,
    pub ara_archive_id: core::cell::UnsafeCell<[u8; ARA_ARCHIVE_ID_BYTES]>,
    pub ara_archive_bytes: core::cell::UnsafeCell<[u8; MAX_ARA_ARCHIVE_BYTES]>,
    /// ARA editor-view lifecycle report (protocol v12), published by
    /// the worker after bind: the role object exists, a native VST3
    /// view object could be created in-sandbox, and the initial host
    /// selection was notified. Embedding the view into a host window
    /// remains host-side work; these flags prove the sandboxed path.
    pub ara_editor_view_available: AtomicU32,
    pub ara_editor_view_created: AtomicU32,
    pub ara_editor_selection_notified: AtomicU32,
    /// Native editor parent handle (protocol v13): the host publishes
    /// its window handle (X11 Window ID on Linux, NSView pointer on
    /// macOS) before spawn; the worker attaches a created native view
    /// to it during load and reports success in
    /// `ara_editor_view_attached`. Zero means no parent offered.
    pub ara_editor_parent_handle: AtomicU64,
    pub ara_editor_view_attached: AtomicU32,
    /// Editor resize handshake (protocol v14), appended after v13:
    /// the worker publishes the view's preferred size (`getSize()`
    /// after `createView`) here, records the plug-in's last
    /// `IPlugFrame::resizeView` request in the requested fields and
    /// raises `ara_editor_resize_requested` (dirty flag, stored
    /// last with Release ordering; the host applier clears it after
    /// applying the size). `ara_editor_content_scale_bits` is the
    /// host-published desired content scale (`f32` bits, 0 = unknown)
    /// that the worker forwards to `IPlugViewContentScaleSupport`
    /// views at attach time.
    pub ara_editor_preferred_width: AtomicU32,
    pub ara_editor_preferred_height: AtomicU32,
    pub ara_editor_requested_width: AtomicU32,
    pub ara_editor_requested_height: AtomicU32,
    pub ara_editor_resize_requested: AtomicU32,
    pub ara_editor_content_scale_bits: AtomicU32,
    /// Extra stereo output-bus planes (protocol v15), appended after
    /// v14: plane `i` holds plugin output bus `i + 1` for the block
    /// the worker just completed. The worker zero-fills every plane,
    /// copies only stereo-configured buses (two channels) up to the
    /// cap, and publishes `aux_output_buses` last with Release
    /// ordering; planes at or after the count are silence for this
    /// block, never stale audio. Routing these planes into aux tracks
    /// is host-side work in a later wave; this wave only transports
    /// and stages them.
    pub aux_outputs: [StereoBlock; MAX_AUX_OUTPUT_BUSES],
    pub aux_output_buses: AtomicU32,
}

impl SharedAudioBlock {
    /// Publishes one window of region audio for the worker's ARA
    /// audio-access reader. Mono publishes mirror plane 0 into plane 1
    /// so an adapter never reads uninitialized plane data. Returns the
    /// number of frames actually stored (clamped to the window bound).
    pub fn publish_ara_audio_window(
        &self,
        start_frame: u64,
        channels: u32,
        left: &[f32],
        right: &[f32],
    ) -> u32 {
        let channels = channels.clamp(1, MAX_CHANNELS as u32) as usize;
        let frames = if channels == 1 {
            left.len().min(MAX_ARA_AUDIO_FRAMES)
        } else {
            left.len().min(right.len()).min(MAX_ARA_AUDIO_FRAMES)
        };
        // SAFETY: The cell owns the window planes; the host is the sole
        // writer and publishes the metadata with Release ordering after
        // the samples land, so the worker's Acquire load of the frame
        // count observes a complete window.
        let planes = unsafe { &mut *self.ara_audio_samples.get() };
        for index in 0..frames {
            planes[0][index] = left[index];
            planes[1][index] = if channels == 1 {
                left[index]
            } else {
                right[index]
            };
        }
        self.ara_audio_channels
            .store(channels as u32, Ordering::Relaxed);
        self.ara_audio_frames
            .store(frames as u32, Ordering::Relaxed);
        self.ara_audio_start_frame
            .store(start_frame, Ordering::Relaxed);
        self.ara_audio_sequence.fetch_add(1, Ordering::Release);
        frames as u32
    }

    /// Describes the region source for the worker's live ARA session
    /// and enables or disables bind-at-load. Metadata lands first;
    /// the enabled flag publishes last with Release ordering.
    pub fn set_ara_session(
        &self,
        enabled: bool,
        sample_count: u64,
        sample_rate: f64,
        channels: u32,
    ) {
        self.ara_source_sample_count
            .store(sample_count, Ordering::Relaxed);
        self.ara_source_sample_rate_bits
            .store(sample_rate.to_bits(), Ordering::Relaxed);
        self.ara_source_channels.store(channels, Ordering::Relaxed);
        self.ara_session_enabled
            .store(u32::from(enabled), Ordering::Release);
    }

    /// Publishes one persisted ARA document archive for restore at
    /// the next bind. The size store publishes last (Release) after
    /// the bytes and ID land. Returns the byte count stored.
    pub fn publish_ara_archive(&self, id: &str, bytes: &[u8]) -> u32 {
        let count = bytes.len().min(MAX_ARA_ARCHIVE_BYTES);
        let id_bytes = id.as_bytes();
        let id_len = id_bytes.len().min(ARA_ARCHIVE_ID_BYTES - 1);
        // SAFETY: The cells own the staging arrays; the host is the
        // sole writer here and the worker reads them only after the
        // Release store of the size (or while exclusively owned
        // before spawn).
        let id_slot = unsafe { &mut *self.ara_archive_id.get() };
        id_slot.fill(0);
        id_slot[..id_len].copy_from_slice(&id_bytes[..id_len]);
        let archive = unsafe { &mut *self.ara_archive_bytes.get() };
        archive[..count].copy_from_slice(&bytes[..count]);
        if count < archive.len() {
            archive[count..].fill(0);
        }
        self.ara_archive_id_len
            .store(id_len as u32, Ordering::Relaxed);
        self.ara_archive_restore_ok.store(0, Ordering::Relaxed);
        self.ara_archive_store_ok.store(0, Ordering::Relaxed);
        self.ara_archive_size.store(count as u32, Ordering::Release);
        count as u32
    }

    /// Copies the staged archive ID and bytes. Returns
    /// `(id_len, bytes_copied)` bounded by the caller's buffers.
    pub fn copy_ara_archive(&self, out_id: &mut [u8], out_bytes: &mut [u8]) -> (u32, u32) {
        let size =
            (self.ara_archive_size.load(Ordering::Acquire) as usize).min(MAX_ARA_ARCHIVE_BYTES);
        let id_len = (self.ara_archive_id_len.load(Ordering::Acquire) as usize)
            .min(ARA_ARCHIVE_ID_BYTES - 1)
            .min(out_id.len());
        // SAFETY: Acquire load above pairs with the publisher's
        // Release store; the cells hold the staged bytes.
        let id_slot = unsafe { &*self.ara_archive_id.get() };
        out_id[..id_len].copy_from_slice(&id_slot[..id_len]);
        let copied = size.min(out_bytes.len());
        let archive = unsafe { &*self.ara_archive_bytes.get() };
        out_bytes[..copied].copy_from_slice(&archive[..copied]);
        (id_len as u32, copied as u32)
    }

    /// Number of extra output-bus planes the worker published for
    /// its last completed block (protocol v15), clamped to the cap.
    pub fn aux_output_bus_count(&self) -> u32 {
        self.aux_output_buses
            .load(Ordering::Acquire)
            .min(MAX_AUX_OUTPUT_BUSES as u32)
    }

    /// Copies the worker's extra output-bus planes into host staging
    /// (protocol v15). Planes beyond the published count are
    /// zero-filled so a bus that stopped being stereo (or a plugin
    /// with fewer buses) can never replay stale samples. Returns the
    /// published count actually staged.
    pub fn copy_aux_outputs_into(&self, staging: &mut [StereoBlock; MAX_AUX_OUTPUT_BUSES]) -> u32 {
        let count = self.aux_output_bus_count() as usize;
        for (index, plane) in staging.iter_mut().enumerate() {
            if index < count {
                plane
                    .samples
                    .copy_from_slice(&self.aux_outputs[index].samples);
            } else {
                for channel in plane.samples.iter_mut() {
                    channel.fill(0.0);
                }
            }
        }
        count as u32
    }

    /// Host-published editor content scale (protocol v14), sanitized:
    /// `0.0` when unset, non-finite, or non-positive.
    pub fn ara_editor_content_scale(&self) -> f32 {
        let scale = f32::from_bits(self.ara_editor_content_scale_bits.load(Ordering::Acquire));
        if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            0.0
        }
    }
}

// The host allocates exactly this many bytes for the mailbox, so a layout
// change here must be made together with the request/response framing.
const _: () = assert!(core::mem::size_of::<AraNoteSegmentStaging>() == 32);
const _: () = assert!(core::mem::align_of::<AraNoteSegmentStaging>() == 8);
const _: () = assert!(core::mem::offset_of!(AraNoteSegmentStaging, start_sample) == 0);
const _: () = assert!(core::mem::offset_of!(AraNoteSegmentStaging, end_sample) == 8);
const _: () = assert!(core::mem::offset_of!(AraNoteSegmentStaging, pitch) == 16);
const _: () = assert!(core::mem::offset_of!(AraNoteSegmentStaging, gain_db) == 20);
const _: () = assert!(core::mem::offset_of!(AraNoteSegmentStaging, formant) == 24);
const _: () = assert!(core::mem::offset_of!(AraNoteSegmentStaging, reserved) == 28);
const _: () = assert!(core::mem::size_of::<PluginParameterInfo>() == 128);
const _: () = assert!(core::mem::align_of::<PluginParameterInfo>() == 8);
const _: () = assert!(core::mem::offset_of!(PluginParameterInfo, id) == 0);
const _: () = assert!(core::mem::offset_of!(PluginParameterInfo, flags) == 4);
const _: () = assert!(core::mem::offset_of!(PluginParameterInfo, min_value) == 8);
const _: () = assert!(core::mem::offset_of!(PluginParameterInfo, max_value) == 16);
const _: () = assert!(core::mem::offset_of!(PluginParameterInfo, default_value) == 24);
const _: () = assert!(core::mem::offset_of!(PluginParameterInfo, name) == 32);
const _: () = assert!(core::mem::offset_of!(PluginParameterInfo, unit) == 96);
const _: () = assert!(core::mem::size_of::<WireMidiEvent>() == 272);
const _: () = assert!(core::mem::align_of::<WireMidiEvent>() == 8);
const _: () = assert!(core::mem::offset_of!(WireMidiEvent, sample_offset) == 0);
const _: () = assert!(core::mem::offset_of!(WireMidiEvent, size) == 8);
const _: () = assert!(core::mem::offset_of!(WireMidiEvent, data) == 12);
const _: () = assert!(core::mem::offset_of!(WireMidiEvent, articulation_id) == 268);
const _: () = assert!(core::mem::size_of::<WireParameterChange>() == 16);
const _: () = assert!(core::mem::align_of::<WireParameterChange>() == 8);
const _: () = assert!(core::mem::offset_of!(WireParameterChange, parameter_id) == 0);
const _: () = assert!(core::mem::offset_of!(WireParameterChange, sample_offset) == 4);
const _: () = assert!(core::mem::offset_of!(WireParameterChange, value) == 8);
const _: () = assert!(core::mem::size_of::<SharedAudioBlock>() == 13_732_544);
const _: () = assert!(core::mem::align_of::<SharedAudioBlock>() == 64);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, protocol_version) == 0);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, request_sequence) == 8);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, completed_sequence) == 16);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, heartbeat) == 24);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, frames) == 32);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, channels) == 36);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, active_sample_rate) == 40);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, active_channels) == 44);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, midi_events) == 48);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, parameter_changes) == 52);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, output_midi_events) == 56);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, output_midi_dropped) == 60);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, mailbox_overruns) == 64);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, input_midi_truncations) == 68);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, process_errors) == 72);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, midi_instrument) == 76);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, state_request_sequence) == 80);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, state_completed_sequence) == 88);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, state_project_generation) == 96);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, state_plugin_generation) == 104);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, state_audio_generation) == 112);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, state_generation) == 120);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, state_size) == 128);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, state_checksum) == 136);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, state_version) == 144);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, state_mode) == 148);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, state_result) == 149);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, state_error) == 150);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, extended_midi) == 192);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, input) == 4_194_688);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, output) == 4_260_224);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, midi) == 4_325_760);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, parameter_change) == 4_604_288);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, output_midi) == 4_669_824);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, state) == 4_948_352);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, plugin_latency_samples) == 9_142_656);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, sidechain_left) == 9_142_660);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, sidechain_right) == 9_175_428);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, sidechain_frames) == 9_208_196);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, ara_audio_sequence) == 9_208_200);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, ara_audio_start_frame) == 9_208_208);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, ara_audio_frames) == 9_208_216);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, ara_audio_channels) == 9_208_220);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, ara_audio_samples) == 9_208_224);
const _: () =
    assert!(core::mem::offset_of!(SharedAudioBlock, ara_source_sample_count) == 9_273_760);
const _: () =
    assert!(core::mem::offset_of!(SharedAudioBlock, ara_source_sample_rate_bits) == 9_273_768);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, ara_source_channels) == 9_273_776);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, ara_session_enabled) == 9_273_780);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, ara_session_active) == 9_273_784);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, ara_note_segment_count) == 9_273_788);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, ara_harvest_requested) == 9_273_792);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, ara_note_segments) == 9_273_800);
const _: () =
    assert!(core::mem::offset_of!(SharedAudioBlock, ara_archive_request_sequence) == 9_275_848);
const _: () =
    assert!(core::mem::offset_of!(SharedAudioBlock, ara_archive_completed_sequence) == 9_275_856);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, ara_archive_size) == 9_275_864);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, ara_archive_id_len) == 9_275_868);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, ara_archive_restore_ok) == 9_275_872);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, ara_archive_store_ok) == 9_275_876);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, ara_archive_id) == 9_275_880);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, ara_archive_bytes) == 9_275_944);
const _: () =
    assert!(core::mem::offset_of!(SharedAudioBlock, ara_editor_view_available) == 13_470_248);
const _: () =
    assert!(core::mem::offset_of!(SharedAudioBlock, ara_editor_view_created) == 13_470_252);
const _: () =
    assert!(core::mem::offset_of!(SharedAudioBlock, ara_editor_selection_notified) == 13_470_256);
const _: () =
    assert!(core::mem::offset_of!(SharedAudioBlock, ara_editor_parent_handle) == 13_470_264);
const _: () =
    assert!(core::mem::offset_of!(SharedAudioBlock, ara_editor_view_attached) == 13_470_272);
// Protocol v15 fields are appended after v14. Unlike v14 they cannot
// hide in tail padding (four stereo planes), so `size_of` grows; the
// version bump is what rejects mismatched peers.
const _: () =
    assert!(core::mem::offset_of!(SharedAudioBlock, ara_editor_preferred_width) == 13_470_276);
const _: () =
    assert!(core::mem::offset_of!(SharedAudioBlock, ara_editor_preferred_height) == 13_470_280);
const _: () =
    assert!(core::mem::offset_of!(SharedAudioBlock, ara_editor_requested_width) == 13_470_284);
const _: () =
    assert!(core::mem::offset_of!(SharedAudioBlock, ara_editor_requested_height) == 13_470_288);
const _: () =
    assert!(core::mem::offset_of!(SharedAudioBlock, ara_editor_resize_requested) == 13_470_292);
const _: () =
    assert!(core::mem::offset_of!(SharedAudioBlock, ara_editor_content_scale_bits) == 13_470_296);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, aux_outputs) == 13_470_336);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, aux_output_buses) == 13_732_480);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, input) % 64 == 0);
const _: () = assert!(core::mem::offset_of!(SharedAudioBlock, extended_midi) % 64 == 0);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn midi_event_slot_holds_the_legacy_payload_bound() {
        assert_eq!(core::mem::size_of::<WireMidiEvent>(), 272);
        assert_eq!(core::mem::offset_of!(WireMidiEvent, data), 12);
        assert_eq!(core::mem::offset_of!(WireMidiEvent, articulation_id), 268);
        assert_eq!(core::mem::size_of::<WireParameterChange>(), 16);
    }

    #[test]
    fn ara_audio_window_publish_clamps_and_mirrors_mono() {
        use core::sync::atomic::Ordering;
        let block: Box<SharedAudioBlock> = unsafe { Box::new_zeroed().assume_init() };
        assert_eq!(block.ara_audio_frames.load(Ordering::Acquire), 0);
        let published = block.publish_ara_audio_window(48_000, 1, &[0.25, -0.5, 0.75], &[]);
        assert_eq!(published, 3);
        assert_eq!(block.ara_audio_start_frame.load(Ordering::Acquire), 48_000);
        assert_eq!(block.ara_audio_channels.load(Ordering::Acquire), 1);
        assert_eq!(block.ara_audio_frames.load(Ordering::Acquire), 3);
        assert!(block.ara_audio_sequence.load(Ordering::Acquire) >= 1);
        // SAFETY: single-threaded test; the cell holds the published planes.
        let planes = unsafe { &*block.ara_audio_samples.get() };
        assert_eq!(planes[0][1], -0.5);
        assert_eq!(planes[1][1], -0.5, "mono publish mirrors plane 1");

        // Stereo publishes clamp to the shorter plane.
        let published = block.publish_ara_audio_window(0, 2, &[1.0, 2.0, 3.0], &[4.0, 5.0]);
        assert_eq!(published, 2);
        assert_eq!(planes[1][1], 5.0);
    }

    #[test]
    fn ara_session_metadata_publishes_before_enable() {
        use core::sync::atomic::Ordering;
        let block: Box<SharedAudioBlock> = unsafe { Box::new_zeroed().assume_init() };
        assert_eq!(block.ara_session_enabled.load(Ordering::Acquire), 0);
        block.set_ara_session(true, 240_000, 48_000.0, 2);
        assert_eq!(
            block.ara_source_sample_count.load(Ordering::Acquire),
            240_000
        );
        assert_eq!(
            f64::from_bits(block.ara_source_sample_rate_bits.load(Ordering::Acquire)),
            48_000.0
        );
        assert_eq!(block.ara_source_channels.load(Ordering::Acquire), 2);
        assert_eq!(block.ara_session_enabled.load(Ordering::Acquire), 1);
        block.set_ara_session(false, 0, 0.0, 0);
        assert_eq!(block.ara_session_enabled.load(Ordering::Acquire), 0);
    }

    #[test]
    fn ara_archive_publish_and_copy_round_trip() {
        use core::sync::atomic::Ordering;
        let block: Box<SharedAudioBlock> = unsafe { Box::new_zeroed().assume_init() };
        let payload = [1u8, 2, 3, 250, 0, 99];
        assert_eq!(block.publish_ara_archive("test.archive.id", &payload), 6);
        assert_eq!(block.ara_archive_size.load(Ordering::Acquire), 6);
        assert_eq!(block.ara_archive_id_len.load(Ordering::Acquire), 15);
        let mut id = [0u8; 64];
        let mut bytes = [0u8; 16];
        let (id_len, copied) = block.copy_ara_archive(&mut id, &mut bytes);
        assert_eq!(id_len, 15);
        assert_eq!(copied, 6);
        assert_eq!(&id[..15], b"test.archive.id");
        assert_eq!(&bytes[..6], &payload);
    }

    #[test]
    fn ara_editor_size_handshake_fields_round_trip() {
        use core::sync::atomic::Ordering;
        let block: Box<SharedAudioBlock> = unsafe { Box::new_zeroed().assume_init() };
        assert_eq!(block.ara_editor_content_scale(), 0.0);
        // Worker publishes the preferred size, then a resizeView
        // request lands in requested + dirty (v14 frame behavior).
        block
            .ara_editor_preferred_width
            .store(320, Ordering::Relaxed);
        block
            .ara_editor_preferred_height
            .store(240, Ordering::Relaxed);
        block
            .ara_editor_requested_width
            .store(640, Ordering::Relaxed);
        block
            .ara_editor_requested_height
            .store(480, Ordering::Relaxed);
        block
            .ara_editor_resize_requested
            .store(1, Ordering::Release);
        block
            .ara_editor_content_scale_bits
            .store(1.5f32.to_bits(), Ordering::Relaxed);
        assert_eq!(
            block.ara_editor_preferred_width.load(Ordering::Acquire),
            320
        );
        assert_eq!(
            block.ara_editor_preferred_height.load(Ordering::Acquire),
            240
        );
        assert_eq!(
            block.ara_editor_requested_width.load(Ordering::Acquire),
            640
        );
        assert_eq!(
            block.ara_editor_requested_height.load(Ordering::Acquire),
            480
        );
        assert_eq!(block.ara_editor_resize_requested.load(Ordering::Acquire), 1);
        assert_eq!(block.ara_editor_content_scale(), 1.5);
        // Unset/garbage scale bits sanitize to "unknown".
        block
            .ara_editor_content_scale_bits
            .store(f32::NAN.to_bits(), Ordering::Relaxed);
        assert_eq!(block.ara_editor_content_scale(), 0.0);
    }

    #[test]
    fn aux_output_planes_stage_published_buses_and_zero_the_rest() {
        use core::sync::atomic::Ordering;
        let mut block: Box<SharedAudioBlock> = unsafe { Box::new_zeroed().assume_init() };
        assert_eq!(block.aux_output_bus_count(), 0);
        // Worker publishes two extra buses (plugin outputs 1 and 2);
        // plane 1 is deliberately left silent by the plugin.
        block.aux_outputs[0].samples[0][0] = 0.25;
        block.aux_outputs[0].samples[1][0] = -0.5;
        block.aux_outputs[0].samples[0][1] = 0.75;
        block.aux_output_buses.store(2, Ordering::Release);
        assert_eq!(block.aux_output_bus_count(), 2);
        let mut staging: [StereoBlock; MAX_AUX_OUTPUT_BUSES] =
            unsafe { core::mem::MaybeUninit::zeroed().assume_init() };
        // Stale audio in every staging plane must not survive the copy:
        // published planes are replaced, unpublished planes zero-filled.
        for plane in staging.iter_mut() {
            for channel in plane.samples.iter_mut() {
                channel.fill(9.0);
            }
        }
        assert_eq!(block.copy_aux_outputs_into(&mut staging), 2);
        assert_eq!(staging[0].samples[0][0], 0.25);
        assert_eq!(staging[0].samples[1][0], -0.5);
        assert_eq!(staging[0].samples[0][1], 0.75);
        assert_eq!(
            staging[1].samples[0][0], 0.0,
            "published silent bus stays silent"
        );
        assert_eq!(
            staging[2].samples[0][0], 0.0,
            "unpublished plane is zero-filled"
        );
        assert_eq!(
            staging[3].samples[1][7], 0.0,
            "unpublished plane is zero-filled"
        );
        // A garbage count past the cap clamps instead of overrunning.
        block.aux_output_buses.store(99, Ordering::Relaxed);
        assert_eq!(block.aux_output_bus_count(), MAX_AUX_OUTPUT_BUSES as u32);
        assert_eq!(AUDIO_BLOCK_PROTOCOL_VERSION, 15);
    }
}
