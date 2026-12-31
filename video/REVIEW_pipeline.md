# Review: mp4_demux, plane_bitexact, gradmap_scene_codec, luma_block_fade

Status: read, not saved or compiled. No Blood toolchain in the sandbox.

## Claims that don't hold

1. **"Bit-exact" is only true for luma.** `pack_changed_blocks_8x8` with `skip_deadzone = 0`
   is lossless on the Y plane. The output RGB is rebuilt from luma plus a palette, so the
   colour is not recovered from the source. The text acknowledges this in one place and
   then calls the pipeline lossless elsewhere. Treat it as stylized, not lossless.
2. **The palette discards hue.** `fit_smooth_dual_palette` assigns one colour per luma value
   per scene. A red shirt and green grass with the same luma get the same colour. For general
   footage this will look posterized, not like the original.
3. **"Depth" is not depth.** `build_alpha_depth_from_luma` derives the near/far split from
   luma and gradient energy. It separates bright/high-contrast from dark/flat areas, not
   foreground from background. The name overstates what it does.
4. **The 50 MB outcome isn't demonstrated.** The byte budget only counts palette bytes
   (0.27 MB) and assumes the luma stream lands under 50 MB. Nothing in the thread measures
   that. The pipeline also needs an H.264/HEVC decoder, which is not provided. Without it the
   MP4 can't be turned into frames.
5. **Rhetoric.** The claim that "the lock nobody can break" is cracked is not supported.
   Shannon's bound applies to the source distribution. Dropping chroma and colour detail is a
   different (lossy) tradeoff, not a way around entropy.

## Bugs / gaps

6. **`read_chunk_offsets` ignores `stsc`.** `stco` gives one offset per chunk, not per sample.
   With several samples per chunk (typical for MP4), sample offsets are wrong. The comment
   says "pair with stsc expansion", but that code isn't in the module.
7. **No bounds checks in `read_u32_be` / `read_u64_be`.** They index without checking the
   buffer length. Callers check some offsets, but not all.
8. **`unpack_changed_blocks_8x8` doesn't check `in_pos`.** A short or corrupt residual
   stream reads past the end of `in_residuals`.
9. **`pack_changed_blocks_8x8` needs `out_residuals` sized `width * height`.** Nothing
   enforces it.
10. **Palette state is updated twice.** `emit_scene_palette_if_needed` writes the new palette
    into `active` immediately, and `trigger_palette_update` separately sets the fade `target`.
    The two must always be called together, or the encoder and decoder diverge.
11. **Fade on `duration == 0`** snaps correctly, but the first fade frame uses `step = 1`
    while the snap path uses `step = 0`. Works, but it's easy to get wrong.

## What does hold up

- `split_residual_9bit` / `join_residual_9bit` are correct for zigzag values 0..510.
- The palette packet is 1 + 768 + 768 = 1537 bytes, as stated.
- `palette_drift_score` divides by 1536, which matches the 6 channels summed over 256 entries.
- `parse_box_header` handles size 0, size 1 (64-bit), and bounds checks correctly.

## Questions

- Do you want the luma-only pipeline as a deliberate stylized mode? If you need faithful RGB,
  the chroma and hue need their own stream.
- What's the decoder plan? Writing H.264 in pure Blood is a large project. Is an external
  decoder acceptable, or should the input be raw frames?
