use crate::ameui::shell::draw_mixer::{
    aux_send_dest_ids, compute_strip_sends, fader_gain, is_mixer_return, mixer_columns,
    mixer_fader_extent, mixer_full_layout, mixer_link_chip_top, mixer_send_chip_local_x,
    MIXER_HOVER_MASTER, MIXER_LINK_CHIP_HEIGHT, MIXER_LINK_CHIP_LEFT, MIXER_LINK_CHIP_RIGHT,
    MIXER_SEND_CHIP_BOTTOM, MIXER_SEND_CHIP_TOP, MIXER_SEND_WELL_BOTTOM, MIXER_SEND_WELL_TOP,
};
use crate::ameui::*;
use hirari_core_bridge::{MixerDragTarget, MixerSendDrag};

#[derive(Clone, Copy, Debug)]
pub(in crate::ameui) enum MixerGesture {
    Fader {
        track_id: Option<u32>,
        top: f64,
        bottom: f64,
        initial_gain: f32,
    },
    Pan {
        track_id: u32,
        scale_x: f64,
        origin_x: f64,
        initial_pan: f32,
    },
    Send {
        drag: MixerSendDrag,
        press_y: f64,
        moved: bool,
    },
}

/// Core `load_generation` from the editor-open-slots envelope — the
/// public envelope the diagnostics poll already parses. It bumps only
/// at project-commit points (load finalize, legacy load, backup
/// restore, new project, completed rollbacks), never on in-project
/// edits, so it scopes the link set to one project without touching
/// within-project link semantics (round-34 P2-7). No new core API:
/// the counter itself is `pub(crate)` core-side.
fn mixer_link_load_generation(core: &HirariCore) -> Option<u64> {
    serde_json::from_str::<serde_json::Value>(&core.plugin_editor_open_slots_json())
        .ok()?
        .get("load_generation")?
        .as_u64()
}include!("preview_mixer_value.rs");
include!("on_mixer_pointer.rs");


#[cfg(test)]
mod tests {
    include!("pointer.rs");
    include!("renamed_return_linked_track_receives_no_linked_moves.rs");
    include!("linked_mute_toggle_flips_the_set_in_one_undo_and_unlink_stops_it.rs");
}
