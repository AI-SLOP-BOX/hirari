// GUI fixture factory: sine processor + X11-view controller.
#include "gui_controller.h"
#include "sine_ids.h"
#include "sine_processor.h"

#include "public.sdk/source/main/pluginfactory_constexpr.h"
#include "projectversion.h"

#define stringPluginName "HirariGui"

BEGIN_FACTORY_DEF ("Hirari", "https://hirari.invalid", "hirari@hirari.invalid", 2)

DEF_CLASS (Steinberg::Vst::SineProcessorUID, Steinberg::PClassInfo::kManyInstances,
           kVstAudioEffectClass,
           stringPluginName,
           Steinberg::Vst::kDistributable,
           "Instrument|Synth",
           FULL_VERSION_STR,
           kVstVersionString,
           Steinberg::Vst::SineProcessor::createInstance,
           nullptr)

// The sine processor points at SineControllerUID, so register the GUI
// controller under that UID.
DEF_CLASS (Steinberg::Vst::SineControllerUID, Steinberg::PClassInfo::kManyInstances,
           kVstComponentControllerClass,
           stringPluginName " Controller",
           0,
           "",
           FULL_VERSION_STR,
           kVstVersionString,
           Steinberg::Vst::GuiController::createInstance,
           nullptr)

END_FACTORY
