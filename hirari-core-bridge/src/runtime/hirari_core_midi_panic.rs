impl HirariCore {
    /// Requests MIDI Panic: the next live engine block sends all-notes-off
    /// and clears preview/instrument voices. Returns false without an engine.
    pub fn midi_panic(&self) -> bool {
        match self.engine_opt() {
            Some(engine) => {
                engine.get_core().request_midi_panic();
                true
            }
            None => false,
        }
    }

    pub fn midi_panic_diagnostic_json(&self) -> String {
        if self.midi_panic() {
            serde_json::json!({
                "ok": true,
                "operation": "midi_panic",
            })
            .to_string()
        } else {
            serde_json::json!({
                "ok": false,
                "code": "engine_unavailable",
                "retryable": true,
            })
            .to_string()
        }
    }
}
