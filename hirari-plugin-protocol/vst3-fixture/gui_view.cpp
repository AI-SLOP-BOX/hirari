// GUI fixture native view implementation (X11 child window).
#include "gui_view.h"

#include <cstdint>
#include <cstring>

namespace Steinberg {
namespace Vst {

static const ViewRect kGuiRect {0, 0, 320, 240};

GuiView::GuiView ()
: CPluginView (&kGuiRect)
{
}

GuiView::~GuiView ()
{
	destroyWindow ();
}

tresult PLUGIN_API GuiView::isPlatformTypeSupported (FIDString type)
{
	return (type && std::strcmp (type, kPlatformTypeX11EmbedWindowID) == 0) ? kResultTrue
	                                                                           : kResultFalse;
}

void GuiView::attachedToParent ()
{
	if (m_display)
		return;
	m_display = XOpenDisplay (nullptr);
	if (!m_display)
		return;
	const auto parent = static_cast<::Window>(reinterpret_cast<uintptr_t> (systemWindow));
	m_window = XCreateSimpleWindow (m_display, parent, 10, 10, 320, 240, 0, 0, 0);
	if (!m_window)
	{
		XCloseDisplay (m_display);
		m_display = nullptr;
		return;
	}
	XStoreName (m_display, m_window, "HirariGuiFixture");
	XMapWindow (m_display, m_window);
	XFlush (m_display);
}

void GuiView::removedFromParent ()
{
	destroyWindow ();
}

void GuiView::destroyWindow ()
{
	if (m_display)
	{
		if (m_window)
			XDestroyWindow (m_display, m_window);
		XCloseDisplay (m_display);
	}
	m_display = nullptr;
	m_window = 0;
}

} // namespace Vst
} // namespace Steinberg
