//! Streaming, causal sample-rate conversion for the JACK/device boundary.
//! The project's graph and timestamps stay at the project rate. Kernel and
//! ring allocations happen while the JACK process callback is paused.

use std::f64::consts::PI;

const TAPS: usize = 64;
const PHASES: usize = 256;
pub(super) const DELAY_FRAMES: u32 = (TAPS / 2 + 1) as u32;

struct Ring {
    // Duplicate the ring so a filter window is always one contiguous slice.
    samples: Vec<f32>,
    length: usize,
}

impl Ring {
    fn new(minimum_length: usize) -> Self {
        let length = minimum_length.next_power_of_two();
        Self {
            samples: vec![0.0; 2 * length],
            length,
        }
    }

    fn push(&mut self, position: u64, samples: &[f32]) {
        let start = position as usize & (self.length - 1);
        let first = samples.len().min(self.length - start);
        let (head, tail) = samples.split_at(first);
        let (ring, mirror) = self.samples.split_at_mut(self.length);
        ring[start..start + first].copy_from_slice(head);
        mirror[start..start + first].copy_from_slice(head);
        ring[..tail.len()].copy_from_slice(tail);
        mirror[..tail.len()].copy_from_slice(tail);
    }

    fn filter(&self, source_floor: u64, coefficients: &[f32; TAPS]) -> f32 {
        let start = source_floor.wrapping_sub(TAPS as u64) as usize & (self.length - 1);
        self.samples[start..start + TAPS]
            .iter()
            .zip(coefficients)
            .map(|(sample, coefficient)| sample * coefficient)
            .sum()
    }
}

pub(super) struct Resampler {
    kernels: Vec<[f32; TAPS]>,
    rings: Vec<Ring>,
    written: u64,
    source_floor: u64,
    phase: u64,
    source_rate: u64,
    destination_rate: u64,
}

impl Resampler {
    pub(super) fn new(
        channels: usize,
        source_rate: u32,
        destination_rate: u32,
        max_source_block: usize,
    ) -> Self {
        // Band-limit downsampling as well as reconstructing fractional
        // samples. Each phase is normalized independently for unity DC gain.
        let cutoff = 0.94 * (f64::from(destination_rate) / f64::from(source_rate)).min(1.0);
        let kernels = (0..PHASES)
            .map(|phase| {
                let fraction = phase as f64 / PHASES as f64;
                let mut kernel = [0.0_f32; TAPS];
                let mut sum = 0.0_f64;
                for (tap, coefficient) in kernel.iter_mut().enumerate() {
                    let offset = tap as f64 - ((TAPS / 2 - 1) as f64 + fraction);
                    let argument = PI * cutoff * offset;
                    let sinc = if argument.abs() < 1e-12 {
                        1.0
                    } else {
                        argument.sin() / argument
                    };
                    let window_position = offset / (TAPS / 2) as f64;
                    let window = 0.42
                        + 0.5 * (PI * window_position).cos()
                        + 0.08 * (2.0 * PI * window_position).cos();
                    let value = cutoff * sinc * window;
                    *coefficient = value as f32;
                    sum += value;
                }
                kernel.iter_mut().for_each(|value| *value /= sum as f32);
                kernel
            })
            .collect();
        Self {
            kernels,
            rings: (0..channels)
                .map(|_| Ring::new(max_source_block + TAPS + 2))
                .collect(),
            written: 0,
            source_floor: 0,
            phase: 0,
            source_rate: u64::from(source_rate),
            destination_rate: u64::from(destination_rate),
        }
    }

    /// The planes are readable for `frames` and are owned by the device or
    /// this callback's preallocated scratch.
    pub(super) unsafe fn push(&mut self, planes: &[*const f32], frames: u32) {
        for (ring, &plane) in self.rings.iter_mut().zip(planes) {
            let samples = unsafe { std::slice::from_raw_parts(plane, frames as usize) };
            ring.push(self.written, samples);
        }
        self.written += u64::from(frames);
    }

    /// The driver has supplied the matching time span before rendering.
    /// Planes are writable, disjoint, and contain at least `frames` samples.
    pub(super) unsafe fn render(&mut self, planes: &[*mut f32], frames: u32) {
        for frame in 0..frames as usize {
            let phase = (self.phase * PHASES as u64 / self.destination_rate) as usize;
            let coefficients = &self.kernels[phase];
            for (ring, &plane) in self.rings.iter().zip(planes) {
                let sample = ring.filter(self.source_floor, coefficients);
                unsafe { plane.add(frame).write(sample) };
            }
            self.phase += self.source_rate;
            self.source_floor += self.phase / self.destination_rate;
            self.phase %= self.destination_rate;
        }
    }
}

/// Carry fractional frame counts across callbacks with exact integer clocks.
#[derive(Default)]
pub(super) struct GraphClock {
    remainder: u64,
}

impl GraphClock {
    pub(super) fn advance(&mut self, frames: u32, device_rate: u32, project_rate: u32) -> u32 {
        let numerator = self.remainder + u64::from(frames) * u64::from(project_rate);
        self.remainder = numerator % u64::from(device_rate);
        (numerator / u64::from(device_rate)) as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn convert(signal: &[f32], chunk: usize, source: u32, output: u32) -> Vec<f32> {
        let mut clock = GraphClock::default();
        let mut converter = Resampler::new(1, source, output, chunk);
        let mut rendered = Vec::new();
        for block in signal.chunks(chunk) {
            let frames = clock.advance(block.len() as u32, source, output);
            let start = rendered.len();
            rendered.resize(start + frames as usize, 0.0);
            unsafe {
                converter.push(&[block.as_ptr()], block.len() as u32);
                converter.render(&[rendered[start..].as_mut_ptr()], frames);
            }
        }
        rendered
    }

    #[test]
    fn fractional_clocks_are_exact_and_chunk_invariant() {
        let signal = (0..48_000)
            .map(|index| (2.0 * PI * 1_000.0 * index as f64 / 48_000.0).sin() as f32)
            .collect::<Vec<_>>();
        let steady = convert(&signal, 1024, 48_000, 44_100);
        let odd = convert(&signal, 127, 48_000, 44_100);
        assert_eq!(steady.len(), 44_100);
        assert_eq!(steady, odd);
        let emitted = convert(&steady, 511, 44_100, 48_000);
        assert_eq!(emitted.len(), 48_000);
        let crossings = emitted[1024..49_024.min(emitted.len())]
            .windows(2)
            .filter(|pair| pair[0] < 0.0 && pair[1] >= 0.0)
            .count();
        assert!((978..=980).contains(&crossings));
    }

    #[test]
    fn downsampling_filters_out_of_band_signal() {
        let signal = (0..96_000)
            .map(|index| (2.0 * PI * 30_000.0 * index as f64 / 96_000.0).sin() as f32)
            .collect::<Vec<_>>();
        let converted = convert(&signal, 256, 96_000, 44_100);
        let peak = converted[128..]
            .iter()
            .fold(0.0_f32, |peak, value| peak.max(value.abs()));
        assert!(peak < 0.005, "out-of-band signal peak was {peak}");
    }
}
