use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicU32, Ordering};

const FFT_SIZE: usize = 1024;
const BAND_COUNT: usize = 64;

pub(crate) struct SpectrumDsp {
    window: [f32; FFT_SIZE],
    bit_reverse: [usize; FFT_SIZE],
    twiddle_real: [f32; FFT_SIZE / 2],
    twiddle_imag: [f32; FFT_SIZE / 2],
    real: [f32; FFT_SIZE],
    imag: [f32; FFT_SIZE],
}

impl SpectrumDsp {
    pub(crate) fn new() -> Self {
        let log2_size = FFT_SIZE.trailing_zeros() as usize;
        let mut window = [0.0; FFT_SIZE];
        let mut bit_reverse = [0; FFT_SIZE];
        let mut twiddle_real = [0.0; FFT_SIZE / 2];
        let mut twiddle_imag = [0.0; FFT_SIZE / 2];
        for index in 0..FFT_SIZE {
            window[index] = (0.5
                * (1.0 - (2.0 * std::f64::consts::PI * index as f64 / (FFT_SIZE - 1) as f64).cos()))
                as f32;
            bit_reverse[index] = Self::reverse_bits(index, log2_size);
        }
        for index in 0..FFT_SIZE / 2 {
            let angle = -2.0 * std::f64::consts::PI * index as f64 / FFT_SIZE as f64;
            twiddle_real[index] = angle.cos() as f32;
            twiddle_imag[index] = angle.sin() as f32;
        }
        Self {
            window,
            bit_reverse,
            twiddle_real,
            twiddle_imag,
            real: [0.0; FFT_SIZE],
            imag: [0.0; FFT_SIZE],
        }
    }

    fn reverse_bits(mut value: usize, count: usize) -> usize {
        let mut reversed = 0;
        for _ in 0..count {
            reversed = (reversed << 1) | (value & 1);
            value >>= 1;
        }
        reversed
    }

    pub(crate) fn process(
        &mut self,
        bands: &[AtomicU32; BAND_COUNT],
        data: &[f32],
        sample_rate: f64,
    ) {
        // Admission mirrors the shared supported-rate range
        // (8_000..=384_000 Hz, finite) instead of the former
        // 1..=768_000 Hz span, so bands are only ever computed for
        // rates the rest of the engine admits. Out-of-range rates
        // leave the bands untouched, as non-finite rates already did.
        if data.len() < FFT_SIZE
            || !crate::dsp_limits::is_supported_sample_rate(sample_rate)
        {
            return;
        }

        for index in 0..FFT_SIZE {
            let sample = if data[index].is_finite() {
                data[index]
            } else {
                0.0
            };
            self.real[index] = sample * self.window[index];
            self.imag[index] = 0.0;
        }
        self.forward();

        let mut new_bands = [0.0_f32; BAND_COUNT];
        for bin in 0..FFT_SIZE / 2 {
            let real = self.real[bin];
            let imag = self.imag[bin];
            let mut magnitude = (real * real + imag * imag).sqrt() / FFT_SIZE as f32;
            if !magnitude.is_finite() {
                magnitude = 0.0;
            }
            let frequency = bin as f32 * sample_rate as f32 / FFT_SIZE as f32;
            if frequency > 20.0 {
                let band = (BAND_COUNT as f32
                    * ((frequency / 20.0).log10() / (20_000.0_f32 / 20.0).log10()))
                    as i32;
                if (0..BAND_COUNT as i32).contains(&band) {
                    let band = band as usize;
                    new_bands[band] = new_bands[band].max(magnitude);
                }
            }
        }

        for index in 0..BAND_COUNT {
            let previous = f32::from_bits(bands[index].load(Ordering::Relaxed));
            let target = new_bands[index];
            let decay = if target > previous { 0.3 } else { 0.05 };
            bands[index].store(
                (previous + (target - previous) * decay).to_bits(),
                Ordering::Relaxed,
            );
        }
    }

    fn forward(&mut self) {
        for index in 0..FFT_SIZE {
            let reverse = self.bit_reverse[index];
            if index < reverse {
                self.real.swap(index, reverse);
                self.imag.swap(index, reverse);
            }
        }
        let mut stage = 1;
        while stage <= FFT_SIZE.trailing_zeros() as usize {
            let span = 1usize << stage;
            let half = span >> 1;
            for block_start in (0..FFT_SIZE).step_by(span) {
                for offset in 0..half {
                    let twiddle = offset * (FFT_SIZE / span);
                    let i1 = block_start + offset;
                    let i2 = i1 + half;
                    let tr = self.twiddle_real[twiddle] * self.real[i2]
                        - self.twiddle_imag[twiddle] * self.imag[i2];
                    let ti = self.twiddle_real[twiddle] * self.imag[i2]
                        + self.twiddle_imag[twiddle] * self.real[i2];
                    self.real[i2] = self.real[i1] - tr;
                    self.imag[i2] = self.imag[i1] - ti;
                    self.real[i1] += tr;
                    self.imag[i1] += ti;
                }
            }
            stage += 1;
        }
    }
}

pub(crate) struct SpectrumState {
    dsp: UnsafeCell<SpectrumDsp>,
    bands: [AtomicU32; BAND_COUNT],
}

impl SpectrumState {
    pub(crate) fn new() -> Self {
        Self {
            dsp: UnsafeCell::new(SpectrumDsp::new()),
            bands: std::array::from_fn(|_| AtomicU32::new(0.0_f32.to_bits())),
        }
    }

    pub(crate) fn process(&self, data: &[f32], sample_rate: f64) {
        let dsp = unsafe { &mut *self.dsp.get() };
        dsp.process(&self.bands, data, sample_rate);
    }

    pub(crate) fn get_band(&self, band: usize) -> f32 {
        if band >= BAND_COUNT {
            return 0.0;
        }
        f32::from_bits(self.bands[band].load(Ordering::Relaxed))
    }
}

#[cfg(test)]
mod tests {
    use super::{SpectrumDsp, BAND_COUNT, FFT_SIZE};
    use std::sync::atomic::{AtomicU32, Ordering};

    fn sine_data() -> Vec<f32> {
        (0..FFT_SIZE)
            .map(|index| {
                (2.0 * std::f64::consts::PI * 440.0 * index as f64 / 48_000.0).sin() as f32
            })
            .collect()
    }

    fn seeded_bands() -> [AtomicU32; BAND_COUNT] {
        std::array::from_fn(|_| AtomicU32::new(0.5_f32.to_bits()))
    }

    #[test]
    fn unsupported_sample_rates_leave_the_bands_untouched() {
        for rejected in [
            0.0,
            -1.0,
            1.0,
            100.0,
            4_000.0,
            7_999.9,
            384_000.1,
            768_000.0,
            1.0e9,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ] {
            let mut dsp = SpectrumDsp::new();
            let bands = seeded_bands();
            dsp.process(&bands, &sine_data(), rejected);
            assert!(
                bands
                    .iter()
                    .all(|band| band.load(Ordering::Relaxed) == 0.5_f32.to_bits()),
                "rate {rejected} must leave the bands untouched"
            );
        }
    }

    #[test]
    fn supported_sample_rates_still_fill_the_bands() {
        for accepted in [8_000.0, 44_100.0, 48_000.0, 384_000.0] {
            let mut dsp = SpectrumDsp::new();
            let bands: [AtomicU32; BAND_COUNT] =
                std::array::from_fn(|_| AtomicU32::new(0.0_f32.to_bits()));
            dsp.process(&bands, &sine_data(), accepted);
            assert!(
                bands.iter().any(|band| {
                    let value = f32::from_bits(band.load(Ordering::Relaxed));
                    value.is_finite() && value > 0.0
                }),
                "rate {accepted} must produce a non-zero band"
            );
        }
    }
}
