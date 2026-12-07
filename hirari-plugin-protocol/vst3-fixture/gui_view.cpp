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
	// Bright fill + label so attach is visible in screenshots even
	// when the host window itself presents black (headless Xvfb).
	// Drawn after mapping so the contents land in the live pixmap.
	{
		XGCValues gcValues {};
		gcValues.foreground = 0xC0288B;
		GC gc = XCreateGC (m_display, m_window, GCForeground, &gcValues);
		XFillRectangle (m_display, m_window, gc, 0, 0, 320, 240);
		XSetForeground (m_display, gc, 0xFFFFFF);
		XFontStruct* font = XLoadQueryFont (m_display, "fixed");
		if (font)
			XSetFont (m_display, gc, font->fid);
		const char* label = "GUI FIXTURE";
		XDrawString (m_display, m_window, gc, 16, 32, label, static_cast<int> (std::strlen (label)));
		if (font)
			XFreeFont (m_display, font);
		XFreeGC (m_display, gc);
	}
	XSync (m_display, False);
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
