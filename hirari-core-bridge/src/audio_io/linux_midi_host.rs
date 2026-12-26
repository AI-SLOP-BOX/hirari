//! Rust-owned ALSA-sequencer MIDI input host for Linux.
//!
//! This is the Linux counterpart of `mac_midi_host.rs` (CoreMIDI): the same
//! bounded input queue (1024 packets, incoming packet dropped and counted
//! when full), the same poll-JSON wire shape
//! (`[{"source_unique_id":N,"host_time":N,"data_hex":"…"}]`), the same
//! device-list JSON shape, and the same lifecycle (`start_input` creates
//! the client/port and connects every readable source, `stop_input`
//! tears them down and clears the queue; polling never starts the host).
//!
//! Differences forced by the platform:
//! * `libasound` is loaded at runtime via `libloading` (the same pattern
//!   `linux_jack_host.rs` uses for JACK), so headless machines without
//!   ALSA simply degrade to the stub answers (`false` / `"[]"` / `0`)
//!   instead of failing to link or load.
//! * Host timestamps are `CLOCK_MONOTONIC` nanoseconds. The consumers
//!   (`hirari_core_recording_preview::MidiRecordingSession::elapsed_samples`
//!   and the UI learn retrospective buffer) only ever compare packet
//!   timestamps against `hirari_core_midi_host_time_now()` through
//!   `hirari_core_midi_host_time_delta_samples`, so nanosecond units here
//!   are exactly what macOS achieves via its mach-timebase conversion.
//! * `source_unique_id` encodes the ALSA address as `(client << 8) | port`.
//! * Outbound send mirrors the macOS host's *addressed* semantics (verified
//!   in `mac_midi_host.rs::hirari_core_midi_send_message`): the caller's
//!   `unique_id` selects exactly one destination endpoint — macOS scans its
//!   destinations for a matching unique id and returns `false` when none
//!   matches — it does **not** broadcast. The Linux send therefore decodes
//!   `unique_id` back to an ALSA `(client, port)`, requires a writable MIDI
//!   port at that address, and emits the event with that explicit
//!   destination. ALSA delivers explicit-destination events directly (no
//!   subscription/connect is needed; subscriptions only route the
//!   `SUBSCRIBERS` broadcast address, which macOS never uses), so no
//!   hotplug rescan thread is needed on the send side either: the
//!   destination is re-validated against a fresh enumeration on every
//!   send. Like macOS, sends are capped at `MAX_PACKET_BYTES` (256) and
//!   return `false` for empty/oversized packets, an unknown destination,
//!   or any host failure (no `libasound`, no sequencer device, port
//!   creation or output failure). ALSA sequencer events are typed, so
//!   byte strings no typed event can represent (running status, undefined
//!   system statuses, data bytes ≥ 0x80, malformed SysEx framing) are
//!   rejected with `false` instead of being forwarded raw as macOS would.
include!("linux_midi_host/alsa_seq_host.rs");
include!("linux_midi_host/alsa_seq_events.rs");
include!("linux_midi_host/queue_bound_drops_incoming_and_counts.rs");
