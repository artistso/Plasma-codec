module bvid_pipeline;

struct FrameScratch {
    curr_luma: &mut [u8],       // width * height
    prev_recon: &mut [u8],      // width * height (persists across frames)
    saved_prev: &mut [u8],      // width * height (snapshot before active-block update)
    depth_alpha: &mut [u8],     // width * height
    block_bitmask: &mut [u8],   // ((blocks_x * blocks_y) + 7) / 8
    raw_residuals: &mut [i16],  // width * height
    zz_vals: &mut [u16],        // width * height
    low_bytes: &mut [u8],       // width * height
    high_bitmask: &mut [u8],    // (width * height + 7) / 8
    pal_packet: &mut [u8],      // 1,537 bytes
    mask_packed: &mut [u8],     // >= block_bitmask.len() + (block_bitmask.len() / 64) + 16
    low_packed: &mut [u8],      // >= width * height + (width * height / 64) + 16
    high_packed: &mut [u8],     // >= high_bitmask.len() + (high_bitmask.len() / 64) + 16
}

struct EncoderState {
    width: usize,
    height: usize,
    edge_weight: u32,
    active_pal: DualGradientPalette,
    candidate_pal: DualGradientPalette,
    rc: GopRateController,
}

struct DecoderState {
    width: usize,
    height: usize,
    edge_weight: u32,
    stream_cursor: usize,
    fade: PaletteFadeState,
    blended_pal: DualGradientPalette,
}

fn clamp_u8(v: i32) -> u8 {
    if v < 0 {
        return 0;
    }
    if v > 255 {
        return 255;
    }
    return v as u8;
}

fn zero_bytes(buf: &mut [u8]) {
    let mut i: usize = 0;
    while i < buf.len() {
        buf[i] = 0;
        i += 1;
    }
}

fn copy_u8_slice(dst: &mut [u8], src: &[u8]) {
    let mut i: usize = 0;
    while i < src.len() {
        dst[i] = src[i];
        i += 1;
    }
}

/// Parses a 1,537-byte `'P'` palette packet emitted by `emit_scene_palette_if_needed`.
fn unpack_palette_packet(packet: &[u8], out_pal: &mut DualGradientPalette) -> bool {
    if packet.len() != 1537 || packet[0] != 0x50 {
        return false;
    }
    let mut off: usize = 1;
    let mut i: usize = 0;
    while i < 256 {
        out_pal.near_lut[i] = Rgb8 {
            r: packet[off],
            g: packet[off + 1],
            b: packet[off + 2],
        };
        off += 3;
        i += 1;
    }
    i = 0;
    while i < 256 {
        out_pal.far_lut[i] = Rgb8 {
            r: packet[off],
            g: packet[off + 1],
            b: packet[off + 2],
        };
        off += 3;
        i += 1;
    }
    return true;
}

/// Re-applies quantized residuals onto `saved_prev` so `prev_recon` matches
/// the decoder's reconstructed luma plane bit-for-bit when `quant_step > 0`.
fn sync_quantized_prev_recon(
    saved_prev: &[u8],
    prev_recon: &mut [u8],
    width: usize,
    height: usize,
    block_bitmask: &[u8],
    dequant_residuals: &[i16],
) {
    copy_u8_slice(prev_recon, saved_prev);
    unpack_changed_blocks_8x8(
        prev_recon,
        width,
        height,
        block_bitmask,
        dequant_residuals,
    );
}

/// Encodes one RGB24 frame (`width * height * 3`) into a CRC-protected `.bvid`
/// packet inside `out_packet`, updating `enc.rc` and `scratch.prev_recon`.
/// Returns packet byte length (> 0) on success, or -1 on error / budget stop.
fn encode_frame_step(
    enc: &mut EncoderState,
    frame_index: u32,
    is_keyframe: bool,
    fade_frames_on_cut: u8,
    orig_rgb: &[u8],
    scratch: &mut FrameScratch,
    out_packet: &mut [u8],
) -> i64 {
    let params: RateControlParams = next_frame_params(&enc.rc);
    let deadzone: u8 = if is_keyframe { 0 } else { params.skip_deadzone };
    let qstep: u8 = params.quant_step;

    if is_keyframe {
        zero_bytes(scratch.prev_recon);
    }
    copy_u8_slice(scratch.saved_prev, scratch.prev_recon);

    rgb_to_luma_plane(orig_rgb, scratch.curr_luma);
    build_alpha_depth_from_luma(
        scratch.curr_luma,
        enc.width,
        enc.height,
        enc.edge_weight,
        scratch.depth_alpha,
    );
    fit_smooth_dual_palette(
        orig_rgb,
        scratch.curr_luma,
        scratch.depth_alpha,
        &mut enc.candidate_pal,
    );

    let pal_len_i64: i64 = emit_scene_palette_if_needed(
        is_keyframe,
        params.drift_threshold,
        &enc.candidate_pal,
        &mut enc.active_pal,
        scratch.pal_packet,
    );
    if pal_len_i64 < 0 {
        return -1;
    }
    let pal_len: usize = pal_len_i64 as usize;

    let active_count: usize = pack_changed_blocks_8x8(
        scratch.curr_luma,
        scratch.prev_recon,
        enc.width,
        enc.height,
        deadzone,
        scratch.block_bitmask,
        scratch.raw_residuals,
    );

    let mut i: usize = 0;
    while i < active_count {
        let qres: i32 = quantize(scratch.raw_residuals[i] as i32, qstep);
        scratch.zz_vals[i] = zigzag_encode(qres);
        if qstep > 0 {
            scratch.raw_residuals[i] = dequantize(qres, qstep) as i16;
        }
        i += 1;
    }
    if qstep > 0 && active_count > 0 {
        sync_quantized_prev_recon(
            scratch.saved_prev,
            scratch.prev_recon,
            enc.width,
            enc.height,
            scratch.block_bitmask,
            &scratch.raw_residuals[0..active_count],
        );
    }

    let high_len: usize = (active_count + 7) >> 3;
    zero_bytes(&mut scratch.high_bitmask[0..high_len]);
    split_residual_9bit(
        &scratch.zz_vals[0..active_count],
        &mut scratch.low_bytes[0..active_count],
        &mut scratch.high_bitmask[0..high_len],
    );

    let mask_packed_len: i64 = packbits_encode(scratch.block_bitmask, scratch.mask_packed);
    let low_packed_len: i64 =
        packbits_encode(&scratch.low_bytes[0..active_count], scratch.low_packed);
    let high_packed_len: i64 =
        packbits_encode(&scratch.high_bitmask[0..high_len], scratch.high_packed);
    if mask_packed_len < 0 || low_packed_len < 0 || high_packed_len < 0 {
        return -1;
    }

    let meta: BvidFrameMeta = BvidFrameMeta {
        frame_index: frame_index,
        flags: if is_keyframe { FRAME_FLAG_KEYFRAME } else { 0 },
        fade_frames: if is_keyframe { 0 } else { fade_frames_on_cut },
        skip_deadzone: deadzone,
        quant_step: qstep,
        active_residuals: active_count as u32,
    };

    let pkt_len: i64 = mux_frame_packet(
        &meta,
        &scratch.pal_packet[0..pal_len],
        &scratch.mask_packed[0..(mask_packed_len as usize)],
        &scratch.low_packed[0..(low_packed_len as usize)],
        &scratch.high_packed[0..(high_packed_len as usize)],
        out_packet,
    );
    if pkt_len < 0 {
        return -1;
    }

    let within_budget: bool = record_muxed_frame(&mut enc.rc, pkt_len as u64);
    if !within_budget {
        return -1;
    }
    return pkt_len;
}

/// Decodes the next `.bvid` packet at `stream[dec.stream_cursor..]` into
/// interleaved RGB24 inside `out_rgb` (`width * height * 3`).
fn decode_frame_step(
    dec: &mut DecoderState,
    stream: &[u8],
    scratch: &mut FrameScratch,
    out_rgb: &mut [u8],
) -> bool {
    let mut slices: BvidFrameSlices = BvidFrameSlices {
        meta: BvidFrameMeta {
            frame_index: 0,
            flags: 0,
            fade_frames: 0,
            skip_deadzone: 0,
            quant_step: 0,
            active_residuals: 0,
        },
        palette_packet: &stream[0..0],
        mask_packed: &stream[0..0],
        low_packed: &stream[0..0],
        high_packed: &stream[0..0],
    };

    if !demux_next_frame_packet(stream, &mut dec.stream_cursor, &mut slices) {
        return false;
    }

    if (slices.meta.flags & FRAME_FLAG_KEYFRAME) != 0 {
        zero_bytes(scratch.prev_recon);
    }

    if (slices.meta.flags & FRAME_FLAG_PALETTE_UPDATE) != 0 {
        let mut next_pal: DualGradientPalette = dec.blended_pal;
        if !unpack_palette_packet(slices.palette_packet, &mut next_pal) {
            return false;
        }
        trigger_palette_update(&mut dec.fade, &next_pal, slices.meta.fade_frames as u16);
    }
    advance_palette_fade(&mut dec.fade, &mut dec.blended_pal);

    let active_count: usize = slices.meta.active_residuals as usize;
    let high_len: usize = (active_count + 7) >> 3;
    if active_count > scratch.zz_vals.len() {
        return false;
    }

    let mask_dec: i64 = packbits_decode(slices.mask_packed, scratch.block_bitmask);
    let low_dec: i64 =
        packbits_decode(slices.low_packed, &mut scratch.low_bytes[0..active_count]);
    let high_dec: i64 =
        packbits_decode(slices.high_packed, &mut scratch.high_bitmask[0..high_len]);
    if mask_dec != (scratch.block_bitmask.len() as i64)
        || low_dec != (active_count as i64)
        || high_dec != (high_len as i64)
    {
        return false;
    }

    join_residual_9bit(
        &scratch.low_bytes[0..active_count],
        &scratch.high_bitmask[0..high_len],
        &mut scratch.zz_vals[0..active_count],
    );

    let mut i: usize = 0;
    while i < active_count {
        let qres: i32 = zigzag_decode(scratch.zz_vals[i]);
        scratch.raw_residuals[i] = dequantize(qres, slices.meta.quant_step) as i16;
        i += 1;
    }

    unpack_changed_blocks_8x8(
        scratch.prev_recon,
        dec.width,
        dec.height,
        scratch.block_bitmask,
        &scratch.raw_residuals[0..active_count],
    );

    build_alpha_depth_from_luma(
        scratch.prev_recon,
        dec.width,
        dec.height,
        dec.edge_weight,
        scratch.depth_alpha,
    );
    reconstruct_rgb_from_gradmap(
        scratch.prev_recon,
        scratch.depth_alpha,
        &dec.blended_pal,
        out_rgb,
    );
    return true;
}
