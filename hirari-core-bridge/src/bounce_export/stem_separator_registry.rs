use std::path::Path;
use std::sync::{Arc, Mutex};

use crate::center_stem_separation::{separate_four_stems, CenterSeparationOptions};
use crate::stem_separator_validation::{backend_name, validate_model, validation_message};
use crate::stem_splitter::{split_stems, StemPlanes};

/// Optional neural-runtime backends registered by an independently linked
/// adapter. The engine itself never vendors a runtime ABI.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StemSeparatorBackend {
    Heuristic = 0,
    OnnxRuntime = 1,
    LibTorch = 2,
    ExternalProcess = 3,
}

impl StemSeparatorBackend {
    pub const fn code(self) -> u8 {
        self as u8
    }

    pub fn from_code(code: u8) -> Option<Self> {
        Some(match code {
            0 => Self::Heuristic,
            1 => Self::OnnxRuntime,
            2 => Self::LibTorch,
            3 => Self::ExternalProcess,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        backend_name(self.code())
    }
}

#[derive(Clone, Debug)]
pub struct StemSeparatorConfig {
    pub backend: StemSeparatorBackend,
    pub model_path: String,
    pub model_sample_rate: u32,
    pub max_channels: u32,
}

impl Default for StemSeparatorConfig {
    fn default() -> Self {
        Self {
            backend: StemSeparatorBackend::Heuristic,
            model_path: String::new(),
            model_sample_rate: 44_100,
            max_channels: 2,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StemSeparatorStatus {
    pub backend: StemSeparatorBackend,
    pub backend_name: String,
    pub display_name: String,
    pub model_file_name: String,
    pub available: bool,
}

pub type SplitFunction = dyn Fn(&[Vec<f32>], f64) -> Option<StemPlanes> + Send + Sync;

#[derive(Clone)]
struct OssProvider {
    config: StemSeparatorConfig,
    split: Arc<SplitFunction>,
}

impl OssProvider {
    /// Mirrors the C++ adapter: a configured but unusable backend reports
    /// unavailable rather than silently falling back to the heuristic split.
    fn available(&self) -> bool {
        self.config.backend != StemSeparatorBackend::Heuristic && !self.config.model_path.is_empty()
    }

    fn model_file_name(&self) -> String {
        Path::new(&self.config.model_path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

#[derive(Clone)]
enum Provider {
    Heuristic,
    Model(OssProvider),
}

/// Control-thread registry. The active provider is replaced atomically under
/// a mutex; separation itself never runs on an audio callback.
pub struct StemSeparatorRegistry {
    provider: Mutex<Provider>,
}

impl StemSeparatorRegistry {
    pub const fn new() -> Self {
        Self {
            provider: Mutex::new(Provider::Heuristic),
        }
    }

    fn snapshot(&self) -> Provider {
        self.provider
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub fn set_oss_provider(&self, config: StemSeparatorConfig, split: Arc<SplitFunction>) {
        let mut provider = self
            .provider
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *provider = Provider::Model(OssProvider { config, split });
    }

    pub fn install_oss_provider(
        &self,
        config: StemSeparatorConfig,
        split: Option<Arc<SplitFunction>>,
    ) -> Result<(), String> {
        let code = validate_model(
            config.backend.code(),
            &config.model_path,
            config.model_sample_rate,
            config.max_channels,
        );
        if code != 0 {
            return Err(validation_message(code).to_string_lossy().into_owned());
        }
        let Some(split) = split else {
            return Err("OSS provider callback is empty".to_string());
        };
        self.set_oss_provider(config, split);
        Ok(())
    }

    pub fn reset_to_heuristic(&self) {
        let mut provider = self
            .provider
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *provider = Provider::Heuristic;
    }

    pub fn status(&self) -> StemSeparatorStatus {
        match self.snapshot() {
            Provider::Heuristic => StemSeparatorStatus {
                backend: StemSeparatorBackend::Heuristic,
                backend_name: StemSeparatorBackend::Heuristic.name().to_string(),
                display_name: StemSeparatorBackend::Heuristic.name().to_string(),
                model_file_name: String::new(),
                available: true,
            },
            Provider::Model(provider) => {
                let backend_name = provider.config.backend.name().to_string();
                let model_file_name = provider.model_file_name();
                let display_name = if model_file_name.is_empty() {
                    backend_name.clone()
                } else {
                    model_file_name.clone()
                };
                StemSeparatorStatus {
                    backend: provider.config.backend,
                    backend_name,
                    display_name,
                    model_file_name,
                    available: provider.available(),
                }
            }
        }
    }

    pub fn split(&self, input: &[Vec<f32>], sample_rate: f64) -> Option<StemPlanes> {
        match self.snapshot() {
            // Batch 555: stereo inputs use the classical STFT
            // four-stem separator. Batch 576: mono inputs take
            // the same STFT path via a duplicated-center pair
            // (frequency masks still apply; the vocal/other
            // split is frequency-only since mono carries no
            // center/side information). Anything else keeps the
            // legacy time-domain heuristic kernel.
            Provider::Heuristic => {
                if input.len() == 1 {
                    if let Some(planes) = heuristic_four_stems_mono(&input[0], sample_rate) {
                        return Some(planes);
                    }
                } else if input.len() == 2 && input[0].len() == input[1].len() {
                    if let Some(planes) = heuristic_four_stems(input, sample_rate) {
                        return Some(planes);
                    }
                }
                split_stems(input, sample_rate)
            }
            Provider::Model(provider) => {
                // The model's configured rate is already validated against
                // the shared supported range at install; refuse runtime
                // rates outside that range here too instead of feeding an
                // absurd rate (100 Hz, 1 GHz) to the provider callback.
                if !provider.available()
                    || !crate::dsp_limits::is_supported_sample_rate(sample_rate)
                {
                    return None;
                }
                (provider.split)(input, sample_rate)
            }
        }
    }
}

impl Default for StemSeparatorRegistry {
    fn default() -> Self {
        Self::new()
    }
}

/// Stereo adapter for the classical STFT four-stem separator
/// (batch 555): interleaves the planar input, separates, and
/// deinterleaves back into StemPlanes. Returns None on any
/// validation failure so the caller can fall back.
fn heuristic_four_stems(input: &[Vec<f32>], sample_rate: f64) -> Option<StemPlanes> {
    let frames = input[0].len();
    let mut interleaved: Vec<f32> = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        interleaved.push(input[0][i]);
        interleaved.push(input[1][i]);
    }
    let planes = separate_four_stems(
        &interleaved,
        sample_rate,
        &CenterSeparationOptions::default(),
    )
    .ok()?;
    let deinterleave = |stereo: &[f32]| -> Vec<Vec<f32>> {
        vec![
            stereo.chunks_exact(2).map(|c| c[0]).collect(),
            stereo.chunks_exact(2).map(|c| c[1]).collect(),
        ]
    };
    Some(StemPlanes {
        drums: deinterleave(&planes.drums),
        bass: deinterleave(&planes.bass),
        vocals: deinterleave(&planes.vocals),
        other: deinterleave(&planes.other),
    })
}

/// Mono adapter for the classical STFT four-stem separator
/// (batch 576): duplicates the mono signal into a perfectly
/// centered stereo pair, separates, and keeps the left plane
/// of each stem (the pair is identical by construction, so the
/// four mono planes still sum back to the mix). Returns None
/// on empty/invalid input so the caller can fall back.
fn heuristic_four_stems_mono(mono: &[f32], sample_rate: f64) -> Option<StemPlanes> {
    if mono.is_empty() {
        return None;
    }
    let mut interleaved: Vec<f32> = Vec::with_capacity(mono.len() * 2);
    for &sample in mono {
        interleaved.push(sample);
        interleaved.push(sample);
    }
    let planes = separate_four_stems(
        &interleaved,
        sample_rate,
        &CenterSeparationOptions::default(),
    )
    .ok()?;
    let take_left = |stereo: &[f32]| -> Vec<Vec<f32>> {
        vec![stereo.chunks_exact(2).map(|c| c[0]).collect()]
    };
    Some(StemPlanes {
        drums: take_left(&planes.drums),
        bass: take_left(&planes.bass),
        vocals: take_left(&planes.vocals),
        other: take_left(&planes.other),
    })
}

pub fn global() -> &'static StemSeparatorRegistry {
    static REGISTRY: StemSeparatorRegistry = StemSeparatorRegistry::new();
    &REGISTRY
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn temp_model_path(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("hirari-{}-{name}", std::process::id()))
    }

    fn two_plane_tone(samples: usize) -> Vec<Vec<f32>> {
        (0..2)
            .map(|_| {
                (0..samples)
                    .map(|index| index as f32 / samples as f32)
                    .collect()
            })
            .collect()
    }

    #[test]
    fn install_rejects_an_empty_callback_and_invalid_models() {
        let registry = StemSeparatorRegistry::new();
        let mut config = StemSeparatorConfig {
            backend: StemSeparatorBackend::OnnxRuntime,
            ..StemSeparatorConfig::default()
        };
        let split: Arc<SplitFunction> = Arc::new(|input, rate| split_stems(input, rate));

        let error = registry
            .install_oss_provider(config.clone(), Some(Arc::clone(&split)))
            .unwrap_err();
        assert!(!error.is_empty());
        assert_eq!(error, "model path is empty");

        config.model_path = temp_model_path("callback.onnx")
            .to_string_lossy()
            .into_owned();
        let path = std::path::PathBuf::from(&config.model_path);
        std::fs::write(&path, b"test").unwrap();
        let error = registry
            .install_oss_provider(config.clone(), None)
            .unwrap_err();
        assert_eq!(error, "OSS provider callback is empty");

        registry.install_oss_provider(config, Some(split)).unwrap();
        let status = registry.status();
        assert_eq!(status.backend, StemSeparatorBackend::OnnxRuntime);
        assert_eq!(status.backend_name, "ONNX Runtime");
        assert_eq!(
            status.display_name,
            path.file_name().unwrap().to_string_lossy()
        );
        assert!(status.available);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn heuristic_registry_splits_and_reports_itself() {
        let registry = StemSeparatorRegistry::new();
        let input = two_plane_tone(64);
        let stems = registry.split(&input, 48_000.0).unwrap();
        assert_eq!(stems.vocals.len(), 2);
        assert_eq!(stems.vocals[0].len(), 64);
        assert_eq!(stems.drums[0].len(), 64);
        assert_eq!(stems.bass[0].len(), 64);
        assert_eq!(stems.other[0].len(), 64);

        let status = registry.status();
        assert_eq!(status.backend, StemSeparatorBackend::Heuristic);
        assert!(status.available);
        assert_eq!(status.display_name, "Heuristic");
    }

    #[test]
    fn mono_input_takes_the_stft_path_and_separates_bands() {
        // Batch 576: mono goes through the duplicated-center
        // STFT path: single-channel planes, exact reconstruction,
        // the low tone lands in bass and the mid tone in vocals.
        let registry = StemSeparatorRegistry::new();
        let frames = 16_384usize;
        let mut mix = vec![0.0f32; frames];
        let mut noise_state = 0x2545_F491u32;
        for i in 0..frames {
            let t = i as f64;
            let bass = 0.5 * (2.0 * std::f64::consts::PI * 2.0 * t / 2048.0).sin();
            let vocal = 0.4 * (2.0 * std::f64::consts::PI * 32.0 * t / 2048.0).sin();
            let click = if (2048..2064).contains(&i) || (8192..8208).contains(&i) {
                noise_state ^= noise_state << 13;
                noise_state ^= noise_state >> 17;
                noise_state ^= noise_state << 5;
                ((noise_state >> 8) as f32 / 16_777_216.0 - 1.0) * 0.8
            } else {
                0.0
            };
            mix[i] = (bass + vocal) as f32 + click;
        }
        let stems = registry
            .split(&[mix.clone()], 48_000.0)
            .expect("mono split must succeed");
        for plane in [&stems.drums, &stems.bass, &stems.vocals, &stems.other] {
            assert_eq!(plane.len(), 1, "mono planes stay single-channel");
            assert_eq!(plane[0].len(), frames);
            assert!(plane[0].iter().all(|s| s.is_finite()));
        }
        let mut max_err = 0.0f32;
        for i in 0..frames {
            let sum = stems.bass[0][i] + stems.vocals[0][i] + stems.drums[0][i] + stems.other[0][i];
            max_err = max_err.max((sum - mix[i]).abs());
        }
        assert!(max_err < 1.0e-4, "mono planes reconstruct the mix: {max_err}");

        let band = |samples: &[f32], bin: usize| -> f64 {
            let mut re = 0.0f64;
            let mut im = 0.0f64;
            for (i, sample) in samples.iter().enumerate() {
                let phase = 2.0 * std::f64::consts::PI * bin as f64 * i as f64 / 2048.0;
                re += f64::from(*sample) * phase.cos();
                im -= f64::from(*sample) * phase.sin();
            }
            re * re + im * im
        };
        let bass_db = 10.0
            * (band(&stems.bass[0], 2) / band(&stems.vocals[0], 2).max(1.0e-30)).log10();
        let vocal_db = 10.0
            * (band(&stems.vocals[0], 32) / band(&stems.bass[0], 32).max(1.0e-30)).log10();
        let click_energy = |samples: &[f32]| -> f64 {
            [2048..2064, 8192..8208]
                .iter()
                .flat_map(|range| range.clone())
                .map(|i| f64::from(samples[i]) * f64::from(samples[i]))
                .sum()
        };
        let click_db = 10.0
            * (click_energy(&stems.drums[0]) / click_energy(&stems.vocals[0]).max(1.0e-30))
                .log10();
        eprintln!(
            "mono-stem: bass {bass_db:.1} dB, vocal {vocal_db:.1} dB, clicks drums/vocal {click_db:.1} dB, max_err {max_err:e}"
        );
        assert!(bass_db > 13.0, "low tone favors bass: {bass_db} dB");
        assert!(vocal_db > 13.0, "mid tone favors vocals: {vocal_db} dB");
        assert!(click_db > 6.0, "clicks favor drums: {click_db} dB");
    }

    #[test]
    fn multichannel_split_keeps_non_finite_inputs_out_of_the_stems() {
        let registry = StemSeparatorRegistry::new();
        let mut input: Vec<Vec<f32>> = (0..3)
            .map(|channel| {
                (0..16)
                    .map(|index| (channel + index) as f32 * 0.01)
                    .collect()
            })
            .collect();
        input[2][3] = f32::NAN;
        let stems = registry.split(&input, 48_000.0).unwrap();
        for plane in [&stems.drums, &stems.bass, &stems.vocals, &stems.other] {
            assert_eq!(plane.len(), 3);
            assert!(plane.iter().all(|channel| channel.len() == 16));
            assert!(plane.iter().flatten().all(|sample| sample.is_finite()));
        }
    }

    #[test]
    fn model_provider_dispatches_to_the_registered_callback() {
        let registry = StemSeparatorRegistry::new();
        let path = temp_model_path("dispatch.onnx");
        std::fs::write(&path, b"test").unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let observed = Arc::clone(&calls);
        let split: Arc<SplitFunction> = Arc::new(move |input, _| {
            observed.fetch_add(1, Ordering::Relaxed);
            split_stems(input, 44_100.0)
        });
        registry
            .install_oss_provider(
                StemSeparatorConfig {
                    backend: StemSeparatorBackend::OnnxRuntime,
                    model_path: path.to_string_lossy().into_owned(),
                    ..StemSeparatorConfig::default()
                },
                Some(split),
            )
            .unwrap();
        assert!(registry.split(&two_plane_tone(8), 44_100.0).is_some());
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        assert!(registry.split(&two_plane_tone(8), 0.0).is_none());
        registry.reset_to_heuristic();
        assert_eq!(registry.status().backend, StemSeparatorBackend::Heuristic);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn model_provider_refuses_rates_outside_the_shared_range() {
        let registry = StemSeparatorRegistry::new();
        let path = temp_model_path("rate-gate.onnx");
        std::fs::write(&path, b"test").unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let observed = Arc::clone(&calls);
        let split: Arc<SplitFunction> = Arc::new(move |input, _| {
            observed.fetch_add(1, Ordering::Relaxed);
            split_stems(input, 44_100.0)
        });
        registry
            .install_oss_provider(
                StemSeparatorConfig {
                    backend: StemSeparatorBackend::OnnxRuntime,
                    model_path: path.to_string_lossy().into_owned(),
                    ..StemSeparatorConfig::default()
                },
                Some(split),
            )
            .unwrap();

        for rejected in [
            0.0,
            -1.0,
            100.0,
            7_999.9,
            384_000.1,
            1.0e9,
            f64::NAN,
            f64::INFINITY,
        ] {
            let before = calls.load(Ordering::Relaxed);
            assert!(
                registry.split(&two_plane_tone(8), rejected).is_none(),
                "{rejected} must be refused"
            );
            assert_eq!(
                calls.load(Ordering::Relaxed),
                before,
                "{rejected} must not reach the provider callback"
            );
        }
        for accepted in [
            crate::dsp_limits::MIN_SAMPLE_RATE,
            44_100.0,
            crate::dsp_limits::MAX_SAMPLE_RATE,
        ] {
            let before = calls.load(Ordering::Relaxed);
            assert!(
                registry.split(&two_plane_tone(8), accepted).is_some(),
                "{accepted} must be accepted"
            );
            assert_eq!(calls.load(Ordering::Relaxed), before + 1);
        }
        std::fs::remove_file(path).unwrap();
    }
}
