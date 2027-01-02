//! Backend-neutral CPU rasterizers for the dense plot surfaces.
//!
//! These turn a [`PlotFrame`] into RGBA pixels. Consumed by the AmeUI canvas upload path and any tooling, so the draw step
//! stays identical while the windowing backend is migrated.

use crate::ui_shared::gpu_canvas::PlotFrame;

pub const WIDTH: u32 = 960;
pub const HEIGHT: u32 = 168;

pub fn waveform_rgba(frame: &PlotFrame) -> Vec<u8> {
    let width = WIDTH as usize;
    let height = HEIGHT as usize;
    let mut pixels = vec![0u8; width * height * 4];
    let mid = (height as f32 - 1.0) * 0.5;
    let mid_row = mid.round() as i32;
    for y in 0..height {
        let t = y as f32 / (height - 1) as f32;
        // Deep obsidian vertical gradient matching the studio backdrop.
        let base_r = 11.0 - 4.0 * t;
        let base_g = 17.0 - 6.0 * t;
        let base_b = 32.0 - 12.0 * t;
        for x in 0..width {
            let index = (y * width + x) * 4;
            let mut r = base_r;
            let mut g = base_g;
            let mut b = base_b;
            // Fine beat lattice, brighter on the major divisions.
            if x % 24 == 0 {
                r += 4.0;
                g += 7.0;
                b += 12.0;
            }
            if x % 96 == 0 {
                r += 6.0;
                g += 10.0;
                b += 18.0;
            }
            let row_offset = (y as i32 - mid_row).abs();
            if row_offset == 0 {
                r += 10.0;
                g += 22.0;
                b += 36.0;
            } else if row_offset % 42 == 0 {
                r += 3.0;
                g += 5.0;
                b += 9.0;
            }
            pixels[index] = r.min(255.0) as u8;
            pixels[index + 1] = g.min(255.0) as u8;
            pixels[index + 2] = b.min(255.0) as u8;
            pixels[index + 3] = 255;
        }
    }
    let samples = frame.waveform_min_max.len();
    if samples > 0 {
        // Every pixel column maps to a span of source buckets so short
        // peak sets span the full width and long sets stay min/max true.
        let bucket_pixel = |x: usize| -> (f32, f32) {
            let start = x * samples / width;
            let end = ((x + 1) * samples / width).max(start + 1).min(samples);
            let mut low = f32::INFINITY;
            let mut high = f32::NEG_INFINITY;
            for pair in &frame.waveform_min_max[start..end] {
                low = low.min(pair[0]);
                high = high.max(pair[1]);
            }
            (low.clamp(-1.0, 1.0), high.clamp(-1.0, 1.0))
        };
        // Soft outer glow behind the core envelope.
        for x in 0..width {
            let (low, high) = bucket_pixel(x);
            let mut y0 = ((1.0 - high) * 0.5 * (height as f32 - 1.0)).floor() as i32;
            let mut y1 = ((1.0 - low) * 0.5 * (height as f32 - 1.0)).ceil() as i32;
            y0 = y0.saturating_sub(2).clamp(0, height as i32 - 1);
            y1 = y1.saturating_add(2).clamp(0, height as i32 - 1);
            for gx in [x.saturating_sub(1), x, (x + 1).min(width - 1)] {
                for y in y0.min(y1)..=y0.max(y1) {
                    let index = (y as usize * width + gx) * 4;
                    let glow = [62.0f32, 132.0, 255.0];
                    for (channel, glow_value) in glow.iter().enumerate() {
                        let value = f32::from(pixels[index + channel]) + glow_value * 0.34;
                        pixels[index + channel] = value.min(255.0) as u8;
                    }
                }
            }
        }
        // Bright azure-to-violet core envelope column by column.
        for x in 0..width {
            let (low, high) = bucket_pixel(x);
            let mut y0 = ((1.0 - high) * 0.5 * (height as f32 - 1.0)).floor() as i32;
            let mut y1 = ((1.0 - low) * 0.5 * (height as f32 - 1.0)).ceil() as i32;
            y0 = y0.clamp(0, height as i32 - 1);
            y1 = y1.clamp(0, height as i32 - 1);
            for y in y0.min(y1)..=y0.max(y1) {
                let index = (y as usize * width + x) * 4;
                let distance = ((y as f32 - mid).abs() / mid.max(1.0)).clamp(0.0, 1.0);
                pixels[index] = (108.0 + distance * 76.0) as u8;
                pixels[index + 1] = (188.0 - distance * 62.0) as u8;
                pixels[index + 2] = 255;
                pixels[index + 3] = 240;
            }
        }
    }
    pixels
}

pub fn spectrum_rgba(frame: &PlotFrame) -> Vec<u8> {
    let mut pixels = vec![0u8; (WIDTH * 96 * 4) as usize];
    for (index, value) in frame.spectrum.iter().enumerate() {
        let x = (index as u32 * WIDTH / frame.spectrum.len().max(1) as u32).min(WIDTH - 1);
        let height = (value.clamp(0.0, 1.0) * 92.0) as u32;
        for y in 0..height {
            let row = 95 - y;
            let offset = ((row * WIDTH + x) * 4) as usize;
            pixels[offset..offset + 4].copy_from_slice(&[59, 198, 200, 220]);
        }
    }
    pixels
}

pub fn meter_rgba(frame: &PlotFrame) -> Vec<u8> {
    let width = 48u32;
    let height = 128u32;
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    for (index, value) in frame.meters.iter().take(2).enumerate() {
        let x = 6 + index as u32 * 20;
        let level = (value.clamp(0.0, 1.0) * 116.0) as u32;
        for y in 0..level {
            let row = height - 1 - y;
            let offset = ((row * width + x) * 4) as usize;
            pixels[offset..offset + 4].copy_from_slice(if *value > 0.9 {
                &[217, 74, 74, 255]
            } else {
                &[53, 211, 154, 255]
            });
            for dx in 1..=7 {
                let fill = ((row * width + x + dx) * 4) as usize;
                pixels[fill..fill + 4].copy_from_slice(if *value > 0.9 {
                    &[217, 74, 74, 255]
                } else {
                    &[53, 211, 154, 255]
                });
            }
        }
    }
    pixels
}

pub fn piano_rgba(frame: &PlotFrame) -> Vec<u8> {
    let width = WIDTH;
    let height = 72u32;
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    for note in &frame.piano_notes {
        let x = (note[0].clamp(0.0, 1.0) * width as f32) as u32;
        let note_width = (note[1].clamp(0.002, 1.0) * width as f32).max(3.0) as u32;
        let y = ((1.0 - note[2].clamp(0.0, 1.0)) * (height - 10) as f32) as u32;
        let alpha = (120.0 + note[3].clamp(0.0, 1.0) * 120.0) as u8;
        for yy in y..(y + 6).min(height) {
            for xx in x..(x + note_width).min(width) {
                let offset = ((yy * width + xx) * 4) as usize;
                pixels[offset..offset + 4].copy_from_slice(&[139, 124, 255, alpha]);
            }
        }
    }
    pixels
}

#[cfg(test)]
mod tests {
    use super::{meter_rgba, piano_rgba, spectrum_rgba, waveform_rgba, HEIGHT, WIDTH};
    use crate::ui_shared::gpu_canvas::PlotFrame;

    #[test]
    fn waveform_texture_has_stable_rgba_dimensions() {
        let frame = PlotFrame {
            revision: 1,
            waveform_min_max: vec![[-0.8, 0.8]],
            spectrum: vec![],
            meters: vec![],
            piano_notes: vec![],
        };
        assert_eq!(waveform_rgba(&frame).len(), (WIDTH * HEIGHT * 4) as usize);
    }

    #[test]
    fn waveform_spans_every_column_for_a_short_peak_set() {
        let empty = waveform_rgba(&PlotFrame::default());
        let frame = PlotFrame {
            revision: 3,
            waveform_min_max: vec![[-1.0, 1.0]],
            spectrum: vec![],
            meters: vec![],
            piano_notes: vec![],
        };
        let pixels = waveform_rgba(&frame);
        assert_ne!(pixels, empty);
        let middle_row = (HEIGHT / 2) as usize;
        for x in [0usize, (WIDTH / 2) as usize, WIDTH as usize - 1] {
            let index = (middle_row * WIDTH as usize + x) * 4;
            assert!(pixels[index + 2] > 200, "column {x} must be lit");
            assert!(pixels[index + 3] == 240);
        }
    }

    #[test]
    fn dense_plot_textures_have_expected_dimensions() {
        let frame = PlotFrame {
            revision: 2,
            waveform_min_max: vec![[-0.5, 0.5]],
            spectrum: vec![0.2, 0.8, 0.4],
            meters: vec![0.3, 0.7],
            piano_notes: vec![[0.1, 0.2, 0.6, 0.9]],
        };
        assert_eq!(spectrum_rgba(&frame).len(), (WIDTH * 96 * 4) as usize);
        assert_eq!(meter_rgba(&frame).len(), 48 * 128 * 4);
        assert_eq!(piano_rgba(&frame).len(), (WIDTH * 72 * 4) as usize);
    }

    #[test]
    fn piano_texture_contains_note_pixels() {
        let empty = PlotFrame::default();
        let with_note = PlotFrame {
            piano_notes: vec![[0.25, 0.12, 0.62, 1.0]],
            ..PlotFrame::default()
        };
        assert_ne!(piano_rgba(&empty), piano_rgba(&with_note));
    }
}
