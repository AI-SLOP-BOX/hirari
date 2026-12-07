// GUI fixture edit controller: hands out the X11 GuiView.
#pragma once

#include "public.sdk/source/vst/vsteditcontroller.h"

namespace Steinberg {
namespace Vst {

class GuiController : public EditController
{
public:
	tresult PLUGIN_API initialize (FUnknown* context) SMTG_OVERRIDE;
	IPlugView* PLUGIN_API createView (FIDString name) SMTG_OVERRIDE;

	static FUnknown* createInstance (void*) { return (IEditController*)new GuiController (); }
};

} // namespace Vst
} // namespace Steinberg
