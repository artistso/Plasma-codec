module bvid_cli;

const MAX_CLI_W: usize = 1920;
const MAX_CLI_H: usize = 1080;
const MAX_CLI_PX: usize = MAX_CLI_W * MAX_CLI_H;              // 2,073,600 px
const MAX_CLI_RGB: usize = MAX_CLI_PX * 3;                    // 6,220,800 bytes
const MAX_CLI_BLOCKS: usize = ((MAX_CLI_W + 7) >> 3) * ((MAX_CLI_H + 7) >> 3); // 32,400
const MAX_CLI_MASK: usize = (MAX_CLI_BLOCKS + 7) >> 3;        // 4,050 bytes
const MAX_CLI_HIGH: usize = (MAX_CLI_PX + 7) >> 3;            // 259,200 bytes
const MAX_CLI_PKT_BUF: usize = 2424832;                       // ~2.31 MiB worst-case packet
const MAX_CLI_KEYFRAMES: usize = 16384;                       // ~136 hrs at 30 s GOP

extern "C" {
    fn malloc(size: usize) -> *mut u8;
    fn free(ptr: *mut u8);
}

fn cstr_eq(a: *const u8, b: *const u8) -> bool {
    let mut i: usize = 0;
    unsafe {
        loop {
            let ca: u8 = *a.add(i);
            let cb: u8 = *b.add(i);
            if ca != cb {
                return false;
            }
            if ca == 0 {
                return true;
            }
            i += 1;
        }
    }
}

fn parse_u64_cstr(s: *const u8, out_val: &mut u64) -> bool {
    let mut i: usize = 0;
    let mut acc: u64 = 0;
    unsafe {
        if *s == 0 {
            return false;
        }
        loop {
            let c: u8 = *s.add(i);
            if c == 0 {
                break;
            }
            if c < 48 || c > 57 {
                return false;
            }
            let digit: u64 = (c - 48) as u64;
            if acc > (0xFFFFFFFFFFFFFFFF - digit) / 10 {
                return false;
            }
            acc = acc * 10 + digit;
            i += 1;
        }
    }
    *out_val = acc;
    return true;
}

/// Reads an exact `dst.len()` byte frame from `fd_ctx`.
/// Returns:
///   `1`  -> full frame read
///   `0`  -> clean EOF right on a frame boundary
///   `-1` -> truncated frame or read error
fn read_exact_frame(fd_ctx: *mut PosixFdCtx, dst: &mut [u8]) -> i32 {
    let raw_ctx: *mut u8 = fd_ctx as *mut u8;
    let mut got_total: usize = 0;
    while got_total < dst.len() {
        let n: i64 = posix_fd_read_cb(raw_ctx, &mut dst[got_total..dst.len()]);
        if n < 0 {
            return -1;
        }
        if n == 0 {
            return if got_total == 0 { 0 } else { -1 };
        }
        got_total += n as usize;
    }
    return 1;
}

fn make_empty_palette() -> DualGradientPalette {
    let z: Rgb8 = Rgb8 { r: 0, g: 0, b: 0 };
    return DualGradientPalette {
        near_lut: [z; 256],
        far_lut: [z; 256],
    };
}

/// Arena-backed scratch buffers allocated once at startup so the stack stays tiny
/// even for full 1920x1080 frames.
struct CliArena {
    base: *mut u8,
    curr_luma: *mut u8,
    prev_recon: *mut u8,
    saved_prev: *mut u8,
    depth_alpha: *mut u8,
    block_mask: *mut u8,
    raw_res: *mut i16,
    zz_vals: *mut u16,
    low_bytes: *mut u8,
    high_mask: *mut u8,
    pal_pkt: *mut u8,
    mask_pkt: *mut u8,
    low_pkt: *mut u8,
    high_pkt: *mut u8,
    pkt_buf: *mut u8,
    rgb_buf: *mut u8,
    kf_entries: *mut KeyframeSeekEntry,
}

fn alloc_cli_arena(out: &mut CliArena) -> bool {
    let total_bytes: usize = (MAX_CLI_PX * 4)
        + MAX_CLI_MASK
        + (MAX_CLI_PX * 2)
        + (MAX_CLI_PX * 2)
        + MAX_CLI_PX
        + MAX_CLI_HIGH
        + 1537
        + (MAX_CLI_MASK + 256)
        + (MAX_CLI_PX + 32768)
        + (MAX_CLI_HIGH + 8192)
        + MAX_CLI_PKT_BUF
        + MAX_CLI_RGB
        + (MAX_CLI_KEYFRAMES * 16)
        + 256;

    unsafe {
        let base: *mut u8 = malloc(total_bytes);
        if base == (0 as *mut u8) {
            return false;
        }
        let mut off: usize = 0;

        out.base = base;
        out.curr_luma = base.add(off);
        off += MAX_CLI_PX;
        out.prev_recon = base.add(off);
        off += MAX_CLI_PX;
        out.saved_prev = base.add(off);
        off += MAX_CLI_PX;
        out.depth_alpha = base.add(off);
        off += MAX_CLI_PX;
        out.block_mask = base.add(off);
        off += MAX_CLI_MASK;

        off = (off + 7) & !7;
        out.raw_res = base.add(off) as *mut i16;
        off += MAX_CLI_PX * 2;
        out.zz_vals = base.add(off) as *mut u16;
        off += MAX_CLI_PX * 2;

        out.low_bytes = base.add(off);
        off += MAX_CLI_PX;
        out.high_mask = base.add(off);
        off += MAX_CLI_HIGH;
        out.pal_pkt = base.add(off);
        off += 1537;
        out.mask_pkt = base.add(off);
        off += MAX_CLI_MASK + 256;
        out.low_pkt = base.add(off);
        off += MAX_CLI_PX + 32768;
        out.high_pkt = base.add(off);
        off += MAX_CLI_HIGH + 8192;
        out.pkt_buf = base.add(off);
        off += MAX_CLI_PKT_BUF;
        out.rgb_buf = base.add(off);
        off += MAX_CLI_RGB;

        off = (off + 7) & !7;
        out.kf_entries = base.add(off) as *mut KeyframeSeekEntry;
    }
    return true;
}

fn free_cli_arena(arena: &mut CliArena) {
    unsafe {
        if arena.base != (0 as *mut u8) {
            free(arena.base);
            arena.base = 0 as *mut u8;
        }
    }
}

fn run_encode_cli(
    in_path: *const u8,
    out_path: *const u8,
    width: usize,
    height: usize,
    fps_num: u32,
    gop_len: u32,
    target_bytes: u64,
) -> i32 {
    if width == 0 || height == 0 || width > MAX_CLI_W || height > MAX_CLI_H || fps_num == 0 {
        return 2;
    }
    let px_count: usize = width * height;
    let rgb_len: usize = px_count * 3;
    let blocks_x: usize = (width + 7) >> 3;
    let blocks_y: usize = (height + 7) >> 3;
    let mask_bytes: usize = ((blocks_x * blocks_y) + 7) >> 3;
    let high_bytes: usize = (px_count + 7) >> 3;

    let mut in_fd: PosixFdCtx = PosixFdCtx { fd: -1, last_errno: 0 };
    let mut in_file_size: u64 = 0;
    if !open_posix_bvid_read_fd(in_path, &mut in_fd, &mut in_file_size) {
        return 10;
    }
    let total_frames: u64 = in_file_size / (rgb_len as u64);
    if total_frames == 0 || (in_file_size % (rgb_len as u64)) != 0 {
        let _ = close_posix_bvid_fd(&mut in_fd);
        return 11;
    }

    let safe_gop: u32 = if gop_len == 0 { 30 } else { gop_len };
    let est_keyframes: u64 = ((total_frames + (safe_gop as u64) - 1) / (safe_gop as u64)) + 1;
    if est_keyframes > (MAX_CLI_KEYFRAMES as u64) {
        let _ = close_posix_bvid_fd(&mut in_fd);
        return 12;
    }

    let mut out_fd: PosixFdCtx = PosixFdCtx { fd: -1, last_errno: 0 };
    if !open_posix_bvid_write_fd(out_path, &mut out_fd) {
        let _ = close_posix_bvid_fd(&mut in_fd);
        return 13;
    }

    let mut arena: CliArena = CliArena {
        base: 0 as *mut u8,
        curr_luma: 0 as *mut u8,
        prev_recon: 0 as *mut u8,
        saved_prev: 0 as *mut u8,
        depth_alpha: 0 as *mut u8,
        block_mask: 0 as *mut u8,
        raw_res: 0 as *mut i16,
        zz_vals: 0 as *mut u16,
        low_bytes: 0 as *mut u8,
        high_mask: 0 as *mut u8,
        pal_pkt: 0 as *mut u8,
        mask_pkt: 0 as *mut u8,
        low_pkt: 0 as *mut u8,
        high_pkt: 0 as *mut u8,
        pkt_buf: 0 as *mut u8,
        rgb_buf: 0 as *mut u8,
        kf_entries: 0 as *mut KeyframeSeekEntry,
    };
    if !alloc_cli_arena(&mut arena) {
        let _ = close_posix_bvid_fd(&mut out_fd);
        let _ = close_posix_bvid_fd(&mut in_fd);
        return 14;
    }

    let footer_reserve: u64 = (est_keyframes * (BIDX_ENTRY_SIZE as u64)) + (BIDX_TRAILER_SIZE as u64);
    let packet_budget: u64 = if target_bytes > footer_reserve {
        target_bytes - footer_reserve
    } else {
        target_bytes
    };

    let mut exit_code: i32 = 0;
    unsafe {
        let mut scratch: FrameScratch = FrameScratch {
            curr_luma: core::slice::from_raw_parts_mut(arena.curr_luma, px_count),
            prev_recon: core::slice::from_raw_parts_mut(arena.prev_recon, px_count),
            saved_prev: core::slice::from_raw_parts_mut(arena.saved_prev, px_count),
            depth_alpha: core::slice::from_raw_parts_mut(arena.depth_alpha, px_count),
            block_bitmask: core::slice::from_raw_parts_mut(arena.block_mask, mask_bytes),
            raw_residuals: core::slice::from_raw_parts_mut(arena.raw_res, px_count),
            zz_vals: core::slice::from_raw_parts_mut(arena.zz_vals, px_count),
            low_bytes: core::slice::from_raw_parts_mut(arena.low_bytes, px_count),
            high_bitmask: core::slice::from_raw_parts_mut(arena.high_mask, high_bytes),
            pal_packet: core::slice::from_raw_parts_mut(arena.pal_pkt, 1537),
            mask_packed: core::slice::from_raw_parts_mut(arena.mask_pkt, mask_bytes + 256),
            low_packed: core::slice::from_raw_parts_mut(arena.low_pkt, px_count + 32768),
            high_packed: core::slice::from_raw_parts_mut(arena.high_pkt, high_bytes + 8192),
        };
        let pkt_slice: &mut [u8] =
            core::slice::from_raw_parts_mut(arena.pkt_buf, MAX_CLI_PKT_BUF);
        let rgb_slice: &mut [u8] = core::slice::from_raw_parts_mut(arena.rgb_buf, rgb_len);
        let kf_slice: &mut [KeyframeSeekEntry] =
            core::slice::from_raw_parts_mut(arena.kf_entries, MAX_CLI_KEYFRAMES);

        let hdr: BvidFileHeader = BvidFileHeader {
            magic: BVID_MAGIC,
            version: BVID_VERSION,
            flags: 0,
            width: width as u32,
            height: height as u32,
            fps_num: fps_num,
            fps_den: 1,
        };
        let raw_out: *mut u8 = (&mut out_fd as *mut PosixFdCtx) as *mut u8;
        let mut writer: BvidStreamWriter = BvidStreamWriter {
            ctx: raw_out,
            write_fn: posix_fd_write_cb,
            packet_buf: pkt_slice,
            bytes_flushed: 0,
            frames_flushed: 0,
        };
        if !open_bvid_writer(raw_out, posix_fd_write_cb, &hdr, pkt_slice, &mut writer) {
            exit_code = 15;
        } else {
// NOTE: the pasted source ends here, partway through this function.
// The remainder of run_encode_cli and the rest of the CLI were not included.
