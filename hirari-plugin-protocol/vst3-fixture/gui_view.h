// GUI fixture native view: creates a real X11 child window under the
// host-provided parent on attached(), destroys it on removed().
#pragma once

#include "public.sdk/source/common/pluginview.h"

#include <X11/Xlib.h>

namespace Steinberg {
namespace Vst {

class GuiView final : public CPluginView
{
public:
	GuiView ();
	~GuiView () SMTG_OVERRIDE;

	tresult PLUGIN_API isPlatformTypeSupported (FIDString type) SMTG_OVERRIDE;

	//---from CPluginView---
	void attachedToParent () SMTG_OVERRIDE;
	void removedFromParent () SMTG_OVERRIDE;

private:
	void destroyWindow ();

	Display* m_display {nullptr};
	::Window m_window {0};
};

} // namespace Vst
} // namespace Steinberg
