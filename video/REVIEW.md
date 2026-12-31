# video_compress.blood review notes

Status: source saved as given. Not compiled (no Blood toolchain in the sandbox).
The PackBits encoder/decoder was checked by porting it to Python: 3000 random round-trips
passed with 0 failures. Expansion is about 0.8% on incompressible data (100000 random bytes
-> 100782), and output must be sized at least `n + ceil(n/128)`.

## Correctness problems

1. **Lossless mode is not bit-exact.** `encode_plane` keeps only `zz & 0xFF`. Any residual
   with |diff| > 127 wraps, so hard edges decode wrong even with `quant_step = 0`. The 9-bit
   overflow mask the note describes is not in the code. Simplest fix: store zigzag values as
   u16 (or split into a low byte plus a bitmask), so no range is lost.
2. **No frame loop, no file I/O, no packet lengths.** Nothing writes `StreamHeader`, and
   nothing stores packet sizes, so the decoder cannot find the boundaries between planes or
   frames.
3. **Keyframe path ignores the caller's buffer.** `encode_plane` writes `recon_frame[idx]`
   while reading `recon_frame[idx - 1]`, which is fine. But P-frames need `prev_frame` to be the
   previous reconstruction. The caller must pass the recon buffer, and it must not alias
   `curr_frame`. The signature doesn't enforce this.
4. **No checks on `width`.** `idx % width` panics or traps if `width == 0`.
5. **Clamping hides drift in lossless mode.** The clamp is harmless for exact residuals, but
   with `quant_step > 0` the encoder and decoder must clamp identically. They do, but nothing
   tests it.
6. **`quantize` rounds toward zero after adding `q/2`.** The error bound is about `q/2`, not
   `q`. That's acceptable, but document it.

## Will it reach 10:1 on 500 MB -> 50 MB?

Not with this design, on typical footage.

- Lossless: the premise is right. H.264/HEVC/AV1 sources won't compress losslessly by 10:1,
  and this scheme (left/temporal prediction + PackBits) only collapses runs of 3+ identical
  bytes. Noisy camera footage gives near 0% savings.
- Near-lossless with `quant_step` up to 6: this helps, but PackBits still only sees short
  zero runs, so noisy footage stays large. The advice to "swap PackBits for rANS" is the right
  direction, but rANS alone won't make up a 10:1 gap.
- A realistic 10:1 path on camera footage is lossy transform coding (8x8 DCT or integer
  transform, quantization, then an entropy coder), which is a different codec from this one.
  Flat animation and screen recordings may reach the target with the current approach.

## Information needed before building further

- Source format: raw RGB24/YUV420p, image sequence, or MP4/MOV?
- Resolution and frame rate.
- Whether bit-exact output is a hard requirement, or whether visually near-lossless is acceptable.
- Whether a 50 MB result is required, or a target ratio is acceptable.
