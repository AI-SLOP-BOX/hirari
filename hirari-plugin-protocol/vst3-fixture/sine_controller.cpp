// Sine instrument fixture controller.
#include "sine_controller.h"
#include "sine_ids.h"
#include "pluginterfaces/base/ibstream.h"
#include "base/source/fstreamer.h"

namespace Steinberg {
namespace Vst {

tresult PLUGIN_API SineController::initialize (FUnknown* context)
{
	tresult result = EditController::initialize (context);
	if (result == kResultTrue)
	{
		parameters.addParameter (STR16 ("Level"), nullptr, 0, 0.8,
		                         ParameterInfo::kCanAutomate, kLevelId);
	}
	return result;
}

tresult PLUGIN_API SineController::setComponentState (IBStream* state)
{
	if (!state)
		return kInvalidArgument;
	float level {0.f};
	if (state->read (&level, sizeof (level)) == kResultOk && level > 0.f && level <= 1.f)
		setParamNormalized (kLevelId, level);
	return kResultOk;
}

} // namespace Vst
} // namespace Steinberg
