//! Composition root for the engine's routing state. The graph, gain, feedback,
//! send-PDC and topology stores used to be five fields of a C++ class that did
//! nothing but forward each call; this module owns them as one object, so the
//! host keeps a single opaque pointer and every routing operation has exactly
//! one implementation.
include!("routing_engine_core/max_nodes.rs");
include!("routing_engine_core/hirari_routing_engine_process_track_fanout.rs");
