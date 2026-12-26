//! Bounded classical center-channel stem separation prototype
//! (batch 553).
//!
//! Splits a stereo mix into a centered "vocal" stem and an
//! accompaniment residual with a short-time Fourier soft
//! mask: per bin, center-ness combines inter-channel balance
//! and phase coherence, raised to a power. The accompaniment
//! is the exact spectral residual, so vocal + accompaniment
//! reconstructs the mix. This is a deterministic DSP
//! prototype — NOT an AI multi-stem separator (no model).
//! Batch 554 wires the two-stem form as an explicit offline
//! file separation (`HirariCore::separate_center_stems_diagnostic_json`).
//! Batch 555 extends the same STFT machinery to four planes
//! (bass -> drums -> vocal -> other spectral masks, exact
//! residual sum) and wires it into the stem-separator
//! registry's heuristic path for stereo inputs; it is still
//! not part of the bounce/stems UI. Batch 577 adds a
//! reproducible SDR benchmark on a realistic synthetic
//! mixture (ground-truth stems) and transfers the transient
//! (onset) part of the bass plane to drums (kick attacks sit
//! under the bass taper); measured mean SDR rose 4.04 -> 5.18
//! dB with vocals/other unchanged, pinned by test floors.
//! Batch 578 sweeps (center-mask power, bass taper, transfer
//! curve) landed on power 6 + a 150/350 Hz bass taper: mean
//! SDR 5.86 dB (bass 5.61, drums 2.30, vocals 9.88, other
//! 5.64), floors updated. Batch 582 diagnosed the drums stem
//! (kick capture 0.75, hat 0.99) and swept the onset-history
//! ring lengths (1/2/3/4/8) plus a kick-tail follower
//! (worse, reverted): shortening both rings to 2 won on the
//! benchmark (mean 6.44 dB) but broke click concentration in
//! the band test, so the shipped split keeps the residual
//! ring at 4 and shortens only the bass ring to 2 — mean SDR
//! 6.21 dB (bass 6.34, drums 2.98, vocals 9.88, other 5.64)
//! with every legacy test green, floors updated. Batch 596
//! swept hop/FFT/taper: hop 256/1024 and FFT 1024/4096 all
//! regressed; widening the drum taper top to 4 kHz (from
//! 2 kHz) raised mean SDR to 6.51 dB (drums 3.23, vocals
//! 11.04) while keeping click concentration green (6 kHz
//! scored 6.57 dB but dented it below threshold, rejected). Batch 583
//! added per-part capture gains to the bench (kick 0.75 at
//! the shipped config's predecessor, hat 0.99) and rejected
//! two further drums experiments on measurement: a
//! low-bin-gated kick-tail follower (mean 6.14 dB) and a
//! sqrt onset drum mask (mean 6.18 dB) — both reverted, the
//! shipped masks are unchanged from batch 582.
include!("center_stem_separation/center_separation_options.rs");
include!("center_stem_separation/center_tone_goes_to_vocal_side_tone_to_accompaniment.rs");
