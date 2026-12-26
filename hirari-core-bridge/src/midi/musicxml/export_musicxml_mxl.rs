

/// Exports as compressed MusicXML (`.mxl`): a deterministic ZIP
/// with a stored `mimetype` entry, `META-INF/container.xml` naming
/// `score.xml` as the rootfile, and the score XML produced by
/// [`export_musicxml`]. Timestamps are pinned to the DOS epoch so
/// re-exporting an unchanged score yields identical bytes.
pub fn export_musicxml_mxl(
    parts: &[MusicXmlExportPart],
    time_signatures: &[MusicXmlTimeSignature],
    tempo_events: &[MusicXmlExportTempoEvent],
    title: &str,
    key_signature_events: &[crate::project_contracts::KeySignatureEventContract],
    fallback_key_signature: &KeySignatureContract,
    chord_events: &[MusicXmlChordEvent],
) -> Result<Vec<u8>, String> {
    export_musicxml_mxl_inner(
        parts,
        time_signatures,
        tempo_events,
        title,
        key_signature_events,
        fallback_key_signature,
        chord_events,
        &[],
    )
}

/// Compressed twin of [`export_musicxml_with_repeat`] (batch 571).
#[allow(clippy::too_many_arguments)]
pub fn export_musicxml_mxl_with_repeat(
    parts: &[MusicXmlExportPart],
    time_signatures: &[MusicXmlTimeSignature],
    tempo_events: &[MusicXmlExportTempoEvent],
    title: &str,
    key_signature_events: &[crate::project_contracts::KeySignatureEventContract],
    fallback_key_signature: &KeySignatureContract,
    chord_events: &[MusicXmlChordEvent],
    repeat_ranges: &[(f64, f64)],
) -> Result<Vec<u8>, String> {
    export_musicxml_mxl_inner(
        parts,
        time_signatures,
        tempo_events,
        title,
        key_signature_events,
        fallback_key_signature,
        chord_events,
        repeat_ranges,
    )
}

#[allow(clippy::too_many_arguments)]
fn export_musicxml_mxl_inner(
    parts: &[MusicXmlExportPart],
    time_signatures: &[MusicXmlTimeSignature],
    tempo_events: &[MusicXmlExportTempoEvent],
    title: &str,
    key_signature_events: &[crate::project_contracts::KeySignatureEventContract],
    fallback_key_signature: &KeySignatureContract,
    chord_events: &[MusicXmlChordEvent],
    repeat_ranges: &[(f64, f64)],
) -> Result<Vec<u8>, String> {
    use std::io::Write as _;
    let xml = export_musicxml_inner(
        parts,
        time_signatures,
        tempo_events,
        title,
        key_signature_events,
        fallback_key_signature,
        chord_events,
        repeat_ranges,
    )?;
    let container = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<container><rootfiles><rootfile full-path=\"score.xml\" media-type=\"application/vnd.recordare.musicxml+xml\"/></rootfiles></container>\n";
    let cursor = std::io::Cursor::new(Vec::<u8>::new());
    let mut archive = zip::ZipWriter::new(cursor);
    let options = zip::write::SimpleFileOptions::default()
        .last_modified_time(crate::project_archive::fixed_zip_time());
    let stored = options.compression_method(zip::CompressionMethod::Stored);
    let deflated = options.compression_method(zip::CompressionMethod::Deflated);
    archive
        .start_file("mimetype", stored)
        .map_err(|error| format!("could not write .mxl mimetype entry: {error}"))?;
    archive
        .write_all(b"application/vnd.recordare.musicxml+xml")
        .map_err(|error| format!("could not write .mxl mimetype entry: {error}"))?;
    archive
        .start_file("META-INF/container.xml", deflated)
        .map_err(|error| format!("could not write .mxl container entry: {error}"))?;
    archive
        .write_all(container.as_bytes())
        .map_err(|error| format!("could not write .mxl container entry: {error}"))?;
    archive
        .start_file("score.xml", deflated)
        .map_err(|error| format!("could not write .mxl score entry: {error}"))?;
    archive
        .write_all(xml.as_bytes())
        .map_err(|error| format!("could not write .mxl score entry: {error}"))?;
    let cursor = archive
        .finish()
        .map_err(|error| format!("could not finish .mxl archive: {error}"))?;
    Ok(cursor.into_inner())
}

pub fn write_musicxml(path: &Path, xml: &str) -> Result<(), String> {
    if path.as_os_str().is_empty() || xml.len() > MAX_XML_BYTES {
        return Err("MusicXML output path or document is invalid".into());
    }
    fs::write(path, xml).map_err(|error| format!("could not write MusicXML: {error}"))
}

#[cfg(test)]
mod tests {
    include!("export_part.rs");
    include!("repeat_range_round_trips_and_plain_exports_emit_none.rs");
    include!("ornaments_round_trip_and_plain_export_emits_none.rs");
}
