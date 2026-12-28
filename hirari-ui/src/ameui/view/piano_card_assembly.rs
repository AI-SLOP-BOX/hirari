// Piano workspace card assembly: the roll card stays focused on the
// primary toolbar, while the expanded advanced tools dock as a
// separate right-hand MIDI TOOLS panel beside it.

impl HirariAmeApp {
    pub(in crate::ameui) fn piano_workspace_card(
        &self,
        piano_selector: View,
        piano_window_header: View,
        advanced_panel: Option<View>,
    ) -> View {
        let canvas_height = if self.compact_layout.get() { 260 } else { 420 };
        let piano_body = View::Card(vec![View::VStack(vec![
            piano_selector,
            piano_window_header,
            View::canvas("piano").frame(None, Some(canvas_height)),
        ])]);
        match advanced_panel {
            Some(tools_panel) => View::HStack(vec![
                piano_body.grow(1),
                tools_panel.frame(
                    Some(if self.compact_layout.get() { 300 } else { 420 }),
                    None,
                ),
            ]),
            None => piano_body,
        }
    }
}
