impl HirariCore {
    /// Embeds BWF `bext` and/or `iXML` chunks into a RIFF/WAVE file. The
    /// payload is JSON `{"bext": {...} | null, "ixml": {...} | null}` with
    /// the `BroadcastWaveChunk` / `IxmlChunk` field names; at least one chunk
    /// is required and invalid metadata leaves the WAV untouched.
    pub fn embed_wav_broadcast_metadata_json(&self, path: &str, payload: &str) -> String {
        if path.trim().is_empty() || path.contains('\0') {
            return serde_json::json!({
                "ok": false,
                "code": "invalid_path",
            })
            .to_string();
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(payload) else {
            return serde_json::json!({
                "ok": false,
                "code": "invalid_broadcast_metadata",
            })
            .to_string();
        };
        if value.get("bext").is_none() && value.get("ixml").is_none() {
            return serde_json::json!({
                "ok": false,
                "code": "invalid_broadcast_metadata",
            })
            .to_string();
        }
        let bext = match value.get("bext") {
            None | Some(serde_json::Value::Null) => None,
            Some(raw) => match serde_json::from_value::<crate::delivery::BroadcastWaveChunk>(
                raw.clone(),
            ) {
                Ok(chunk) => Some(chunk),
                Err(_) => {
                    return serde_json::json!({
                        "ok": false,
                        "code": "invalid_broadcast_metadata",
                    })
                    .to_string();
                }
            },
        };
        let ixml = match value.get("ixml") {
            None | Some(serde_json::Value::Null) => None,
            Some(raw) => match serde_json::from_value::<crate::delivery::IxmlChunk>(raw.clone())
            {
                Ok(chunk) => Some(chunk),
                Err(_) => {
                    return serde_json::json!({
                        "ok": false,
                        "code": "invalid_broadcast_metadata",
                    })
                    .to_string();
                }
            },
        };
        match crate::delivery::embed_broadcast_metadata(
            std::path::Path::new(path),
            bext.as_ref(),
            ixml.as_ref(),
        ) {
            Ok(bytes) => serde_json::json!({
                "ok": true,
                "operation": "embed_wav_broadcast_metadata",
                "path": path,
                "bext": bext.is_some(),
                "ixml": ixml.is_some(),
                "bytes": bytes,
            })
            .to_string(),
            Err(code) => serde_json::json!({
                "ok": false,
                "code": code,
            })
            .to_string(),
        }
    }
}


impl HirariCore {
    /// Reads BWF `bext` and iXML metadata embedded in a RIFF/WAVE file as
    /// JSON: `{ok, bext: {...} | null, ixml: string | null}`.
    pub fn wav_broadcast_metadata_json(&self, path: &str) -> String {
        if path.trim().is_empty() || path.contains('\0') {
            return serde_json::json!({"ok": false, "code": "invalid_path"}).to_string();
        }
        match crate::delivery::read_wav_broadcast_metadata(std::path::Path::new(path)) {
            Ok(metadata) => {
                let bext = match metadata.bext {
                    Some(chunk) => serde_json::to_value(chunk).unwrap_or(serde_json::Value::Null),
                    None => serde_json::Value::Null,
                };
                serde_json::json!({
                    "ok": true,
                    "operation": "wav_broadcast_metadata",
                    "path": path,
                    "bext": bext,
                    "ixml": metadata.ixml,
                })
                .to_string()
            }
            Err(code) => serde_json::json!({"ok": false, "code": code}).to_string(),
        }
    }
}
