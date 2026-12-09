#pragma once

#if defined(HIRARI_ENABLE_VST3_SDK)

#include "public.sdk/source/vst/hosting/hostclasses.h"
#include "public.sdk/source/vst/hosting/module.h"
#include "public.sdk/source/vst/hosting/plugprovider.h"
#include "public.sdk/source/vst/hosting/processdata.h"
#include "public.sdk/source/vst/hosting/eventlist.h"
#if __has_include("public.sdk/source/vst/utility/parameterchanges.h")
#include "public.sdk/source/vst/utility/parameterchanges.h"
#define HIRARI_HAS_VST3_PARAMETER_CHANGES 1
#else
#define HIRARI_HAS_VST3_PARAMETER_CHANGES 0
#endif
#include "public.sdk/source/common/memorystream.h"
#include "pluginterfaces/base/funknownimpl.h"
#include "pluginterfaces/vst/ivstaudioprocessor.h"
#include "pluginterfaces/vst/ivstcomponent.h"
#include "pluginterfaces/vst/ivsteditcontroller.h"
#include "pluginterfaces/gui/iplugview.h"
#include "pluginterfaces/gui/iplugviewcontentscalesupport.h"
#include "pluginterfaces/vst/ivstevents.h"
#include "pluginterfaces/vst/ivstmidicontrollers.h"

#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <algorithm>
#include <cstdint>
#include <memory>
#include <string>
#include <vector>
#include <limits>

#include "vst3_layout.hpp"

#if defined(HIRARI_HAS_ARA_SDK)
#include "ARAVST3.h"
#endif

namespace {
// Mailbox attached by the Runtime for the duration of a process call,
// probe session, or session bind; nullptr selects the synthesized-tone
// fallback in the ARA reader. The worker is single-threaded across
// these entry points, so a plain pointer plus atomic counters is
// sufficient. Declared outside the ARA guard so the plain VST3
// process path can attach without the ARA headers.
Hirari::Core::Plugins::SandboxProtocol::SharedAudioBlock* g_araMailbox = nullptr;
std::atomic<uint64_t> g_araSamplesServed{0};
std::atomic<uint32_t> g_araSourceChannels{1};
// Set by the model-update callbacks when the plug-in reports content
// changes; the process path harvests note segments when it sees this.
std::atomic<uint32_t> g_araModelChanged{0};
// Factory document-archive ID of the live session (owned by the
// plug-in factory), and the write extent of an in-flight archive
// store into the mailbox staging cells.
const char* g_araFactoryArchiveId = nullptr;
std::atomic<uint64_t> g_araArchiveWriteExtent{0};

// Opt-in diagnostic for ARA session/harvest bring-up (stderr only).
inline void araDebug(const char* what, long long value) {
    if (std::getenv("HIRARI_ARA_DEBUG")) {
        std::fprintf(stderr, "[hirari-ara] %s=%lld\n", what, value);
        std::fflush(stderr);
    }
}

// RAII attachment of the mailbox the audio-access reader serves from;
// restores the previous attachment on every exit path.
struct AraMailboxScope {
    Hirari::Core::Plugins::SandboxProtocol::SharedAudioBlock* previous;
    explicit AraMailboxScope(Hirari::Core::Plugins::SandboxProtocol::SharedAudioBlock* mailbox)
        : previous(g_araMailbox) {
        g_araMailbox = mailbox;
    }
    ~AraMailboxScope() { g_araMailbox = previous; }
    AraMailboxScope(const AraMailboxScope&) = delete;
    AraMailboxScope& operator=(const AraMailboxScope&) = delete;
};
} // namespace

#if defined(HIRARI_HAS_ARA_SDK)
namespace {

// Minimal ARA host controller tables, modeled on the official MiniHost
// example: mailbox-backed audio access and archiving, fixed
// 120 bpm / 4-4 musical context content, no-op model updates. The
// host publishes one window of region audio into the shared mailbox
// (`ara_audio_samples`); when no Runtime has attached a mailbox the
// reader falls back to a deterministic tone so probe sessions stay
// exercisable without a host.
constexpr ARA::ARASize kAraFakeSourceSamples = 240000; // 5 s at 48 kHz
constexpr double kAraFakeSourceRate = 48000.0;

ARA::ARAAudioReaderHostRef ARA_CALL araCreateAudioReader(
    ARA::ARAAudioAccessControllerHostRef, ARA::ARAAudioSourceHostRef, ARA::ARABool use64BitSamples) {
    return use64BitSamples ? reinterpret_cast<ARA::ARAAudioReaderHostRef>(21)
                           : reinterpret_cast<ARA::ARAAudioReaderHostRef>(20);
}

// The mailbox attachment, served counter, and RAII scope live above
// the ARA guard (see g_araMailbox) so the plain VST3 process path can
// attach unconditionally.

ARA::ARABool ARA_CALL araReadAudioSamples(ARA::ARAAudioAccessControllerHostRef,
                                          ARA::ARAAudioReaderHostRef readerRef,
                                          ARA::ARASamplePosition samplePosition,
                                          ARA::ARASampleCount samplesPerChannel,
                                          void* const buffers[]) {
    if (!buffers || !buffers[0]) return ARA::kARAFalse;
    const bool is64Bit = readerRef == reinterpret_cast<ARA::ARAAudioReaderHostRef>(21);
    // Host-published mailbox window first: positions inside
    // [araAudioStartFrame, +araAudioFrames) serve plane 0; everything
    // else is silence (the host owns the source extent). Without an
    // attached mailbox, fall back to the deterministic 440 Hz tone so
    // probe sessions remain exercisable without a host.
    const auto* mailbox = g_araMailbox;
    const uint64_t windowStart =
        mailbox ? mailbox->araAudioStartFrame.load(std::memory_order_acquire) : 0;
    const uint64_t windowFrames =
        mailbox ? mailbox->araAudioFrames.load(std::memory_order_acquire) : 0;
    const uint32_t windowChannels =
        mailbox ? mailbox->araAudioChannels.load(std::memory_order_acquire) : 1;
    // The buffers array carries one entry per declared source channel;
    // sessions publish that count in g_araSourceChannels at bind time.
    const uint32_t sourceChannels =
        std::max<uint32_t>(1, g_araSourceChannels.load(std::memory_order_relaxed));
    uint64_t servedNow = 0;
    for (ARA::ARASampleCount index = 0; index < samplesPerChannel; ++index) {
        const uint64_t position = static_cast<uint64_t>(samplePosition + index);
        const bool inWindow = mailbox && windowFrames > 0 && position >= windowStart &&
                              position - windowStart < windowFrames;
        if (inWindow) ++servedNow;
        for (uint32_t channel = 0; channel < sourceChannels; ++channel) {
            if (!buffers[channel]) continue;
            double value;
            if (mailbox) {
                if (inWindow) {
                    const uint32_t plane = (windowChannels >= 2 && channel == 1) ? 1 : 0;
                    value = static_cast<double>(mailbox->araAudioSamples[plane]
                                                           [static_cast<size_t>(position -
                                                                                 windowStart)]);
                } else {
                    value = 0.0;
                }
            } else {
                const double phase = 2.0 * 3.141592653589793 * 440.0 *
                                     static_cast<double>(position) / kAraFakeSourceRate;
                value = std::sin(phase) * 0.5;
            }
            if (is64Bit) {
                static_cast<double*>(buffers[channel])[index] = value;
            } else {
                static_cast<float*>(buffers[channel])[index] = static_cast<float>(value);
            }
        }
    }
    if (servedNow > 0) {
        g_araSamplesServed.fetch_add(servedNow, std::memory_order_relaxed);
    }
    return ARA::kARATrue;
}

void ARA_CALL araDestroyAudioReader(ARA::ARAAudioAccessControllerHostRef,
                                    ARA::ARAAudioReaderHostRef) {}

const ARA::ARAAudioAccessControllerInterface kAraAudioAccessInterface = {
    ARA_IMPLEMENTED_STRUCT_SIZE(ARAAudioAccessControllerInterface, destroyAudioReader),
    &araCreateAudioReader, &araReadAudioSamples, &araDestroyAudioReader};

ARA::ARASize ARA_CALL araGetArchiveSize(ARA::ARAArchivingControllerHostRef,
                                        ARA::ARAArchiveReaderHostRef) {
    const auto* mailbox = g_araMailbox;
    return mailbox ? static_cast<ARA::ARASize>(
                         mailbox->araArchiveSize.load(std::memory_order_acquire))
                   : 0;
}

ARA::ARABool ARA_CALL araReadBytesFromArchive(ARA::ARAArchivingControllerHostRef,
                                              ARA::ARAArchiveReaderHostRef, ARA::ARASize position,
                                              ARA::ARASize length, ARA::ARAByte buffer[]) {
    if (length == 0) return ARA::kARATrue;
    if (!buffer) return ARA::kARAFalse;
    const auto* mailbox = g_araMailbox;
    if (!mailbox) return ARA::kARAFalse;
    const uint64_t size = mailbox->araArchiveSize.load(std::memory_order_acquire);
    if (position > size || length > size - position) return ARA::kARAFalse;
    std::memcpy(buffer, &mailbox->araArchiveBytes[position], static_cast<size_t>(length));
    return ARA::kARATrue;
}

ARA::ARABool ARA_CALL araWriteBytesToArchive(ARA::ARAArchivingControllerHostRef,
                                             ARA::ARAArchiveWriterHostRef, ARA::ARASize position,
                                             ARA::ARASize length, const ARA::ARAByte buffer[]) {
    auto* mailbox = g_araMailbox;
    // Without an attached mailbox (probe sessions) writes are
    // discarded, mirroring the MiniHost stub behavior.
    if (!mailbox) return ARA::kARATrue;
    if (length == 0) return ARA::kARATrue;
    if (!buffer) return ARA::kARAFalse;
    const uint64_t end = static_cast<uint64_t>(position) + static_cast<uint64_t>(length);
    if (end < position ||
        end > Hirari::Core::Plugins::SandboxProtocol::kMaxAraArchiveBytes)
        return ARA::kARAFalse;
    const uint64_t extent = g_araArchiveWriteExtent.load(std::memory_order_relaxed);
    if (position > extent) {
        std::memset(&mailbox->araArchiveBytes[extent], 0,
                    static_cast<size_t>(position - extent));
    }
    std::memcpy(&mailbox->araArchiveBytes[position], buffer, static_cast<size_t>(length));
    if (end > extent) g_araArchiveWriteExtent.store(end, std::memory_order_relaxed);
    return ARA::kARATrue;
}

void ARA_CALL araNotifyArchivingProgress(ARA::ARAArchivingControllerHostRef, float) {}
void ARA_CALL araNotifyUnarchivingProgress(ARA::ARAArchivingControllerHostRef, float) {}

ARA::ARAPersistentID ARA_CALL araGetDocumentArchiveID(ARA::ARAArchivingControllerHostRef,
                                                      ARA::ARAArchiveReaderHostRef) {
    const auto* mailbox = g_araMailbox;
    if (mailbox) {
        const uint32_t len = mailbox->araArchiveIdLen.load(std::memory_order_acquire);
        if (len > 0 && len < Hirari::Core::Plugins::SandboxProtocol::kAraArchiveIdBytes) {
            return reinterpret_cast<const char*>(mailbox->araArchiveId);
        }
    }
    return g_araFactoryArchiveId;
}

const ARA::ARAArchivingControllerInterface kAraArchivingInterface = {
    ARA_IMPLEMENTED_STRUCT_SIZE(ARAArchivingControllerInterface, getDocumentArchiveID),
    &araGetArchiveSize, &araReadBytesFromArchive, &araWriteBytesToArchive,
    &araNotifyArchivingProgress, &araNotifyUnarchivingProgress, &araGetDocumentArchiveID};

const ARA::ARAContentBarSignature kAraSignature{4, 4, 0.0};
const ARA::ARAContentTempoEntry kAraTempoPoints[2] = {{0.0, 0.0}, {0.5, 1.0}};

ARA::ARABool ARA_CALL araIsMusicalContextContentAvailable(
    ARA::ARAContentAccessControllerHostRef, ARA::ARAMusicalContextHostRef, ARA::ARAContentType type) {
    return (type == ARA::kARAContentTypeTempoEntries ||
            type == ARA::kARAContentTypeBarSignatures)
               ? ARA::kARATrue
               : ARA::kARAFalse;
}

ARA::ARAContentGrade ARA_CALL araGetMusicalContextContentGrade(
    ARA::ARAContentAccessControllerHostRef, ARA::ARAMusicalContextHostRef, ARA::ARAContentType type) {
    return (type == ARA::kARAContentTypeTempoEntries ||
            type == ARA::kARAContentTypeBarSignatures)
               ? ARA::kARAContentGradeAdjusted
               : ARA::kARAContentGradeInitial;
}

ARA::ARAContentReaderHostRef ARA_CALL araCreateMusicalContextContentReader(
    ARA::ARAContentAccessControllerHostRef, ARA::ARAMusicalContextHostRef, ARA::ARAContentType type,
    const ARA::ARAContentTimeRange*) {
    if (type == ARA::kARAContentTypeTempoEntries)
        return reinterpret_cast<ARA::ARAContentReaderHostRef>(30);
    if (type == ARA::kARAContentTypeBarSignatures)
        return reinterpret_cast<ARA::ARAContentReaderHostRef>(31);
    return nullptr;
}

ARA::ARABool ARA_CALL araIsAudioSourceContentAvailable(ARA::ARAContentAccessControllerHostRef,
                                                       ARA::ARAAudioSourceHostRef,
                                                       ARA::ARAContentType) {
    return ARA::kARAFalse;
}

ARA::ARAContentGrade ARA_CALL araGetAudioSourceContentGrade(ARA::ARAContentAccessControllerHostRef,
                                                             ARA::ARAAudioSourceHostRef,
                                                             ARA::ARAContentType) {
    return ARA::kARAContentGradeInitial;
}

ARA::ARAContentReaderHostRef ARA_CALL araCreateAudioSourceContentReader(
    ARA::ARAContentAccessControllerHostRef, ARA::ARAAudioSourceHostRef, ARA::ARAContentType,
    const ARA::ARAContentTimeRange*) {
    return nullptr;
}

ARA::ARAInt32 ARA_CALL araGetContentReaderEventCount(ARA::ARAContentAccessControllerHostRef,
                                                     ARA::ARAContentReaderHostRef readerRef) {
    if (readerRef == reinterpret_cast<ARA::ARAContentReaderHostRef>(30)) return 2;
    if (readerRef == reinterpret_cast<ARA::ARAContentReaderHostRef>(31)) return 1;
    return 0;
}

const void* ARA_CALL araGetContentReaderDataForEvent(ARA::ARAContentAccessControllerHostRef,
                                                     ARA::ARAContentReaderHostRef readerRef,
                                                     ARA::ARAInt32 eventIndex) {
    if (readerRef == reinterpret_cast<ARA::ARAContentReaderHostRef>(30))
        return &kAraTempoPoints[eventIndex];
    if (readerRef == reinterpret_cast<ARA::ARAContentReaderHostRef>(31))
        return &kAraSignature;
    return nullptr;
}

void ARA_CALL araDestroyContentReader(ARA::ARAContentAccessControllerHostRef,
                                      ARA::ARAContentReaderHostRef) {}

const ARA::ARAContentAccessControllerInterface kAraContentAccessInterface = {
    ARA_IMPLEMENTED_STRUCT_SIZE(ARAContentAccessControllerInterface, destroyContentReader),
    &araIsMusicalContextContentAvailable, &araGetMusicalContextContentGrade,
    &araCreateMusicalContextContentReader, &araIsAudioSourceContentAvailable,
    &araGetAudioSourceContentGrade, &araCreateAudioSourceContentReader,
    &araGetContentReaderEventCount, &araGetContentReaderDataForEvent, &araDestroyContentReader};

void ARA_CALL araNotifyAnalysisProgress(ARA::ARAModelUpdateControllerHostRef,
                                        ARA::ARAAudioSourceHostRef, ARA::ARAAnalysisProgressState,
                                        float) {}
void ARA_CALL araNotifyAudioSourceContentChanged(ARA::ARAModelUpdateControllerHostRef,
                                                 ARA::ARAAudioSourceHostRef,
                                                 const ARA::ARAContentTimeRange*,
                                                 ARA::ARAContentUpdateFlags) {}
void ARA_CALL araNotifyAudioModificationContentChanged(ARA::ARAModelUpdateControllerHostRef,
                                                       ARA::ARAAudioModificationHostRef,
                                                       const ARA::ARAContentTimeRange*,
                                                       ARA::ARAContentUpdateFlags) {
    g_araModelChanged.store(1, std::memory_order_relaxed);
}
void ARA_CALL araNotifyPlaybackRegionContentChanged(ARA::ARAModelUpdateControllerHostRef,
                                                    ARA::ARAPlaybackRegionHostRef,
                                                    const ARA::ARAContentTimeRange*,
                                                    ARA::ARAContentUpdateFlags) {
    g_araModelChanged.store(1, std::memory_order_relaxed);
}
void ARA_CALL araNotifyDocumentDataChanged(ARA::ARAModelUpdateControllerHostRef) {
    g_araModelChanged.store(1, std::memory_order_relaxed);
}

const ARA::ARAModelUpdateControllerInterface kAraModelUpdateInterface = {
    ARA_IMPLEMENTED_STRUCT_SIZE(ARAModelUpdateControllerInterface, notifyDocumentDataChanged),
    &araNotifyAnalysisProgress, &araNotifyAudioSourceContentChanged,
    &araNotifyAudioModificationContentChanged, &araNotifyPlaybackRegionContentChanged,
    &araNotifyDocumentDataChanged};

} // namespace
#endif

namespace Hirari::Core::Plugins::SandboxVST3 {

// Host-side IPlugFrame for the native editor view (protocol v14
// resize handshake), modeled on the SDK EditorHost sample: the
// plug-in calls resizeView() when it wants a new size; we record
// the request in the mailbox (dirty flag stored last, Release) and,
// once the view is attached, complete the SDK handshake by calling
// IPlugView::onSize() in the same callstack so the plug-in resizes
// its platform representation. Runtime-owned member (not heap COM):
// addRef/release are no-ops returning a high constant, so plug-in
// IPtr copies of the frame can never destroy it; shutdown clears
// the frame on the view before removing it.
class EditorPlugFrame final : public Steinberg::IPlugFrame {
public:
    void setMailbox(SandboxProtocol::SharedAudioBlock* mailbox) { m_mailbox = mailbox; }
    void setViewAttached(bool attached) { m_viewAttached = attached; }

    Steinberg::tresult PLUGIN_API resizeView(Steinberg::IPlugView* view,
                                              Steinberg::ViewRect* newSize) override {
        if (!view || !newSize) return Steinberg::kInvalidArgument;
        const Steinberg::int32 width = newSize->getWidth();
        const Steinberg::int32 height = newSize->getHeight();
        if (width <= 0 || height <= 0) return Steinberg::kInvalidArgument;
        if (m_resizeInProgress) return Steinberg::kResultFalse;
        if (m_mailbox) {
            m_mailbox->araEditorRequestedWidth.store(static_cast<uint32_t>(width),
                                                     std::memory_order_relaxed);
            m_mailbox->araEditorRequestedHeight.store(static_cast<uint32_t>(height),
                                                      std::memory_order_relaxed);
            m_mailbox->araEditorResizeRequested.store(1, std::memory_order_release);
        }
        araDebug("editor_resize_requested_width", width);
        araDebug("editor_resize_requested_height", height);
        if (!m_viewAttached) return Steinberg::kResultOk;
        Steinberg::ViewRect current{};
        if (view->getSize(&current) != Steinberg::kResultOk) return Steinberg::kResultOk;
        if (current.getWidth() == width && current.getHeight() == height)
            return Steinberg::kResultOk;
        m_resizeInProgress = true;
        (void)view->onSize(newSize);
        m_resizeInProgress = false;
        return Steinberg::kResultOk;
    }

    Steinberg::tresult PLUGIN_API queryInterface(const Steinberg::TUID iid, void** obj) override {
        if (!obj) return Steinberg::kInvalidArgument;
        if (Steinberg::FUnknownPrivate::iidEqual(iid, Steinberg::IPlugFrame::iid) ||
            Steinberg::FUnknownPrivate::iidEqual(iid, Steinberg::FUnknown::iid)) {
            *obj = static_cast<Steinberg::IPlugFrame*>(this);
            addRef();
            return Steinberg::kResultOk;
        }
        return Steinberg::kNoInterface;
    }
    uint32_t PLUGIN_API addRef() override { return 1000; }
    uint32_t PLUGIN_API release() override { return 1000; }

private:
    SandboxProtocol::SharedAudioBlock* m_mailbox = nullptr;
    bool m_viewAttached = false;
    bool m_resizeInProgress = false;
};

class Runtime final {
public:
    Runtime() = default;
    Runtime(const Runtime&) = delete;
    Runtime& operator=(const Runtime&) = delete;
    ~Runtime() { shutdown(); }

    bool load(const char* path, double sampleRate, uint32_t maxFrames,
              SandboxProtocol::SharedAudioBlock* mailbox = nullptr) {
        return loadInternal(path, sampleRate, maxFrames, true, mailbox);
    }

    bool loadInternal(const char* path, double sampleRate, uint32_t maxFrames, bool activate,
                      SandboxProtocol::SharedAudioBlock* mailbox = nullptr) {
        shutdown();
        m_error.clear();
        if (!path || *path == '\0' || !std::isfinite(sampleRate) || sampleRate <= 0.0 || maxFrames == 0)
            return fail("invalid VST3 load arguments");

        std::string error;
        m_module = VST3::Hosting::Module::create(path, error);
        if (!m_module) return fail(error.empty() ? "VST3 module load failed" : error.c_str());

        for (const auto& info : m_module->getFactory().classInfos()) {
            if (info.category() == kVstAudioEffectClass) {
                m_classInfo = info;
                break;
            }
        }
        if (m_classInfo.ID() == VST3::UID{}) return fail("no VST3 audio effect class found");

        m_host = std::make_unique<Steinberg::Vst::HostApplication>();
        Steinberg::Vst::PluginContextFactory::instance().setPluginContext(m_host.get());
        m_provider = std::make_unique<Steinberg::Vst::PlugProvider>(m_module->getFactory(), m_classInfo, true);
        if (!m_provider->initialize()) return fail("VST3 component/controller initialization failed");
        m_component = m_provider->getComponentPtr();
        if (!m_component) return fail("VST3 component creation failed");
        m_processor = Steinberg::FUnknownPtr<Steinberg::Vst::IAudioProcessor>(m_component);
        if (!m_processor) return fail("VST3 IAudioProcessor interface unavailable");
        m_controller = Steinberg::FUnknownPtr<Steinberg::Vst::IEditController>(
            m_provider->getControllerPtr());

        m_sampleRate = sampleRate;
        m_maxFrames = maxFrames;
        if (!activate) {
            // ARA sessions bind before the first setActive (see
            // IPlugInEntryPoint2::bindToDocumentControllerWithRoles).
            return true;
        }
#if defined(HIRARI_HAS_ARA_SDK)
        // Live session: a host-enabled mailbox binds the document
        // controller now (before activation, per the ARA contract);
        // any bind failure falls back to plain VST3 processing.
        if (mailbox && mailbox->araSessionEnabled.load(std::memory_order_acquire) != 0) {
            (void)startAraSession(mailbox);
        }
#endif
        if (!activateForRender()) return false;
        if (mailbox && !araSessionActive() &&
            mailbox->araEditorParentHandle.load(std::memory_order_acquire) != 0) {
            runNativeEditorAttach(mailbox);
        }
        return true;
    }

    // Native editor attach: create the VST3 editor view and attach it
    // to the host-published parent handle (X11 Window ID on Linux,
    // NSView pointer on macOS). The view stays referenced in
    // m_editorView until shutdown removes it.
    void runNativeEditorAttach(SandboxProtocol::SharedAudioBlock* mailbox) {
        if (!mailbox || !m_controller) return;
        const uint64_t parent = mailbox->araEditorParentHandle.load(std::memory_order_acquire);
        if (parent == 0) return;
        Steinberg::FUnknownPtr<Steinberg::IPlugView> view(
            m_controller->createView(Steinberg::Vst::ViewType::kEditor));
        if (!view) {
            araDebug("editor_attach_no_view", 1);
            return;
        }
        mailbox->araEditorViewCreated.store(1, std::memory_order_relaxed);
#if defined(__APPLE__)
        const char* platformType = Steinberg::kPlatformTypeNSView;
#elif defined(__linux__)
        const char* platformType = Steinberg::kPlatformTypeX11EmbedWindowID;
#else
        (void)parent;
        return;
#endif
        if (view->isPlatformTypeSupported(platformType) != Steinberg::kResultOk) {
            araDebug("editor_attach_unsupported", 1);
            return;
        }
        // Resize handshake (protocol v14): install our IPlugFrame
        // BEFORE attached() so a resizeView() issued during attach
        // is captured instead of dropped, publish the preferred
        // size from getSize(), and refresh it after attach (the
        // plug-in may adjust its size while attaching, and may
        // answer a content-scale change with resizeView()). The
        // Windows platform branch above returns before this point,
        // unchanged.
        m_editorFrame.setMailbox(mailbox);
        m_editorFrame.setViewAttached(false);
        (void)view->setFrame(&m_editorFrame);
        publishEditorPreferredSize(mailbox, view.getInterface());
        // Content scale (protocol v14): forward the host-published
        // scale (0/nan = unknown: no call) to views implementing
        // IPlugViewContentScaleSupport. Works pre-attach per the SDK
        // contract; accepting plug-ins respond via resizeView().
        {
            const uint32_t scaleBits =
                mailbox->araEditorContentScaleBits.load(std::memory_order_acquire);
            float scale = 0.0f;
            if (scaleBits != 0) std::memcpy(&scale, &scaleBits, sizeof(scale));
            if (scaleBits != 0 && std::isfinite(scale) && scale > 0.0f) {
                Steinberg::FUnknownPtr<Steinberg::IPlugViewContentScaleSupport> scaleSupport(
                    view.getInterface());
                if (scaleSupport) (void)scaleSupport->setContentScaleFactor(scale);
            }
        }
        if (view->attached(reinterpret_cast<void*>(static_cast<uintptr_t>(parent)),
                           platformType) == Steinberg::kResultOk) {
            mailbox->araEditorViewAttached.store(1, std::memory_order_relaxed);
            m_editorFrame.setViewAttached(true);
            publishEditorPreferredSize(mailbox, view.getInterface());
            m_editorView = view;
        } else {
            araDebug("editor_attach_failed", 1);
            (void)view->setFrame(nullptr);
            m_editorFrame.setMailbox(nullptr);
        }
    }

    // Publishes getSize() as the preferred editor size (protocol
    // v14) and seeds requested from it when no explicit resizeView
    // request has been recorded yet, so host readers always have an
    // effective size. Seeding is not a plug-in resize request: the
    // dirty flag is left untouched.
    void publishEditorPreferredSize(SandboxProtocol::SharedAudioBlock* mailbox,
                                    Steinberg::IPlugView* view) {
        if (!mailbox || !view) return;
        Steinberg::ViewRect size{};
        if (view->getSize(&size) != Steinberg::kResultOk) return;
        const Steinberg::int32 width = size.getWidth();
        const Steinberg::int32 height = size.getHeight();
        if (width <= 0 || height <= 0) return;
        mailbox->araEditorPreferredWidth.store(static_cast<uint32_t>(width),
                                                std::memory_order_relaxed);
        mailbox->araEditorPreferredHeight.store(static_cast<uint32_t>(height),
                                                 std::memory_order_relaxed);
        if (mailbox->araEditorRequestedWidth.load(std::memory_order_relaxed) == 0 &&
            mailbox->araEditorRequestedHeight.load(std::memory_order_relaxed) == 0) {
            mailbox->araEditorRequestedWidth.store(static_cast<uint32_t>(width),
                                                   std::memory_order_relaxed);
            mailbox->araEditorRequestedHeight.store(static_cast<uint32_t>(height),
                                                    std::memory_order_relaxed);
        }
        araDebug("editor_preferred_width", width);
        araDebug("editor_preferred_height", height);
    }

    // Bus activation + processing setup shared by load() and the ARA
    // session probe (which activates only after binding).
    bool activateForRender() {
        for (int32_t bus = 0; bus < m_component->getBusCount(Steinberg::Vst::kAudio, Steinberg::Vst::kInput); ++bus)
            m_component->activateBus(Steinberg::Vst::kAudio, Steinberg::Vst::kInput, bus, true);
        for (int32_t bus = 0; bus < m_component->getBusCount(Steinberg::Vst::kAudio, Steinberg::Vst::kOutput); ++bus)
            m_component->activateBus(Steinberg::Vst::kAudio, Steinberg::Vst::kOutput, bus, true);
        if (!m_processData.prepare(*m_component, static_cast<Steinberg::int32>(m_maxFrames), Steinberg::Vst::kSample32))
            return fail("VST3 process buffer preparation failed");

        Steinberg::Vst::ProcessSetup setup{Steinberg::Vst::kRealtime, Steinberg::Vst::kSample32,
                                           static_cast<Steinberg::int32>(m_maxFrames), m_sampleRate};
        if (m_processor->setupProcessing(setup) != Steinberg::kResultOk)
            return fail("VST3 setupProcessing failed");
        if (m_component->setActive(true) != Steinberg::kResultOk)
            return fail("VST3 component activation failed");
        // Some valid VST3 processors return kNotImplemented here while still
        // accepting process calls. The SDK hosting example deliberately does
        // not reject that result; keep the same compatibility behavior.
        (void)m_processor->setProcessing(true);
        m_ready = true;
        return true;
    }

    // ARA factory discovery: queries the component for the
    // ARA::IPlugInEntryPoint extension and reads its factory
    // identity + supported API generation range. Returns false for
    // non-ARA plug-ins (and when built without the ARA headers).
    bool araFactoryInfo(std::string& factoryId, uint32_t& lowest, uint32_t& highest) {
#if defined(HIRARI_HAS_ARA_SDK)
        auto entryPoint = araEntryPoint();
        if (!entryPoint) return false;
        const ARA::ARAFactory* factory = entryPoint->getFactory();
        if (!factory || !factory->factoryID) return false;
        factoryId = factory->factoryID;
        lowest = static_cast<uint32_t>(factory->lowestSupportedApiGeneration);
        highest = static_cast<uint32_t>(factory->highestSupportedApiGeneration);
        return true;
#else
        (void)factoryId;
        (void)lowest;
        (void)highest;
        return false;
#endif
    }

    // Full ARA session probe: loads a fresh unactivated instance,
    // initializes ARA, creates a document (musical context, region
    // sequence, audio source + modification, playback region) with
    // the host tables above, binds the instance with the playback
    // renderer role, then tears everything down in MiniHost order.
    // Returns true only when the bind produced an extension instance.
    bool araProbeSession(const char* path, std::string& factoryId, uint32_t& lowest,
                         uint32_t& highest, uint32_t& renderedFrames, double& outputEnergy,
                         SandboxProtocol::SharedAudioBlock* mailbox,
                         uint64_t& samplesServed) {
        renderedFrames = 0;
        outputEnergy = 0.0;
        samplesServed = 0;
#if defined(HIRARI_HAS_ARA_SDK)
        if (!loadInternal(path, 48000.0, 512, false)) return false;
        // Serve audio-access reads from the host-published mailbox
        // window for the whole session (nullptr keeps the tone).
        AraMailboxScope araScope(mailbox);
        g_araSamplesServed.store(0, std::memory_order_relaxed);
        g_araSourceChannels.store(1, std::memory_order_relaxed);
        auto entryPoint = araEntryPoint();
        const ARA::ARAFactory* factory = entryPoint ? entryPoint->getFactory() : nullptr;
        if (!factory || !factory->factoryID) {
            shutdown();
            return false;
        }
        factoryId = factory->factoryID;
        lowest = static_cast<uint32_t>(factory->lowestSupportedApiGeneration);
        highest = static_cast<uint32_t>(factory->highestSupportedApiGeneration);
        const uint32_t desired = std::clamp<uint32_t>(
            static_cast<uint32_t>(ARA::kARAAPIGeneration_2_0_Final), lowest, highest);
        ARA::ARAInterfaceConfiguration configuration{};
        configuration.structSize =
            ARA_IMPLEMENTED_STRUCT_SIZE(ARAInterfaceConfiguration, assertFunctionAddress);
        configuration.desiredApiGeneration = static_cast<ARA::ARAAPIGeneration>(desired);
        configuration.assertFunctionAddress = nullptr;
        factory->initializeARAWithConfiguration(&configuration);

        ARA::ARADocumentControllerHostInstance hostInstance{};
        hostInstance.structSize = ARA_IMPLEMENTED_STRUCT_SIZE(ARADocumentControllerHostInstance, playbackControllerInterface);
        hostInstance.audioAccessControllerHostRef =
            reinterpret_cast<ARA::ARAAudioAccessControllerHostRef>(10);
        hostInstance.audioAccessControllerInterface = &kAraAudioAccessInterface;
        hostInstance.archivingControllerHostRef =
            reinterpret_cast<ARA::ARAArchivingControllerHostRef>(11);
        hostInstance.archivingControllerInterface = &kAraArchivingInterface;
        hostInstance.contentAccessControllerHostRef =
            reinterpret_cast<ARA::ARAContentAccessControllerHostRef>(12);
        hostInstance.contentAccessControllerInterface = &kAraContentAccessInterface;
        hostInstance.modelUpdateControllerHostRef =
            reinterpret_cast<ARA::ARAModelUpdateControllerHostRef>(13);
        hostInstance.modelUpdateControllerInterface = &kAraModelUpdateInterface;
        hostInstance.playbackControllerHostRef = nullptr;
        hostInstance.playbackControllerInterface = nullptr;

        ARA::ARADocumentProperties documentProperties{};
        documentProperties.structSize =
            ARA_IMPLEMENTED_STRUCT_SIZE(ARADocumentProperties, name);
        documentProperties.name = "Hirari document";
        const ARA::ARADocumentControllerInstance* documentInstance =
            factory->createDocumentControllerWithDocument(&hostInstance, &documentProperties);
        if (!documentInstance || !documentInstance->documentControllerInterface) {
            samplesServed = g_araSamplesServed.load(std::memory_order_relaxed);
            factory->uninitializeARA();
            shutdown();
            return false;
        }
        const auto* documentInterface = documentInstance->documentControllerInterface;
        const auto documentRef = documentInstance->documentControllerRef;

        documentInterface->beginEditing(documentRef);
        ARA::ARAMusicalContextProperties contextProperties{};
        contextProperties.structSize =
            ARA_IMPLEMENTED_STRUCT_SIZE(ARAMusicalContextProperties, color);
        const auto contextRef = documentInterface->createMusicalContext(
            documentRef, reinterpret_cast<ARA::ARAMusicalContextHostRef>(3),
            &contextProperties);
        ARA::ARARegionSequenceProperties sequenceProperties{};
        sequenceProperties.structSize =
            ARA_IMPLEMENTED_STRUCT_SIZE(ARARegionSequenceProperties, color);
        sequenceProperties.name = "Track 1";
        sequenceProperties.musicalContextRef = contextRef;
        const auto sequenceRef = documentInterface->createRegionSequence(
            documentRef, reinterpret_cast<ARA::ARARegionSequenceHostRef>(4),
            &sequenceProperties);
        ARA::ARAAudioSourceProperties sourceProperties{};
        sourceProperties.structSize =
            ARA_IMPLEMENTED_STRUCT_SIZE(ARAAudioSourceProperties, merits64BitSamples);
        sourceProperties.name = "Hirari source";
        sourceProperties.persistentID = "hirariSourceID";
        sourceProperties.sampleCount = kAraFakeSourceSamples;
        sourceProperties.sampleRate = kAraFakeSourceRate;
        sourceProperties.channelCount = 1;
        sourceProperties.merits64BitSamples = ARA::kARAFalse;
        sourceProperties.channelArrangementDataType = ARA::kARAChannelArrangementUndefined;
        sourceProperties.channelArrangement = nullptr;
        const auto sourceRef = documentInterface->createAudioSource(
            documentRef, reinterpret_cast<ARA::ARAAudioSourceHostRef>(1), &sourceProperties);
        ARA::ARAAudioModificationProperties modificationProperties{};
        modificationProperties.structSize =
            ARA_IMPLEMENTED_STRUCT_SIZE(ARAAudioModificationProperties, persistentID);
        modificationProperties.name = "Hirari modification";
        modificationProperties.persistentID = "hirariModificationID";
        const auto modificationRef = documentInterface->createAudioModification(
            documentRef, sourceRef,
            reinterpret_cast<ARA::ARAAudioModificationHostRef>(2), &modificationProperties);
        ARA::ARAPlaybackRegionProperties playbackProperties{};
        playbackProperties.structSize =
            ARA_IMPLEMENTED_STRUCT_SIZE(ARAPlaybackRegionProperties, color);
        playbackProperties.transformationFlags = ARA::kARAPlaybackTransformationNoChanges;
        playbackProperties.startInModificationTime = 0.0;
        playbackProperties.durationInModificationTime = 5.0;
        playbackProperties.startInPlaybackTime = 0.0;
        playbackProperties.durationInPlaybackTime = 5.0;
        playbackProperties.regionSequenceRef = sequenceRef;
        playbackProperties.name = "Hirari playback region";
        const auto playbackRef = documentInterface->createPlaybackRegion(
            documentRef, modificationRef,
            reinterpret_cast<ARA::ARAPlaybackRegionHostRef>(5), &playbackProperties);
        documentInterface->endEditing(documentRef);
        documentInterface->enableAudioSourceSamplesAccess(documentRef, sourceRef,
                                                          ARA::kARATrue);

        const ARA::ARAPlugInExtensionInstance* bound = nullptr;
        {
            ARA::IPlugInEntryPoint2* rawEntryPoint2 = nullptr;
            Steinberg::FUnknownPtr<ARA::IPlugInEntryPoint2> entryPoint2;
            if (m_component->queryInterface(ARA::IPlugInEntryPoint2::iid,
                                             reinterpret_cast<void**>(&rawEntryPoint2)) ==
                    Steinberg::kResultOk &&
                rawEntryPoint2) {
                entryPoint2 = Steinberg::FUnknownPtr<ARA::IPlugInEntryPoint2>(rawEntryPoint2);
                bound = entryPoint2->bindToDocumentControllerWithRoles(
                    documentRef,
                    static_cast<ARA::ARAPlugInInstanceRoleFlags>(
                        ARA::kARAPlaybackRendererRole | ARA::kARAEditorRendererRole |
                        ARA::kARAEditorViewRole),
                    static_cast<ARA::ARAPlugInInstanceRoleFlags>(ARA::kARAPlaybackRendererRole |
                                                     ARA::kARAEditorRendererRole |
                                                     ARA::kARAEditorViewRole));
            } else {
                bound = entryPoint->bindToDocumentController(documentRef);
            }
        }
        const bool bound_ok = bound != nullptr;

        // Playback rendering proof: attach the playback region while
        // rendering is disabled (the plug-in validates this order),
        // then activate and process ten blocks. The audio reader above
        // feeds the plug-in's own analysis/render path exactly like a
        // host serving samples (mailbox window, or tone fallback).
        if (bound_ok && bound->playbackRendererInterface) {
            bound->playbackRendererInterface->addPlaybackRegion(
                bound->playbackRendererRef, playbackRef);
        }
        if (bound_ok && activateForRender()) {
            m_events.clear();
            m_outputEvents.clear();
            m_processData.inputEvents = &m_events;
            m_processData.outputEvents = &m_outputEvents;
            m_processData.inputParameterChanges = nullptr;
            m_processData.outputParameterChanges = nullptr;
            m_processData.numSamples = 128;
            // ARA playback rendering reads the transport context: give
            // the processor a minimal valid one (120 bpm, 4/4) instead
            // of the null context the mailbox process path tolerates.
            Steinberg::Vst::ProcessContext context{};
            context.state = Steinberg::Vst::ProcessContext::kPlaying |
                            Steinberg::Vst::ProcessContext::kTempoValid |
                            Steinberg::Vst::ProcessContext::kTimeSigValid |
                            Steinberg::Vst::ProcessContext::kBarPositionValid |
                            Steinberg::Vst::ProcessContext::kProjectTimeMusicValid;
            context.sampleRate = m_sampleRate;
            context.tempo = 120.0;
            context.timeSigNumerator = 4;
            context.timeSigDenominator = 4;
            context.projectTimeSamples = 0;
            context.projectTimeMusic = 0.0;
            context.barPositionMusic = 0.0;
            m_processData.processContext = &context;
            for (int32_t bus = 0; bus < m_processData.numInputs; ++bus) {
                for (int32_t channel = 0; channel < m_processData.inputs[bus].numChannels; ++channel) {
                    Steinberg::Vst::AudioBusBuffers& buffers = m_processData.inputs[bus];
                    if (buffers.channelBuffers32 && buffers.channelBuffers32[channel]) {
                        std::fill_n(buffers.channelBuffers32[channel], 128, 0.0f);
                    }
                }
            }
            for (int32_t block = 0; block < 10; ++block) {
                context.projectTimeSamples = static_cast<Steinberg::int64>(block) * 128;
                context.projectTimeMusic =
                    static_cast<double>(context.projectTimeSamples) / m_sampleRate * 2.0;
                context.barPositionMusic =
                    std::floor(context.projectTimeMusic / 4.0) * 4.0;
                if (m_processor->process(m_processData) != Steinberg::kResultOk) break;
                renderedFrames += 128;
                if (m_processData.numOutputs > 0 && m_processData.outputs[0].channelBuffers32) {
                    for (int32_t channel = 0; channel < m_processData.outputs[0].numChannels; ++channel) {
                        const float* samples = m_processData.outputs[0].channelBuffers32[channel];
                        if (!samples) continue;
                        for (int32_t index = 0; index < 128; ++index) {
                            outputEnergy += std::fabs(static_cast<double>(samples[index]));
                        }
                    }
                }
            }
            if (m_processor) (void)m_processor->setProcessing(false);
            if (m_component) (void)m_component->setActive(false);
            m_ready = false;
            if (bound->playbackRendererInterface) {
                bound->playbackRendererInterface->removePlaybackRegion(
                    bound->playbackRendererRef, playbackRef);
            }
        }

        // Teardown in MiniHost order: component first, then document.
        entryPoint = nullptr;
        shutdown();
        documentInterface->enableAudioSourceSamplesAccess(documentRef, sourceRef,
                                                          ARA::kARAFalse);
        documentInterface->beginEditing(documentRef);
        documentInterface->destroyPlaybackRegion(documentRef, playbackRef);
        documentInterface->destroyAudioModification(documentRef, modificationRef);
        documentInterface->destroyAudioSource(documentRef, sourceRef);
        documentInterface->destroyRegionSequence(documentRef, sequenceRef);
        documentInterface->destroyMusicalContext(documentRef, contextRef);
        documentInterface->endEditing(documentRef);
        documentInterface->destroyDocumentController(documentRef);
        factory->uninitializeARA();
        samplesServed = g_araSamplesServed.load(std::memory_order_relaxed);
        return bound_ok;
#else
        (void)path;
        (void)factoryId;
        (void)lowest;
        (void)highest;
        (void)mailbox;
        return false;
#endif
    }

#if defined(HIRARI_HAS_ARA_SDK)
    bool araSessionActive() const noexcept { return m_araSessionActive; }
#else
    bool araSessionActive() const noexcept { return false; }
#endif

#if defined(HIRARI_HAS_ARA_SDK)
    // Live ARA session: creates the bound region's document from the
    // host-published mailbox metadata and binds this instance with
    // the playback renderer role primary (editor renderer/view roles
    // requested too; view creation awaits host window embedding).
    // Returns false without disturbing plain VST3 processing.
    bool startAraSession(SandboxProtocol::SharedAudioBlock* mailbox) {
        if (m_araSessionActive || !mailbox || !m_component) return false;
        // Attach for the session lifetime: plug-in analysis threads
        // read samples through this pointer between process blocks.
        m_araMailbox = mailbox;
        g_araMailbox = mailbox;
        uint64_t sampleCount = mailbox->araSourceSampleCount.load(std::memory_order_acquire);
        if (sampleCount == 0) sampleCount = static_cast<uint64_t>(kAraFakeSourceSamples);
        const uint64_t rateBits = mailbox->araSourceSampleRateBits.load(std::memory_order_acquire);
        double rate = 0.0;
        std::memcpy(&rate, &rateBits, sizeof(rate));
        if (!std::isfinite(rate) || rate < 8000.0 || rate > 384000.0) rate = kAraFakeSourceRate;
        const uint32_t metaChannels = mailbox->araSourceChannels.load(std::memory_order_acquire);
        const uint32_t channels = metaChannels >= 2 ? 2 : 1;
        m_araSourceRate = rate;
        m_araSourceSampleCount = sampleCount;

        m_araEntryPoint = araEntryPoint();
        if (!m_araEntryPoint) {
            stopAraSession();
            return false;
        }
        const ARA::ARAFactory* factory = m_araEntryPoint->getFactory();
        if (!factory || !factory->factoryID) {
            m_araEntryPoint = nullptr;
            stopAraSession();
            return false;
        }
        m_araFactory = factory;
        g_araFactoryArchiveId = factory->documentArchiveID;
        const uint32_t desired = std::clamp<uint32_t>(
            static_cast<uint32_t>(ARA::kARAAPIGeneration_2_0_Final),
            static_cast<uint32_t>(factory->lowestSupportedApiGeneration),
            static_cast<uint32_t>(factory->highestSupportedApiGeneration));
        ARA::ARAInterfaceConfiguration configuration{};
        configuration.structSize =
            ARA_IMPLEMENTED_STRUCT_SIZE(ARAInterfaceConfiguration, assertFunctionAddress);
        configuration.desiredApiGeneration = static_cast<ARA::ARAAPIGeneration>(desired);
        configuration.assertFunctionAddress = nullptr;
        factory->initializeARAWithConfiguration(&configuration);

        ARA::ARADocumentControllerHostInstance hostInstance{};
        hostInstance.structSize =
            ARA_IMPLEMENTED_STRUCT_SIZE(ARADocumentControllerHostInstance, playbackControllerInterface);
        hostInstance.audioAccessControllerHostRef =
            reinterpret_cast<ARA::ARAAudioAccessControllerHostRef>(10);
        hostInstance.audioAccessControllerInterface = &kAraAudioAccessInterface;
        hostInstance.archivingControllerHostRef =
            reinterpret_cast<ARA::ARAArchivingControllerHostRef>(11);
        hostInstance.archivingControllerInterface = &kAraArchivingInterface;
        hostInstance.contentAccessControllerHostRef =
            reinterpret_cast<ARA::ARAContentAccessControllerHostRef>(12);
        hostInstance.contentAccessControllerInterface = &kAraContentAccessInterface;
        hostInstance.modelUpdateControllerHostRef =
            reinterpret_cast<ARA::ARAModelUpdateControllerHostRef>(13);
        hostInstance.modelUpdateControllerInterface = &kAraModelUpdateInterface;
        hostInstance.playbackControllerHostRef = nullptr;
        hostInstance.playbackControllerInterface = nullptr;

        ARA::ARADocumentProperties documentProperties{};
        documentProperties.structSize =
            ARA_IMPLEMENTED_STRUCT_SIZE(ARADocumentProperties, name);
        documentProperties.name = "Hirari document";
        m_araDocument =
            factory->createDocumentControllerWithDocument(&hostInstance, &documentProperties);
        if (!m_araDocument || !m_araDocument->documentControllerInterface) {
            stopAraSession();
            return false;
        }
        const auto* documentInterface = m_araDocument->documentControllerInterface;
        m_araDocumentRef = m_araDocument->documentControllerRef;

        documentInterface->beginEditing(m_araDocumentRef);
        ARA::ARAMusicalContextProperties contextProperties{};
        contextProperties.structSize =
            ARA_IMPLEMENTED_STRUCT_SIZE(ARAMusicalContextProperties, color);
        m_araContextRef = documentInterface->createMusicalContext(
            m_araDocumentRef, reinterpret_cast<ARA::ARAMusicalContextHostRef>(3), &contextProperties);
        ARA::ARARegionSequenceProperties sequenceProperties{};
        sequenceProperties.structSize =
            ARA_IMPLEMENTED_STRUCT_SIZE(ARARegionSequenceProperties, color);
        sequenceProperties.name = "Track 1";
        sequenceProperties.musicalContextRef = m_araContextRef;
        m_araSequenceRef = documentInterface->createRegionSequence(
            m_araDocumentRef, reinterpret_cast<ARA::ARARegionSequenceHostRef>(4),
            &sequenceProperties);
        ARA::ARAAudioSourceProperties sourceProperties{};
        sourceProperties.structSize =
            ARA_IMPLEMENTED_STRUCT_SIZE(ARAAudioSourceProperties, merits64BitSamples);
        sourceProperties.name = "Hirari source";
        sourceProperties.persistentID = "hirariSourceID";
        sourceProperties.sampleCount = static_cast<ARA::ARASampleCount>(sampleCount);
        sourceProperties.sampleRate = rate;
        sourceProperties.channelCount = static_cast<ARA::ARAInt32>(channels);
        sourceProperties.merits64BitSamples = ARA::kARAFalse;
        sourceProperties.channelArrangementDataType = ARA::kARAChannelArrangementUndefined;
        sourceProperties.channelArrangement = nullptr;
        m_araSourceRef = documentInterface->createAudioSource(
            m_araDocumentRef, reinterpret_cast<ARA::ARAAudioSourceHostRef>(1), &sourceProperties);
        ARA::ARAAudioModificationProperties modificationProperties{};
        modificationProperties.structSize =
            ARA_IMPLEMENTED_STRUCT_SIZE(ARAAudioModificationProperties, persistentID);
        modificationProperties.name = "Hirari modification";
        modificationProperties.persistentID = "hirariModificationID";
        m_araModificationRef = documentInterface->createAudioModification(
            m_araDocumentRef, m_araSourceRef,
            reinterpret_cast<ARA::ARAAudioModificationHostRef>(2), &modificationProperties);
        const double durationSeconds =
            rate > 0.0 ? static_cast<double>(sampleCount) / rate : 0.0;
        ARA::ARAPlaybackRegionProperties playbackProperties{};
        playbackProperties.structSize =
            ARA_IMPLEMENTED_STRUCT_SIZE(ARAPlaybackRegionProperties, color);
        playbackProperties.transformationFlags = ARA::kARAPlaybackTransformationNoChanges;
        playbackProperties.startInModificationTime = 0.0;
        playbackProperties.durationInModificationTime = durationSeconds;
        playbackProperties.startInPlaybackTime = 0.0;
        playbackProperties.durationInPlaybackTime = durationSeconds;
        playbackProperties.regionSequenceRef = m_araSequenceRef;
        playbackProperties.name = "Hirari playback region";
        m_araPlaybackRef = documentInterface->createPlaybackRegion(
            m_araDocumentRef, m_araModificationRef,
            reinterpret_cast<ARA::ARAPlaybackRegionHostRef>(5), &playbackProperties);
        // Restore the host-persisted archive into the rebuilt graph
        // (same editing session, per the ARA contract) when present.
        {
            const uint32_t archiveSize =
                mailbox->araArchiveSize.load(std::memory_order_acquire);
            if (archiveSize > 0 &&
                documentInterface->structSize >=
                    ARA_IMPLEMENTED_STRUCT_SIZE(ARADocumentControllerInterface,
                                                restoreObjectsFromArchive) &&
                documentInterface->restoreObjectsFromArchive) {
                const ARA::ARABool restored = documentInterface->restoreObjectsFromArchive(
                    m_araDocumentRef, reinterpret_cast<ARA::ARAArchiveReaderHostRef>(31), nullptr);
                mailbox->araArchiveRestoreOk.store(restored == ARA::kARATrue ? 1 : 0,
                                                   std::memory_order_relaxed);
                araDebug("archive_restore_ok", restored == ARA::kARATrue ? 1 : 0);
                araDebug("archive_restore_size", static_cast<long long>(archiveSize));
            }
        }
        documentInterface->endEditing(m_araDocumentRef);
        documentInterface->enableAudioSourceSamplesAccess(m_araDocumentRef, m_araSourceRef,
                                                          ARA::kARATrue);

        const ARA::ARAPlugInExtensionInstance* bound = nullptr;
        {
            ARA::IPlugInEntryPoint2* rawEntryPoint2 = nullptr;
            if (m_component->queryInterface(ARA::IPlugInEntryPoint2::iid,
                                             reinterpret_cast<void**>(&rawEntryPoint2)) ==
                    Steinberg::kResultOk &&
                rawEntryPoint2) {
                m_araEntryPoint2 =
                    Steinberg::FUnknownPtr<ARA::IPlugInEntryPoint2>(rawEntryPoint2);
                araDebug("bind_entrypoint2", 1);
                bound = m_araEntryPoint2->bindToDocumentControllerWithRoles(
                    m_araDocumentRef,
                    static_cast<ARA::ARAPlugInInstanceRoleFlags>(
                        ARA::kARAPlaybackRendererRole | ARA::kARAEditorRendererRole |
                        ARA::kARAEditorViewRole),
                    static_cast<ARA::ARAPlugInInstanceRoleFlags>(ARA::kARAPlaybackRendererRole |
                                                     ARA::kARAEditorRendererRole |
                                                     ARA::kARAEditorViewRole));
            } else {
                araDebug("bind_entrypoint2", 0);
                bound = m_araEntryPoint->bindToDocumentController(m_araDocumentRef);
            }
        }
        if (!bound) {
            stopAraSession();
            return false;
        }
        m_araBound = bound;
        m_araSessionActive = true;
        g_araSourceChannels.store(channels, std::memory_order_relaxed);
        // Attach while rendering is still disabled (bind-time order).
        if (bound->playbackRendererInterface) {
            bound->playbackRendererInterface->addPlaybackRegion(
                bound->playbackRendererRef, m_araPlaybackRef);
        }
        // Editor-view role path: the plug-in library created the view
        // object at bind because we assigned the role. Report it,
        // deliver the initial host selection, and create the native
        // VST3 view in-sandbox — attaching it to the host-published
        // parent handle when one is offered.
        araDebug("editor_view_interface_null", bound->editorViewInterface ? 0 : 1);
        araDebug("editor_renderer_interface_null", bound->editorRendererInterface ? 0 : 1);
        araDebug("editor_view_struct_size",
                 static_cast<long long>(bound->structSize));
        araDebug("editor_view_ref_null", bound->editorViewRef ? 0 : 1);
        if (bound->editorViewInterface && bound->editorViewRef) {
            mailbox->araEditorViewAvailable.store(1, std::memory_order_relaxed);
            const auto* viewIf = bound->editorViewInterface;
            if (viewIf->structSize >=
                ARA_IMPLEMENTED_STRUCT_SIZE(ARAEditorViewInterface, notifyHideRegionSequences)) {
                ARA::ARAViewSelection selection{};
                selection.structSize = ARA_IMPLEMENTED_STRUCT_SIZE(ARAViewSelection, timeRange);
                selection.playbackRegionRefsCount = 1;
                selection.playbackRegionRefs = &m_araPlaybackRef;
                selection.regionSequenceRefsCount = 1;
                selection.regionSequenceRefs = &m_araSequenceRef;
                selection.timeRange = nullptr;
                if (viewIf->notifySelection) {
                    viewIf->notifySelection(bound->editorViewRef, &selection);
                }
                if (viewIf->notifyHideRegionSequences) {
                    viewIf->notifyHideRegionSequences(bound->editorViewRef, 0, nullptr);
                }
                mailbox->araEditorSelectionNotified.store(1, std::memory_order_relaxed);
            }
        }
        if (mailbox->araEditorParentHandle.load(std::memory_order_acquire) != 0) {
            runNativeEditorAttach(mailbox);
        } else if (m_controller) {
            Steinberg::FUnknownPtr<Steinberg::IPlugView> nativeView(
                m_controller->createView(Steinberg::Vst::ViewType::kEditor));
            araDebug("editor_native_view_null", nativeView ? 0 : 1);
            if (nativeView) {
                mailbox->araEditorViewCreated.store(1, std::memory_order_relaxed);
                // Detached size probe (protocol v14): same frame +
                // preferred-size publish as the attach path, minus
                // attached()/content-scale (the view is discarded).
                m_editorFrame.setMailbox(mailbox);
                m_editorFrame.setViewAttached(false);
                (void)nativeView->setFrame(&m_editorFrame);
                publishEditorPreferredSize(mailbox, nativeView.getInterface());
                (void)nativeView->setFrame(nullptr);
                m_editorFrame.setMailbox(nullptr);
                // Never attached in-sandbox; releasing the reference
                // is the complete teardown for a detached view.
                nativeView = nullptr;
            }
        }
        return true;
    }

    // Tears the live session down in MiniHost order. Safe to call when
    // no session (or a partially built one) exists.
    void stopAraSession() {
        const ARA::ARADocumentControllerInterface* documentInterface =
            m_araDocument ? m_araDocument->documentControllerInterface : nullptr;
        if (m_araBound && m_araBound->playbackRendererInterface && m_araPlaybackRef) {
            m_araBound->playbackRendererInterface->removePlaybackRegion(
                m_araBound->playbackRendererRef, m_araPlaybackRef);
        }
        if (documentInterface && m_araDocumentRef) {
            documentInterface->enableAudioSourceSamplesAccess(m_araDocumentRef, m_araSourceRef,
                                                              ARA::kARAFalse);
            documentInterface->beginEditing(m_araDocumentRef);
            if (m_araPlaybackRef)
                documentInterface->destroyPlaybackRegion(m_araDocumentRef, m_araPlaybackRef);
            if (m_araModificationRef)
                documentInterface->destroyAudioModification(m_araDocumentRef,
                                                            m_araModificationRef);
            if (m_araSourceRef)
                documentInterface->destroyAudioSource(m_araDocumentRef, m_araSourceRef);
            if (m_araSequenceRef)
                documentInterface->destroyRegionSequence(m_araDocumentRef, m_araSequenceRef);
            if (m_araContextRef)
                documentInterface->destroyMusicalContext(m_araDocumentRef, m_araContextRef);
            documentInterface->endEditing(m_araDocumentRef);
            documentInterface->destroyDocumentController(m_araDocumentRef);
        }
        if (m_araFactory) {
            m_araFactory->uninitializeARA();
        }
        m_araEntryPoint2 = nullptr;
        m_araEntryPoint = nullptr;
        m_araFactory = nullptr;
        m_araDocument = nullptr;
        m_araBound = nullptr;
        m_araDocumentRef = nullptr;
        m_araContextRef = nullptr;
        m_araSequenceRef = nullptr;
        m_araSourceRef = nullptr;
        m_araModificationRef = nullptr;
        m_araPlaybackRef = nullptr;
        m_araSessionActive = false;
        m_araAnalysisRequested = false;
        if (g_araMailbox == m_araMailbox) g_araMailbox = nullptr;
        m_araMailbox = nullptr;
        g_araFactoryArchiveId = nullptr;
        g_araArchiveWriteExtent.store(0, std::memory_order_relaxed);
        g_araSourceChannels.store(1, std::memory_order_relaxed);
    }

    // Copies the plug-in's analyzed notes (kARAContentTypeNotes on the
    // modification) into the mailbox staging snapshot and publishes
    // the count. Called from the process path when the host requests
    // a harvest or the plug-in reports model changes.
    void harvestAraNoteSegments(SandboxProtocol::SharedAudioBlock& shared) {
        araDebug("harvest_enter", m_araSessionActive ? 1 : 0);
        uint32_t written = 0;
        if (m_araSessionActive && m_araDocument && m_araModificationRef) {
            const auto* docIf = m_araDocument->documentControllerInterface;
            // Analysis is host-driven: request note analysis once; the
            // plug-in runs it asynchronously off the audio-access
            // reader and later harvests see the completed content.
            // Prefer a pitched (monophonic/polyphonic) algorithm when
            // the plug-in offers one: the factory default may be an
            // unpitched placeholder whose notes carry no pitch.
            if (docIf && !m_araAnalysisRequested && m_araSourceRef &&
                docIf->structSize >=
                    ARA_IMPLEMENTED_STRUCT_SIZE(ARADocumentControllerInterface,
                                                requestProcessingAlgorithmForAudioSource) &&
                docIf->getProcessingAlgorithmsCount && docIf->getProcessingAlgorithmProperties &&
                docIf->requestProcessingAlgorithmForAudioSource) {
                const int32_t algoCount = docIf->getProcessingAlgorithmsCount(m_araDocumentRef);
                int32_t chosen = -1;
                const char* prefs[] = {"monophonic", "polyphonic", "pseudo"};
                for (const char* pref : prefs) {
                    for (int32_t i = 0; i < algoCount && chosen < 0; ++i) {
                        const auto* props = docIf->getProcessingAlgorithmProperties(
                            m_araDocumentRef, i);
                        if (props && props->persistentID &&
                            std::strstr(props->persistentID, pref)) {
                            chosen = i;
                        }
                    }
                    if (chosen >= 0) break;
                }
                araDebug("algo_chosen", static_cast<long long>(chosen));
                if (chosen >= 0) {
                    docIf->beginEditing(m_araDocumentRef);
                    docIf->requestProcessingAlgorithmForAudioSource(m_araDocumentRef,
                                                                    m_araSourceRef, chosen);
                    docIf->endEditing(m_araDocumentRef);
                }
            }
            if (docIf && !m_araAnalysisRequested &&
                docIf->structSize >=
                    ARA_IMPLEMENTED_STRUCT_SIZE(ARADocumentControllerInterface,
                                                requestAudioSourceContentAnalysis) &&
                docIf->requestAudioSourceContentAnalysis && m_araSourceRef) {
                araDebug("analysis_request_struct_size",
                         static_cast<long long>(docIf->structSize));
                const ARA::ARAContentType types[] = {ARA::kARAContentTypeNotes};
                docIf->requestAudioSourceContentAnalysis(m_araDocumentRef, m_araSourceRef, 1,
                                                         types);
                m_araAnalysisRequested = true;
                araDebug("analysis_requested", 1);
            } else if (docIf && !m_araAnalysisRequested) {
                araDebug("analysis_request_skipped_struct_size",
                         static_cast<long long>(docIf->structSize));
            }
            if (docIf &&
                docIf->structSize >=
                    ARA_IMPLEMENTED_STRUCT_SIZE(ARADocumentControllerInterface,
                                                createAudioModificationContentReader) &&
                docIf->isAudioModificationContentAvailable &&
                docIf->isAudioModificationContentAvailable(m_araDocumentRef,
                                                           m_araModificationRef,
                                                           ARA::kARAContentTypeNotes)) {
                if (auto reader = docIf->createAudioModificationContentReader(
                        m_araDocumentRef, m_araModificationRef, ARA::kARAContentTypeNotes,
                        nullptr)) {
                    const int32_t eventCount =
                        docIf->getContentReaderEventCount(m_araDocumentRef, reader);
                    araDebug("reader_event_count", static_cast<long long>(eventCount));
                    const int32_t limit =
                        std::min<int32_t>(std::max<int32_t>(eventCount, 0),
                                          static_cast<int32_t>(SandboxProtocol::kMaxAraNoteSegments));
                    const double rate = m_araSourceRate > 0.0 ? m_araSourceRate : 48000.0;
                    const auto toSample = [rate](double seconds) {
                        const double v = std::round(seconds * rate);
                        return v <= 0.0 ? uint64_t{0} : static_cast<uint64_t>(v);
                    };
                    for (int32_t index = 0; index < limit; ++index) {
                        const void* data = docIf->getContentReaderDataForEvent(
                            m_araDocumentRef, reader, index);
                        if (!data) continue;
                        const auto* note = static_cast<const ARA::ARAContentNote*>(data);
                        araDebug("note_pitch_number", static_cast<long long>(note->pitchNumber));
                        araDebug("note_frequency_x100",
                                 static_cast<long long>(note->frequency * 100.0f));
                        araDebug("note_start_ms",
                                 static_cast<long long>(note->startPosition * 1000.0));
                        araDebug("note_duration_ms",
                                 static_cast<long long>(note->noteDuration * 1000.0));
                        araDebug("note_signal_ms",
                                 static_cast<long long>(note->signalDuration * 1000.0));
                        double pitch;
                        if (note->pitchNumber != ARA::kARAInvalidPitchNumber) {
                            pitch = static_cast<double>(note->pitchNumber);
                        } else if (note->frequency > 0.0f) {
                            pitch = 69.0 + 12.0 * std::log2(static_cast<double>(note->frequency) /
                                                             440.0);
                        } else {
                            continue;
                        }
                        if (!std::isfinite(pitch)) continue;
                        const double startSec = note->startPosition;
                        double endSec = startSec + note->noteDuration;
                        if (!(endSec > startSec)) endSec = startSec + note->signalDuration;
                        if (!(endSec > startSec)) continue;
                        uint64_t startSample = toSample(startSec);
                        uint64_t endSample = toSample(endSec);
                        if (m_araSourceSampleCount > 0) {
                            startSample = std::min(startSample, m_araSourceSampleCount);
                            endSample = std::min(endSample, m_araSourceSampleCount);
                        }
                        if (endSample <= startSample) continue;
                        const float volume = std::clamp(note->volume, 0.001f, 1.0f);
                        auto& out = shared.araNoteSegments[written];
                        out.startSample = startSample;
                        out.endSample = endSample;
                        out.pitch = static_cast<float>(pitch);
                        out.gainDb = std::max(-60.0f, 20.0f * std::log10(volume));
                        out.formant = 1.0f;
                        out.reserved = 0;
                        ++written;
                    }
                    docIf->destroyContentReader(m_araDocumentRef, reader);
                }
            }
        }
        shared.araNoteSegmentCount.store(written, std::memory_order_release);
        shared.araHarvestRequested.store(0, std::memory_order_release);
        g_araModelChanged.store(0, std::memory_order_relaxed);
    }

    // Stores the live document archive into the mailbox staging cells
    // when the host has requested a new sequence. Safe to call on
    // every idle tick: pending work is detected by sequence compare.
    bool storeAraArchive(SandboxProtocol::SharedAudioBlock& shared) {
        const uint64_t request =
            shared.araArchiveRequestSequence.load(std::memory_order_acquire);
        if (request == shared.araArchiveCompletedSequence.load(std::memory_order_relaxed)) {
            return true;
        }
        bool ok = false;
        uint64_t extent = 0;
        if (m_araSessionActive && m_araDocument && m_araFactory) {
            AraMailboxScope araScope(&shared);
            const char* fid = m_araFactory->documentArchiveID;
            std::memset(shared.araArchiveId, 0, sizeof(shared.araArchiveId));
            uint32_t idLen = 0;
            if (fid) {
                const size_t len = std::strlen(fid);
                idLen = static_cast<uint32_t>(
                    std::min<size_t>(len, SandboxProtocol::kAraArchiveIdBytes - 1));
                std::memcpy(shared.araArchiveId, fid, idLen);
            }
            shared.araArchiveIdLen.store(idLen, std::memory_order_relaxed);
            g_araArchiveWriteExtent.store(0, std::memory_order_relaxed);
            const auto* docIf = m_araDocument->documentControllerInterface;
            if (docIf &&
                docIf->structSize >=
                    ARA_IMPLEMENTED_STRUCT_SIZE(ARADocumentControllerInterface,
                                                storeObjectsToArchive) &&
                docIf->storeObjectsToArchive) {
                ok = docIf->storeObjectsToArchive(
                         m_araDocumentRef, reinterpret_cast<ARA::ARAArchiveWriterHostRef>(32),
                         nullptr) == ARA::kARATrue;
            }
            extent = g_araArchiveWriteExtent.load(std::memory_order_relaxed);
            araDebug("archive_store_ok", ok ? 1 : 0);
            araDebug("archive_store_size", static_cast<long long>(extent));
        }
        shared.araArchiveSize.store(ok ? static_cast<uint32_t>(extent) : 0,
                                     std::memory_order_relaxed);
        shared.araArchiveStoreOk.store(ok ? 1 : 0, std::memory_order_relaxed);
        shared.araArchiveCompletedSequence.store(request, std::memory_order_release);
        return ok;
    }
#endif

    uint32_t latencySamples() const noexcept {
        if (!m_ready || !m_processor) return 0;
        const auto latency = m_processor->getLatencySamples();
        return latency > 0 ? static_cast<uint32_t>(latency) : 0;
    }

    uint32_t parameterCount() const noexcept {
        if (!m_ready || !m_controller) return 0;
        const auto count = m_controller->getParameterCount();
        return count > 0 ? static_cast<uint32_t>(count) : 0;
    }

    struct ParameterRecord {
        uint32_t id = 0;
        uint32_t flags = 0;
        double minValue = 0.0;
        double maxValue = 1.0;
        double defaultValue = 0.0;
        std::string name;
        std::string unit;
    };

    bool parameterInfo(uint32_t index, ParameterRecord& record) const noexcept {
        if (!m_ready || !m_controller || index >= parameterCount()) return false;
        Steinberg::Vst::ParameterInfo info{};
        if (m_controller->getParameterInfo(static_cast<Steinberg::int32>(index), info) !=
            Steinberg::kResultOk)
            return false;
        record.id = static_cast<uint32_t>(info.id);
        record.flags =
            ((info.flags & Steinberg::Vst::ParameterInfo::kCanAutomate) ? 1u : 0u) |
            ((info.flags & Steinberg::Vst::ParameterInfo::kIsReadOnly) ? 2u : 0u);
        const double steps =
            info.stepCount > 0 ? static_cast<double>(info.stepCount) : 1.0;
        record.minValue = 0.0;
        record.maxValue = steps;
        record.defaultValue = info.defaultNormalizedValue * steps;
        const auto toUtf8 = [](const Steinberg::Vst::TChar* text) {
            std::string out;
            for (const auto* p = text; *p != 0 && out.size() < 120; ++p) {
                const auto c = static_cast<uint32_t>(*p);
                if (c < 0x80) {
                    out.push_back(static_cast<char>(c));
                } else if (c < 0x800) {
                    out.push_back(static_cast<char>(0xC0 | (c >> 6)));
                    out.push_back(static_cast<char>(0x80 | (c & 0x3F)));
                } else {
                    out.push_back(static_cast<char>(0xE0 | (c >> 12)));
                    out.push_back(static_cast<char>(0x80 | ((c >> 6) & 0x3F)));
                    out.push_back(static_cast<char>(0x80 | (c & 0x3F)));
                }
            }
            return out;
        };
        record.name = toUtf8(info.title);
        record.unit = toUtf8(info.units);
        return true;
    }

    // One audio output bus as reported by IComponent::getBusInfo,
    // plus the live arrangement from IAudioProcessor::getBusArrangement
    // (BusInfo carries no arrangement in this SDK). Discovery only:
    // the sandbox chain still renders outputs[0]; routing to the
    // remaining buses is a follow-up wave consuming this manifest.
    struct OutputBusRecord {
        uint32_t index = 0;
        uint32_t channels = 0;
        uint64_t speakerArrangement = 0;
        uint32_t busType = 0; // Vst::BusTypes: kMain (0) / kAux (1)
        uint32_t flags = 0;   // Vst::BusInfo::BusFlags bits
        std::string name;
    };

    uint32_t outputBusCount() const noexcept {
        if (!m_ready || !m_component) return 0;
        const auto count =
            m_component->getBusCount(Steinberg::Vst::kAudio, Steinberg::Vst::kOutput);
        return count > 0 ? static_cast<uint32_t>(count) : 0;
    }

    bool outputBusInfo(uint32_t index, OutputBusRecord& record) const noexcept {
        if (!m_ready || !m_component || index >= outputBusCount()) return false;
        Steinberg::Vst::BusInfo info{};
        if (m_component->getBusInfo(Steinberg::Vst::kAudio, Steinberg::Vst::kOutput,
                                     static_cast<Steinberg::int32>(index), info) !=
            Steinberg::kResultOk)
            return false;
        record.index = index;
        record.channels =
            info.channelCount > 0 ? static_cast<uint32_t>(info.channelCount) : 0;
        record.busType = static_cast<uint32_t>(info.busType);
        record.flags = info.flags;
        record.name = utf16ToUtf8(info.name);
        record.speakerArrangement = 0;
        if (m_processor) {
            Steinberg::Vst::SpeakerArrangement arrangement = 0;
            if (m_processor->getBusArrangement(Steinberg::Vst::kOutput,
                                                static_cast<Steinberg::int32>(index),
                                                arrangement) == Steinberg::kResultOk)
                record.speakerArrangement = static_cast<uint64_t>(arrangement);
        }
        return true;
    }

    // Steinberg::String128 is UTF-16 (TChar = char16). Decode surrogate
    // pairs properly (e.g. emoji in bus names); unpaired units become
    // U+FFFD. Output is truncated on a codepoint boundary.
    static std::string utf16ToUtf8(const Steinberg::Vst::TChar* text) {
        std::string out;
        const auto pushCodepoint = [&out](uint32_t cp) {
            if (cp < 0x80) {
                out.push_back(static_cast<char>(cp));
            } else if (cp < 0x800) {
                out.push_back(static_cast<char>(0xC0 | (cp >> 6)));
                out.push_back(static_cast<char>(0x80 | (cp & 0x3F)));
            } else if (cp < 0x10000) {
                out.push_back(static_cast<char>(0xE0 | (cp >> 12)));
                out.push_back(static_cast<char>(0x80 | ((cp >> 6) & 0x3F)));
                out.push_back(static_cast<char>(0x80 | (cp & 0x3F)));
            } else {
                out.push_back(static_cast<char>(0xF0 | (cp >> 18)));
                out.push_back(static_cast<char>(0x80 | ((cp >> 12) & 0x3F)));
                out.push_back(static_cast<char>(0x80 | ((cp >> 6) & 0x3F)));
                out.push_back(static_cast<char>(0x80 | (cp & 0x3F)));
            }
        };
        for (size_t i = 0; text && text[i] != 0; ++i) {
            const auto unit = static_cast<uint32_t>(text[i]);
            uint32_t cp = unit;
            if (unit >= 0xD800 && unit <= 0xDBFF && text[i + 1] != 0) {
                const auto low = static_cast<uint32_t>(text[i + 1]);
                if (low >= 0xDC00 && low <= 0xDFFF) {
                    cp = 0x10000 + ((unit - 0xD800) << 10) + (low - 0xDC00);
                    ++i;
                } else {
                    cp = 0xFFFD;
                }
            } else if (unit >= 0xDC00 && unit <= 0xDFFF) {
                cp = 0xFFFD;
            }
            const size_t before = out.size();
            pushCodepoint(cp);
            if (out.size() > 120) {
                out.resize(before);
                break;
            }
        }
        return out;
    }

    bool isMidiInstrument() const noexcept {
        return m_component &&
            m_component->getBusCount(Steinberg::Vst::kAudio, Steinberg::Vst::kInput) == 0 &&
            m_component->getBusCount(Steinberg::Vst::kEvent, Steinberg::Vst::kInput) > 0 &&
            m_component->getBusCount(Steinberg::Vst::kAudio, Steinberg::Vst::kOutput) > 0;
    }

    // VST3 has no universal reset() entry point.  Toggling processing at the
    // component boundary is the portable lifecycle reset used by Steinberg's
    // hosting examples: it flushes pending note/event state and forces the
    // processor to re-enter its initialized processing state without
    // destroying the component/controller pair.
    bool reset() noexcept {
        if (!m_ready || !m_processor || !m_component) return false;
        if (m_processor->setProcessing(false) != Steinberg::kResultOk) {
            m_error = "VST3 processing reset stop failed";
            return false;
        }
        const auto result = m_processor->setProcessing(true);
        if (result != Steinberg::kResultOk && result != Steinberg::kNotImplemented) {
            m_error = "VST3 processing reset start failed";
            return false;
        }
        return true;
    }

    bool process(SandboxProtocol::SharedAudioBlock& shared,
                 uint32_t channels, uint32_t frames) noexcept {
        // Attach the live mailbox so any ARA audio-access reads during
        // this block serve the host-published region window.
        AraMailboxScope araScope(&shared);
        // Instruments commonly expose no audio input bus. A zero-input,
        // output-producing VST3 is valid and must still receive process calls;
        // only an absent output bus is a hard failure.
        if (!m_ready || !m_processor || channels == 0 || channels > SandboxProtocol::kMaxChannels ||
            frames == 0 || frames > m_maxFrames || m_processData.numOutputs == 0) {
            m_error = "VST3 process precondition failed";
            return false;
        }
#if defined(HIRARI_HAS_ARA_SDK)
        if (m_araSessionActive) {
            // ARA playback rendering reads the transport context on
            // every block; publish a minimal valid one advancing with
            // the block count (120 bpm, 4/4 like the probe session).
            Steinberg::Vst::ProcessContext& context = m_araProcessContext;
            context.state = Steinberg::Vst::ProcessContext::kPlaying |
                            Steinberg::Vst::ProcessContext::kTempoValid |
                            Steinberg::Vst::ProcessContext::kTimeSigValid |
                            Steinberg::Vst::ProcessContext::kBarPositionValid |
                            Steinberg::Vst::ProcessContext::kProjectTimeMusicValid;
            context.sampleRate = m_sampleRate;
            context.tempo = 120.0;
            context.timeSigNumerator = 4;
            context.timeSigDenominator = 4;
            context.projectTimeSamples = static_cast<Steinberg::int64>(m_transportSamples);
            context.projectTimeMusic = m_sampleRate > 0.0
                                           ? static_cast<double>(m_transportSamples) /
                                                 m_sampleRate * 2.0
                                           : 0.0;
            context.barPositionMusic = std::floor(context.projectTimeMusic / 4.0) * 4.0;
            m_processData.processContext = &context;
            m_transportSamples += frames;
        }
#endif
        m_processData.numSamples = static_cast<Steinberg::int32>(frames);
        // Parameter changes arrive through the same bounded worker mailbox as
        // CLAP/AU.  Apply them on the sandbox worker immediately before the
        // processor call; the host's realtime callback never touches the VST3
        // controller.  VST3 receives normalized values at this boundary.
        const uint32_t parameterCount = std::min<uint32_t>(
            shared.parameterChanges.load(std::memory_order_acquire),
            SandboxProtocol::kMaxParameterChanges);
        bool parameterOk = true;
#if HIRARI_HAS_VST3_PARAMETER_CHANGES
        m_parameterChanges.clear();
        for (uint32_t index = 0; index < parameterCount; ++index) {
            const auto& change = shared.parameterChange[index];
            if (change.sampleOffset >= frames || !std::isfinite(change.value)) continue;
            int32_t queueIndex = -1;
            auto* queue = m_parameterChanges.addParameterData(
                static_cast<Steinberg::Vst::ParamID>(change.parameterId), queueIndex);
            if (!queue || queue->addPoint(
                    static_cast<Steinberg::int32>(change.sampleOffset),
                    std::clamp(change.value, 0.0, 1.0), queueIndex) != Steinberg::kResultOk) {
                parameterOk = false;
                break;
            }
        }
#else
        // Older SDK checkouts do not ship the utility helper. Keep a
        // conservative compatibility path instead of making the whole SDK
        // enabled build fail; the worker still owns the update and clamps
        // values before handing them to the controller.
        if (m_controller) {
            for (uint32_t index = 0; index < parameterCount; ++index) {
                const auto& change = shared.parameterChange[index];
                if (change.sampleOffset >= frames || !std::isfinite(change.value)) continue;
                if (m_controller->setParamNormalized(
                        static_cast<Steinberg::Vst::ParamID>(change.parameterId),
                        std::clamp(change.value, 0.0, 1.0)) != Steinberg::kResultOk) {
                    parameterOk = false;
                }
            }
        } else if (parameterCount != 0) {
            parameterOk = false;
        }
#endif
        if (!parameterOk) {
            m_error = "VST3 parameter update failed";
            return false;
        }
        m_events.clear();
        const uint32_t midiCount = std::min<uint32_t>(
            shared.midiEvents.load(std::memory_order_acquire), SandboxProtocol::kMaxMidiEvents);
        for (uint32_t index = 0; index < midiCount; ++index) {
            const auto& midi = shared.midi[index];
            // The shared mailbox uses a wider timestamp than VST3's int32
            // event offset. Never clamp an event from a later block onto the
            // final sample: that changes note timing and can create stuck
            // notes at loop boundaries.
            if (midi.size == 0 || midi.size > sizeof(midi.data) ||
                midi.sampleOffset >= frames || midi.sampleOffset >
                    static_cast<uint64_t>(std::numeric_limits<Steinberg::int32>::max())) continue;
            const uint8_t statusByte = midi.data[0];
            const uint8_t status = statusByte & 0xF0u;
            const uint8_t channel = statusByte & 0x0Fu;
            const bool needsThreeBytes = status == 0x80u || status == 0x90u ||
                                         status == 0xB0u || status == 0xE0u;
            if (needsThreeBytes && midi.size < 3) continue;
            Steinberg::Vst::Event event{};
            event.busIndex = 0;
            event.sampleOffset = static_cast<Steinberg::int32>(midi.sampleOffset);
            event.ppqPosition = 0.0;
            event.flags = Steinberg::Vst::Event::kIsLive;
            if (status == 0x80u || status == 0x90u) {
                const bool noteOn = status == 0x90u && midi.data[2] != 0;
                event.type = noteOn ? Steinberg::Vst::Event::kNoteOnEvent
                                    : Steinberg::Vst::Event::kNoteOffEvent;
                if (noteOn) {
                    event.noteOn.channel = channel;
                    event.noteOn.pitch = midi.data[1] & 0x7Fu;
                    event.noteOn.tuning = 0.0f;
                    event.noteOn.velocity = static_cast<float>(midi.data[2] & 0x7Fu) / 127.0f;
                    event.noteOn.length = 0;
                    event.noteOn.noteId = -1;
                } else {
                    event.noteOff.channel = channel;
                    event.noteOff.pitch = midi.data[1] & 0x7Fu;
                    event.noteOff.velocity = static_cast<float>(midi.data[2] & 0x7Fu) / 127.0f;
                    event.noteOff.noteId = -1;
                    event.noteOff.tuning = 0.0f;
                }
            } else if (status == 0xB0u) {
                event.type = Steinberg::Vst::Event::kLegacyMIDICCOutEvent;
                event.midiCCOut.channel = static_cast<Steinberg::int8>(channel);
                event.midiCCOut.controlNumber = midi.data[1] & 0x7Fu;
                event.midiCCOut.value = static_cast<Steinberg::int8>(midi.data[2] & 0x7Fu);
                event.midiCCOut.value2 = 0;
            } else if (status == 0xE0u) {
                event.type = Steinberg::Vst::Event::kLegacyMIDICCOutEvent;
                event.midiCCOut.channel = static_cast<Steinberg::int8>(channel);
                event.midiCCOut.controlNumber = Steinberg::Vst::kPitchBend;
                event.midiCCOut.value = static_cast<Steinberg::int8>(midi.data[1] & 0x7Fu);
                event.midiCCOut.value2 = static_cast<Steinberg::int8>(midi.data[2] & 0x7Fu);
            } else if (statusByte == 0xF0u && midi.size <= sizeof(midi.data)) {
                event.type = Steinberg::Vst::Event::kDataEvent;
                event.data.type = Steinberg::Vst::DataEvent::kMidiSysEx;
                event.data.size = midi.size;
                event.data.bytes = midi.data;
            } else {
                continue;
            }
            (void)m_events.addEvent(event);
        }
        m_processData.inputEvents = &m_events;
        m_outputEvents.clear();
        m_processData.outputEvents = &m_outputEvents;
#if HIRARI_HAS_VST3_PARAMETER_CHANGES
        m_processData.inputParameterChanges = &m_parameterChanges;
#else
        m_processData.inputParameterChanges = nullptr;
#endif
        m_processData.outputParameterChanges = nullptr;
        const auto inputChannels = m_component->getBusCount(Steinberg::Vst::kAudio, Steinberg::Vst::kInput) > 0
            ? std::min<uint32_t>(channels, static_cast<uint32_t>(m_processData.inputs[0].numChannels)) : 0;
        const auto outputChannels = std::min<uint32_t>(channels, static_cast<uint32_t>(m_processData.outputs[0].numChannels));
        // VST3 plugins are allowed to expose fewer output channels than the
        // host bus. Clear the complete shared output first so channels the
        // plugin does not write cannot leak stale audio from a prior block.
        for (uint32_t channel = 0; channel < channels; ++channel)
            std::fill_n(shared.output[channel], frames, 0.0f);
        // Copy in/out through the SDK-owned buffers: attaching the shared
        // arrays as channel buffers directly would make destroyBuffers try
        // to free memory the SDK never allocated (double ownership abort).
        for (uint32_t channel = 0; channel < inputChannels; ++channel) {
            std::copy_n(shared.input[channel],
                        frames,
                        m_processData.inputs[0].channelBuffers32[channel]);
        }
        // VST3 sidechain convention: a second audio input bus carries the
        // detector signal. Copy it through the same SDK-owned buffers.
        if (m_processData.numInputs > 1) {
            const auto sidechainFrames = std::min<uint32_t>(
                shared.sidechainFrames.load(std::memory_order_acquire), frames);
            const auto sidechainChannels = std::min<uint32_t>(
                2, static_cast<uint32_t>(m_processData.inputs[1].numChannels));
            for (uint32_t channel = 0; channel < sidechainChannels; ++channel) {
                const auto* source =
                    channel == 0 ? shared.sidechainLeft : shared.sidechainRight;
                std::copy_n(source, sidechainFrames,
                            m_processData.inputs[1].channelBuffers32[channel]);
                std::fill_n(m_processData.inputs[1].channelBuffers32[channel] + sidechainFrames,
                            frames - sidechainFrames, 0.0f);
            }
        }
        const auto result = m_processor->process(m_processData);
        if (result != Steinberg::kResultOk) {
            m_error = "VST3 processor returned an error";
            return false;
        }
        for (uint32_t channel = 0; channel < outputChannels; ++channel) {
            std::copy_n(m_processData.outputs[0].channelBuffers32[channel],
                        frames,
                        shared.output[channel]);
        }
        // Protocol v15: carry extra output buses beside the main
        // stereo pair. Plane i maps to plug-in output bus i+1
        // directly (identity, not compaction); only buses the live
        // process buffers configure as exactly stereo are copied,
        // every other plane stays zero-filled for this block, and
        // the count publishes last with Release ordering so the host
        // staging copy never reads a half-written block. All buses
        // were activated in activateForRender(); the host chain
        // still renders outputs[0] only until aux routing lands.
        {
            const int32_t auxSlots = std::max<int32_t>(
                0, std::min<int32_t>(m_processData.numOutputs - 1,
                                      static_cast<int32_t>(SandboxProtocol::kMaxAuxOutputBuses)));
            for (uint32_t plane = 0; plane < SandboxProtocol::kMaxAuxOutputBuses; ++plane) {
                for (uint32_t channel = 0; channel < SandboxProtocol::kMaxChannels; ++channel) {
                    std::fill_n(shared.auxOutputs[plane][channel], frames, 0.0f);
                }
            }
            for (int32_t bus = 1; bus <= auxSlots; ++bus) {
                const Steinberg::Vst::AudioBusBuffers& buffers = m_processData.outputs[bus];
                if (buffers.numChannels != 2 || !buffers.channelBuffers32 ||
                    !buffers.channelBuffers32[0] || !buffers.channelBuffers32[1]) {
                    continue;
                }
                const uint32_t plane = static_cast<uint32_t>(bus - 1);
                std::copy_n(buffers.channelBuffers32[0], frames,
                            shared.auxOutputs[plane][0]);
                std::copy_n(buffers.channelBuffers32[1], frames,
                            shared.auxOutputs[plane][1]);
            }
            shared.auxOutputBuses.store(static_cast<uint32_t>(auxSlots),
                                        std::memory_order_release);
        }
        const auto outputCount = std::min<Steinberg::int32>(
            m_outputEvents.getEventCount(),
            static_cast<Steinberg::int32>(SandboxProtocol::kMaxMidiEvents));
        for (Steinberg::int32 index = 0; index < outputCount; ++index) {
            Steinberg::Vst::Event event{};
            if (m_outputEvents.getEvent(index, event) != Steinberg::kResultOk) continue;
            uint8_t data[3]{};
            uint32_t dataSize = sizeof(data);
            const uint8_t* dataBytes = data;
            switch (event.type) {
                case Steinberg::Vst::Event::kNoteOnEvent:
                    data[0] = static_cast<uint8_t>(0x90u | (event.noteOn.channel & 0x0Fu));
                    data[1] = static_cast<uint8_t>(event.noteOn.pitch & 0x7Fu);
                    data[2] = static_cast<uint8_t>(std::clamp(event.noteOn.velocity * 127.0f, 0.0f, 127.0f));
                    break;
                case Steinberg::Vst::Event::kNoteOffEvent:
                    data[0] = static_cast<uint8_t>(0x80u | (event.noteOff.channel & 0x0Fu));
                    data[1] = static_cast<uint8_t>(event.noteOff.pitch & 0x7Fu);
                    data[2] = static_cast<uint8_t>(std::clamp(event.noteOff.velocity * 127.0f, 0.0f, 127.0f));
                    break;
                case Steinberg::Vst::Event::kLegacyMIDICCOutEvent:
                    if (event.midiCCOut.channel < 0 || event.midiCCOut.channel > 15)
                        continue;
                    if (event.midiCCOut.controlNumber == Steinberg::Vst::kPitchBend) {
                        data[0] = static_cast<uint8_t>(0xE0u | (event.midiCCOut.channel & 0x0F));
                        data[1] = static_cast<uint8_t>(event.midiCCOut.value & 0x7F);
                        data[2] = static_cast<uint8_t>(event.midiCCOut.value2 & 0x7F);
                    } else if (event.midiCCOut.controlNumber <= 127) {
                        data[0] = static_cast<uint8_t>(0xB0u | (event.midiCCOut.channel & 0x0F));
                        data[1] = event.midiCCOut.controlNumber;
                        data[2] = static_cast<uint8_t>(event.midiCCOut.value & 0x7F);
                    } else {
                        continue;
                    }
                    break;
                case Steinberg::Vst::Event::kDataEvent:
                    if (event.data.type != Steinberg::Vst::DataEvent::kMidiSysEx ||
                        !event.data.bytes || event.data.size == 0 ||
                        event.data.size > SandboxProtocol::kMaxMidiPayloadBytes) {
                        if (event.data.size > SandboxProtocol::kMaxMidiPayloadBytes)
                            shared.outputMidiDropped.fetch_add(1, std::memory_order_relaxed);
                        continue;
                    }
                    dataSize = event.data.size;
                    dataBytes = event.data.bytes;
                    break;
                default:
                    continue;
            }
            const auto sampleOffset = static_cast<uint32_t>(std::clamp<Steinberg::int32>(
                event.sampleOffset, 0, static_cast<Steinberg::int32>(frames - 1)));
            const uint32_t current = shared.outputMidiEvents.load(std::memory_order_relaxed);
            if (current >= SandboxProtocol::kMaxMidiEvents) {
                shared.outputMidiDropped.fetch_add(1, std::memory_order_relaxed);
                continue;
            }
            auto& destination = shared.outputMidi[current];
            destination.sampleOffset = sampleOffset;
            destination.size = dataSize;
            destination.articulationId = 0;
            std::copy_n(dataBytes, dataSize, destination.data);
            shared.outputMidiEvents.store(current + 1, std::memory_order_release);
        }
#if defined(HIRARI_HAS_ARA_SDK)
        // Harvest plug-in analysis notes after the render call (never
        // reenter the plug-in mid-process) when requested or when the
        // plug-in reported model changes.
        if (m_araSessionActive &&
            (shared.araHarvestRequested.load(std::memory_order_acquire) != 0 ||
             g_araModelChanged.load(std::memory_order_relaxed) != 0)) {
            harvestAraNoteSegments(shared);
        }
#endif
        return true;
    }

    bool saveState(std::vector<uint8_t>& state) {
        if (!m_ready || !m_component) return failState("VST3 state save unavailable");
        Steinberg::MemoryStream componentStream;
        if (m_component->getState(&componentStream) != Steinberg::kResultOk)
            return failState("VST3 component state save failed");
        const auto componentSize = componentStream.getSize();
        if (componentSize < 0 || static_cast<uint64_t>(componentSize) > SandboxProtocol::kMaxStateBytes)
            return failState("VST3 component state exceeds shared limit");
        std::vector<uint8_t> controllerState;
        if (m_controller) {
            Steinberg::MemoryStream controllerStream;
            // A controller may legitimately not implement persistent state.
            // Component state remains authoritative in that case; hard
            // failures are still reported so corrupted controller state is
            // never silently serialized as valid data.
            const auto result = m_controller->getState(&controllerStream);
            if (result == Steinberg::kResultOk) {
                const auto size = controllerStream.getSize();
                if (size < 0 || static_cast<uint64_t>(size) > SandboxProtocol::kMaxStateBytes)
                    return failState("VST3 controller state exceeds shared limit");
                controllerState.assign(
                    reinterpret_cast<const uint8_t*>(controllerStream.getData()),
                    reinterpret_cast<const uint8_t*>(controllerStream.getData()) + size);
            } else if (result != Steinberg::kNotImplemented) {
                return failState("VST3 controller state save failed");
            }
        }
        constexpr std::array<uint8_t, 8> kStateMagic{'A','U','R','A','V','3','S','1'};
        constexpr size_t kHeaderBytes = 16;
        const uint64_t total = kHeaderBytes + static_cast<uint64_t>(componentSize) + controllerState.size();
        if (total > SandboxProtocol::kMaxStateBytes || total > UINT32_MAX)
            return failState("VST3 combined state exceeds shared limit");
        state.assign(static_cast<size_t>(total), 0);
        std::copy(kStateMagic.begin(), kStateMagic.end(), state.begin());
        const auto writeU32 = [&state](size_t offset, uint32_t value) {
            state[offset + 0] = static_cast<uint8_t>(value);
            state[offset + 1] = static_cast<uint8_t>(value >> 8);
            state[offset + 2] = static_cast<uint8_t>(value >> 16);
            state[offset + 3] = static_cast<uint8_t>(value >> 24);
        };
        writeU32(8, static_cast<uint32_t>(componentSize));
        writeU32(12, static_cast<uint32_t>(controllerState.size()));
        std::memcpy(state.data() + kHeaderBytes, componentStream.getData(), static_cast<size_t>(componentSize));
        if (!controllerState.empty())
            std::memcpy(state.data() + kHeaderBytes + componentSize,
                        controllerState.data(), controllerState.size());
        return true;
    }

    bool loadState(const uint8_t* data, size_t size) {
        if (!m_ready || !m_component || size > SandboxProtocol::kMaxStateBytes ||
            (size != 0 && !data))
            return failState("VST3 state load unavailable");
        constexpr std::array<uint8_t, 8> kStateMagic{'A','U','R','A','V','3','S','1'};
        const bool enveloped = size >= 16 && std::equal(kStateMagic.begin(), kStateMagic.end(), data);
        const uint8_t* componentData = data;
        size_t componentSize = size;
        const uint8_t* controllerData = nullptr;
        size_t controllerSize = 0;
        if (enveloped) {
            const auto readU32 = [data](size_t offset) -> uint32_t {
                return static_cast<uint32_t>(data[offset]) |
                    (static_cast<uint32_t>(data[offset + 1]) << 8) |
                    (static_cast<uint32_t>(data[offset + 2]) << 16) |
                    (static_cast<uint32_t>(data[offset + 3]) << 24);
            };
            componentSize = readU32(8);
            controllerSize = readU32(12);
            if (componentSize > size - 16 || controllerSize > size - 16 - componentSize)
                return failState("VST3 state envelope is truncated");
            componentData = data + 16;
            controllerData = componentData + componentSize;
        }
        Steinberg::MemoryStream componentStream(const_cast<uint8_t*>(componentData),
                                                static_cast<Steinberg::TSize>(componentSize));
        if (m_component->setState(&componentStream) != Steinberg::kResultOk)
            return failState("VST3 component state load failed");
        if (enveloped && controllerSize != 0 && m_controller) {
            Steinberg::MemoryStream controllerStream(
                const_cast<uint8_t*>(controllerData), static_cast<Steinberg::TSize>(controllerSize));
            const auto result = m_controller->setState(&controllerStream);
            if (result != Steinberg::kResultOk && result != Steinberg::kNotImplemented)
                return failState("VST3 controller state load failed");
        }
        return true;
    }

    bool ready() const noexcept { return m_ready; }
    const char* error() const noexcept { return m_error.c_str(); }

private:
#if defined(HIRARI_HAS_ARA_SDK)
    Steinberg::FUnknownPtr<ARA::IPlugInEntryPoint> araEntryPoint() {
        if (!m_component) return nullptr;
        ARA::IPlugInEntryPoint* rawEntryPoint = nullptr;
        if (m_component->queryInterface(ARA::IPlugInEntryPoint::iid,
                                         reinterpret_cast<void**>(&rawEntryPoint)) !=
                Steinberg::kResultOk ||
            !rawEntryPoint)
            return nullptr;
        return Steinberg::FUnknownPtr<ARA::IPlugInEntryPoint>(rawEntryPoint);
    }
#endif

    void shutdown() noexcept {
        if (m_processor && m_ready) {
            m_processor->setProcessing(false);
            m_component->setActive(false);
        }
        if (m_editorView) {
            // Unlink the frame first (EditorHost closePlugView order)
            // so the plug-in cannot call resizeView into a dying
            // Runtime after removal begins.
            (void)m_editorView->setFrame(nullptr);
            (void)m_editorView->removed();
            m_editorView = nullptr;
        }
        m_editorFrame.setViewAttached(false);
        m_editorFrame.setMailbox(nullptr);
#if defined(HIRARI_HAS_ARA_SDK)
        stopAraSession();
#endif
        m_transportSamples = 0;
        m_ready = false;
        m_processor = nullptr;
        m_controller = nullptr;
        m_component = nullptr;
        m_processData.unprepare();
        m_provider.reset();
        m_host.reset();
        m_module.reset();
    }

    bool fail(const char* message) noexcept {
        m_error = message ? message : "VST3 host failure";
        shutdown();
        return false;
    }

    bool failState(const char* message) noexcept {
        m_error = message ? message : "VST3 state failure";
        return false;
    }

    VST3::Hosting::Module::Ptr m_module;
    std::unique_ptr<Steinberg::Vst::HostApplication> m_host;
    std::unique_ptr<Steinberg::Vst::PlugProvider> m_provider;
    VST3::Hosting::ClassInfo m_classInfo;
    Steinberg::IPtr<Steinberg::Vst::IComponent> m_component;
    Steinberg::FUnknownPtr<Steinberg::Vst::IAudioProcessor> m_processor;
    Steinberg::FUnknownPtr<Steinberg::Vst::IEditController> m_controller;
    Steinberg::Vst::HostProcessData m_processData;
#if defined(HIRARI_HAS_ARA_SDK)
    Steinberg::FUnknownPtr<ARA::IPlugInEntryPoint> m_araEntryPoint;
    Steinberg::FUnknownPtr<ARA::IPlugInEntryPoint2> m_araEntryPoint2;
    const ARA::ARAFactory* m_araFactory = nullptr;
    const ARA::ARADocumentControllerInstance* m_araDocument = nullptr;
    const ARA::ARAPlugInExtensionInstance* m_araBound = nullptr;
    ARA::ARADocumentControllerRef m_araDocumentRef = nullptr;
    ARA::ARAMusicalContextRef m_araContextRef = nullptr;
    ARA::ARARegionSequenceRef m_araSequenceRef = nullptr;
    ARA::ARAAudioSourceRef m_araSourceRef = nullptr;
    ARA::ARAAudioModificationRef m_araModificationRef = nullptr;
    ARA::ARAPlaybackRegionRef m_araPlaybackRef = nullptr;
    bool m_araSessionActive = false;
    bool m_araAnalysisRequested = false;
    SandboxProtocol::SharedAudioBlock* m_araMailbox = nullptr;
    double m_araSourceRate = 48000.0;
    uint64_t m_araSourceSampleCount = 0;
#endif
    Steinberg::Vst::ProcessContext m_araProcessContext{};
    uint64_t m_transportSamples = 0;
    // Declared before m_editorView so the view is destroyed (and
    // unframed in shutdown()) before the frame object dies.
    EditorPlugFrame m_editorFrame;
    Steinberg::FUnknownPtr<Steinberg::IPlugView> m_editorView;
#if HIRARI_HAS_VST3_PARAMETER_CHANGES
    Steinberg::Vst::ParameterChanges m_parameterChanges{SandboxProtocol::kMaxParameterChanges};
#endif
    Steinberg::Vst::EventList m_events{SandboxProtocol::kMaxMidiEvents};
    Steinberg::Vst::EventList m_outputEvents{SandboxProtocol::kMaxMidiEvents};
    double m_sampleRate = 44100.0;
    uint32_t m_maxFrames = 0;
    bool m_ready = false;
    std::string m_error;
};

} // namespace Hirari::Core::Plugins::SandboxVST3

#endif
