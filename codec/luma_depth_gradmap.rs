module luma_depth_gradmap;



struct Rgb8 {

    r: u8,

    g: u8,

    b: u8,

}



/// Compact per-scene color payload: 2 x 256 RGB entries = 1,536 bytes total.

/// `near_lut` maps luma 0..255 for foreground depth (alpha -> 255).

/// `far_lut` maps luma 0..255 for background depth (alpha -> 0).

struct DualGradientPalette {

    near_lut: [Rgb8; 256],

    far_lut: [Rgb8; 256],

}



/// Converts interleaved RGB24 into a single 8-bit Rec.709 grayscale luma plane.

fn rgb_to_luma_plane(rgb: &[u8], out_luma: &mut [u8]) {

    let px_count: usize = out_luma.len();

    let mut i: usize = 0;

    while i < px_count {

        let base: usize = i * 3;

        let r: u32 = rgb[base] as u32;

        let g: u32 = rgb[base + 1] as u32;

        let b: u32 = rgb[base + 2] as u32;

        // Fixed-point Rec.709: 0.2126 R + 0.7152 G + 0.0722 B (scaled by 1024)

        let y: u32 = (r * 218 + g * 732 + b * 74) >> 10;

        out_luma[i] = if y > 255 { 255 } else { y as u8 };

        i += 1;

    }

}



fn abs_diff_i32(a: i32, b: i32) -> i32 {

    if a >= b {

        return a - b;

    }

    return b - a;

}



/// Builds a 0..255 alpha depth matte strictly from grayscale luma:

/// combines normalized tone value with local Sobel-like gradient energy

/// (sharp high-contrast detail pulls toward foreground = 255).

/// Zero extra stream bytes needed if recomputed identically on decode.

fn build_alpha_depth_from_luma(

    luma: &[u8],

    width: usize,

    height: usize,

    edge_weight: u32, // e.g. 2 or 3

    out_depth_alpha: &mut [u8],

) {

    let mut y: usize = 0;

    while y < height {

        let y_prev: usize = if y > 0 { y - 1 } else { 0 };

        let y_next: usize = if y + 1 < height { y + 1 } else { height - 1 };



        let mut x: usize = 0;

        while x < width {

            let x_prev: usize = if x > 0 { x - 1 } else { 0 };

            let x_next: usize = if x + 1 < width { x + 1 } else { width - 1 };



            let idx: usize = y * width + x;

            let c: u32 = luma[idx] as u32;

            let gx: i32 = abs_diff_i32(

                luma[y * width + x_next] as i32,

                luma[y * width + x_prev] as i32,

            );

            let gy: i32 = abs_diff_i32(

                luma[y_next * width + x] as i32,

                luma[y_prev * width + x] as i32,

            );



            let edge: u32 = (gx + gy) as u32;

            let score: u32 = (c >> 1) + ((edge * edge_weight) >> 1);

            out_depth_alpha[idx] = if score > 255 { 255 } else { score as u8 };

            x += 1;

        }

        y += 1;

    }

}



/// Fits scene-specific `near_lut` and `far_lut` by averaging original RGB

/// pixels inside each (depth_split, luma_bin 0..255) bucket.

fn fit_dual_gradient_palette(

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

        let fallback: u8 = bin as u8;

        if near_n[bin] > 0 {

            out_pal.near_lut[bin] = Rgb8 {

                r: (near_r[bin] / near_n[bin]) as u8,

                g: (near_g[bin] / near_n[bin]) as u8,

                b: (near_b[bin] / near_n[bin]) as u8,

            };

        } else {

            out_pal.near_lut[bin] = Rgb8 { r: fallback, g: fallback, b: fallback };

        }



        if far_n[bin] > 0 {

            out_pal.far_lut[bin] = Rgb8 {

                r: (far_r[bin] / far_n[bin]) as u8,

                g: (far_g[bin] / far_n[bin]) as u8,

                b: (far_b[bin] / far_n[bin]) as u8,

            };

        } else {

            out_pal.far_lut[bin] = Rgb8 { r: fallback, g: fallback, b: fallback };

        }

        bin += 1;

    }

}



fn lerp_u8(a: u8, b: u8, alpha: u8) -> u8 {

    let inv: u32 = 255 - (alpha as u32);

    let t: u32 = alpha as u32;

    return (((a as u32) * inv + (b as u32) * t + 127) / 255) as u8;

}



/// Decoder reconstruction: paints color back on top of the grayscale plane

/// by blending `far_lut[y]` and `near_lut[y]` using `depth_alpha`.

fn reconstruct_rgb_from_gradmap(

    luma: &[u8],

    depth_alpha: &[u8],

    pal: &DualGradientPalette,

    out_rgb: &mut [u8],

) {

    let px_count: usize = luma.len();

    let mut i: usize = 0;

    while i < px_count {

        let y_idx: usize = luma[i] as usize;

        let a: u8 = depth_alpha[i];

        let far_c: Rgb8 = pal.far_lut[y_idx];

        let near_c: Rgb8 = pal.near_lut[y_idx];



        let base: usize = i * 3;

        out_rgb[base] = lerp_u8(far_c.r, near_c.r, a);

        out_rgb[base + 1] = lerp_u8(far_c.g, near_c.g, a);

        out_rgb[base + 2] = lerp_u8(far_c.b, near_c.b, a);

        i += 1;

    }

}
