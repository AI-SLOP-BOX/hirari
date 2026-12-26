//! DAWproject 1.0 import/export for exchanging a Hirari arrangement with other DAWs.
//! Audio is embedded; tracks, audio clips, MIDI notes, tempo, meter, and
//! arrangement markers are represented in the portable project XML. The
//! import/export families and the XML/JSON primitives were split into
//! sibling modules; see dawproject_import.rs, dawproject_export.rs and
//! dawproject_parse.rs.
include!("dawproject/max_media_file_bytes.rs");
