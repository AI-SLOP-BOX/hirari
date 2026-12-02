use super::resampler::{GraphClock, Resampler};
use super::{CAPTURE_FRAMES, MAX_CHANNELS};
use std::ptr;

pub(super) struct RateBridge {
    device_rate: u32,
    project_rate: u32,
    clock: GraphClock,
    input: Resampler,
    output: Resampler,
    input_scratch: Vec<f32>,
    output_scratch: Vec<f32>,
    max_device_frames: u32,
}

impl RateBridge {
    pub(super) fn new(device_rate: u32, project_rate: u32, inputs: usize) -> Self {
        let max_device_frames =
            ((CAPTURE_FRAMES as u64 * u64::from(device_rate)) / u64::from(project_rate))
                .min(u64::from(crate::engine_native::MAX_AUDIO_BLOCK_SIZE)) as u32;
        Self {
            device_rate,
            project_rate,
            clock: GraphClock::default(),
            input: Resampler::new(
                inputs,
                device_rate,
                project_rate,
                max_device_frames as usize,
            ),
            output: Resampler::new(2, project_rate, device_rate, CAPTURE_FRAMES),
            input_scratch: vec![0.0; inputs * CAPTURE_FRAMES],
            output_scratch: vec![0.0; 2 * CAPTURE_FRAMES],
            max_device_frames,
        }
    }

    /// The JACK buffers are valid throughout this callback. The graph receives
    /// planar scratch at the project clock, never the JACK clock.
    pub(super) unsafe fn process(
        &mut self,
        device_input: &[*const f32],
        device_output: [*mut f32; 2],
        frames: u32,
        mut render_graph: impl FnMut(&[*const f32], [*mut f32; 2], u32),
    ) {
        let mut offset = 0;
        while offset < frames {
            let count = (frames - offset).min(self.max_device_frames);
            let project_frames = self
                .clock
                .advance(count, self.device_rate, self.project_rate);
            let mut input = [ptr::null(); MAX_CHANNELS];
            for (slot, &plane) in input.iter_mut().zip(device_input) {
                *slot = unsafe { plane.add(offset as usize) };
            }
            unsafe { self.input.push(&input[..device_input.len()], count) };
            if project_frames != 0 {
                let mut project_input = [ptr::null_mut(); MAX_CHANNELS];
                for (plane, scratch) in project_input
                    .iter_mut()
                    .take(device_input.len())
                    .zip(self.input_scratch.chunks_exact_mut(CAPTURE_FRAMES))
                {
                    *plane = scratch.as_mut_ptr();
                }
                let active = &project_input[..device_input.len()];
                unsafe { self.input.render(active, project_frames) };

                let output = self.output_scratch.as_mut_ptr();
                let project_output = [output, unsafe { output.add(CAPTURE_FRAMES) }];
                for plane in project_output {
                    unsafe { plane.write_bytes(0, project_frames as usize) };
                }
                let project_input = project_input.map(|plane| plane.cast_const());
                render_graph(
                    &project_input[..device_input.len()],
                    project_output,
                    project_frames,
                );
                unsafe {
                    self.output.push(
                        &project_output.map(|plane| plane.cast_const()),
                        project_frames,
                    )
                };
            }
            let output = device_output.map(|plane| unsafe { plane.add(offset as usize) });
            unsafe { self.output.render(&output, count) };
            offset += count;
        }
    }
}
