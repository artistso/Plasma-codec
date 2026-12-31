module bvid_scrub;

/// Callback contract for repositioning the underlying byte source.
/// Returns `true` when positioned at `byte_offset`, or `false` on I/O error.
type ByteSeekFn = fn(ctx: *mut u8, byte_offset: u64) -> bool;

struct BvidScrubReader<'a> {
    inner: BvidStreamReader<'a>,
    seek_fn: ByteSeekFn,
    file_size: u64,
    data_end: u64,   // Byte offset where frame packets end (`file_size - footer_bytes`)
    stream_pos: u64, // Logical file offset of `inner.packet_buf[0]`
    current_frame: u32,
}

fn read_exact_at(
    ctx: *mut u8,
    read_fn: ByteReadFn,
    seek_fn: ByteSeekFn,
    offset: u64,
    dst: &mut [u8],
) -> bool {
    if !seek_fn(ctx, offset) {
        return false;
    }
    let mut got_total: usize = 0;
    while got_total < dst.len() {
        let n: i64 = read_fn(ctx, &mut dst[got_total..dst.len()]);
        if n <= 0 {
            return false;
        }
        got_total += n as usize;
    }
    return true;
}

/// Ensures `scrub.inner.packet_buf` holds at least `needed` frame-packet bytes
/// without ever reading past `scrub.data_end` into the trailing `BIDX` footer.
fn ensure_bounded_buffered(scrub: &mut BvidScrubReader, needed: usize) -> bool {
    if needed > scrub.inner.packet_buf.len() {
        return false;
    }
    while scrub.inner.filled < needed {
        let abs_fill_pos: u64 = scrub.stream_pos + (scrub.inner.filled as u64);
        if abs_fill_pos >= scrub.data_end || scrub.inner.eof {
            scrub.inner.eof = true;
            return false;
        }
        let max_from_stream: u64 = scrub.data_end - abs_fill_pos;
        let room_in_buf: usize = scrub.inner.packet_buf.len() - scrub.inner.filled;
        let read_cap: usize = if (room_in_buf as u64) < max_from_stream {
            room_in_buf
        } else {
            max_from_stream as usize
        };

        let end_idx: usize = scrub.inner.filled + read_cap;
        let got: i64 =
            (scrub.inner.read_fn)(scrub.inner.ctx, &mut scrub.inner.packet_buf[scrub.inner.filled..end_idx]);
        if got < 0 {
            return false;
        }
        if got == 0 {
            scrub.inner.eof = true;
            return false;
        }
        scrub.inner.filled += got as usize;
    }
    return true;
}

/// Opens a `.bvid` stream of known `file_size`, validates the optional trailing
/// `BIDX` footer into `out_table`, sets `data_end`, and positions at frame 0.
fn open_bvid_scrub_reader<'a>(
    ctx: *mut u8,
    read_fn: ByteReadFn,
    seek_fn: ByteSeekFn,
    file_size: u64,
    packet_buf: &'a mut [u8],
    out_table: &mut KeyframeSeekTable,
    out_scrub: &mut BvidScrubReader<'a>,
) -> bool {
    out_table.count = 0;
    let mut data_end: u64 = file_size;

    if file_size >= ((BVID_FILE_HEADER_SIZE + BIDX_TRAILER_SIZE) as u64) {
        let mut trailer: [u8; BIDX_TRAILER_SIZE] = [0; BIDX_TRAILER_SIZE];
        if read_exact_at(
            ctx,
            read_fn,
            seek_fn,
            file_size - (BIDX_TRAILER_SIZE as u64),
            &mut trailer,
        ) {
            let footer_bytes: usize = peek_seek_footer_size(&trailer);
            if footer_bytes > 0
                && (footer_bytes as u64) <= (file_size - (BVID_FILE_HEADER_SIZE as u64))
                && footer_bytes <= packet_buf.len()
            {
                let footer_start: u64 = file_size - (footer_bytes as u64);
                if read_exact_at(
                    ctx,
                    read_fn,
                    seek_fn,
                    footer_start,
                    &mut packet_buf[0..footer_bytes],
                ) && demux_seek_footer(&packet_buf[0..footer_bytes], out_table)
                {
                    data_end = footer_start;
                }
            }
        }
    }

    if !seek_fn(ctx, 0) {
        return false;
    }
    let mut inner: BvidStreamReader<'a> = BvidStreamReader {
        ctx: ctx,
        read_fn: read_fn,
        packet_buf: packet_buf,
        filled: 0,
        eof: false,
        header: BvidFileHeader {
            magic: 0,
            version: 0,
            flags: 0,
            width: 0,
            height: 0,
            fps_num: 0,
            fps_den: 0,
        },
    };
    if !open_bvid_reader(ctx, read_fn, packet_buf, &mut inner) {
        return false;
    }

    out_scrub.inner = inner;
    out_scrub.seek_fn = seek_fn;
    out_scrub.file_size = file_size;
    out_scrub.data_end = data_end;
    out_scrub.stream_pos = BVID_FILE_HEADER_SIZE as u64;
    out_scrub.current_frame = 0;
    return true;
}

/// Reads and decodes the next frame packet strictly within `[BVID_FILE_HEADER_SIZE, data_end)`.
/// Returns `false` cleanly at `data_end` without ever touching `BIDX` footer bytes.
fn read_next_bounded_frame(
    scrub: &mut BvidScrubReader,
    dec: &mut DecoderState,
    scratch: &mut FrameScratch,
    out_rgb: &mut [u8],
) -> bool {
    if !ensure_bounded_buffered(scrub, BVID_FRAME_HEADER_SIZE + BVID_CRC_SIZE) {
        return false;
    }

    let flags: u8 = scrub.inner.packet_buf[4];
    let pal_len: usize = if (flags & FRAME_FLAG_PALETTE_UPDATE) != 0 {
        1537
    } else {
        1
    };
    let mask_len: usize = read_u32_le(scrub.inner.packet_buf, 12) as usize;
    let low_len: usize = read_u32_le(scrub.inner.packet_buf, 16) as usize;
    let high_len: usize = read_u32_le(scrub.inner.packet_buf, 20) as usize;
    let total_pkt_len: usize =
        BVID_FRAME_HEADER_SIZE + pal_len + mask_len + low_len + high_len + BVID_CRC_SIZE;

    if !ensure_bounded_buffered(scrub, total_pkt_len) {
        return false;
    }

    let decoded_index: u32 = read_u32_le(scrub.inner.packet_buf, 0);
    dec.stream_cursor = 0;
    if !decode_frame_step(
        dec,
        &scrub.inner.packet_buf[0..total_pkt_len],
        scratch,
        out_rgb,
    ) {
        return false;
    }

    scrub.inner.filled = compact_front(scrub.inner.packet_buf, total_pkt_len, scrub.inner.filled);
    scrub.stream_pos += total_pkt_len as u64;
    scrub.current_frame = decoded_index;
    return true;
}

/// Seeks to the nearest preceding keyframe (`<= target_frame`) using `table`,
/// resets fade/read-buffer state, and decodes forward until `target_frame` lands
/// in `out_rgb`.
fn scrub_to_frame(
    scrub: &mut BvidScrubReader,
    table: &KeyframeSeekTable,
    target_frame: u32,
    dec: &mut DecoderState,
    scratch: &mut FrameScratch,
    out_rgb: &mut [u8],
) -> bool {
    let mut entry: KeyframeSeekEntry = KeyframeSeekEntry {
        frame_index: 0,
        byte_offset: 0,
    };
    if !lookup_keyframe_for_frame(table, target_frame, &mut entry) {
        return false;
    }
    if entry.byte_offset < (BVID_FILE_HEADER_SIZE as u64) || entry.byte_offset >= scrub.data_end {
        return false;
    }
    if !(scrub.seek_fn)(scrub.inner.ctx, entry.byte_offset) {
        return false;
    }

    scrub.inner.filled = 0;
    scrub.inner.eof = false;
    scrub.stream_pos = entry.byte_offset;
    dec.fade.step = 0;
    dec.fade.duration = 0;

    while read_next_bounded_frame(scrub, dec, scratch, out_rgb) {
        if scrub.current_frame == target_frame {
            return true;
        }
        if scrub.current_frame > target_frame {
            return false;
        }
    }
    return false;
}

struct MemStreamCtx {
    buf: *mut u8,
    cap: usize,
    len: usize,
    pos: usize,
}

fn mem_write_cb(raw_ctx: *mut u8, data: &[u8]) -> i64 {
    let ctx: *mut MemStreamCtx = raw_ctx as *mut MemStreamCtx;
    unsafe {
        if (*ctx).pos + data.len() > (*ctx).cap {
            return -1;
        }
        let mut i: usize = 0;
        while i < data.len() {
            *((*ctx).buf.add((*ctx).pos + i)) = data[i];
            i += 1;
        }
        (*ctx).pos += data.len();
        if (*ctx).pos > (*ctx).len {
            (*ctx).len = (*ctx).pos;
        }
    }
    return data.len() as i64;
}

fn mem_read_cb(raw_ctx: *mut u8, dst: &mut [u8]) -> i64 {
    let ctx: *mut MemStreamCtx = raw_ctx as *mut MemStreamCtx;
    unsafe {
        if (*ctx).pos >= (*ctx).len {
            return 0;
        }
        let avail: usize = (*ctx).len - (*ctx).pos;
        let take: usize = if dst.len() < avail { dst.len() } else { avail };
        let mut i: usize = 0;
        while i < take {
            dst[i] = *((*ctx).buf.add((*ctx).pos + i));
            i += 1;
        }
        (*ctx).pos += take;
        return take as i64;
    }
}

fn mem_seek_cb(raw_ctx: *mut u8, byte_offset: u64) -> bool {
    let ctx: *mut MemStreamCtx = raw_ctx as *mut MemStreamCtx;
    unsafe {
        if (byte_offset as usize) > (*ctx).len {
            return false;
        }
        (*ctx).pos = byte_offset as usize;
    }
    return true;
}

/// Streams 4 frames (keyframes at 0 and 2) + trailing `BIDX` footer, verifies
/// bounded sequential EOF before footer bytes, and tests backward/forward scrubs.
/// Returns 0 on pass, or 201..243 on failure.
fn run_bvid_scrub_selftest() -> i32 {
    let mut backing: [u8; TEST_STREAM_CAP] = [0; TEST_STREAM_CAP];
    let mut mem: MemStreamCtx = MemStreamCtx {
        buf: &mut backing[0],
        cap: TEST_STREAM_CAP,
        len: 0,
        pos: 0,
    };
    let raw_mem: *mut u8 = (&mut mem as *mut MemStreamCtx) as *mut u8;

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

    let mut io_pkt_buf: [u8; 4096] = [0; 4096];
    let file_hdr: BvidFileHeader = BvidFileHeader {
        magic: BVID_MAGIC,
        version: BVID_VERSION,
        flags: 0,
        width: TEST_W as u32,
        height: TEST_H as u32,
        fps_num: 30,
        fps_den: 1,
    };

    let mut writer: BvidStreamWriter = BvidStreamWriter {
        ctx: raw_mem,
        write_fn: mem_write_cb,
        packet_buf: &mut io_pkt_buf,
        bytes_flushed: 0,
        frames_flushed: 0,
    };
    if !open_bvid_writer(raw_mem, mem_write_cb, &file_hdr, &mut io_pkt_buf, &mut writer) {
        return 201;
    }

    let mut write_entries: [KeyframeSeekEntry; 8] = [KeyframeSeekEntry {
        frame_index: 0,
        byte_offset: 0,
    }; 8];
    let mut write_table: KeyframeSeekTable = KeyframeSeekTable {
        entries: &mut write_entries,
        count: 0,
    };

    let mut enc: EncoderState = EncoderState {
        width: TEST_W,
        height: TEST_H,
        edge_weight: 2,
        active_pal: make_zero_palette(),
        candidate_pal: make_zero_palette(),
        rc: init_gop_controller(DEFAULT_TARGET_BYTES, 4, 2, 6, 10),
    };

    // Snapshot expected lossless luma for all 4 frames.
    let mut expected_luma: [[u8; TEST_PX]; 4] = [[0; TEST_PX]; 4];
    let mut src_rgb: [u8; TEST_RGB_BYTES] = [0; TEST_RGB_BYTES];
    let mut out_rgb: [u8; TEST_RGB_BYTES] = [0; TEST_RGB_BYTES];

    let mut f: usize = 0;
    while f < 4 {
        let is_kf: bool = (f & 1) == 0; // Keyframes at frame 0 and frame 2
        if is_kf && !record_keyframe_offset(&mut write_table, f as u32, writer.bytes_flushed) {
            return 202;
        }
        fill_synthetic_rgb_frame(f, &mut src_rgb);
        if write_next_bvid_frame(
            &mut writer,
            &mut enc,
            f as u32,
            is_kf,
            2,
            &src_rgb,
            &mut enc_scratch,
        ) <= 0
        {
            return 210 + (f as i32);
        }
        let mut p: usize = 0;
        while p < TEST_PX {
            expected_luma[f][p] = enc_scratch.curr_luma[p];
            p += 1;
        }
        f += 1;
    }

    let packet_data_end: u64 = writer.bytes_flushed;
    let footer_len: i64 = finalize_bvid_writer_with_index(&mut writer, &write_table);
    if footer_len != (((2 * BIDX_ENTRY_SIZE) + BIDX_TRAILER_SIZE) as i64) {
        return 203;
    }

    let mut read_entries: [KeyframeSeekEntry; 8] = [KeyframeSeekEntry {
        frame_index: 0,
        byte_offset: 0,
    }; 8];
    let mut read_table: KeyframeSeekTable = KeyframeSeekTable {
        entries: &mut read_entries,
        count: 0,
    };

    let mut read_pkt_buf: [u8; 4096] = [0; 4096];
    let mut scrub: BvidScrubReader = BvidScrubReader {
        inner: BvidStreamReader {
            ctx: raw_mem,
            read_fn: mem_read_cb,
            packet_buf: &mut read_pkt_buf,
            filled: 0,
            eof: false,
            header: file_hdr,
        },
        seek_fn: mem_seek_cb,
        file_size: 0,
        data_end: 0,
        stream_pos: 0,
        current_frame: 0,
    };

    if !open_bvid_scrub_reader(
        raw_mem,
        mem_read_cb,
        mem_seek_cb,
        mem.len as u64,
        &mut read_pkt_buf,
        &mut read_table,
        &mut scrub,
    ) {
        return 204;
    }
    if read_table.count != 2 || scrub.data_end != packet_data_end {
        return 205;
    }

    let zero_pal: DualGradientPalette = make_zero_palette();
    let mut dec: DecoderState = DecoderState {
        width: TEST_W,
        height: TEST_H,
        edge_weight: 2,
        stream_cursor: 0,
        fade: PaletteFadeState {
            from_pal: zero_pal,
            target_pal: zero_pal,
            step: 0,
            duration: 0,
        },
        blended_pal: zero_pal,
    };

    // Sequential read of frames 0..4 must succeed, and frame 4 must stop cleanly at data_end.
    f = 0;
    while f < 4 {
        if !read_next_bounded_frame(&mut scrub, &mut dec, &mut dec_scratch, &mut out_rgb) {
            return 220 + (f as i32);
        }
        if scrub.current_frame != (f as u32) {
            return 225 + (f as i32);
        }
        f += 1;
    }
    if read_next_bounded_frame(&mut scrub, &mut dec, &mut dec_scratch, &mut out_rgb) {
        return 230;
    }

    // Backward scrub from EOF -> frame 1 (lands on keyframe 0, steps to 1).
    if !scrub_to_frame(&mut scrub, &read_table, 1, &mut dec, &mut dec_scratch, &mut out_rgb) {
        return 231;
    }
    let mut p: usize = 0;
    while p < TEST_PX {
        if dec_scratch.prev_recon[p] != expected_luma[1][p] {
            return 232;
        }
        p += 1;
    }

    // Forward GOP scrub -> frame 3 (lands on keyframe 2, steps to 3).
    if !scrub_to_frame(&mut scrub, &read_table, 3, &mut dec, &mut dec_scratch, &mut out_rgb) {
        return 241;
    }
    p = 0;
    while p < TEST_PX {
        if dec_scratch.prev_recon[p] != expected_luma[3][p] {
            return 242;
        }
        p += 1;
    }

    return 0;
}

fn main() -> i32 {
    let rt_code: i32 = run_bvid_roundtrip_selftest();
    if rt_code != 0 {
        return rt_code;
    }

    let rc_code: i32 = run_bvid_ratecontrol_selftest();
    if rc_code != 0 {
        return rc_code;
    }

    return run_bvid_scrub_selftest();
}
