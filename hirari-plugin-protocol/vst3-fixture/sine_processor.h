// Sine instrument fixture: one voice, note-on -> sine, for the worker's
// VST3 instrument smoke test. UI-less by design (the Linux CI box has no
// vstgui toolchain); built by vst3-fixture/build.sh.
#pragma once

#include "sine_ids.h"
#include "public.sdk/source/vst/vstaudioeffect.h"

namespace Steinberg {
namespace Vst {

class SineProcessor : public AudioEffect
{
public:
	SineProcessor () { setControllerClass (FUID::fromTUID (SineControllerUID)); }

	tresult PLUGIN_API initialize (FUnknown* context) SMTG_OVERRIDE;
	tresult PLUGIN_API setBusArrangements (SpeakerArrangement* inputs, int32 numIns,
	                                       SpeakerArrangement* outputs, int32 numOuts) SMTG_OVERRIDE;
	tresult PLUGIN_API setActive (TBool state) SMTG_OVERRIDE;
	tresult PLUGIN_API setProcessing (TBool state) SMTG_OVERRIDE;
	tresult PLUGIN_API process (ProcessData& data) SMTG_OVERRIDE;
	tresult PLUGIN_API setState (IBStream* state) SMTG_OVERRIDE;
	tresult PLUGIN_API getState (IBStream* state) SMTG_OVERRIDE;

	static FUnknown* createInstance (void*) { return (IAudioProcessor*)new SineProcessor (); }

private:
	void handleEvents (IEventList* events);

	double mPhase {0.};
	double mPhaseIncrement {0.};
	bool mNoteActive {false};
	float mLevel {0.8f};
	bool mProcessing {false};
};

} // namespace Vst
} // namespace Steinberg
