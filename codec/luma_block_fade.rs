module luma_block_fade;



struct Rgb8 {

    r: u8,

    g: u8,

    b: u8,

}



struct DualGradientPalette {

    near_lut: [Rgb8; 256],

    far_lut: [Rgb8; 256],

}



struct PaletteFadeState {

    from_pal: DualGradientPalette,

    target_pal: DualGradientPalette,

    step: u16,

    duration: u16, // e.g. 8..16 frames; 0 = instant snap on hard cut

}



fn abs_diff_u8(a: u8, b: u8) -> u8 {

    if a >= b {

        return a - b;

    }

    return b - a;

}



fn blend_u8(a: u8, b: u8, step: u32, duration: u32) -> u8 {

    let av: u32 = a as u32;

    let bv: u32 = b as u32;

    return ((av * (duration - step) + bv * step + (duration >> 1)) / duration) as u8;

}



/// Call when packet tag == 0x50 ('P').

/// Set `fade_frames = 0` on hard scene cuts so shots do not smear together,

/// or `8..16` on gradual lighting shifts.

fn trigger_palette_update(

    state: &mut PaletteFadeState,

    next_pal: &DualGradientPalette,

    fade_frames: u16,

) {

    state.from_pal = state.target_pal;

    state.target_pal = *next_pal;

    state.duration = fade_frames;

    state.step = if fade_frames == 0 { 0 } else { 1 };

}



/// Produces the active frame's interpolated `DualGradientPalette` identically

/// on encoder and decoder using zero extra stream bytes per fade frame.

fn advance_palette_fade(state: &mut PaletteFadeState, out_pal: &mut DualGradientPalette) {

    if state.duration == 0 || state.step >= state.duration {

        *out_pal = state.target_pal;

        state.duration = 0;

        state.step = 0;

        return;

    }



    let s: u32 = state.step as u32;

    let d: u32 = state.duration as u32;

    let mut i: usize = 0;

    while i < 256 {

        let nf: Rgb8 = state.from_pal.near_lut[i];

        let nt: Rgb8 = state.target_pal.near_lut[i];

        out_pal.near_lut[i] = Rgb8 {

            r: blend_u8(nf.r, nt.r, s, d),

            g: blend_u8(nf.g, nt.g, s, d),

            b: blend_u8(nf.b, nt.b, s, d),

        };



        let ff: Rgb8 = state.from_pal.far_lut[i];

        let ft: Rgb8 = state.target_pal.far_lut[i];

        out_pal.far_lut[i] = Rgb8 {

            r: blend_u8(ff.r, ft.r, s, d),

            g: blend_u8(ff.g, ft.g, s, d),

            b: blend_u8(ff.b, ft.b, s, d),

        };

        i += 1;

    }

    state.step += 1;

}



/// Scans `curr_luma` in 8x8 blocks against `prev_recon`.

/// Blocks where every pixel delta <= `skip_deadzone` (0 = bit-exact) emit a 0 bit

/// in `block_bitmask` and copy directly from `prev_recon`.

/// Changed blocks emit a 1 bit and append signed residuals (`curr - prev`) into

/// `out_residuals` for ZigZag + 9-bit split + PackBits.

/// Returns number of signed residuals written.

fn pack_changed_blocks_8x8(

    curr_luma: &[u8],

    prev_recon: &mut [u8],

    width: usize,

    height: usize,

    skip_deadzone: u8,

    block_bitmask: &mut [u8],

    out_residuals: &mut [i16],

) -> usize {

    let blocks_x: usize = (width + 7) >> 3;

    let blocks_y: usize = (height + 7) >> 3;

    let total_blocks: usize = blocks_x * blocks_y;

    let mask_bytes: usize = (total_blocks + 7) >> 3;



    let mut m: usize = 0;

    while m < mask_bytes {

        block_bitmask[m] = 0;

        m += 1;

    }



    let mut out_len: usize = 0;

    let mut by: usize = 0;

    while by < blocks_y {

        let mut bx: usize = 0;

        while bx < blocks_x {

            let block_id: usize = by * blocks_x + bx;

            let x0: usize = bx << 3;

            let y0: usize = by << 3;

            let x_end: usize = if x0 + 8 < width { x0 + 8 } else { width };

            let y_end: usize = if y0 + 8 < height { y0 + 8 } else { height };



            let mut max_delta: u8 = 0;

            let mut y: usize = y0;

            while y < y_end {

                let mut x: usize = x0;

                while x < x_end {

                    let idx: usize = y * width + x;

                    let d: u8 = abs_diff_u8(curr_luma[idx], prev_recon[idx]);

                    if d > max_delta {

                        max_delta = d;

                    }

                    x += 1;

                }

                y += 1;

            }



            if max_delta > skip_deadzone {

                let byte_idx: usize = block_id >> 3;

                let bit_idx: u8 = (block_id & 7) as u8;

                block_bitmask[byte_idx] = block_bitmask[byte_idx] | (1 << bit_idx);



                y = y0;

                while y < y_end {

                    let mut x: usize = x0;

                    while x < x_end {

                        let idx: usize = y * width + x;

                        out_residuals[out_len] =

                            (curr_luma[idx] as i16) - (prev_recon[idx] as i16);

                        prev_recon[idx] = curr_luma[idx];

                        out_len += 1;

                        x += 1;

                    }

                    y += 1;

                }

            }



            bx += 1;

        }

        by += 1;

    }



    return out_len;

}



/// Decoder mirror of `pack_changed_blocks_8x8`: copies skipped blocks from

/// `prev_recon` in place and adds unpacked signed residuals into active blocks.

fn unpack_changed_blocks_8x8(

    prev_recon: &mut [u8],

    width: usize,

    height: usize,

    block_bitmask: &[u8],

    in_residuals: &[i16],

) {

    let blocks_x: usize = (width + 7) >> 3;

    let blocks_y: usize = (height + 7) >> 3;

    let mut in_pos: usize = 0;

    let mut by: usize = 0;



    while by < blocks_y {

        let mut bx: usize = 0;

        while bx < blocks_x {

            let block_id: usize = by * blocks_x + bx;

            let is_active: u8 = (block_bitmask[block_id >> 3] >> ((block_id & 7) as u8)) & 1;



            if is_active != 0 {

                let x0: usize = bx << 3;

                let y0: usize = by << 3;

                let x_end: usize = if x0 + 8 < width { x0 + 8 } else { width };

                let y_end: usize = if y0 + 8 < height { y0 + 8 } else { height };



                let mut y: usize = y0;

                while y < y_end {

                    let mut x: usize = x0;

                    while x < x_end {

                        let idx: usize = y * width + x;

                        let px: i32 = (prev_recon[idx] as i32) + (in_residuals[in_pos] as i32);

                        prev_recon[idx] = if px < 0 {

                            0

                        } else if px > 255 {

                            255

                        } else {

                            px as u8

                        };

                        in_pos += 1;

                        x += 1;

                    }

                    y += 1;

                }

            }



            bx += 1;

        }

        by += 1;

    }

}
