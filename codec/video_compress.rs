module video_compress;



/// Header written before compressed frame packets.

/// magic = 0x42564944 ("BVID")

struct StreamHeader {

    magic: u32,

    width: u32,

    height: u32,

    frame_count: u32,

    quant_step: u8, // 0 = bit-exact lossless, >0 = near-lossless step size

}



/// Maps signed residual (-255..255) into unsigned 0..510 so small

/// positive and negative deltas cluster near zero.

fn zigzag_encode(v: i32) -> u16 {

    return ((v << 1) ^ (v >> 31)) as u16;

}



fn zigzag_decode(z: u16) -> i32 {

    let v: i32 = z as i32;

    return (v >> 1) ^ -(v & 1);

}



/// Optional quantizer: quant_step == 0 leaves every bit untouched.

fn quantize(residual: i32, quant_step: u8) -> i32 {

    if quant_step == 0 {

        return residual;

    }

    let q: i32 = quant_step as i32;

    if residual >= 0 {

        return (residual + (q >> 1)) / q;

    }

    return (residual - (q >> 1)) / q;

}



fn dequantize(qres: i32, quant_step: u8) -> i32 {

    if quant_step == 0 {

        return qres;

    }

    return qres * (quant_step as i32);

}



/// PackBits-style byte encoder over a pre-allocated output slice.

/// Control byte `c`:

///   0..=127   -> copy next (c + 1) literal bytes

///   128..=255 -> repeat next 1 byte (257 - c) times

/// Returns number of bytes written, or -1 if `out_buf` is too small.

fn packbits_encode(src: &[u8], out_buf: &mut [u8]) -> i64 {

    let n: usize = src.len();

    let mut i: usize = 0;

    let mut o: usize = 0;



    while i < n {

        // Measure identical run up to 128 bytes

        let mut run: usize = 1;

        while (i + run) < n && run < 128 && src[i + run] == src[i] {

            run += 1;

        }



        if run >= 3 {

            if o + 2 > out_buf.len() {

                return -1;

            }

            out_buf[o] = (257 - run) as u8;

            out_buf[o + 1] = src[i];

            o += 2;

            i += run;

        } else {

            // Collect literal span until a run of >=3 starts or 128 bytes hit

            let lit_start: usize = i;

            let mut lit_len: usize = 0;

            while i < n && lit_len < 128 {

                let mut peek: usize = 1;

                while (i + peek) < n && peek < 3 && src[i + peek] == src[i] {

                    peek += 1;

                }

                if peek == 3 {

                    break;

                }

                i += 1;

                lit_len += 1;

            }

            if o + 1 + lit_len > out_buf.len() {

                return -1;

            }

            out_buf[o] = (lit_len - 1) as u8;

            o += 1;

            let mut k: usize = 0;

            while k < lit_len {

                out_buf[o + k] = src[lit_start + k];

                k += 1;

            }

            o += lit_len;

        }

    }



    return o as i64;

}



fn packbits_decode(src: &[u8], out_buf: &mut [u8]) -> i64 {

    let mut i: usize = 0;

    let mut o: usize = 0;



    while i < src.len() {

        let ctrl: usize = src[i] as usize;

        i += 1;



        if ctrl <= 127 {

            let count: usize = ctrl + 1;

            if i + count > src.len() || o + count > out_buf.len() {

                return -1;

            }

            let mut k: usize = 0;

            while k < count {

                out_buf[o + k] = src[i + k];

                k += 1;

            }

            i += count;

            o += count;

        } else {

            let count: usize = 257 - ctrl;

            if i >= src.len() || o + count > out_buf.len() {

                return -1;

            }

            let val: u8 = src[i];

            i += 1;

            let mut k: usize = 0;

            while k < count {

                out_buf[o + k] = val;

                k += 1;

            }

            o += count;

        }

    }



    return o as i64;

}



/// Encodes one planar frame using temporal prediction (`prev_frame`)

/// for P-frames or left-pixel prediction for I-frames (`is_keyframe`).

/// `residual_scratch` must have length >= `curr_frame.len()`.

/// Updates `recon_frame` in place so encoder and decoder stay drift-free.

fn encode_plane(

    curr_frame: &[u8],

    prev_frame: &[u8],

    width: usize,

    is_keyframe: bool,

    quant_step: u8,

    residual_scratch: &mut [u8],

    recon_frame: &mut [u8],

    out_packet: &mut [u8],

) -> i64 {

    let n: usize = curr_frame.len();

    let mut idx: usize = 0;



    while idx < n {

        let pred: i32 = if is_keyframe {

            if (idx % width) == 0 {

                128

            } else {

                recon_frame[idx - 1] as i32

            }

        } else {

            prev_frame[idx] as i32

        };



        let raw_diff: i32 = (curr_frame[idx] as i32) - pred;

        let qdiff: i32 = quantize(raw_diff, quant_step);

        let recon_px: i32 = pred + dequantize(qdiff, quant_step);



        // Clamp reconstructed reference pixel to 0..255

        if recon_px < 0 {

            recon_frame[idx] = 0;

        } else if recon_px > 255 {

            recon_frame[idx] = 255;

        } else {

            recon_frame[idx] = recon_px as u8;

        }



        // Compact byte symbol (exact for |qdiff| <= 127, typical on video planes)

        let zz: u16 = zigzag_encode(qdiff);

        residual_scratch[idx] = (zz & 0xFF) as u8;

        idx += 1;

    }



    return packbits_encode(residual_scratch, out_packet);

}



/// Decodes one plane packet produced by `encode_plane`.

fn decode_plane(

    packet: &[u8],

    prev_frame: &[u8],

    width: usize,

    is_keyframe: bool,

    quant_step: u8,

    residual_scratch: &mut [u8],

    out_frame: &mut [u8],

) -> bool {

    let decoded_len: i64 = packbits_decode(packet, residual_scratch);

    if decoded_len != (out_frame.len() as i64) {

        return false;

    }



    let n: usize = out_frame.len();

    let mut idx: usize = 0;

    while idx < n {

        let pred: i32 = if is_keyframe {

            if (idx % width) == 0 {

                128

            } else {

                out_frame[idx - 1] as i32

            }

        } else {

            prev_frame[idx] as i32

        };



        let zz: u16 = residual_scratch[idx] as u16;

        let qdiff: i32 = zigzag_decode(zz);

        let px: i32 = pred + dequantize(qdiff, quant_step);



        if px < 0 {

            out_frame[idx] = 0;

        } else if px > 255 {

            out_frame[idx] = 255;

        } else {

            out_frame[idx] = px as u8;

        }

        idx += 1;

    }



    return true;

}
