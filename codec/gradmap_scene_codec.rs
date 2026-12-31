module gradmap_scene_codec;



struct Rgb8 {

    r: u8,

    g: u8,

    b: u8,

}



struct DualGradientPalette {

    near_lut: [Rgb8; 256],

    far_lut: [Rgb8; 256],

}



fn abs_i32(v: i32) -> i32 {

    if v < 0 {

        return -v;

    }

    return v;

}



fn lerp_channel(a: u8, b: u8, num: usize, den: usize) -> u8 {

    let av: usize = a as usize;

    let bv: usize = b as usize;

    return ((av * (den - num) + bv * num + (den >> 1)) / den) as u8;

}



/// Fills unpopulated bins (`counts[i] == 0`) inside a 256-entry RGB LUT by

/// linearly interpolating between the nearest populated neighbors.

/// Clamps leading/trailing empty bins to the first/last populated color.

fn fill_lut_gaps(lut: &mut [Rgb8; 256], counts: &[u64; 256]) {

    let mut first: usize = 256;

    let mut last: usize = 0;

    let mut i: usize = 0;



    while i < 256 {

        if counts[i] > 0 {

            if first == 256 {

                first = i;

            }

            last = i;

        }

        i += 1;

    }



    // No populated bins at all: fall back to neutral grayscale ramp.

    if first == 256 {

        i = 0;

        while i < 256 {

            let g: u8 = i as u8;

            lut[i] = Rgb8 { r: g, g: g, b: g };

            i += 1;

        }

        return;

    }



    // Clamp low end (0..first).

    i = 0;

    while i < first {

        lut[i] = lut[first];

        i += 1;

    }



    // Clamp high end ((last + 1)..256).

    i = last + 1;

    while i < 256 {

        lut[i] = lut[last];

        i += 1;

    }



    // Linearly bridge interior gaps.

    let mut prev: usize = first;

    i = first + 1;

    while i <= last {

        if counts[i] > 0 {

            let span: usize = i - prev;

            if span > 1 {

                let c0: Rgb8 = lut[prev];

                let c1: Rgb8 = lut[i];

                let mut step: usize = 1;

                while step < span {

                    lut[prev + step] = Rgb8 {

                        r: lerp_channel(c0.r, c1.r, step, span),

                        g: lerp_channel(c0.g, c1.g, step, span),

                        b: lerp_channel(c0.b, c1.b, step, span),

                    };

                    step += 1;

                }

            }

            prev = i;

        }

        i += 1;

    }

}



/// Fits both near (foreground) and far (background) 256-stop LUTs from a frame

/// and removes empty-bin gray banding with `fill_lut_gaps`.

fn fit_smooth_dual_palette(

    orig_rgb: &[u8],

    luma: &[u8],

    depth_alpha: &[u8],

    out_pal: &mut DualGradientPalette,

) {

    let mut near_r: [u64; 256] = [0; 256];

    let mut near_g: [u64; 256] = [0; 256];

    let mut near_b: [u64; 256] = [0; 256];

    let mut near_n: [u64; 256] = [0; 256];



    let mut far_r: [u64; 256] = [0; 256];

    let mut far_g: [u64; 256] = [0; 256];

    let mut far_b: [u64; 256] = [0; 256];

    let mut far_n: [u64; 256] = [0; 256];



    let px_count: usize = luma.len();

    let mut i: usize = 0;

    while i < px_count {

        let bin: usize = luma[i] as usize;

        let base: usize = i * 3;

        let r: u64 = orig_rgb[base] as u64;

        let g: u64 = orig_rgb[base + 1] as u64;

        let b: u64 = orig_rgb[base + 2] as u64;



        if depth_alpha[i] >= 128 {

            near_r[bin] += r;

            near_g[bin] += g;

            near_b[bin] += b;

            near_n[bin] += 1;

        } else {

            far_r[bin] += r;

            far_g[bin] += g;

            far_b[bin] += b;

            far_n[bin] += 1;

        }

        i += 1;

    }



    let mut bin: usize = 0;

    while bin < 256 {

        if near_n[bin] > 0 {

            out_pal.near_lut[bin] = Rgb8 {

                r: (near_r[bin] / near_n[bin]) as u8,

                g: (near_g[bin] / near_n[bin]) as u8,

                b: (near_b[bin] / near_n[bin]) as u8,

            };

        }

        if far_n[bin] > 0 {

            out_pal.far_lut[bin] = Rgb8 {

                r: (far_r[bin] / far_n[bin]) as u8,

                g: (far_g[bin] / far_n[bin]) as u8,

                b: (far_b[bin] / far_n[bin]) as u8,

            };

        }

        bin += 1;

    }



    fill_lut_gaps(&mut out_pal.near_lut, &near_n);

    fill_lut_gaps(&mut out_pal.far_lut, &far_n);

}



/// Computes mean per-channel L1 distance (0..255) across all 512 RGB stops.

fn palette_drift_score(a: &DualGradientPalette, b: &DualGradientPalette) -> u32 {

    let mut total: u64 = 0;

    let mut i: usize = 0;

    while i < 256 {

        total += abs_i32((a.near_lut[i].r as i32) - (b.near_lut[i].r as i32)) as u64;

        total += abs_i32((a.near_lut[i].g as i32) - (b.near_lut[i].g as i32)) as u64;

        total += abs_i32((a.near_lut[i].b as i32) - (b.near_lut[i].b as i32)) as u64;

        total += abs_i32((a.far_lut[i].r as i32) - (b.far_lut[i].r as i32)) as u64;

        total += abs_i32((a.far_lut[i].g as i32) - (b.far_lut[i].g as i32)) as u64;

        total += abs_i32((a.far_lut[i].b as i32) - (b.far_lut[i].b as i32)) as u64;

        i += 1;

    }

    return (total / (512 * 3)) as u32;

}



/// Emits either:

///   - 1 byte  (`0x4B` = 'K') when the active scene LUT still holds, or

///   - 1,537 bytes (`0x50` = 'P' + 256 near RGB + 256 far RGB) on a lighting shift.

/// Returns bytes written, or -1 if `out_buf` is too small.

fn emit_scene_palette_if_needed(

    force_keyframe: bool,

    drift_threshold: u32,

    candidate: &DualGradientPalette,

    active: &mut DualGradientPalette,

    out_buf: &mut [u8],

) -> i64 {

    let drift: u32 = palette_drift_score(active, candidate);

    if !force_keyframe && drift < drift_threshold {

        if out_buf.len() < 1 {

            return -1;

        }

        out_buf[0] = 0x4B; // 'K' = keep active LUT

        return 1;

    }



    if out_buf.len() < 1537 {

        return -1;

    }

    out_buf[0] = 0x50; // 'P' = new DualGradientPalette follows

    let mut o: usize = 1;

    let mut i: usize = 0;

    while i < 256 {

        let c: Rgb8 = candidate.near_lut[i];

        out_buf[o] = c.r;

        out_buf[o + 1] = c.g;

        out_buf[o + 2] = c.b;

        active.near_lut[i] = c;

        o += 3;

        i += 1;

    }

    i = 0;

    while i < 256 {

        let c: Rgb8 = candidate.far_lut[i];

        out_buf[o] = c.r;

        out_buf[o + 1] = c.g;

        out_buf[o + 2] = c.b;

        active.far_lut[i] = c;

        o += 3;

        i += 1;

    }

    return 1537;

}
