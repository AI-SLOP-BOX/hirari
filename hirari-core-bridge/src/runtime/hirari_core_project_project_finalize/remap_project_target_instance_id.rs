fn remap_project_target_instance_id(
    target_instance_id: &str,
    native_track_ids: &std::collections::HashMap<u32, u32>,
) -> anyhow::Result<String> {
    if target_instance_id.starts_with("macro:") {
        return Ok(target_instance_id.to_owned());
    }
    let Some((persisted_track_id, slot_index)) =
        parse_plugin_instance_id(target_instance_id)
    else {
        anyhow::bail!("project mapping targets an invalid plugin instance");
    };
    let Some(native_track_id) = native_track_ids.get(&persisted_track_id).copied() else {
        anyhow::bail!("project mapping targets an unknown track");
    };
    Ok(format!("track:{native_track_id}:slot:{slot_index}"))
}include!("finalize_loaded_project.rs");

