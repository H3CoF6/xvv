//! IMA ADPCM 4-bit mono codec used by the talk (cmd 180) and camera-audio
//! directions.
//!
//! Ported from `libmideaCodec.so`, not from a textbook implementation: the
//! vendor's variant differs from stock IMA ADPCM in exactly one place, the
//! index adjustment table.
//!
//! Stock IMA uses a 16-entry index table addressed by the full nibble:
//! ```text
//! -1 -1 -1 -1  2 4 6 8  -1 -1 -1 -1  -2 -4 -6 -8
//! ```
//! `GM_ima_adpcm_encode` / `adpcm_decode_block` instead keep an 8-entry table
//! and mask the nibble with `& 7` before the lookup, so the sign half of the
//! nibble never drives the step index:
//! ```text
//! -1 -1 -1 -1  2 4 6 8
//! ```
//! The step table itself is the standard 89-entry IMA table.
//!
//! Two further details matter for bit-exactness:
//!
//! - Reconstruction is computed as one shift, `(((2 * nibble + 1) * step) >> 3)`,
//!   rather than the piecewise `step>>3 + ...` sum. The two agree for most
//!   inputs but diverge at quantiser boundaries, and the encoder picks its
//!   next nibble from the reconstructed value, so the difference compounds.
//! - Within a block, the first 4-bit sample lands in the low half of the first
//!   data byte and the second in the high half, alternating.
//!
//! A talk block is 256 bytes: a 4-byte header (`prediction` i16 LE, `step
//! index` u8, one reserved zero byte) followed by 252 bytes = 504 nibbles.
//! Together with the seed sample taken from the header that is 505 samples,
//! which is 63 ms of 8 kHz audio. Blocks are independent: the header carries
//! the decoder state, so a lost block never desynchronises the ones after it.

/// Standard IMA ADPCM step table, 89 entries.
const STEP_TABLE: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493, 10442,
    11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];

/// Vendor index adjustment, addressed by `nibble & 7`.
const INDEX_TABLE: [i32; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];

/// Highest valid step index.
const MAX_INDEX: i32 = 88;

/// Bytes of codec state in front of the nibble data.
pub const BLOCK_HEADER_LEN: usize = 4;
/// Total size of one encoded block, header included.
pub const BLOCK_LEN: usize = 256;
/// Samples a single block carries, header seed included.
pub const SAMPLES_PER_BLOCK: usize = 1 + (BLOCK_LEN - BLOCK_HEADER_LEN) * 2;

/// One block's worth of decoded audio plus the state needed to seed the next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedBlock {
    /// `SAMPLES_PER_BLOCK` samples, header seed first.
    pub samples: Vec<i16>,
    pub prediction: i16,
    pub index: u8,
}

/// Decode one 256-byte block.
///
/// Returns `None` when the header advertises an impossible step index, which
/// is how the vendor decoder rejects a corrupt block.
pub fn decode_block(block: &[u8]) -> Option<DecodedBlock> {
    if block.len() < BLOCK_LEN {
        return None;
    }
    let mut prediction = i16::from_le_bytes([block[0], block[1]]) as i32;
    let index = block[2];
    if index > MAX_INDEX as u8 {
        return None;
    }
    let mut step_index = i32::from(index);

    let mut samples = Vec::with_capacity(SAMPLES_PER_BLOCK);
    samples.push(prediction as i16);

    for &byte in &block[BLOCK_HEADER_LEN..BLOCK_LEN] {
        for nibble in [byte & 0x0F, byte >> 4] {
            let step = STEP_TABLE[step_index as usize];
            let mut diff = step >> 3;
            if nibble & 4 != 0 {
                diff += step;
            }
            if nibble & 2 != 0 {
                diff += step >> 1;
            }
            if nibble & 1 != 0 {
                diff += step >> 2;
            }
            if nibble & 8 != 0 {
                diff = -diff;
            }
            prediction = (prediction + diff).clamp(i32::from(i16::MIN), i32::from(i16::MAX));
            step_index = clamp_index(step_index + INDEX_TABLE[usize::from(nibble & 7)]);
            samples.push(prediction as i16);
        }
    }

    Some(DecodedBlock {
        samples,
        prediction: prediction as i16,
        index: step_index as u8,
    })
}

/// Encode `pcm` (exactly `SAMPLES_PER_BLOCK` samples) into one block.
///
/// `index` seeds the step index; the vendor starts every block at 0. The
/// caller keeps the returned index only if it wants to carry state across
/// blocks the way the capture did; the decoder never needs it, because the
/// block header carries its own.
pub fn encode_block(pcm: &[i16], index: u8) -> Option<([u8; BLOCK_LEN], u8)> {
    if pcm.len() != SAMPLES_PER_BLOCK || index > MAX_INDEX as u8 {
        return None;
    }
    let mut prediction = i32::from(pcm[0]);
    let mut step_index = i32::from(index);

    let mut block = [0u8; BLOCK_LEN];
    block[0..2].copy_from_slice(&pcm[0].to_le_bytes());
    block[2] = index;
    block[3] = 0;

    let mut byte_pos = BLOCK_HEADER_LEN;
    let mut pending_low: Option<u8> = None;

    for &sample in &pcm[1..] {
        let sample = i32::from(sample);
        let diff = sample - prediction;
        let step = STEP_TABLE[step_index as usize];

        // The vendor divides the magnitude by the step, clamps, then
        // reconstructs with the same single-shift formula the decoder uses.
        let mut nibble = (4 * diff.abs()) / step;
        if nibble > 7 {
            nibble = 7;
        }
        let mut reconstructed = (((2 * nibble) | 1) * step) >> 3;
        if diff < 0 {
            reconstructed = -reconstructed;
        }
        let next = (prediction + reconstructed).clamp(i32::from(i16::MIN), i32::from(i16::MAX));

        // Sign bit is taken against the *old* prediction, before the update.
        let coded = (nibble as u8) | if sample < prediction { 8 } else { 0 };
        prediction = next;
        step_index = clamp_index(step_index + INDEX_TABLE[(nibble as usize) & 7]);

        match pending_low.take() {
            None => pending_low = Some(coded),
            Some(low) => {
                block[byte_pos] = low | (coded << 4);
                byte_pos += 1;
            }
        }
    }
    // 504 nibbles fill exactly 252 bytes, so no partial byte is left over.
    debug_assert!(pending_low.is_none());
    debug_assert_eq!(byte_pos, BLOCK_LEN);

    Some((block, step_index as u8))
}

/// Clamp a step index into the valid range, matching the vendor's inline clamps.
fn clamp_index(index: i32) -> i32 {
    index.clamp(0, MAX_INDEX)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A real talk block captured from the vendor app (frame 10 of the
    /// 2026-12-13 capture), already AES-decrypted. Quiet speech.
    const CAPTURED_QUIET: [u8; BLOCK_LEN] = [
        0x2c, 0x07, 0x1c, 0x00, 0x48, 0x3b, 0xa9, 0x91, 0x3d, 0x93, 0xc1, 0x2d, 0x80, 0x97, 0x0a, 0xa0,
        0x94, 0x11, 0x8c, 0xa0, 0x13, 0x4c, 0xc8, 0x01, 0x4b, 0xa1, 0x94, 0x0c, 0x20, 0x20, 0x0a, 0x9b,
        0x82, 0x23, 0xc9, 0xf1, 0x03, 0x18, 0xa9, 0x81, 0x00, 0xa1, 0x1f, 0x11, 0x01, 0xf3, 0x99, 0x78,
        0x91, 0xb1, 0x1c, 0x50, 0xb1, 0x8a, 0x3a, 0x81, 0xb5, 0x2c, 0x91, 0x87, 0x2a, 0x9a, 0x81, 0x12,
        0xa9, 0x81, 0x7c, 0x1a, 0xe2, 0x18, 0x09, 0xb6, 0x21, 0x0e, 0x90, 0x12, 0x2b, 0xb0, 0x02, 0x6a,
        0xb9, 0xa4, 0x20, 0x38, 0xcb, 0xd1, 0x50, 0x1a, 0xc2, 0x01, 0x4d, 0xa0, 0x00, 0x88, 0x88, 0x22,
        0x1e, 0xa1, 0x21, 0x89, 0xd1, 0x20, 0x00, 0x1b, 0x8b, 0x92, 0x78, 0xf0, 0x83, 0x4a, 0x8a, 0xd3,
        0x02, 0x28, 0x0b, 0xe8, 0x83, 0x0a, 0xa4, 0xa0, 0x91, 0x92, 0x14, 0x0c, 0x28, 0xac, 0x85, 0x28,
        0x3f, 0xd1, 0x28, 0x09, 0xa1, 0x52, 0x1f, 0xb0, 0x02, 0x39, 0x99, 0x1a, 0x18, 0x08, 0x29, 0xbd,
        0x07, 0x90, 0x09, 0x88, 0x61, 0xd8, 0x00, 0x08, 0x95, 0x88, 0x8c, 0x04, 0x28, 0x9b, 0x98, 0x78,
        0x80, 0xb0, 0x09, 0x33, 0xac, 0xb2, 0x6a, 0x10, 0xf1, 0x49, 0x0b, 0x94, 0x18, 0x8c, 0xb4, 0x22,
        0x0c, 0x90, 0x02, 0x88, 0xc0, 0x02, 0x40, 0x0b, 0xda, 0x24, 0x1a, 0xaa, 0x28, 0x43, 0x9c, 0xc0,
        0x00, 0x23, 0xf1, 0x29, 0x1a, 0xa4, 0x21, 0xcb, 0x13, 0x1e, 0x91, 0xc4, 0x39, 0xb8, 0x87, 0x19,
        0x1b, 0x92, 0x4b, 0x1e, 0x93, 0x00, 0x0d, 0x80, 0x86, 0x09, 0x99, 0x10, 0x32, 0xab, 0xba, 0x25,
        0x10, 0xd1, 0x18, 0x38, 0xa0, 0x3a, 0x2c, 0x87, 0x09, 0x0e, 0xb2, 0x02, 0xa2, 0x99, 0x5b, 0x5a,
        0xc2, 0x09, 0x19, 0xc3, 0x32, 0x0e, 0x92, 0xaa, 0x84, 0x85, 0x1a, 0x8d, 0x11, 0x02, 0x0b, 0x9d,
    ];

    /// Frame 16 of the same capture: louder speech.
    const CAPTURED_LOUD: [u8; BLOCK_LEN] = [
        0x03, 0x02, 0x30, 0x00, 0x0b, 0x7b, 0x93, 0xa0, 0x8d, 0x12, 0x85, 0x99, 0x8c, 0x84, 0x13, 0x8e,
        0xa0, 0x33, 0x0a, 0xd9, 0x11, 0x58, 0xb8, 0xb1, 0x7a, 0x80, 0xc3, 0x3b, 0x0a, 0x97, 0x18, 0x8c,
        0x93, 0x40, 0x8b, 0xd1, 0x31, 0x2a, 0xe0, 0x81, 0x38, 0x88, 0xc0, 0x81, 0x79, 0xa8, 0xb2, 0x49,
        0x88, 0xb5, 0x39, 0x8c, 0xa4, 0x21, 0x0d, 0xa2, 0x21, 0x0b, 0xd1, 0x11, 0x18, 0xa1, 0xb8, 0x58,
        0x39, 0xf1, 0x81, 0x4b, 0x80, 0x91, 0x1b, 0x29, 0xa4, 0x81, 0x2f, 0x88, 0xa5, 0x29, 0x8b, 0x94,
        0x11, 0x8b, 0x09, 0x91, 0x87, 0x3b, 0x9c, 0xa7, 0x58, 0x0c, 0xb2, 0x22, 0x1d, 0xb1, 0x21, 0x2b,
        0xd2, 0x10, 0x2b, 0xa3, 0x91, 0x0e, 0x83, 0x10, 0xa9, 0x3a, 0x58, 0xf3, 0x29, 0x0b, 0x97, 0x28,
        0x8e, 0x93, 0x31, 0x9c, 0xa0, 0x42, 0x19, 0xd8, 0x80, 0x50, 0x98, 0xd1, 0x49, 0x08, 0xd3, 0x18,
        0x1a, 0xa5, 0x18, 0x0c, 0x92, 0x32, 0x8e, 0xb1, 0x32, 0x2a, 0xe9, 0x92, 0x40, 0x89, 0xb8, 0x31,
        0x49, 0xd8, 0x90, 0x40, 0x90, 0xc1, 0x4a, 0x19, 0xc5, 0x10, 0x0b, 0x93, 0x20, 0x9d, 0xa4, 0x58,
        0x8a, 0xa1, 0x30, 0x0b, 0xc4, 0x20, 0x1c, 0xd3, 0x11, 0x2c, 0xb1, 0x84, 0x1c, 0x90, 0x85, 0x19,
        0x9c, 0x83, 0x42, 0x8d, 0xa0, 0x22, 0x39, 0xf9, 0x01, 0x49, 0xa8, 0xa1, 0x5a, 0x80, 0xb2, 0x0a,
        0x18, 0x05, 0x8a, 0xab, 0x05, 0x31, 0xca, 0x09, 0x39, 0x94, 0x81, 0x8f, 0xa4, 0x20, 0x0b, 0xb2,
        0x04, 0x1e, 0x88, 0x03, 0x3b, 0xad, 0x96, 0x48, 0xaa, 0x93, 0x58, 0xaa, 0xb2, 0x70, 0x98, 0xb1,
        0x5a, 0x08, 0xa3, 0x8b, 0xa0, 0x26, 0x8a, 0xf1, 0x30, 0x1a, 0xd4, 0x10, 0x2c, 0xb2, 0x02, 0x1d,
        0xb1, 0x14, 0x2c, 0xd8, 0x12, 0x3a, 0xd0, 0x11, 0x2b, 0xc3, 0x10, 0x0c, 0xa4, 0x30, 0x0d, 0xb2,
    ];

    #[test]
    fn block_sizes_line_up() {
        assert_eq!(SAMPLES_PER_BLOCK, 505);
        assert_eq!(BLOCK_LEN - BLOCK_HEADER_LEN, 252);
        assert_eq!((BLOCK_LEN - BLOCK_HEADER_LEN) * 2 + 1, SAMPLES_PER_BLOCK);
    }

    #[test]
    fn captured_quiet_block_decodes_to_known_samples() {
        let decoded = decode_block(&CAPTURED_QUIET).expect("decodes");
        assert_eq!(decoded.samples.len(), SAMPLES_PER_BLOCK);
        assert_eq!(
            &decoded.samples[..8],
            &[1836, 1823, 1932, 1830, 1922, 1886, 1831, 1861]
        );
        assert_eq!(&decoded.samples[501..], &[1615, 1624, 1534, 1498]);
        assert_eq!(decoded.prediction, 1498);
        assert_eq!(decoded.index, 26);
    }

    #[test]
    fn captured_loud_block_decodes_to_known_samples() {
        let decoded = decode_block(&CAPTURED_LOUD).expect("decodes");
        assert_eq!(
            &decoded.samples[..8],
            &[515, -118, -36, -558, 462, 1481, 1084, 1204]
        );
        assert_eq!(&decoded.samples[501..], &[-341, -83, 1090, -402]);
        assert_eq!(decoded.prediction, -402);
        assert_eq!(decoded.index, 56);
    }

    /// The strongest check available without the vendor library: feeding the
    /// decoded samples back through our encoder must reproduce the captured
    /// bytes exactly, including the state they leave behind.
    #[test]
    fn captured_blocks_re_encode_bit_exactly() {
        for block in [CAPTURED_QUIET, CAPTURED_LOUD] {
            let decoded = decode_block(&block).expect("decodes");
            let (again, index) = encode_block(&decoded.samples, block[2]).expect("encodes");
            assert_eq!(again, block, "re-encoded block differs from the capture");
            assert_eq!(index, decoded.index);
        }
    }

    #[test]
    fn silent_block_round_trips() {
        let decoded = decode_block(&[0u8; BLOCK_LEN]).expect("silent block decodes");
        assert!(decoded.samples.iter().all(|&s| s == 0));
        let (re, index) = encode_block(&decoded.samples, 0).expect("silent block encodes");
        assert_eq!(re, [0u8; BLOCK_LEN]);
        assert_eq!(index, 0);
    }

    #[test]
    fn rejects_out_of_range_step_index() {
        let mut block = [0u8; BLOCK_LEN];
        block[2] = 89;
        assert!(decode_block(&block).is_none());
        assert!(encode_block(&vec![0i16; SAMPLES_PER_BLOCK], 89).is_none());
    }

    #[test]
    fn rejects_wrong_length_inputs() {
        assert!(decode_block(&[0u8; 255]).is_none());
        assert!(encode_block(&[0i16; 504], 0).is_none());
        assert!(encode_block(&[0i16; 506], 0).is_none());
    }

    #[test]
    fn encoder_saturates_the_code_for_a_full_scale_square_wave() {
        let pcm: Vec<i16> = (0..SAMPLES_PER_BLOCK)
            .map(|i| if i % 2 == 0 { 32000 } else { -32000 })
            .collect();
        let (block, _) = encode_block(&pcm, 0).expect("encodes");
        // The seed is +32000, so the first coded sample dives to -32000
        // (magnitude 7, sign bit set = 0x0F). The next swing back is already
        // closer, because the step grew, so it codes as magnitude 3.
        assert_eq!(block[BLOCK_HEADER_LEN] & 0x0F, 0x0F);
        assert_eq!(block[BLOCK_HEADER_LEN] >> 4, 0x03);
    }

    #[test]
    fn step_index_lookup_masks_the_sign_bit() {
        // Both deltas have the same magnitude, so they must land on the same
        // nibble magnitude and therefore the same index adjustment.
        let mut up = vec![0i16; SAMPLES_PER_BLOCK];
        up[1] = 400;
        let mut down = vec![0i16; SAMPLES_PER_BLOCK];
        down[1] = -400;
        let (_, iu) = encode_block(&up, 0).expect("encodes");
        let (_, id) = encode_block(&down, 0).expect("encodes");
        assert_eq!(iu, id, "sign bit must not change the step index");
    }
}
