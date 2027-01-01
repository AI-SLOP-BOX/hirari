impl HirariAmeApp {
    pub(in crate::ameui) fn poll_ddp_package(&mut self, core: &HirariCore) {
        for outcome in drain_dialog_outcomes(&self.pending_ddp_package) {
            match dialog_picked_path(outcome) {
                Ok(Some(wav_path)) => {
                    let project_stem = self
                        .project_path
                        .borrow()
                        .as_deref()
                        .and_then(|project| std::path::Path::new(project).file_stem())
                        .and_then(|stem| stem.to_str())
                        .map(str::to_owned)
                        .unwrap_or_else(|| "Untitled Session".to_owned());
                    let album: String = project_stem
                        .chars()
                        .filter(|character| !character.is_control() && *character != '"')
                        .take(128)
                        .collect();
                    let album = if album.trim().is_empty() {
                        "Untitled Session".to_owned()
                    } else {
                        album.trim().to_owned()
                    };
                    let wav_stem: String = wav_path
                        .file_stem()
                        .and_then(|stem| stem.to_str())
                        .unwrap_or("master")
                        .chars()
                        .filter(|character| {
                            character.is_alphanumeric() || matches!(character, '-' | '_' | ' ')
                        })
                        .take(64)
                        .collect();
                    let wav_stem = if wav_stem.trim().is_empty() {
                        "master".to_owned()
                    } else {
                        wav_stem.trim().to_owned()
                    };
                    let parent = wav_path
                        .parent()
                        .filter(|parent| !parent.as_os_str().is_empty())
                        .unwrap_or_else(|| std::path::Path::new("."));
                    let package_dir = parent.join(format!("{wav_stem}-ddp-package"));
                    let directory = package_dir.to_string_lossy();
                    let wav_text = wav_path.to_string_lossy();
                    let response = core.export_ddp_package_json(
                        &directory,
                        &wav_text,
                        &album,
                        "",
                        "Hirari",
                    );
                    let value: serde_json::Value =
                        serde_json::from_str(&response).unwrap_or_default();
                    if value.get("ok").and_then(serde_json::Value::as_bool) == Some(true) {
                        let tracks = value["tracks"].as_u64().unwrap_or(0);
                        let sectors = value["sectors"].as_u64().unwrap_or(0);
                        self.status.set("DDP PACKAGE EXPORTED".to_owned());
                        self.set_transport_feedback(format!(
                            "DDP PACKAGE SAVED: {} · {tracks} TRACKS · {sectors} SECTORS",
                            package_dir.display()
                        ));
                    } else {
                        let code = value
                            .get("code")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("failed");
                        self.status.set("DDP PACKAGE FAILED".to_owned());
                        self.set_transport_feedback(format!("DDP PACKAGE FAILED: {code}"));
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    self.set_transport_feedback(format!("DDP PACKAGE FAILED: {error}"));
                }
            }
        }
    }
}
