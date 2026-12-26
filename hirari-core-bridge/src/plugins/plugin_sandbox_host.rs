//! Rust-owned process supervisor for the isolated plugin worker.
//!
//! The worker (a separate OS process) is the only component allowed to load
//! VST3/AU/CLAP binaries. This module owns everything on the host side of that
//! boundary: spawning and reaping the helper, the control/status pipes, the
//! shared-memory mailbox, request/response framing and validation, timeouts,
//! restart policy, and teardown.
//!
//! The C++ side is the engine's `ProcessSandboxProcessor` DSP boundary only; it
//! names this host directly instead of forwarding through another C++ wrapper.
include!("plugin_sandbox_host_parts/part_001.rs");
include!("plugin_sandbox_host_parts/part_002.rs");
