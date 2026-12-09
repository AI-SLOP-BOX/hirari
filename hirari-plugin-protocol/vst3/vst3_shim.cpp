// VST3 sandbox adapter entry points for the Rust worker.
//
// This translation unit is only compiled when the build script detects the
// official Steinberg VST3 SDK (HIRARI_VST3_SDK); without it the Rust worker
// fails VST3 requests closed and the shim does not exist. The ABI mirrors
// the CLAP/AU instance adapters (hirari_<fmt>_instance_{load,destroy,reset},
// hirari_<fmt>_process_block, hirari_<fmt>_state_block) and the Rust worker
// calls these symbols directly.

#include "vst3_adapter.hpp"

#if defined(HIRARI_HAS_ARA_SDK)
// The ARA VST3 interface IIDs are declared in ARAVST3.h but defined by
// the plug-in/host library TU; provide the host-side definitions here
// (GUIDs from DECLARE_CLASS_IID in ARAVST3.h).
namespace ARA {
const Steinberg::FUID IPlugInEntryPoint::iid(0x12814E54, 0xA1CE4076, 0x82B96813, 0x16950BD6);
const Steinberg::FUID IPlugInEntryPoint2::iid(0xCD9A5913, 0xC9EB46D7, 0x96CA53AD, 0xD1DB89F5);
} // namespace ARA
#endif

#include <cstddef>
#include <cstdint>
#include <cstring>

extern "C" {
// Rust-side mailbox state envelope (worker_runtime.rs): validates the
// version/checksum contract and publishes stateSize/stateVersion/
// stateChecksum on success.
uint8_t hirari_plugin_worker_publish_state(
    const uint8_t* state, uint32_t size, uint32_t* state_size, uint32_t* state_version,
    uint64_t* state_checksum);
uint8_t hirari_plugin_worker_validate_state(
    const uint8_t* state, const uint32_t* state_size, const uint32_t* state_version,
    const uint64_t* state_checksum);
}

extern "C" bool hirari_worker_vst3_supported() { return true; }

extern "C" void* hirari_worker_vst3_load(const char* path, double sampleRate,
                                         uint32_t maxFrames, bool* midiInstrument) {
    auto runtime = std::make_unique<Hirari::Core::Plugins::SandboxVST3::Runtime>();
    if (!runtime->load(path, sampleRate, maxFrames)) return nullptr;
    if (midiInstrument) *midiInstrument = runtime->isMidiInstrument();
    return runtime.release();
}

// Live-path load: the mailbox carries the host's ARA session request
// (enabled flag + source metadata at protocol v9); the adapter binds
// a persistent document session before activation when enabled.
extern "C" void* hirari_worker_vst3_load_with_mailbox(const char* path, double sampleRate,
                                                      uint32_t maxFrames, void* mailbox,
                                                      bool* midiInstrument) {
    auto runtime = std::make_unique<Hirari::Core::Plugins::SandboxVST3::Runtime>();
    if (!runtime->load(path, sampleRate, maxFrames,
                       static_cast<Hirari::Core::Plugins::SandboxProtocol::SharedAudioBlock*>(
                           mailbox)))
        return nullptr;
    if (midiInstrument) *midiInstrument = runtime->isMidiInstrument();
    return runtime.release();
}

extern "C" bool hirari_worker_vst3_ara_session_active(void* instance) {
    auto* runtime = static_cast<Hirari::Core::Plugins::SandboxVST3::Runtime*>(instance);
    return runtime && runtime->araSessionActive();
}

// Stores the live ARA document archive into the mailbox staging
// cells when the host has requested a new sequence (idle-safe).
extern "C" bool hirari_worker_vst3_ara_store_archive(void* instance, void* mailbox) {
    auto* runtime = static_cast<Hirari::Core::Plugins::SandboxVST3::Runtime*>(instance);
    if (!runtime || !mailbox) return false;
    return runtime->storeAraArchive(*static_cast<
                                     Hirari::Core::Plugins::SandboxProtocol::SharedAudioBlock*>(
        mailbox));
}

extern "C" bool hirari_worker_vst3_ara_factory_info(void* instance, char* outId,
                                                    uint32_t capacity, uint32_t* lowest,
                                                    uint32_t* highest) {
    auto* runtime = static_cast<Hirari::Core::Plugins::SandboxVST3::Runtime*>(instance);
    if (!runtime || !outId || capacity == 0 || !lowest || !highest) return false;
    std::string factoryId;
    uint32_t lo = 0;
    uint32_t hi = 0;
    if (!runtime->araFactoryInfo(factoryId, lo, hi)) return false;
    const auto take = std::min(capacity - 1, static_cast<uint32_t>(factoryId.size()));
    std::memcpy(outId, factoryId.data(), take);
    outId[take] = '\0';
    *lowest = lo;
    *highest = hi;
    return true;
}

// Per-class identity for the `--params` probe, mirroring the ARA
// factory-info export above: loads the module by path (no instance
// creation) and copies the name/vendor/version of the first audio
// effect class — the same class `Runtime::loadInternal` selects.
// Vendor falls back to the factory vendor when the class info
// carries none. Returns false when no audio-effect class exists.
extern "C" bool hirari_worker_vst3_class_info(const char* path, char* outName,
                                              uint32_t nameCapacity, char* outVendor,
                                              uint32_t vendorCapacity, char* outVersion,
                                              uint32_t versionCapacity) {
    if (!path || !outName || nameCapacity == 0 || !outVendor || vendorCapacity == 0 ||
        !outVersion || versionCapacity == 0)
        return false;
    std::string error;
    auto module = VST3::Hosting::Module::create(path, error);
    if (!module) return false;
    const auto copy = [](char* dest, uint32_t capacity, const std::string& value) {
        const auto take = std::min(capacity - 1, static_cast<uint32_t>(value.size()));
        std::memcpy(dest, value.data(), take);
        dest[take] = '\0';
    };
    for (const auto& info : module->getFactory().classInfos()) {
        if (info.category() != kVstAudioEffectClass) continue;
        std::string vendor = info.vendor();
        if (vendor.empty()) vendor = module->getFactory().info().vendor();
        copy(outName, nameCapacity, info.name());
        copy(outVendor, vendorCapacity, vendor);
        copy(outVersion, versionCapacity, info.version());
        return true;
    }
    return false;
}

extern "C" bool hirari_worker_vst3_ara_probe_session(const char* path, char* outId,
                                                     uint32_t capacity, uint32_t* lowest,
                                                     uint32_t* highest, uint32_t* renderedFrames,
                                                     double* outputEnergy, void* mailbox,
                                                     uint64_t* samplesServed) {
    if (!path || !outId || capacity == 0 || !lowest || !highest || !renderedFrames ||
        !outputEnergy || !samplesServed)
        return false;
    *renderedFrames = 0;
    *outputEnergy = 0.0;
    *samplesServed = 0;
    Hirari::Core::Plugins::SandboxVST3::Runtime runtime;
    std::string factoryId;
    uint32_t lo = 0;
    uint32_t hi = 0;
    if (!runtime.araProbeSession(
            path, factoryId, lo, hi, *renderedFrames, *outputEnergy,
            static_cast<Hirari::Core::Plugins::SandboxProtocol::SharedAudioBlock*>(mailbox),
            *samplesServed))
        return false;
    const auto take = std::min(capacity - 1, static_cast<uint32_t>(factoryId.size()));
    std::memcpy(outId, factoryId.data(), take);
    outId[take] = '\0';
    *lowest = lo;
    *highest = hi;
    return true;
}

extern "C" uint32_t hirari_worker_vst3_latency(void* instance) {
    auto* runtime = static_cast<Hirari::Core::Plugins::SandboxVST3::Runtime*>(instance);
    return runtime ? runtime->latencySamples() : 0;
}

namespace {
// Mirrors Rust `mailbox::PluginParameterInfo` (hirari-plugin-protocol).
struct ParameterInfoOut {
    uint32_t id = 0;
    uint32_t flags = 0;
    double minValue = 0.0;
    double maxValue = 0.0;
    double defaultValue = 0.0;
    uint8_t name[64]{};
    uint8_t unit[32]{};
};

static_assert(sizeof(ParameterInfoOut) == 128);
static_assert(alignof(ParameterInfoOut) == 8);
static_assert(offsetof(ParameterInfoOut, id) == 0);
static_assert(offsetof(ParameterInfoOut, flags) == 4);
static_assert(offsetof(ParameterInfoOut, minValue) == 8);
static_assert(offsetof(ParameterInfoOut, maxValue) == 16);
static_assert(offsetof(ParameterInfoOut, defaultValue) == 24);
static_assert(offsetof(ParameterInfoOut, name) == 32);
static_assert(offsetof(ParameterInfoOut, unit) == 96);
} // namespace

extern "C" uint32_t hirari_worker_vst3_parameter_count(void* instance) {
    auto* runtime = static_cast<Hirari::Core::Plugins::SandboxVST3::Runtime*>(instance);
    return runtime ? runtime->parameterCount() : 0;
}

extern "C" bool hirari_worker_vst3_parameter_info(void* instance, uint32_t index,
                                                  ParameterInfoOut* out) {
    auto* runtime = static_cast<Hirari::Core::Plugins::SandboxVST3::Runtime*>(instance);
    if (!runtime || !out) return false;
    Hirari::Core::Plugins::SandboxVST3::Runtime::ParameterRecord record;
    if (!runtime->parameterInfo(index, record)) return false;
    out->id = record.id;
    out->flags = record.flags;
    out->minValue = record.minValue;
    out->maxValue = record.maxValue;
    out->defaultValue = record.defaultValue;
    const auto copy = [](uint8_t* dest, size_t capacity, const std::string& value) {
        const auto take = std::min(capacity - 1, value.size());
        std::memcpy(dest, value.data(), take);
    };
    copy(out->name, sizeof(out->name), record.name);
    copy(out->unit, sizeof(out->unit), record.unit);
    return true;
}

namespace {
// Mirrors the Rust probe-side output-bus descriptor in worker_main.rs.
struct OutputBusInfoOut {
    uint32_t index = 0;
    uint32_t channels = 0;
    uint64_t speakerArrangement = 0;
    uint32_t busType = 0;
    uint32_t flags = 0;
    uint8_t name[128]{};
};

static_assert(sizeof(OutputBusInfoOut) == 152);
static_assert(alignof(OutputBusInfoOut) == 8);
static_assert(offsetof(OutputBusInfoOut, index) == 0);
static_assert(offsetof(OutputBusInfoOut, channels) == 4);
static_assert(offsetof(OutputBusInfoOut, speakerArrangement) == 8);
static_assert(offsetof(OutputBusInfoOut, busType) == 16);
static_assert(offsetof(OutputBusInfoOut, flags) == 20);
static_assert(offsetof(OutputBusInfoOut, name) == 24);
} // namespace

extern "C" uint32_t hirari_worker_vst3_output_bus_count(void* instance) {
    auto* runtime = static_cast<Hirari::Core::Plugins::SandboxVST3::Runtime*>(instance);
    return runtime ? runtime->outputBusCount() : 0;
}

extern "C" bool hirari_worker_vst3_output_bus_info(void* instance, uint32_t index,
                                                   OutputBusInfoOut* out) {
    auto* runtime = static_cast<Hirari::Core::Plugins::SandboxVST3::Runtime*>(instance);
    if (!runtime || !out) return false;
    Hirari::Core::Plugins::SandboxVST3::Runtime::OutputBusRecord record;
    if (!runtime->outputBusInfo(index, record)) return false;
    out->index = record.index;
    out->channels = record.channels;
    out->speakerArrangement = record.speakerArrangement;
    out->busType = record.busType;
    out->flags = record.flags;
    const auto take = std::min(sizeof(out->name) - 1, record.name.size());
    std::memcpy(out->name, record.name.data(), take);
    out->name[take] = '\0';
    return true;
}

extern "C" void hirari_worker_vst3_destroy(void* instance) {
    delete static_cast<Hirari::Core::Plugins::SandboxVST3::Runtime*>(instance);
}

extern "C" bool hirari_worker_vst3_reset(void* instance, double, uint32_t, uint32_t) {
    auto* runtime = static_cast<Hirari::Core::Plugins::SandboxVST3::Runtime*>(instance);
    return runtime && runtime->reset();
}

extern "C" bool hirari_worker_vst3_process(void* instance, void* opaque, uint32_t channels,
                                           uint32_t frames) {
    auto* runtime = static_cast<Hirari::Core::Plugins::SandboxVST3::Runtime*>(instance);
    if (!runtime || !opaque) return false;
    return runtime->process(*static_cast<Hirari::Core::Plugins::SandboxProtocol::SharedAudioBlock*>(
                                opaque),
                            channels, frames);
}

extern "C" uint16_t hirari_worker_vst3_state(void* instance, void* opaque, uint8_t mode) {
    using Hirari::Core::Plugins::SandboxProtocol::kStateErrorNone;
    using Hirari::Core::Plugins::SandboxProtocol::kStateErrorOversize;
    using Hirari::Core::Plugins::SandboxProtocol::kStateErrorPlugin;
    auto* runtime = static_cast<Hirari::Core::Plugins::SandboxVST3::Runtime*>(instance);
    auto* shared = static_cast<Hirari::Core::Plugins::SandboxProtocol::SharedAudioBlock*>(opaque);
    if (!runtime || !shared) return static_cast<uint16_t>(kStateErrorPlugin) << 8;
    bool stateOk = false;
    uint8_t stateError = kStateErrorPlugin;
    if (mode == 1) {
        std::vector<uint8_t> state;
        stateOk = runtime->saveState(state);
        if (stateOk && state.size() <= sizeof(shared->state)) {
            std::memcpy(shared->state, state.data(), state.size());
            uint32_t state_size = 0;
            uint32_t state_version = 0;
            uint64_t state_checksum = 0;
            stateError = hirari_plugin_worker_publish_state(
                shared->state, static_cast<uint32_t>(state.size()),
                &state_size, &state_version, &state_checksum);
            shared->stateSize.store(state_size, std::memory_order_release);
            shared->stateVersion.store(state_version, std::memory_order_release);
            shared->stateChecksum.store(state_checksum, std::memory_order_release);
            if (stateError != kStateErrorNone) stateOk = false;
        } else if (stateOk) {
            stateOk = false;
            stateError = kStateErrorOversize;
        }
    } else if (mode == 2) {
        const uint32_t size = shared->stateSize.load(std::memory_order_acquire);
        const uint32_t version = shared->stateVersion.load(std::memory_order_acquire);
        const uint64_t checksum = shared->stateChecksum.load(std::memory_order_acquire);
        stateError = hirari_plugin_worker_validate_state(
            shared->state, &size, &version, &checksum);
        if (stateError == kStateErrorNone) {
            stateOk = runtime->loadState(shared->state, size);
            if (!stateOk) stateError = kStateErrorPlugin;
        }
    }
    return static_cast<uint16_t>((static_cast<uint16_t>(stateError) << 8) |
                                 static_cast<uint16_t>(stateOk));
}
