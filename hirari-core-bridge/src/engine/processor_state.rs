use std::slice;

pub const PROCESSOR_STATE_ENVELOPE_LEN: usize = 16;
const STATE_SIZE: usize = PROCESSOR_STATE_ENVELOPE_LEN;
const STATE_MAGIC: u32 = 0x4155_5241;
const STATE_VERSION: u16 = 1;

/// Encodes the host-owned processor state in the existing native-endian format.
#[no_mangle]
pub unsafe extern "C" fn hirari_processor_state_encode(
    bypassed: bool,
    mix: f32,
    sidechain_bus: u32,
    output: *mut u8,
    output_len: usize,
) -> bool {
    if output.is_null()
        || output_len != STATE_SIZE
        || !mix.is_finite()
        || !(0.0..=1.0).contains(&mix)
    {
        return false;
    }
    // SAFETY: the caller provides a writable buffer of exactly STATE_SIZE bytes.
    let output = unsafe { slice::from_raw_parts_mut(output, STATE_SIZE) };
    output[..4].copy_from_slice(&STATE_MAGIC.to_ne_bytes());
    output[4..6].copy_from_slice(&STATE_VERSION.to_ne_bytes());
    output[6..8].copy_from_slice(&u16::from(bypassed).to_ne_bytes());
    output[8..12].copy_from_slice(&mix.to_ne_bytes());
    output[12..16].copy_from_slice(&sidechain_bus.to_ne_bytes());
    true
}

/// Validates and decodes the host-owned processor state.
#[no_mangle]
pub unsafe extern "C" fn hirari_processor_state_decode(
    input: *const u8,
    input_len: usize,
    bypassed_out: *mut u8,
    mix_out: *mut f32,
    sidechain_bus_out: *mut u32,
) -> bool {
    if input.is_null()
        || input_len != STATE_SIZE
        || bypassed_out.is_null()
        || mix_out.is_null()
        || sidechain_bus_out.is_null()
    {
        return false;
    }
    // SAFETY: the caller provides a readable buffer of exactly STATE_SIZE bytes.
    let input = unsafe { slice::from_raw_parts(input, STATE_SIZE) };
    let magic = u32::from_ne_bytes(input[..4].try_into().unwrap());
    let version = u16::from_ne_bytes(input[4..6].try_into().unwrap());
    let flags = u16::from_ne_bytes(input[6..8].try_into().unwrap());
    let mix = f32::from_ne_bytes(input[8..12].try_into().unwrap());
    let sidechain_bus = u32::from_ne_bytes(input[12..16].try_into().unwrap());
    if magic != STATE_MAGIC
        || version != STATE_VERSION
        || flags & !1 != 0
        || !mix.is_finite()
        || !(0.0..=1.0).contains(&mix)
    {
        return false;
    }
    // SAFETY: all output pointers were checked and point to caller-owned scalars.
    unsafe {
        *bypassed_out = (flags & 1) as u8;
        *mix_out = mix;
        *sidechain_bus_out = sidechain_bus;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_accepts_the_same_mix_range_decode_admits_and_round_trips() {
        for mix in [0.0_f32, 0.25, 1.0] {
            let mut output = [0_u8; STATE_SIZE];
            assert!(
                unsafe {
                    hirari_processor_state_encode(
                        true,
                        mix,
                        7,
                        output.as_mut_ptr(),
                        output.len(),
                    )
                },
                "mix {mix} must be admitted"
            );
            let mut bypassed = 0_u8;
            let mut decoded_mix = -1.0_f32;
            let mut sidechain_bus = 0_u32;
            assert!(unsafe {
                hirari_processor_state_decode(
                    output.as_ptr(),
                    output.len(),
                    &mut bypassed,
                    &mut decoded_mix,
                    &mut sidechain_bus,
                )
            });
            assert_eq!((bypassed, decoded_mix, sidechain_bus), (1, mix, 7));
        }
    }

    #[test]
    fn encode_refuses_mixes_decode_would_reject_without_writing() {
        for rejected in [-1.0_f32, -0.1, 1.1, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut output = [0xA5_u8; STATE_SIZE];
            assert!(
                !unsafe {
                    hirari_processor_state_encode(
                        false,
                        rejected,
                        7,
                        output.as_mut_ptr(),
                        output.len(),
                    )
                },
                "mix {rejected} must be refused at encode, as decode refuses it"
            );
            assert_eq!(output, [0xA5_u8; STATE_SIZE], "a refused encode must not write");
        }
    }
}
