module mp4_demux;



struct BoxHeader {

    fourcc: u32,

    header_size: u64,

    total_size: u64,

}



struct SampleEntry {

    offset: u64,

    size: u32,

}



fn fourcc(a: u8, b: u8, c: u8, d: u8) -> u32 {

    return ((a as u32) << 24)

        | ((b as u32) << 16)

        | ((c as u32) << 8)

        | (d as u32);

}



fn read_u32_be(buf: &[u8], off: usize) -> u32 {

    return ((buf[off] as u32) << 24)

        | ((buf[off + 1] as u32) << 16)

        | ((buf[off + 2] as u32) << 8)

        | (buf[off + 3] as u32);

}



fn read_u64_be(buf: &[u8], off: usize) -> u64 {

    let hi: u64 = read_u32_be(buf, off) as u64;

    let lo: u64 = read_u32_be(buf, off + 4) as u64;

    return (hi << 32) | lo;

}



/// Parses one ISO BMFF box header at `off`, supporting 32-bit size,

/// 64-bit `largesize` (size == 1), and EOF-extending boxes (size == 0).

fn parse_box_header(buf: &[u8], off: usize, end: usize, out: &mut BoxHeader) -> bool {

    if off + 8 > end {

        return false;

    }

    let size32: u32 = read_u32_be(buf, off);

    let kind: u32 = read_u32_be(buf, off + 4);



    if size32 == 1 {

        if off + 16 > end {

            return false;

        }

        let size64: u64 = read_u64_be(buf, off + 8);

        if size64 < 16 || (off as u64) + size64 > (end as u64) {

            return false;

        }

        out.fourcc = kind;

        out.header_size = 16;

        out.total_size = size64;

        return true;

    }



    if size32 == 0 {

        out.fourcc = kind;

        out.header_size = 8;

        out.total_size = (end - off) as u64;

        return true;

    }



    if size32 < 8 || (off as u64) + (size32 as u64) > (end as u64) {

        return false;

    }

    out.fourcc = kind;

    out.header_size = 8;

    out.total_size = size32 as u64;

    return true;

}



/// Finds the first direct child box matching `target_fourcc` inside `[start, end)`.

fn find_child_box(

    buf: &[u8],

    start: usize,

    end: usize,

    target_fourcc: u32,

    out_payload_start: &mut usize,

    out_payload_end: &mut usize,

) -> bool {

    let mut cursor: usize = start;

    let mut hdr: BoxHeader = BoxHeader {

        fourcc: 0,

        header_size: 0,

        total_size: 0,

    };



    while cursor < end {

        if !parse_box_header(buf, cursor, end, &mut hdr) {

            return false;

        }

        let payload_start: usize = cursor + (hdr.header_size as usize);

        let box_end: usize = cursor + (hdr.total_size as usize);

        if hdr.fourcc == target_fourcc {

            *out_payload_start = payload_start;

            *out_payload_end = box_end;

            return true;

        }

        cursor = box_end;

    }

    return false;

}



/// Walks `moov -> trak -> mdia -> minf -> stbl` to extract sample byte sizes

/// from `stsz` and chunk offsets from `stco` (1 sample per chunk fast path;

/// pair with `stsc` expansion when multiple samples share a chunk).

fn read_stsz_sizes(stsz_payload: &[u8], out_sizes: &mut [u32]) -> usize {

    if stsz_payload.len() < 12 {

        return 0;

    }

    // Bytes 0..4: version + flags

    let fixed_size: u32 = read_u32_be(stsz_payload, 4);

    let sample_count: usize = read_u32_be(stsz_payload, 8) as usize;

    let limit: usize = if sample_count < out_sizes.len() {

        sample_count

    } else {

        out_sizes.len()

    };



    let mut i: usize = 0;

    while i < limit {

        if fixed_size != 0 {

            out_sizes[i] = fixed_size;

        } else {

            let entry_off: usize = 12 + (i * 4);

            if entry_off + 4 > stsz_payload.len() {

                return i;

            }

            out_sizes[i] = read_u32_be(stsz_payload, entry_off);

        }

        i += 1;

    }

    return limit;

}



fn read_chunk_offsets(stbl_buf: &[u8], out_offsets: &mut [u64]) -> usize {

    let mut p_start: usize = 0;

    let mut p_end: usize = 0;



    if find_child_box(

        stbl_buf,

        0,

        stbl_buf.len(),

        fourcc('s' as u8, 't' as u8, 'c' as u8, 'o' as u8),

        &mut p_start,

        &mut p_end,

    ) {

        if p_start + 8 > p_end {

            return 0;

        }

        let count: usize = read_u32_be(stbl_buf, p_start + 4) as usize;

        let limit: usize = if count < out_offsets.len() { count } else { out_offsets.len() };

        let mut i: usize = 0;

        while i < limit {

            let entry_off: usize = p_start + 8 + (i * 4);

            if entry_off + 4 > p_end {

                return i;

            }

            out_offsets[i] = read_u32_be(stbl_buf, entry_off) as u64;

            i += 1;

        }

        return limit;

    }



    if find_child_box(

        stbl_buf,

        0,

        stbl_buf.len(),

        fourcc('c' as u8, 'o' as u8, '6' as u8, '4' as u8),

        &mut p_start,

        &mut p_end,

    ) {

        if p_start + 8 > p_end {

            return 0;

        }

        let count: usize = read_u32_be(stbl_buf, p_start + 4) as usize;

        let limit: usize = if count < out_offsets.len() { count } else { out_offsets.len() };

        let mut i: usize = 0;

        while i < limit {

            let entry_off: usize = p_start + 8 + (i * 8);

            if entry_off + 8 > p_end {

                return i;

            }

            out_offsets[i] = read_u64_be(stbl_buf, entry_off);

            i += 1;

        }

        return limit;

    }



    return 0;

}
