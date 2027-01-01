impl HirariAmeApp {
    pub(in crate::ameui) fn poll_cd_delivery(&mut self, core: &HirariCore) {
        // CD disc-delivery dialog result: CUE sheet or DDP manifest JSON
        // selected by the destination extension from the export card.
        for outcome in drain_dialog_outcomes(&self.pending_cd_delivery) {
            match dialog_picked_path(outcome) {
                Ok(Some(path)) => {
                    let extension = path
                        .extension()
                        .and_then(|extension| extension.to_str())
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    let project_stem = self
                        .project_path
                        .borrow()
                        .as_deref()
                        .and_then(|project| std::path::Path::new(project).file_stem())
                        .and_then(|stem| stem.to_str())
                        .map(str::to_owned)
                        .unwrap_or_else(|| "Untitled Session".to_owned());
                    let stem: String = project_stem
                        .chars()
                        .filter(|character| !character.is_control() && *character != '"' && *character != '\0')
                        .take(128)
                        .collect();
                    let stem = if stem.trim().is_empty() {
                        "Untitled Session".to_owned()
                    } else {
                        stem.trim().to_owned()
                    };
                    let path_text = path.to_string_lossy();
                    let (response, success_status, success_feedback, failure_label) = if extension
                        == "cue"
                    {
                        (
                            core.export_cd_cue_sheet_json(&path_text, &format!("{stem}.wav")),
                            "CD CUE SHEET EXPORTED",
                            format!("CUE SHEET SAVED: {}", path.display()),
                            "CUE SHEET",
                        )
                    } else if extension == "json" {
                        (
                            core.export_ddp_manifest_json(&path_text, &stem, "", "Hirari"),
                            "DDP MANIFEST EXPORTED",
                            format!("DDP MANIFEST SAVED: {}", path.display()),
                            "DDP MANIFEST",
                        )
                    } else if extension == "wav" {
                        let payload = self.bwf_metadata.get().payload_json();
                        (
                            core.embed_wav_broadcast_metadata_json(&path_text, &payload),
                            "BWF METADATA EMBEDDED",
                            format!("BWF METADATA SAVED: {}", path.display()),
                            "BWF METADATA",
                        )
                    } else {
                        (
                            "{\"ok\":false,\"code\":\"unsupported_extension\"}".to_owned(),
                            "CD EXPORT FAILED",
                            format!("CD EXPORT FAILED: UNSUPPORTED EXTENSION {}", path.display()),
                            "CD EXPORT",
                        )
                    };
                    let value: serde_json::Value =
                        serde_json::from_str(&response).unwrap_or_default();
                    if value.get("ok").and_then(serde_json::Value::as_bool) == Some(true) {
                        self.status.set(success_status.to_owned());
                        self.set_transport_feedback(success_feedback);
                    } else {
                        let code = value
                            .get("code")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("failed");
                        self.status.set(format!("{failure_label} FAILED"));
                        self.set_transport_feedback(format!("{failure_label} FAILED: {code}"));
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    self.set_transport_feedback(format!("CD EXPORT FAILED: {error}"));
                }
            }
        }
        self.poll_ddp_package(core);
    }
}
