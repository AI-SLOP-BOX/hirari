

fn format_for_path(path: &str) -> &'static str {
    let normalized = path.to_ascii_lowercase();
    if normalized.starts_with("builtin://") {
        "builtin"
    } else if normalized.ends_with(".clap") {
        "clap"
    } else if normalized.ends_with(".vst3") {
        "vst3"
    } else if normalized.ends_with(".component") {
        "au"
    } else {
        "auto"
    }
}

const MAX_SANDBOX_PLUGIN_PATH_BYTES: usize = 4096;

/// Byte-level counterpart of `format_for_path` for engine callers: the path
/// may be non-UTF-8, so acceptance only compares ASCII prefixes/suffixes.
pub(crate) fn path_supported(path: &str) -> bool {
    supported_bundle_path(path.as_bytes())
}

fn supported_bundle_path(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.len() > MAX_SANDBOX_PLUGIN_PATH_BYTES || bytes.contains(&0) {
        return false;
    }
    let ends_with = |suffix: &[u8]| {
        bytes.len() >= suffix.len()
            && bytes[bytes.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
    };
    (bytes.len() >= b"builtin://".len()
        && bytes[..b"builtin://".len()].eq_ignore_ascii_case(b"builtin://"))
        || ends_with(b".vst3")
        || ends_with(b".component")
        || ends_with(b".clap")
}

/// Reports whether the engine should attempt to load this path as a sandboxed
/// plugin bundle. This module owns the accepted formats, so the engine no
/// longer normalises and re-checks the suffix itself.
#[no_mangle]
pub unsafe extern "C" fn hirari_plugin_sandbox_path_supported(
    path: *const u8,
    path_len: usize,
) -> bool {
    if path.is_null() || path_len == 0 {
        return false;
    }
    let bytes = unsafe { std::slice::from_raw_parts(path, path_len) };
    supported_bundle_path(bytes)
}

#[cfg(test)]
#[path = "../plugin_sandbox_host_path_policy_tests.rs"]
mod plugin_sandbox_host_path_policy_tests;

/// Parses one `--params` probe document into validated parameter records.
/// Malformed entries are skipped; the probe stays fail-open (an empty list
/// just means "no discovery", never a load failure).
pub(crate) fn parse_discovered_parameters(
    json: &str,
) -> Vec<crate::plugin_parameters::PluginParameter> {
    let Ok(document) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    let Some(parameters) = document
        .get("parameters")
        .and_then(|value| value.as_array())
    else {
        return Vec::new();
    };
    parameters
        .iter()
        .filter_map(|entry| {
            let id = entry.get("id")?.as_u64()? as u32;
            let name = entry.get("name")?.as_str()?.to_owned();
            let unit = entry.get("unit")?.as_str().unwrap_or("").to_owned();
            let min = entry.get("min")?.as_f64().unwrap_or(0.0);
            let max = entry.get("max")?.as_f64().unwrap_or(1.0);
            let default = entry.get("default")?.as_f64().unwrap_or(0.0);
            let flags = entry.get("flags")?.as_u64().unwrap_or(0);
            let parameter = crate::plugin_parameters::PluginParameter {
                id,
                name,
                unit,
                min,
                max,
                default,
                automatable: flags & 1 != 0,
                read_only: flags & 2 != 0,
            };
            parameter.validate().then_some(parameter)
        })
        .collect()
}

fn worker_format(plugin_path: &str, requested_format: &str) -> String {
    if requested_format.is_empty() || requested_format == "auto" {
        format_for_path(plugin_path).to_string()
    } else {
        requested_format.to_ascii_lowercase()
    }
}

fn new_sandbox_host(
    plugin_path: &str,
    sample_rate: f64,
    max_block_size: u32,
    channels: u32,
    requested_format: &str,
) -> Box<SandboxHost> {
    SandboxHost::new(
        plugin_path.to_string(),
        sample_rate,
        max_block_size,
        channels,
        requested_format.to_string(),
    )
}

/// Chain-owned worker node: the effect chain holds one of these per isolated
/// plugin slot and calls it directly. The C++ engine used to wrap the same host
/// in a `DSP::IProcessor` subclass; the marshalling below is that wrapper.
#[path = "../plugin_sandbox_chain.rs"]
pub mod chain;

#[cfg(test)]
mod sandbox_host_initial_rate_tests {
    use super::*;

    #[test]
    fn initial_rate_passes_supported_rates_through_and_falls_back_otherwise() {
        for rate in [8_000.0, 44_100.0, 48_000.0, 192_000.0, 384_000.0] {
            assert_eq!(normalized_initial_sample_rate(rate), rate, "{rate}");
        }
        for rate in [
            0.0,
            -1.0,
            1.0,
            7_999.9,
            384_000.1,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ] {
            assert_eq!(normalized_initial_sample_rate(rate), 44_100.0, "{rate}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn new_host_uses_normalized_initial_rate_everywhere() {
        for (given, expected) in [(48_000.0, 48_000.0), (100.0, 44_100.0), (f64::NAN, 44_100.0)] {
            let host =
                SandboxHost::new("unused.clap".to_owned(), given, 64, 2, "CLAP".to_owned());
            assert_eq!(host.sample_rate(), expected, "{given}");
            assert_eq!(
                f64::from_bits(host.prepared_rate_bits.load(Ordering::Acquire)),
                expected,
                "{given}"
            );
            assert_eq!(lock_control(&host.control).sample_rate, expected, "{given}");
        }
    }
}
