// Sine instrument fixture processor. A note-on drives one sine voice;
// the smoke test asserts the note-on is audible.
#include "sine_processor.h"
#include "base/source/fstreamer.h"
#include "pluginterfaces/base/ibstream.h"
#include "pluginterfaces/vst/ivstevents.h"
#include "pluginterfaces/vst/ivstparameterchanges.h"

#include <cmath>

namespace Steinberg {
namespace Vst {

tresult PLUGIN_API SineProcessor::initialize (FUnknown* context)
{
	tresult result = AudioEffect::initialize (context);
	if (result == kResultTrue)
	{
		addAudioOutput (STR16 ("AudioOutput"), SpeakerArr::kStereo);
		addEventInput (STR16 ("Note Input"), 1);
	}
	return result;
}

tresult PLUGIN_API SineProcessor::setBusArrangements (SpeakerArrangement* inputs, int32 numIns,
                                                      SpeakerArrangement* outputs, int32 numOuts)
{
	if (numIns == 0 && numOuts == 1 && outputs[0] == SpeakerArr::kStereo)
		return AudioEffect::setBusArrangements (inputs, numIns, outputs, numOuts);
	return kResultFalse;
}

tresult PLUGIN_API SineProcessor::setActive (TBool state)
{
	mNoteActive = false;
	mPhase = 0.;
	return AudioEffect::setActive (state);
}

tresult PLUGIN_API SineProcessor::setProcessing (TBool state)
{
	mProcessing = state;
	if (!state)
	{
		mNoteActive = false;
		mPhase = 0.;
	}
	return kResultOk;
}

void SineProcessor::handleEvents (IEventList* events)
{
	if (!events)
		return;
	Event event;
	int32 count = events->getEventCount ();
	for (int32 index = 0; index < count; ++index)
	{
		if (events->getEvent (index, event) != kResultOk)
			continue;
		if (event.type == Event::kNoteOnEvent && event.noteOn.onVelocity > 0.f)
		{
			mNoteActive = true;
			mPhase = 0.;
			const double pitch = static_cast<double> (event.noteOn.pitch);
			// equal temperament: 440 Hz at A4 (pitch 69)
			mPhaseIncrement = 440. * std::pow (2., (pitch - 69.) / 12.) /
			                  processSetup.sampleRate;
		}
		else if (event.type == Event::kNoteOffEvent)
		{
			mNoteActive = false;
		}
	}
}

tresult PLUGIN_API SineProcessor::process (ProcessData& data)
{
	handleEvents (data.inputEvents);
	if (data.numOutputs == 0 || data.outputs == nullptr)
		return kResultOk;
	ProcessContext* context = data.processContext;
	if (context && context->state & ProcessContext::kTempoValid && context->tempo > 0.)
		mLevel = 0.8f; // context read keeps the host contract exercised

	const float level = mNoteActive ? mLevel : 0.f;
	const int32 frames = data.numSamples;
	for (int32 frame = 0; frame < frames; ++frame)
	{
		const float sample = level * static_cast<float> (std::sin (2. * M_PI * mPhase));
		mPhase += mPhaseIncrement;
		if (mPhase >= 1.)
			mPhase -= std::floor (mPhase);
		for (int32 channel = 0; channel < data.outputs[0].numChannels; ++channel)
			data.outputs[0].channelBuffers32[channel][frame] = sample;
	}
	return kResultOk;
}

tresult PLUGIN_API SineProcessor::setState (IBStream* state)
{
	if (!state)
		return kInvalidArgument;
	float level {0.f};
	if (state->read (&level, sizeof (level)) != kResultOk)
		return kResultFalse;
	if (level > 0.f && level <= 1.f)
		mLevel = level;
	return kResultOk;
}

tresult PLUGIN_API SineProcessor::getState (IBStream* state)
{
	if (!state)
		return kInvalidArgument;
	return state->write (&mLevel, sizeof (mLevel));
}

} // namespace Vst
} // namespace Steinberg
