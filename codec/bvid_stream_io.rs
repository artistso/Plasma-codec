module bvid_stream_io;

/// Callback contract for writing bytes to a file descriptor, socket, or ring buffer.
/// Returns number of bytes written (`> 0`), or `< 0` on I/O error.
type ByteWriteFn = fn(ctx: *mut u8, data: &[u8]) -> i64;

/// Callback contract for reading bytes from a file descriptor, socket, or ring buffer.
/// Returns bytes read (`> 0`), `0` on clean EOF, or `< 0` on I/O error.
type ByteReadFn = fn(ctx: *mut u8, dst: &mut [u8]) -> i64;

struct BvidStreamWriter<'a> {
    ctx: *mut u8,
    write_fn: ByteWriteFn,
    packet_buf: &'a mut [u8], // Sized for worst-case single frame packet
    bytes_flushed: u64,
    frames_flushed: u64,
}

struct BvidStreamReader<'a> {
    ctx: *mut u8,
    read_fn: ByteReadFn,
    packet_buf: &'a mut [u8], // Sized for worst-case single frame packet
    filled: usize,            // Valid bytes currently buffered in `packet_buf[0..filled]`
    eof: bool,
    header: BvidFileHeader,
}

fn write_all(ctx: *mut u8, write_fn: ByteWriteFn, data: &[u8]) -> bool {
    let mut sent: usize = 0;
    while sent < data.len() {
        let n: i64 = write_fn(ctx, &data[sent..data.len()]);
        if n <= 0 {
            return false;
        }
        sent += n as usize;
    }
    return true;
}

fn compact_front(buf: &mut [u8], consumed: usize, filled: usize) -> usize {
    let remain: usize = filled - consumed;
    let mut i: usize = 0;
    while i < remain {
        buf[i] = buf[consumed + i];
        i += 1;
    }
    return remain;
}

/// Ensures `reader.packet_buf` holds at least `needed` bytes (unless EOF hits first).
fn ensure_buffered(reader: &mut BvidStreamReader, needed: usize) -> bool {
    if needed > reader.packet_buf.len() {
        return false;
    }
    while reader.filled < needed {
        if reader.eof {
            return false;
        }
        let got: i64 =
            (reader.read_fn)(reader.ctx, &mut reader.packet_buf[reader.filled..reader.packet_buf.len()]);
        if got < 0 {
            return false;
        }
        if got == 0 {
            reader.eof = true;
            return false;
        }
        reader.filled += got as usize;
    }
    return true;
}

/// Opens a streaming writer and immediately flushes the 24-byte `.bvid` header.
fn open_bvid_writer<'a>(
    ctx: *mut u8,
    write_fn: ByteWriteFn,
    hdr: &BvidFileHeader,
    packet_buf: &'a mut [u8],
    out_writer: &mut BvidStreamWriter<'a>,
) -> bool {
    let hdr_len: i64 = mux_file_header(hdr, packet_buf);
    if hdr_len != (BVID_FILE_HEADER_SIZE as i64) {
        return false;
    }
    if !write_all(ctx, write_fn, &packet_buf[0..BVID_FILE_HEADER_SIZE]) {
        return false;
    }
    out_writer.ctx = ctx;
    out_writer.write_fn = write_fn;
    out_writer.packet_buf = packet_buf;
    out_writer.bytes_flushed = BVID_FILE_HEADER_SIZE as u64;
    out_writer.frames_flushed = 0;
    return true;
}

/// Encodes one RGB24 frame into `writer.packet_buf` and flushes only that packet.
/// Returns bytes flushed (`> 0`), or `-1` on encode error, I/O error, or 50 MB cap.
fn write_next_bvid_frame(
    writer: &mut BvidStreamWriter,
    enc: &mut EncoderState,
    frame_index: u32,
    is_keyframe: bool,
    fade_frames_on_cut: u8,
    orig_rgb: &[u8],
    scratch: &mut FrameScratch,
) -> i64 {
    let pkt_len: i64 = encode_frame_step(
        enc,
        frame_index,
        is_keyframe,
        fade_frames_on_cut,
        orig_rgb,
        scratch,
        writer.packet_buf,
    );
    if pkt_len <= 0 {
        return -1;
    }
    let n: usize = pkt_len as usize;
    if !write_all(writer.ctx, writer.write_fn, &writer.packet_buf[0..n]) {
        return -1;
    }
    writer.bytes_flushed += n as u64;
    writer.frames_flushed += 1;
    return pkt_len;
}

/// Opens a streaming reader and parses the initial 24-byte `.bvid` header.
fn open_bvid_reader<'a>(
    ctx: *mut u8,
    read_fn: ByteReadFn,
    packet_buf: &'a mut [u8],
    out_reader: &mut BvidStreamReader<'a>,
) -> bool {
    out_reader.ctx = ctx;
    out_reader.read_fn = read_fn;
    out_reader.packet_buf = packet_buf;
    out_reader.filled = 0;
    out_reader.eof = false;

    if !ensure_buffered(out_reader, BVID_FILE_HEADER_SIZE) {
        return false;
    }
    if !demux_file_header(
        &out_reader.packet_buf[0..BVID_FILE_HEADER_SIZE],
        &mut out_reader.header,
    ) {
        return false;
    }
    out_reader.filled =
        compact_front(out_reader.packet_buf, BVID_FILE_HEADER_SIZE, out_reader.filled);
    return true;
}

/// Reads exactly one frame packet from the underlying stream, decodes it into
/// `out_rgb` (`width * height * 3`), and compacts leftover bytes to offset 0.
/// Returns `false` on clean EOF, short read, CRC-32 mismatch, or decode failure.
fn read_next_bvid_frame(
    reader: &mut BvidStreamReader,
    dec: &mut DecoderState,
    scratch: &mut FrameScratch,
    out_rgb: &mut [u8],
) -> bool {
    if !ensure_buffered(reader, BVID_FRAME_HEADER_SIZE + BVID_CRC_SIZE) {
        return false;
    }

    let flags: u8 = reader.packet_buf[4];
    let pal_len: usize = if (flags & FRAME_FLAG_PALETTE_UPDATE) != 0 {
        1537
    } else {
        1
    };
    let mask_len: usize = read_u32_le(reader.packet_buf, 12) as usize;
    let low_len: usize = read_u32_le(reader.packet_buf, 16) as usize;
    let high_len: usize = read_u32_le(reader.packet_buf, 20) as usize;
    let total_pkt_len: usize =
        BVID_FRAME_HEADER_SIZE + pal_len + mask_len + low_len + high_len + BVID_CRC_SIZE;

    if !ensure_buffered(reader, total_pkt_len) {
        return false;
    }

    dec.stream_cursor = 0;
    let ok: bool = decode_frame_step(
        dec,
        &reader.packet_buf[0..total_pkt_len],
        scratch,
        out_rgb,
    );
    if !ok {
        return false;
    }

    reader.filled = compact_front(reader.packet_buf, total_pkt_len, reader.filled);
    return true;
}
