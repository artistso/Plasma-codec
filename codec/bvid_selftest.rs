module bvid_selftest;

const TEST_W: usize = 16;
const TEST_H: usize = 16;
const TEST_PX: usize = TEST_W * TEST_H;           // 256 pixels
const TEST_RGB_BYTES: usize = TEST_PX * 3;        // 768 bytes
const TEST_BLOCKS: usize = (TEST_W >> 3) * (TEST_H >> 3); // 2 * 2 = 4 blocks
const TEST_MASK_BYTES: usize = (TEST_BLOCKS + 7) >> 3;    // 1 byte
const TEST_HIGH_BYTES: usize = (TEST_PX + 7) >> 3;        // 32 bytes
const TEST_PACK_CAP: usize = TEST_PX + 64;                // 320 bytes
const TEST_STREAM_CAP: usize = 16384;

fn make_zero_palette() -> DualGradientPalette {
    let black: Rgb8 = Rgb8 { r: 0, g: 0, b: 0 };
    return DualGradientPalette {
        near_lut: [black; 256],
        far_lut: [black; 256],
    };
}

/// Generates synthetic frame `t` (0..4):
/// - Smooth horizontal luma gradient
/// - Moving 4-pixel-wide full-contrast bar (0 <-> 255 edge stresses 9-bit ZigZag)
/// - Warm foreground tint on the bar, cool background tint outside
fn fill_synthetic_rgb_frame(t: usize, out_rgb: &mut [u8]) {
    let bar_x: usize = (t * 3) % (TEST_W - 4);
    let mut y: usize = 0;
    while y < TEST_H {
        let mut x: usize = 0;
        while x < TEST_W {
            let idx: usize = (y * TEST_W + x) * 3;
            let in_bar: bool = x >= bar_x && x < (bar_x + 4) && y >= 4 && y < 12;
            if in_bar {
                out_rgb[idx] = 255;
                out_rgb[idx + 1] = 240;
                out_rgb[idx + 2] = 210;
            } else if ((x + y + t) & 1) == 0 && x == 0 {
                // Hard black pixel adjacent to bright bar to force |delta| > 127
                out_rgb[idx] = 0;
                out_rgb[idx + 1] = 0;
                out_rgb[idx + 2] = 0;
            } else {
                let ramp: u8 = ((x * 14 + y * 2) & 0xFF) as u8;
                out_rgb[idx] = ramp >> 1;
                out_rgb[idx + 1] = ramp;
                out_rgb[idx + 2] = if ramp > 220 { 255 } else { ramp + 30 };
            }
            x += 1;
        }
        y += 1;
    }
}

/// Returns 0 when all 4 frames round-trip with bit-exact luma (`quant_step == 0`),
/// or a non-zero failure code identifying which stage failed.
fn run_bvid_roundtrip_selftest() -> i32 {
    let mut enc_curr_luma: [u8; TEST_PX] = [0; TEST_PX];
    let mut enc_prev_recon: [u8; TEST_PX] = [0; TEST_PX];
    let mut enc_saved_prev: [u8; TEST_PX] = [0; TEST_PX];
    let mut enc_depth: [u8; TEST_PX] = [0; TEST_PX];
    let mut enc_block_mask: [u8; TEST_MASK_BYTES] = [0; TEST_MASK_BYTES];
    let mut enc_raw_res: [i16; TEST_PX] = [0; TEST_PX];
    let mut enc_zz: [u16; TEST_PX] = [0; TEST_PX];
    let mut enc_low: [u8; TEST_PX] = [0; TEST_PX];
    let mut enc_high: [u8; TEST_HIGH_BYTES] = [0; TEST_HIGH_BYTES];
    let mut enc_pal_pkt: [u8; 1537] = [0; 1537];
    let mut enc_mask_pkt: [u8; 64] = [0; 64];
    let mut enc_low_pkt: [u8; TEST_PACK_CAP] = [0; TEST_PACK_CAP];
    let mut enc_high_pkt: [u8; 96] = [0; 96];

    let mut enc_scratch: FrameScratch = FrameScratch {
        curr_luma: &mut enc_curr_luma,
        prev_recon: &mut enc_prev_recon,
        saved_prev: &mut enc_saved_prev,
        depth_alpha: &mut enc_depth,
        block_bitmask: &mut enc_block_mask,
        raw_residuals: &mut enc_raw_res,
        zz_vals: &mut enc_zz,
        low_bytes: &mut enc_low,
        high_bitmask: &mut enc_high,
        pal_packet: &mut enc_pal_pkt,
        mask_packed: &mut enc_mask_pkt,
        low_packed: &mut enc_low_pkt,
        high_packed: &mut enc_high_pkt,
    };

    let mut dec_curr_luma: [u8; TEST_PX] = [0; TEST_PX];
    let mut dec_prev_recon: [u8; TEST_PX] = [0; TEST_PX];
    let mut dec_saved_prev: [u8; TEST_PX] = [0; TEST_PX];
    let mut dec_depth: [u8; TEST_PX] = [0; TEST_PX];
    let mut dec_block_mask: [u8; TEST_MASK_BYTES] = [0; TEST_MASK_BYTES];
    let mut dec_raw_res: [i16; TEST_PX] = [0; TEST_PX];
    let mut dec_zz: [u16; TEST_PX] = [0; TEST_PX];
    let mut dec_low: [u8; TEST_PX] = [0; TEST_PX];
    let mut dec_high: [u8; TEST_HIGH_BYTES] = [0; TEST_HIGH_BYTES];
    let mut dec_pal_pkt: [u8; 1537] = [0; 1537];
    let mut dec_mask_pkt: [u8; 64] = [0; 64];
    let mut dec_low_pkt: [u8; TEST_PACK_CAP] = [0; TEST_PACK_CAP];
    let mut dec_high_pkt: [u8; 96] = [0; 96];

    let mut dec_scratch: FrameScratch = FrameScratch {
        curr_luma: &mut dec_curr_luma,
        prev_recon: &mut dec_prev_recon,
        saved_prev: &mut dec_saved_prev,
        depth_alpha: &mut dec_depth,
        block_bitmask: &mut dec_block_mask,
        raw_residuals: &mut dec_raw_res,
        zz_vals: &mut dec_zz,
        low_bytes: &mut dec_low,
        high_bitmask: &mut dec_high,
        pal_packet: &mut dec_pal_pkt,
        mask_packed: &mut dec_mask_pkt,
        low_packed: &mut dec_low_pkt,
        high_packed: &mut dec_high_pkt,
    };

    let mut stream: [u8; TEST_STREAM_CAP] = [0; TEST_STREAM_CAP];
    let file_hdr: BvidFileHeader = BvidFileHeader {
        magic: BVID_MAGIC,
        version: BVID_VERSION,
        flags: 0,
        width: TEST_W as u32,
        height: TEST_H as u32,
        fps_num: 30,
        fps_den: 1,
    };

    let hdr_bytes: i64 = mux_file_header(&file_hdr, &mut stream);
    if hdr_bytes != (BVID_FILE_HEADER_SIZE as i64) {
        return 1;
    }

    let mut parsed_hdr: BvidFileHeader = file_hdr;
    if !demux_file_header(&stream, &mut parsed_hdr) {
        return 2;
    }
    if parsed_hdr.width != (TEST_W as u32) || parsed_hdr.height != (TEST_H as u32) {
        return 3;
    }

    let mut enc: EncoderState = EncoderState {
        width: TEST_W,
        height: TEST_H,
        edge_weight: 2,
        active_pal: make_zero_palette(),
        candidate_pal: make_zero_palette(),
        // High budget keeps skip_deadzone == 0 and quant_step == 0 across all 4 frames.
        rc: init_gop_controller(DEFAULT_TARGET_BYTES, 4, 4, 6, 10),
    };

    let zero_pal: DualGradientPalette = make_zero_palette();
    let mut dec: DecoderState = DecoderState {
        width: TEST_W,
        height: TEST_H,
        edge_weight: 2,
        stream_cursor: BVID_FILE_HEADER_SIZE,
        fade: PaletteFadeState {
            from_pal: zero_pal,
            target_pal: zero_pal,
            step: 0,
            duration: 0,
        },
        blended_pal: zero_pal,
    };

    let mut src_rgb: [u8; TEST_RGB_BYTES] = [0; TEST_RGB_BYTES];
    let mut out_rgb: [u8; TEST_RGB_BYTES] = [0; TEST_RGB_BYTES];
    let mut write_pos: usize = BVID_FILE_HEADER_SIZE;

    let mut frame: usize = 0;
    while frame < 4 {
        fill_synthetic_rgb_frame(frame, &mut src_rgb);
        let pkt_len: i64 = encode_frame_step(
            &mut enc,
            frame as u32,
            frame == 0,
            2,
            &src_rgb,
            &mut enc_scratch,
            &mut stream[write_pos..TEST_STREAM_CAP],
        );
        if pkt_len <= 0 {
            return 10 + (frame as i32);
        }
        write_pos += pkt_len as usize;

        if !decode_frame_step(
            &mut dec,
            &stream[0..write_pos],
            &mut dec_scratch,
            &mut out_rgb,
        ) {
            return 20 + (frame as i32);
        }

        // Verify bit-exact luma plane equality between original source, encoder, and decoder.
        let mut p: usize = 0;
        while p < TEST_PX {
            if enc_scratch.prev_recon[p] != enc_scratch.curr_luma[p] {
                return 30 + (frame as i32);
            }
            if dec_scratch.prev_recon[p] != enc_scratch.curr_luma[p] {
                return 40 + (frame as i32);
            }
            p += 1;
        }
        frame += 1;
    }

    if dec.stream_cursor != write_pos {
        return 50;
    }
    return 0;
}

/// Stress-tests `GopRateController` under a tight 2,400-byte total budget
/// across 4 frames (`gop_len = 1`) so every frame boundary rebalances.
/// Verifies that:
///   1. Rate-control pressure actually rises (`skip_deadzone > 0` or `quant_step > 0`).
///   2. Encoder and decoder `prev_recon` planes stay bit-identical even when
///      lossy quantization (`quant_step > 0`) and block skipping are active.
///   3. Stream either stays inside 2,400 bytes or cleanly returns `-1` once capped.
/// Returns 0 on pass, or a non-zero failure code.
fn run_bvid_ratecontrol_selftest() -> i32 {
    const TIGHT_BUDGET_BYTES: u64 = 2400;

    let mut enc_curr_luma: [u8; TEST_PX] = [0; TEST_PX];
    let mut enc_prev_recon: [u8; TEST_PX] = [0; TEST_PX];
    let mut enc_saved_prev: [u8; TEST_PX] = [0; TEST_PX];
    let mut enc_depth: [u8; TEST_PX] = [0; TEST_PX];
    let mut enc_block_mask: [u8; TEST_MASK_BYTES] = [0; TEST_MASK_BYTES];
    let mut enc_raw_res: [i16; TEST_PX] = [0; TEST_PX];
    let mut enc_zz: [u16; TEST_PX] = [0; TEST_PX];
    let mut enc_low: [u8; TEST_PX] = [0; TEST_PX];
    let mut enc_high: [u8; TEST_HIGH_BYTES] = [0; TEST_HIGH_BYTES];
    let mut enc_pal_pkt: [u8; 1537] = [0; 1537];
    let mut enc_mask_pkt: [u8; 64] = [0; 64];
    let mut enc_low_pkt: [u8; TEST_PACK_CAP] = [0; TEST_PACK_CAP];
    let mut enc_high_pkt: [u8; 96] = [0; 96];

    let mut enc_scratch: FrameScratch = FrameScratch {
        curr_luma: &mut enc_curr_luma,
        prev_recon: &mut enc_prev_recon,
        saved_prev: &mut enc_saved_prev,
        depth_alpha: &mut enc_depth,
        block_bitmask: &mut enc_block_mask,
        raw_residuals: &mut enc_raw_res,
        zz_vals: &mut enc_zz,
        low_bytes: &mut enc_low,
        high_bitmask: &mut enc_high,
        pal_packet: &mut enc_pal_pkt,
        mask_packed: &mut enc_mask_pkt,
        low_packed: &mut enc_low_pkt,
        high_packed: &mut enc_high_pkt,
    };

    let mut dec_curr_luma: [u8; TEST_PX] = [0; TEST_PX];
    let mut dec_prev_recon: [u8; TEST_PX] = [0; TEST_PX];
    let mut dec_saved_prev: [u8; TEST_PX] = [0; TEST_PX];
    let mut dec_depth: [u8; TEST_PX] = [0; TEST_PX];
    let mut dec_block_mask: [u8; TEST_MASK_BYTES] = [0; TEST_MASK_BYTES];
    let mut dec_raw_res: [i16; TEST_PX] = [0; TEST_PX];
    let mut dec_zz: [u16; TEST_PX] = [0; TEST_PX];
    let mut dec_low: [u8; TEST_PX] = [0; TEST_PX];
    let mut dec_high: [u8; TEST_HIGH_BYTES] = [0; TEST_HIGH_BYTES];
    let mut dec_pal_pkt: [u8; 1537] = [0; 1537];
    let mut dec_mask_pkt: [u8; 64] = [0; 64];
    let mut dec_low_pkt: [u8; TEST_PACK_CAP] = [0; TEST_PACK_CAP];
    let mut dec_high_pkt: [u8; 96] = [0; 96];

    let mut dec_scratch: FrameScratch = FrameScratch {
        curr_luma: &mut dec_curr_luma,
        prev_recon: &mut dec_prev_recon,
        saved_prev: &mut dec_saved_prev,
        depth_alpha: &mut dec_depth,
        block_bitmask: &mut dec_block_mask,
        raw_residuals: &mut dec_raw_res,
        zz_vals: &mut dec_zz,
        low_bytes: &mut dec_low,
        high_bitmask: &mut dec_high,
        pal_packet: &mut dec_pal_pkt,
        mask_packed: &mut dec_mask_pkt,
        low_packed: &mut dec_low_pkt,
        high_packed: &mut dec_high_pkt,
    };

    let mut stream: [u8; TEST_STREAM_CAP] = [0; TEST_STREAM_CAP];
    let file_hdr: BvidFileHeader = BvidFileHeader {
        magic: BVID_MAGIC,
        version: BVID_VERSION,
        flags: 0,
        width: TEST_W as u32,
        height: TEST_H as u32,
        fps_num: 30,
        fps_den: 1,
    };
    if mux_file_header(&file_hdr, &mut stream) != (BVID_FILE_HEADER_SIZE as i64) {
        return 101;
    }

    let mut enc: EncoderState = EncoderState {
        width: TEST_W,
        height: TEST_H,
        edge_weight: 2,
        active_pal: make_zero_palette(),
        candidate_pal: make_zero_palette(),
        // gop_len = 1 forces a GOP rebalance after every single frame.
        rc: init_gop_controller(TIGHT_BUDGET_BYTES, 4, 1, 6, 10),
    };

    let zero_pal: DualGradientPalette = make_zero_palette();
    let mut dec: DecoderState = DecoderState {
        width: TEST_W,
        height: TEST_H,
        edge_weight: 2,
        stream_cursor: BVID_FILE_HEADER_SIZE,
        fade: PaletteFadeState {
            from_pal: zero_pal,
            target_pal: zero_pal,
            step: 0,
            duration: 0,
        },
        blended_pal: zero_pal,
    };

    let mut src_rgb: [u8; TEST_RGB_BYTES] = [0; TEST_RGB_BYTES];
    let mut out_rgb: [u8; TEST_RGB_BYTES] = [0; TEST_RGB_BYTES];
    let mut write_pos: usize = BVID_FILE_HEADER_SIZE;
    let mut saw_pressure_step: bool = false;
    let mut hit_budget_cap: bool = false;

    let mut frame: usize = 0;
    while frame < 4 {
        fill_synthetic_rgb_frame(frame, &mut src_rgb);
        let pkt_len: i64 = encode_frame_step(
            &mut enc,
            frame as u32,
            frame == 0,
            2,
            &src_rgb,
            &mut enc_scratch,
            &mut stream[write_pos..TEST_STREAM_CAP],
        );

        let params: RateControlParams = next_frame_params(&enc.rc);
        if params.skip_deadzone > 0 || params.quant_step > 0 {
            saw_pressure_step = true;
        }

        if pkt_len < 0 {
            // Only valid when the budget controller intentionally clamped at cap.
            if enc.rc.bytes_written < TIGHT_BUDGET_BYTES {
                return 110 + (frame as i32);
            }
            hit_budget_cap = true;
            break;
        }

        write_pos += pkt_len as usize;
        if (write_pos as u64) > TIGHT_BUDGET_BYTES {
            return 120 + (frame as i32);
        }

        if !decode_frame_step(
            &mut dec,
            &stream[0..write_pos],
            &mut dec_scratch,
            &mut out_rgb,
        ) {
            return 130 + (frame as i32);
        }

        // Encoder and decoder reconstructed reference planes must stay identical
        // even under nonzero `skip_deadzone` and `quant_step`.
        let mut p: usize = 0;
        while p < TEST_PX {
            if dec_scratch.prev_recon[p] != enc_scratch.prev_recon[p] {
                return 140 + (frame as i32);
            }
            p += 1;
        }

        frame += 1;
    }

    if !saw_pressure_step {
        return 150;
    }
    if !hit_budget_cap && dec.stream_cursor != write_pos {
        return 151;
    }
    return 0;
}

/// Executes both self-tests in order:
///   0 -> both `run_bvid_roundtrip_selftest` and `run_bvid_ratecontrol_selftest` passed
///   >0 -> exact failure code returned by the first failing test
fn main() -> i32 {
    let rt_code: i32 = run_bvid_roundtrip_selftest();
    if rt_code != 0 {
        return rt_code;
    }

    let rc_code: i32 = run_bvid_ratecontrol_selftest();
    if rc_code != 0 {
        return rc_code;
    }

    return 0;
}
