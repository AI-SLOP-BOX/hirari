//! Inherent entry points for the engine operations that used to be relayed
//! through two C++ layers: the `AudioEngine` wrapper forwarder and a
//! `HirariUnifiedEngine` method that only called one `hirari_*` function.
//! Both layers are gone; the calls land in the same Rust policy directly.
include!("audio_engine_delegate_ext/scalar_clip_gain.rs");
