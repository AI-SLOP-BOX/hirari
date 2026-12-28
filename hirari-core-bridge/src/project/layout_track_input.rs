#[derive(Debug, Deserialize)]
struct LayoutTrack {
    id: u32,
    #[serde(default)]
    name: String,
    #[serde(rename = "type", default = "default_track_type")]
    track_type: String,
    #[serde(default = "default_volume")]
    volume: f32,
    #[serde(default)]
    pan: f32,
    #[serde(default)]
    spatial_x: f32,
    #[serde(default)]
    spatial_y: f32,
    #[serde(default)]
    spatial_z: f32,
    #[serde(default)]
    midi_transpose: Option<f32>,
    #[serde(default)]
    midi_velocity_shift: Option<f32>,
    #[serde(default)]
    midi_velocity_scale: Option<f32>,
    #[serde(default)]
    midi_velocity_compression: Option<f32>,
    #[serde(default)]
    midi_velocity_limit: Option<f32>,
    #[serde(default, alias = "mute")]
    muted: bool,
    #[serde(default)]
    solo: bool,
    #[serde(default, alias = "recordArmed")]
    record_armed: bool,
    #[serde(default, alias = "phaseInvert")]
    phase_invert: bool,
    #[serde(default)]
    follow_chord_track: bool,
    #[serde(default)]
    color: Option<u32>,
    #[serde(default)]
    hidden: bool,
    #[serde(default)]
    input_monitor_mode: u8,
    #[serde(default)]
    deactivated: bool,
    #[serde(default, alias = "trackDelaySamples")]
    track_delay_samples: u32,
    #[serde(default)]
    frozen: bool,
    #[serde(default)]
    frozen_total_samples: u64,
    #[serde(default)]
    frozen_sample_rate: u32,
    #[serde(default)]
    frozen_path: String,
    #[serde(default)]
    volume_automation: Vec<AutomationPointContract>,
    #[serde(default)]
    pan_automation: Vec<AutomationPointContract>,
    #[serde(default, alias = "trackDelayAutomation")]
    track_delay_automation: Vec<AutomationPointContract>,
    #[serde(default)]
    plugin_automation: Vec<crate::plugin_parameters::PluginAutomationLane>,
    #[serde(default)]
    plugin_types: Vec<u32>,
    #[serde(
        default,
        rename = "plugin_bypass",
        alias = "pluginBypass",
        alias = "plugin_bypasses"
    )]
    plugin_bypasses: Vec<bool>,
    #[serde(default, alias = "pluginParameterValues")]
    plugin_parameter_values: Vec<Vec<f32>>,
    #[serde(default)]
    plugin_state_hex: Vec<String>,
    #[serde(default)]
    plugin_gui_state_hex: Vec<String>,
    #[serde(default)]
    plugin_state_versions: Vec<u32>,
    #[serde(default)]
    sandbox_plugin_paths: Vec<String>,
    #[serde(default)]
    sandbox_plugin_state_hex: Vec<String>,
    #[serde(default)]
    sandbox_plugin_state_versions: Vec<u32>,
    #[serde(default)]
    expression_map: Vec<crate::project_contracts::ExpressionMapEntry>,
    #[serde(default)]
    expression_map_pro: Option<crate::expression_map::ExpressionMapPro>,
    #[serde(default)]
    sidechain_routes: Vec<SidechainRouteContract>,
    #[serde(default)]
    feedback_routes: Vec<FeedbackRouteContract>,
    #[serde(default)]
    regions: Vec<LayoutRegion>,
}
