//! Ownership, ordering and control-side mutation for Track/Bus effect chains.
//!
//! The chain owns its nodes outright: each slot is an `Arc<ChainNode>` holding
//! either a built-in catalog host or an isolated worker (`chain::SandboxNode`).
//! The C++ engine no longer wraps processors in a vtable; it addresses slots by
//! index and this module answers with the same node it stores. Snapshot
//! publication and the realtime reader rules live in `effect_chain.rs`.
include!("effect_chain_host/timed_parameter_event.rs");
include!("effect_chain_host/hirari_effect_chain_gr_amplitude.rs");
