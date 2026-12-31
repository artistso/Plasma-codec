module bvid_mux;

const BVID_MAGIC: u32 = 0x44495642; // "BVID" in little-endian bytes
const BVID_VERSION: u16 = 1;
const BVID_FILE_HEADER_SIZE: usize = 24;
const BVID_FRAME_HEADER_SIZE: usize = 26;
const BVID_CRC_SIZE: usize = 4;

const FRAME_FLAG_KEYFRAME: u8 = 1;
const FRAME_FLAG_PALETTE_UPDATE: u8 = 2;

struct BvidFileHeader {
    magic: u32,
    version: u16,
    flags: u16,
    width: u32,
    height: u32,
    fps_num: u32,
    fps_den: u32,
}

struct BvidFrameMeta {
    frame_index: u32,
    flags: u8,
    fade_frames: u8,
    skip_deadzone: u8,
    quant_step: u8,
    active_residuals: u32,
}

struct BvidFrameSlices<'a> {
    meta: BvidFrameMeta,
    palette_packet: &'a [u8], // 1 byte ('K') or 1,537 bytes ('P' + LUTs)
    mask_packed: &'a [u8],
    low_packed: &'a [u8],
    high_packed: &'a [u8],
}

fn write_u16_le(buf: &mut [u8], off: usize, v: u16) {
    buf[off] = (v & 0xFF) as u8;
    buf[off + 1] = ((v >> 8) & 0xFF) as u8;
}

fn write_u32_le(buf: &mut [u8], off: usize, v: u32) {
    buf[off] = (v & 0xFF) as u8;
    buf[off + 1] = ((v >> 8) & 0xFF) as u8;
    buf[off + 2] = ((v >> 16) & 0xFF) as u8;
    buf[off + 3] = ((v >> 24) & 0xFF) as u8;
}

fn read_u16_le(buf: &[u8], off: usize) -> u16 {
    return (buf[off] as u16) | ((buf[off + 1] as u16) << 8);
}

fn read_u32_le(buf: &[u8], off: usize) -> u32 {
    return (buf[off] as u32)
        | ((buf[off + 1] as u32) << 8)
        | ((buf[off + 2] as u32) << 16)
        | ((buf[off + 3] as u32) << 24);
}

fn copy_bytes(dst: &mut [u8], dst_off: usize, src: &[u8]) {
    let mut i: usize = 0;
    while i < src.len() {
        dst[dst_off + i] = src[i];
        i += 1;
    }
}

/// Bitwise IEEE 802.3 CRC-32 (zero lookup-table allocation).
fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFFFFFF;
    let mut i: usize = 0;
    while i < data.len() {
        crc = crc ^ (data[i] as u32);
        let mut bit: u8 = 0;
        while bit < 8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0xEDB88320;
            } else {
                crc = crc >> 1;
            }
            bit += 1;
        }
        i += 1;
    }
    return crc ^ 0xFFFFFFFF;
}

/// Writes the 24-byte `.bvid` stream header into `out_buf`.
/// Returns 24 on success, or -1 if `out_buf` is too small.
fn mux_file_header(hdr: &BvidFileHeader, out_buf: &mut [u8]) -> i64 {
    if out_buf.len() < BVID_FILE_HEADER_SIZE {
        return -1;
    }
    write_u32_le(out_buf, 0, BVID_MAGIC);
    write_u16_le(out_buf, 4, hdr.version);
    write_u16_le(out_buf, 6, hdr.flags);
    write_u32_le(out_buf, 8, hdr.width);
    write_u32_le(out_buf, 12, hdr.height);
    write_u32_le(out_buf, 16, hdr.fps_num);
    write_u32_le(out_buf, 20, hdr.fps_den);
    return BVID_FILE_HEADER_SIZE as i64;
}

/// Parses and validates the 24-byte `.bvid` stream header at offset 0.
fn demux_file_header(src: &[u8], out_hdr: &mut BvidFileHeader) -> bool {
    if src.len() < BVID_FILE_HEADER_SIZE {
        return false;
    }
    let magic: u32 = read_u32_le(src, 0);
    let version: u16 = read_u16_le(src, 4);
    if magic != BVID_MAGIC || version != BVID_VERSION {
        return false;
    }
    let width: u32 = read_u32_le(src, 8);
    let height: u32 = read_u32_le(src, 12);
    let fps_den: u32 = read_u32_le(src, 20);
    if width == 0 || height == 0 || fps_den == 0 {
        return false;
    }

    out_hdr.magic = magic;
    out_hdr.version = version;
    out_hdr.flags = read_u16_le(src, 6);
    out_hdr.width = width;
    out_hdr.height = height;
    out_hdr.fps_num = read_u32_le(src, 16);
    out_hdr.fps_den = fps_den;
    return true;
}

/// Packs one encoded frame packet (`palette_packet` + PackBits-compressed
/// `mask_packed`, `low_packed`, and `high_packed`) plus trailing CRC-32.
/// Returns total bytes written, or -1 on invalid palette tag / short buffer.
fn mux_frame_packet(
    meta: &BvidFrameMeta,
    palette_packet: &[u8],
    mask_packed: &[u8],
    low_packed: &[u8],
    high_packed: &[u8],
    out_buf: &mut [u8],
) -> i64 {
    if palette_packet.len() != 1 && palette_packet.len() != 1537 {
        return -1;
    }
    if palette_packet.len() == 1 && palette_packet[0] != 0x4B {
        return -1;
    }
    if palette_packet.len() == 1537 && palette_packet[0] != 0x50 {
        return -1;
    }

    let body_len: usize = BVID_FRAME_HEADER_SIZE
        + palette_packet.len()
        + mask_packed.len()
        + low_packed.len()
        + high_packed.len();
    let total_len: usize = body_len + BVID_CRC_SIZE;
    if total_len > out_buf.len() {
        return -1;
    }

    let mut frame_flags: u8 = meta.flags & !FRAME_FLAG_PALETTE_UPDATE;
    if palette_packet.len() == 1537 {
        frame_flags = frame_flags | FRAME_FLAG_PALETTE_UPDATE;
    }

    write_u32_le(out_buf, 0, meta.frame_index);
    out_buf[4] = frame_flags;
    out_buf[5] = meta.fade_frames;
    out_buf[6] = meta.skip_deadzone;
    out_buf[7] = meta.quant_step;
    write_u32_le(out_buf, 8, meta.active_residuals);
    write_u32_le(out_buf, 12, mask_packed.len() as u32);
    write_u32_le(out_buf, 16, low_packed.len() as u32);
    write_u32_le(out_buf, 20, high_packed.len() as u32);
    write_u16_le(out_buf, 24, 0);

    let mut cursor: usize = BVID_FRAME_HEADER_SIZE;
    copy_bytes(out_buf, cursor, palette_packet);
    cursor += palette_packet.len();
    copy_bytes(out_buf, cursor, mask_packed);
    cursor += mask_packed.len();
    copy_bytes(out_buf, cursor, low_packed);
    cursor += low_packed.len();
    copy_bytes(out_buf, cursor, high_packed);

    let crc: u32 = crc32_ieee(&out_buf[0..body_len]);
    write_u32_le(out_buf, body_len, crc);
    return total_len as i64;
}

/// Demuxes one frame packet starting at `stream[*cursor..]`, verifies its
/// CRC-32 and sub-slice bounds, populates `out`, and advances `*cursor`.
fn demux_next_frame_packet<'a>(
    stream: &'a [u8],
    cursor: &mut usize,
    out: &mut BvidFrameSlices<'a>,
) -> bool {
    let start: usize = *cursor;
    if start + BVID_FRAME_HEADER_SIZE + BVID_CRC_SIZE > stream.len() {
        return false;
    }

    let flags: u8 = stream[start + 4];
    let pal_len: usize = if (flags & FRAME_FLAG_PALETTE_UPDATE) != 0 {
        1537
    } else {
        1
    };
    let mask_len: usize = read_u32_le(stream, start + 12) as usize;
    let low_len: usize = read_u32_le(stream, start + 16) as usize;
    let high_len: usize = read_u32_le(stream, start + 20) as usize;

    let body_len: usize = BVID_FRAME_HEADER_SIZE + pal_len + mask_len + low_len + high_len;
    let total_len: usize = body_len + BVID_CRC_SIZE;
    if start + total_len > stream.len() {
        return false;
    }

    let expected_crc: u32 = read_u32_le(stream, start + body_len);
    let actual_crc: u32 = crc32_ieee(&stream[start..(start + body_len)]);
    if actual_crc != expected_crc {
        return false;
    }

    let pal_start: usize = start + BVID_FRAME_HEADER_SIZE;
    let expected_tag: u8 = if pal_len == 1537 { 0x50 } else { 0x4B };
    if stream[pal_start] != expected_tag {
        return false;
    }

    let mask_start: usize = pal_start + pal_len;
    let low_start: usize = mask_start + mask_len;
    let high_start: usize = low_start + low_len;

    out.meta = BvidFrameMeta {
        frame_index: read_u32_le(stream, start),
        flags: flags,
        fade_frames: stream[start + 5],
        skip_deadzone: stream[start + 6],
        quant_step: stream[start + 7],
        active_residuals: read_u32_le(stream, start + 8),
    };
    out.palette_packet = &stream[pal_start..mask_start];
    out.mask_packed = &stream[mask_start..low_start];
    out.low_packed = &stream[low_start..high_start];
    out.high_packed = &stream[high_start..(high_start + high_len)];

    *cursor = start + total_len;
    return true;
}
