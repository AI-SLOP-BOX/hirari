use super::*;

pub(crate) fn write_automation_points(
    writer: &mut LayoutWriter,
    points: &[HirariLayoutAutomationPoint],
) -> bool {
    writer.raw(b"[");
    for (index, point) in points.iter().enumerate() {
        if writer.cancelled() {
            return false;
        }
        if index > 0 {
            writer.raw(b",");
        }
        writer.raw(b"{\"time\":");
        writer.number(point.time);
        writer.raw(b",\"value\":");
        writer.number32(point.value);
        writer.raw(b",\"curve\":");
        writer.number32(point.curve);
        writer.raw(b"}");
    }
    writer.raw(b"]");
    true
}

pub(crate) fn write_note_segment(
    writer: &mut LayoutWriter,
    start_seconds: f64,
    end_seconds: f64,
    detected_pitch_cents: f64,
    pitch_offset_cents: f64,
    formant_offset_cents: f64,
    anchors: &[HirariAudioNoteAnchor],
) -> bool {
    writer.raw(b"{\"start\":");
    writer.number(start_seconds);
    writer.raw(b",\"end\":");
    writer.number(end_seconds);
    writer.raw(b",\"detected_pitch_cents\":");
    writer.number(detected_pitch_cents);
    writer.raw(b",\"pitch_offset_cents\":");
    writer.number(pitch_offset_cents);
    writer.raw(b",\"formant_offset_cents\":");
    writer.number(formant_offset_cents);
    writer.raw(b",\"anchors\":[");
    for (index, anchor) in anchors.iter().enumerate() {
        if writer.cancelled() {
            return false;
        }
        if index > 0 {
            writer.raw(b",");
        }
        writer.raw(b"{\"position\":");
        writer.number(anchor.position_seconds);
        writer.raw(b",\"pitch_cents\":");
        writer.number(anchor.pitch_cents);
        writer.raw(b",\"formant_cents\":");
        writer.number(anchor.formant_cents);
        writer.raw(b"}");
    }
    writer.raw(b"]}");
    true
}

pub(crate) unsafe fn write_region_note_segments(
    writer: &mut LayoutWriter,
    region: &HirariLayoutRegion,
) -> bool {
    if region.note_store.is_null() {
        return false;
    }
    writer.raw(b"[");
    let mut first = true;
    if !region.note_frozen.is_null() {
        let frozen = unsafe { &*region.note_frozen };
        for (curve, range) in frozen.segment_views() {
            if writer.cancelled() {
                return false;
            }
            let anchors = match unsafe { optional_slice(curve.anchors, curve.anchor_count) } {
                Some(anchors) => anchors,
                None => return false,
            };
            if !first {
                writer.raw(b",");
            }
            first = false;
            if !write_note_segment(
                writer,
                curve.start_seconds,
                curve.end_seconds,
                range.detected_pitch_cents,
                curve.pitch_offset_cents,
                curve.formant_offset_cents,
                anchors,
            ) {
                return false;
            }
        }
        writer.raw(b"]");
        return true;
    }

    let mut segment_count = 0usize;
    let mut anchor_total = 0usize;
    if !unsafe {
        hirari_region_vari_audio_store_sizes(
            region.note_store,
            &mut segment_count,
            &mut anchor_total,
        )
    } {
        return false;
    }
    // The note store already enforces these bounds; they only keep the
    // materialization allocation honest if a foreign store is passed in.
    if segment_count > 4096 || anchor_total > 4096 * 4096 {
        return false;
    }
    if segment_count > 0 {
        let mut segments = vec![HirariAudioNoteSegment::default(); segment_count];
        let mut anchors = vec![HirariAudioNoteAnchor::default(); anchor_total];
        let mut offsets = vec![0usize; segment_count];
        let mut counts = vec![0usize; segment_count];
        let mut written_segments = 0usize;
        let mut written_anchors = 0usize;
        if !unsafe {
            hirari_region_vari_audio_store_materialize(
                region.note_store,
                segments.as_mut_ptr(),
                segments.len(),
                anchors.as_mut_ptr(),
                anchors.len(),
                offsets.as_mut_ptr(),
                counts.as_mut_ptr(),
                &mut written_segments,
                &mut written_anchors,
            )
        } {
            return false;
        }
        for index in 0..written_segments {
            if writer.cancelled() {
                return false;
            }
            let segment = segments[index];
            let start = offsets[index];
            let count = counts[index];
            if start > written_anchors || count > written_anchors - start {
                return false;
            }
            if !first {
                writer.raw(b",");
            }
            first = false;
            if !write_note_segment(
                writer,
                segment.start_seconds,
                segment.end_seconds,
                segment.detected_pitch_cents,
                segment.pitch_offset_cents,
                segment.formant_offset_cents,
                &anchors[start..start + count],
            ) {
                return false;
            }
        }
    }
    writer.raw(b"]");
    true
}

pub(crate) unsafe fn write_region_processing_history(
    writer: &mut LayoutWriter,
    region: &HirariLayoutRegion,
) -> bool {
    if region.processing_store.is_null() {
        return false;
    }
    let mut count = 0usize;
    let mut byte_total = 0usize;
    if !unsafe {
        crate::region_processing_history::hirari_region_processing_history_sizes(
            region.processing_store,
            &mut count,
            &mut byte_total,
        )
    } {
        return false;
    }
    if count > 4096 || byte_total > 1_048_576 {
        return false;
    }
    let mut views = vec![HirariEventStepView::default(); count];
    let mut bytes = vec![0u8; byte_total];
    let mut written_count = 0usize;
    let mut written_bytes = 0usize;
    if !unsafe {
        crate::region_processing_history::hirari_region_processing_history_materialize(
            region.processing_store,
            views.as_mut_ptr(),
            views.len(),
            bytes.as_mut_ptr(),
            bytes.len(),
            &mut written_count,
            &mut written_bytes,
        )
    } {
        return false;
    }
    writer.raw(b"[");
    for (index, view) in views.iter().take(written_count).enumerate() {
        if writer.cancelled() {
            return false;
        }
        if index > 0 {
            writer.raw(b",");
        }
        if view.operation_offset > written_bytes
            || view.operation_len > written_bytes - view.operation_offset
        {
            return false;
        }
        let operation = &bytes[view.operation_offset..view.operation_offset + view.operation_len];
        writer.raw(b"{\"id\":");
        writer.raw(view.id.to_string().as_bytes());
        writer.raw(b",\"operation\":\"");
        writer.text(operation);
        writer.raw(b"\",\"parameter\":");
        writer.number32(view.parameter);
        writer.raw(b",\"enabled\":");
        writer.boolean(view.enabled);
        writer.raw(b"}");
    }
    writer.raw(b"]");
    true
}

pub(crate) unsafe fn write_region(writer: &mut LayoutWriter, region: &HirariLayoutRegion) -> bool {
    let state = &region.state;
    let name = match unsafe { string_bytes(&region.name) } {
        Some(name) => name,
        None => return false,
    };
    let path = match unsafe { string_bytes(&region.path) } {
        Some(path) => path,
        None => return false,
    };
    let markers = match unsafe { optional_slice(region.warp_markers, region.warp_marker_count) } {
        Some(markers) => markers,
        None => return false,
    };
    let ranges = match unsafe { optional_slice(region.range_edits, region.range_edit_count) } {
        Some(ranges) => ranges,
        None => return false,
    };

    writer.raw(b"{\"id\":");
    writer.raw(region.id.to_string().as_bytes());
    writer.raw(b",\"name\":\"");
    writer.text(name);
    writer.raw(b"\",\"start\":");
    writer.raw(state.start.to_string().as_bytes());
    writer.raw(b",\"len\":");
    writer.raw(state.len.to_string().as_bytes());
    writer.raw(b",\"source_length\":");
    writer.raw(state.source_length.to_string().as_bytes());
    writer.raw(b",\"source_sample_rate\":");
    writer.raw(region.source_sample_rate.to_string().as_bytes());
    writer.raw(b",\"source_offset\":");
    writer.raw(state.source_offset.to_string().as_bytes());
    writer.raw(b",\"base_start\":");
    writer.raw(state.base_start.to_string().as_bytes());
    writer.raw(b",\"base_source_offset\":");
    writer.raw(state.base_source_offset.to_string().as_bytes());
    writer.raw(b",\"base_length\":");
    writer.raw(state.base_length.to_string().as_bytes());
    writer.raw(b",\"muted\":");
    writer.boolean(state.muted);
    writer.raw(b",\"locked\":");
    writer.boolean(state.locked);
    writer.raw(b",\"path\":\"");
    writer.text(path);
    writer.raw(b"\",\"missing\":");
    writer.boolean(region.missing);
    writer.raw(b",\"audio_loaded\":");
    writer.boolean(region.audio_loaded);
    writer.raw(b",\"clip_gain\":");
    writer.number32(state.clip_gain);
    writer.raw(b",\"fade_in_samples\":");
    writer.raw(state.fade_in_samples.to_string().as_bytes());
    writer.raw(b",\"fade_out_samples\":");
    writer.raw(state.fade_out_samples.to_string().as_bytes());
    if state.fade_in_shape != 0 {
        writer.raw(b",\"fade_in_shape\":");
        writer.raw(state.fade_in_shape.to_string().as_bytes());
    }
    if state.fade_out_shape != 0 {
        writer.raw(b",\"fade_out_shape\":");
        writer.raw(state.fade_out_shape.to_string().as_bytes());
    }
    writer.raw(b",\"reverse\":");
    writer.boolean(state.reverse);
    writer.raw(b",\"warp_ratio\":");
    writer.number(state.warp_ratio);
    writer.raw(b",\"pitch_preserve_warp\":");
    writer.boolean(state.pitch_preserve_warp);
    writer.raw(b",\"pitch_semitones\":");
    writer.number32(state.pitch_semitones);
    writer.raw(b",\"loop_count\":");
    writer.raw(state.loop_count.to_string().as_bytes());
    writer.raw(b",\"sync_group\":");
    writer.raw(state.sync_group.to_string().as_bytes());
    writer.raw(b",\"warp_markers\":[");
    for (index, marker) in markers.iter().enumerate() {
        if writer.cancelled() {
            return false;
        }
        if index > 0 {
            writer.raw(b",");
        }
        writer.raw(b"{\"source_sample\":");
        writer.raw(marker.source_sample.to_string().as_bytes());
        writer.raw(b",\"timeline_sample\":");
        writer.raw(marker.timeline_sample.to_string().as_bytes());
        writer.raw(b",\"transient\":");
        writer.boolean(marker.transient != 0);
        writer.raw(b"}");
    }
    writer.raw(b"],\"range_edits\":[");
    for (index, edit) in ranges.iter().enumerate() {
        if writer.cancelled() {
            return false;
        }
        if index > 0 {
            writer.raw(b",");
        }
        writer.raw(b"{\"start\":");
        writer.raw(edit.start.to_string().as_bytes());
        writer.raw(b",\"end\":");
        writer.raw(edit.end.to_string().as_bytes());
        writer.raw(b",\"gain\":");
        writer.number32(edit.gain);
        writer.raw(b",\"fade_in\":");
        writer.raw(edit.fade_in.to_string().as_bytes());
        writer.raw(b",\"fade_out\":");
        writer.raw(edit.fade_out.to_string().as_bytes());
        writer.raw(b"}");
    }
    writer.raw(b"],\"audio_note_segments\":");
    if !unsafe { write_region_note_segments(writer, region) } {
        return false;
    }
    writer.raw(b",\"processing_history\":");
    if !unsafe { write_region_processing_history(writer, region) } {
        return false;
    }
    writer.raw(b"}");
    true
}

pub(crate) fn marker_value(parameters: &[HirariLayoutParameterBlock], index: usize) -> Option<f32> {
    let Some(block) = parameters.get(index) else {
        return Some(0.0);
    };
    let values = unsafe { optional_slice(block.values, block.count) }?;
    Some(values.first().copied().unwrap_or(0.0))
}
