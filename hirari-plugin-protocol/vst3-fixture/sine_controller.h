// Sine instrument fixture edit controller (one level parameter).
#pragma once

#include "public.sdk/source/vst/vsteditcontroller.h"

namespace Steinberg {
namespace Vst {

class SineController : public EditController
{
public:
	tresult PLUGIN_API initialize (FUnknown* context) SMTG_OVERRIDE;
	tresult PLUGIN_API setComponentState (IBStream* state) SMTG_OVERRIDE;

	static FUnknown* createInstance (void*) { return (IEditController*)new SineController (); }
};

} // namespace Vst
} // namespace Steinberg
