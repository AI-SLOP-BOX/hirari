#pragma once

// Shared-memory mailbox layout mirror for the VST3 sandbox adapter.
//
// This header describes exactly the bytes the Rust worker's
// `SharedAudioBlock` (hirari-plugin-protocol/src/mailbox.rs) owns: field
// order, atomic sizes and array extents are copied from that single source
// of truth, and the static_asserts below pin the same offsets the Rust side
// asserts, so a layout change on either side fails to compile.

#include <array>
#include <atomic>
#include <cstddef>
#include <cstdint>

namespace Hirari::Core::Plugins::SandboxProtocol {

inline constexpr uint8_t kStateErrorNone = 0u;
inline constexpr uint8_t kStateErrorOversize = 1u;
inline constexpr uint8_t kStateErrorVersion = 2u;
inline constexpr uint8_t kStateErrorChecksum = 3u;
inline constexpr uint8_t kStateErrorPlugin = 4u;
inline constexpr uint8_t kStateErrorUnavailable = 5u;
inline constexpr uint8_t kStateErrorBusy = 6u;
inline constexpr uint8_t kStateErrorTimeout = 7u;

inline constexpr uint32_t kMaxFrames = 8192;
inline constexpr uint32_t kMaxChannels = 2;
inline constexpr uint32_t kMaxMidiEvents = 1024;
inline constexpr uint32_t kMaxParameterChanges = 4096;
inline constexpr uint32_t kMaxMidiPayloadBytes = 256;
inline constexpr uint32_t kMaxStateBytes = 4u * 1024u * 1024u;
inline constexpr uint32_t kStateProtocolVersion = 1u;
inline constexpr uint32_t kAudioBlockProtocolVersion = 15u;
// Extra stereo output buses beside the main output block (v15):
// plugin output buses 1..=4 map to planes 0..4 in order.
inline constexpr uint32_t kMaxAuxOutputBuses = 4;
inline constexpr uint32_t kMaxAraNoteSegments = 64;
inline constexpr uint32_t kMaxAraArchiveBytes = 4u * 1024u * 1024u;
inline constexpr uint32_t kAraArchiveIdBytes = 64;
// RING_STORAGE_BYTES in mailbox.rs: 4 slots * (16 + 1024*1024) + 128.
inline constexpr std::size_t kRingStorageBytes = 4u * (16u + 1024u * 1024u) + 128u;

// One harvested note segment (protocol v10), mirrored from Rust
// `mailbox::AraNoteSegmentStaging`.
struct AraNoteSegmentStaging {
    uint64_t startSample = 0;
    uint64_t endSample = 0;
    float pitch = 0.0f;
    float gainDb = 0.0f;
    float formant = 1.0f;
    uint32_t reserved = 0;
};

static_assert(sizeof(AraNoteSegmentStaging) == 32);
static_assert(alignof(AraNoteSegmentStaging) == 8);
static_assert(offsetof(AraNoteSegmentStaging, startSample) == 0);
static_assert(offsetof(AraNoteSegmentStaging, endSample) == 8);
static_assert(offsetof(AraNoteSegmentStaging, pitch) == 16);
static_assert(offsetof(AraNoteSegmentStaging, gainDb) == 20);
static_assert(offsetof(AraNoteSegmentStaging, formant) == 24);
static_assert(offsetof(AraNoteSegmentStaging, reserved) == 28);

struct MidiEvent {
    uint64_t sampleOffset = 0;
    uint32_t size = 0;
    uint8_t data[kMaxMidiPayloadBytes]{};
    uint8_t articulationId = 0;
};

struct ParameterChange {
    uint32_t parameterId = 0;
    uint32_t sampleOffset = 0;
    double value = 0.0;
};

static_assert(sizeof(MidiEvent) == 272);
static_assert(alignof(MidiEvent) == 8);
static_assert(offsetof(MidiEvent, sampleOffset) == 0);
static_assert(offsetof(MidiEvent, size) == 8);
static_assert(offsetof(MidiEvent, data) == 12);
static_assert(offsetof(MidiEvent, articulationId) == 268);
static_assert(sizeof(ParameterChange) == 16);
static_assert(alignof(ParameterChange) == 8);
static_assert(offsetof(ParameterChange, parameterId) == 0);
static_assert(offsetof(ParameterChange, sampleOffset) == 4);
static_assert(offsetof(ParameterChange, value) == 8);

struct SharedAudioBlock {
    std::atomic<uint32_t> protocolVersion{0};
    std::atomic<uint64_t> requestSequence{0};
    std::atomic<uint64_t> completedSequence{0};
    std::atomic<uint64_t> heartbeat{0};
    std::atomic<uint32_t> frames{0};
    std::atomic<uint32_t> channels{0};
    std::atomic<uint32_t> activeSampleRate{0};
    std::atomic<uint32_t> activeChannels{0};
    std::atomic<uint32_t> midiEvents{0};
    std::atomic<uint32_t> parameterChanges{0};
    std::atomic<uint32_t> outputMidiEvents{0};
    std::atomic<uint32_t> outputMidiDropped{0};
    std::atomic<uint32_t> mailboxOverruns{0};
    std::atomic<uint32_t> inputMidiTruncations{0};
    std::atomic<uint32_t> processErrors{0};
    std::atomic<uint8_t> midiInstrument{0};
    std::atomic<uint64_t> stateRequestSequence{0};
    std::atomic<uint64_t> stateCompletedSequence{0};
    std::atomic<uint64_t> stateProjectGeneration{0};
    std::atomic<uint64_t> statePluginGeneration{0};
    std::atomic<uint64_t> stateAudioGeneration{0};
    std::atomic<uint64_t> stateGeneration{0};
    std::atomic<uint32_t> stateSize{0};
    std::atomic<uint64_t> stateChecksum{0};
    std::atomic<uint32_t> stateVersion{0};
    std::atomic<uint8_t> stateMode{0};
    std::atomic<uint8_t> stateResult{0};
    std::atomic<uint8_t> stateError{kStateErrorNone};
    alignas(64) uint8_t extendedMidi[kRingStorageBytes]{};
    alignas(64) float input[kMaxChannels][kMaxFrames]{};
    alignas(64) float output[kMaxChannels][kMaxFrames]{};
    MidiEvent midi[kMaxMidiEvents]{};
    ParameterChange parameterChange[kMaxParameterChanges]{};
    MidiEvent outputMidi[kMaxMidiEvents]{};
    alignas(64) uint8_t state[kMaxStateBytes]{};
    std::atomic<uint32_t> pluginLatencySamples{0};
    float sidechainLeft[kMaxFrames]{};
    float sidechainRight[kMaxFrames]{};
    std::atomic<uint32_t> sidechainFrames{0};
    // ARA host audio window (protocol v8): published by the host, read
    // by the ARA audio-access callback while a session is active.
    std::atomic<uint64_t> araAudioSequence{0};
    std::atomic<uint64_t> araAudioStartFrame{0};
    std::atomic<uint32_t> araAudioFrames{0};
    std::atomic<uint32_t> araAudioChannels{0};
    float araAudioSamples[kMaxChannels][kMaxFrames]{};
    // Live ARA session request (protocol v9): host-published source
    // metadata + bind-at-load enable; active is worker-published.
    std::atomic<uint64_t> araSourceSampleCount{0};
    std::atomic<uint64_t> araSourceSampleRateBits{0};
    std::atomic<uint32_t> araSourceChannels{0};
    std::atomic<uint32_t> araSessionEnabled{0};
    std::atomic<uint32_t> araSessionActive{0};
    // Harvested plug-in note segments (protocol v10).
    std::atomic<uint32_t> araNoteSegmentCount{0};
    std::atomic<uint32_t> araHarvestRequested{0};
    AraNoteSegmentStaging araNoteSegments[kMaxAraNoteSegments]{};
    // ARA document archive (protocol v11): host-published for restore
    // at bind, worker-stored on request into the same staging cells.
    std::atomic<uint64_t> araArchiveRequestSequence{0};
    std::atomic<uint64_t> araArchiveCompletedSequence{0};
    std::atomic<uint32_t> araArchiveSize{0};
    std::atomic<uint32_t> araArchiveIdLen{0};
    std::atomic<uint32_t> araArchiveRestoreOk{0};
    std::atomic<uint32_t> araArchiveStoreOk{0};
    uint8_t araArchiveId[kAraArchiveIdBytes]{};
    uint8_t araArchiveBytes[kMaxAraArchiveBytes]{};
    // ARA editor-view lifecycle report (protocol v12).
    std::atomic<uint32_t> araEditorViewAvailable{0};
    std::atomic<uint32_t> araEditorViewCreated{0};
    std::atomic<uint32_t> araEditorSelectionNotified{0};
    // Native editor parent handle (protocol v13).
    std::atomic<uint64_t> araEditorParentHandle{0};
    std::atomic<uint32_t> araEditorViewAttached{0};
    // Editor resize handshake (protocol v14): worker-published
    // preferred size, plug-in resizeView requests + dirty flag,
    // host-published content scale bits (0 = unknown).
    std::atomic<uint32_t> araEditorPreferredWidth{0};
    std::atomic<uint32_t> araEditorPreferredHeight{0};
    std::atomic<uint32_t> araEditorRequestedWidth{0};
    std::atomic<uint32_t> araEditorRequestedHeight{0};
    std::atomic<uint32_t> araEditorResizeRequested{0};
    std::atomic<uint32_t> araEditorContentScaleBits{0};
    // Extra stereo output-bus planes (protocol v15): plane i holds
    // plug-in output bus i+1; the worker zero-fills, copies only
    // stereo-configured buses up to the cap, and publishes the count
    // last with Release ordering.
    alignas(64) float auxOutputs[kMaxAuxOutputBuses][kMaxChannels][kMaxFrames]{};
    std::atomic<uint32_t> auxOutputBuses{0};
};

static_assert(sizeof(SharedAudioBlock) == 13'732'544);
static_assert(alignof(SharedAudioBlock) == 64);
static_assert(offsetof(SharedAudioBlock, protocolVersion) == 0);
static_assert(offsetof(SharedAudioBlock, requestSequence) == 8);
static_assert(offsetof(SharedAudioBlock, completedSequence) == 16);
static_assert(offsetof(SharedAudioBlock, heartbeat) == 24);
static_assert(offsetof(SharedAudioBlock, frames) == 32);
static_assert(offsetof(SharedAudioBlock, channels) == 36);
static_assert(offsetof(SharedAudioBlock, activeSampleRate) == 40);
static_assert(offsetof(SharedAudioBlock, activeChannels) == 44);
static_assert(offsetof(SharedAudioBlock, midiEvents) == 48);
static_assert(offsetof(SharedAudioBlock, parameterChanges) == 52);
static_assert(offsetof(SharedAudioBlock, outputMidiEvents) == 56);
static_assert(offsetof(SharedAudioBlock, outputMidiDropped) == 60);
static_assert(offsetof(SharedAudioBlock, mailboxOverruns) == 64);
static_assert(offsetof(SharedAudioBlock, inputMidiTruncations) == 68);
static_assert(offsetof(SharedAudioBlock, processErrors) == 72);
static_assert(offsetof(SharedAudioBlock, midiInstrument) == 76);
static_assert(offsetof(SharedAudioBlock, stateRequestSequence) == 80);
static_assert(offsetof(SharedAudioBlock, stateCompletedSequence) == 88);
static_assert(offsetof(SharedAudioBlock, stateProjectGeneration) == 96);
static_assert(offsetof(SharedAudioBlock, statePluginGeneration) == 104);
static_assert(offsetof(SharedAudioBlock, stateAudioGeneration) == 112);
static_assert(offsetof(SharedAudioBlock, stateGeneration) == 120);
static_assert(offsetof(SharedAudioBlock, stateSize) == 128);
static_assert(offsetof(SharedAudioBlock, stateChecksum) == 136);
static_assert(offsetof(SharedAudioBlock, stateVersion) == 144);
static_assert(offsetof(SharedAudioBlock, stateMode) == 148);
static_assert(offsetof(SharedAudioBlock, stateResult) == 149);
static_assert(offsetof(SharedAudioBlock, stateError) == 150);
static_assert(offsetof(SharedAudioBlock, extendedMidi) == 192);
static_assert(offsetof(SharedAudioBlock, input) == 4'194'688);
static_assert(offsetof(SharedAudioBlock, output) == 4'260'224);
static_assert(offsetof(SharedAudioBlock, midi) == 4'325'760);
static_assert(offsetof(SharedAudioBlock, parameterChange) == 4'604'288);
static_assert(offsetof(SharedAudioBlock, outputMidi) == 4'669'824);
static_assert(offsetof(SharedAudioBlock, state) == 4'948'352);
static_assert(offsetof(SharedAudioBlock, pluginLatencySamples) == 9'142'656);
static_assert(offsetof(SharedAudioBlock, sidechainLeft) == 9'142'660);
static_assert(offsetof(SharedAudioBlock, sidechainRight) == 9'175'428);
static_assert(offsetof(SharedAudioBlock, sidechainFrames) == 9'208'196);
static_assert(offsetof(SharedAudioBlock, araAudioSequence) == 9'208'200);
static_assert(offsetof(SharedAudioBlock, araAudioStartFrame) == 9'208'208);
static_assert(offsetof(SharedAudioBlock, araAudioFrames) == 9'208'216);
static_assert(offsetof(SharedAudioBlock, araAudioChannels) == 9'208'220);
static_assert(offsetof(SharedAudioBlock, araAudioSamples) == 9'208'224);
static_assert(offsetof(SharedAudioBlock, araSourceSampleCount) == 9'273'760);
static_assert(offsetof(SharedAudioBlock, araSourceSampleRateBits) == 9'273'768);
static_assert(offsetof(SharedAudioBlock, araSourceChannels) == 9'273'776);
static_assert(offsetof(SharedAudioBlock, araSessionEnabled) == 9'273'780);
static_assert(offsetof(SharedAudioBlock, araSessionActive) == 9'273'784);
static_assert(offsetof(SharedAudioBlock, araNoteSegmentCount) == 9'273'788);
static_assert(offsetof(SharedAudioBlock, araHarvestRequested) == 9'273'792);
static_assert(offsetof(SharedAudioBlock, araNoteSegments) == 9'273'800);
static_assert(offsetof(SharedAudioBlock, araArchiveRequestSequence) == 9'275'848);
static_assert(offsetof(SharedAudioBlock, araArchiveCompletedSequence) == 9'275'856);
static_assert(offsetof(SharedAudioBlock, araArchiveSize) == 9'275'864);
static_assert(offsetof(SharedAudioBlock, araArchiveIdLen) == 9'275'868);
static_assert(offsetof(SharedAudioBlock, araArchiveRestoreOk) == 9'275'872);
static_assert(offsetof(SharedAudioBlock, araArchiveStoreOk) == 9'275'876);
static_assert(offsetof(SharedAudioBlock, araArchiveId) == 9'275'880);
static_assert(offsetof(SharedAudioBlock, araArchiveBytes) == 9'275'944);
static_assert(offsetof(SharedAudioBlock, araEditorViewAvailable) == 13'470'248);
static_assert(offsetof(SharedAudioBlock, araEditorViewCreated) == 13'470'252);
static_assert(offsetof(SharedAudioBlock, araEditorSelectionNotified) == 13'470'256);
static_assert(offsetof(SharedAudioBlock, araEditorParentHandle) == 13'470'264);
static_assert(offsetof(SharedAudioBlock, araEditorViewAttached) == 13'470'272);
// Protocol v14 fields appended inside the previous tail padding:
// sizeof was unchanged then; the version bump rejected old peers.
static_assert(offsetof(SharedAudioBlock, araEditorPreferredWidth) == 13'470'276);
static_assert(offsetof(SharedAudioBlock, araEditorPreferredHeight) == 13'470'280);
static_assert(offsetof(SharedAudioBlock, araEditorRequestedWidth) == 13'470'284);
static_assert(offsetof(SharedAudioBlock, araEditorRequestedHeight) == 13'470'288);
static_assert(offsetof(SharedAudioBlock, araEditorResizeRequested) == 13'470'292);
static_assert(offsetof(SharedAudioBlock, araEditorContentScaleBits) == 13'470'296);
// Protocol v15 aux planes cannot hide in tail padding: sizeof grew.
static_assert(offsetof(SharedAudioBlock, auxOutputs) == 13'470'336);
static_assert(offsetof(SharedAudioBlock, auxOutputBuses) == 13'732'480);
static_assert(offsetof(SharedAudioBlock, input) % 64 == 0);
static_assert(offsetof(SharedAudioBlock, extendedMidi) % 64 == 0);

} // namespace Hirari::Core::Plugins::SandboxProtocol
