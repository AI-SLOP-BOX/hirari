// Sine instrument fixture factory (category: Instrument|Synth so the
// worker's isMidiInstrument contract matches: no audio input bus, one
// event input bus, one audio output bus).
#include "sine_controller.h"
#include "sine_ids.h"
#include "sine_processor.h"

#include "public.sdk/source/main/pluginfactory_constexpr.h"
#include "/tmp/vst3fix/inc/projectversion.h"

#define stringPluginName "HirariSine"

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

DEF_CLASS (Steinberg::Vst::SineControllerUID, Steinberg::PClassInfo::kManyInstances,
           kVstComponentControllerClass,
           stringPluginName " Controller",
           0,
           "",
           FULL_VERSION_STR,
           kVstVersionString,
           Steinberg::Vst::SineController::createInstance,
           nullptr)

END_FACTORY
