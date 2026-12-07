// GUI fixture edit controller implementation.
#include "gui_controller.h"
#include "gui_view.h"

#include <cstring>

namespace Steinberg {
namespace Vst {

tresult PLUGIN_API GuiController::initialize (FUnknown* context)
{
	return EditController::initialize (context);
}

IPlugView* PLUGIN_API GuiController::createView (FIDString name)
{
	if (name && std::strcmp (name, ViewType::kEditor) == 0)
		return new GuiView ();
	return nullptr;
}

} // namespace Vst
} // namespace Steinberg
