# Review: bvid_mux, bvid_rate_control, bvid_pipeline, bvid_stream_io, bvid_seek_index, bvid_scrub, bvid_selftest

Status: read only, not saved, not compiled. No Blood toolchain in the sandbox, so none
of the exit codes or "bit-exact" results in the self-tests have been observed.

## Verified claims vs. unverified claims

- Unverified: every "passes with exit 0" statement, including the 1,024-sample luma check
  and the 2,400-byte rate-control test. These need a toolchain to confirm.
- Checked by reading, consistent: the CRC-32 framing (standard reflected polynomial
  0xEDB88320), the 1537-byte palette packet (1 + 768 + 768), the BIDX trailer layout, and
  the worst-case PackBits sizes against `MAX_CLI_PKT_BUF` (~2.36 MB worst case vs 2.42 MB).

## Real issues

1. **Encoder and decoder disagree on palette timing.** `emit_scene_palette_if_needed` writes
   the new palette into `active_pal` at once. The decoder crossfades via
   `trigger_palette_update` and `advance_palette_fade` over `fade_frames`. The encoder never
   runs the fade. Luma is unaffected, but any RGB comparison between encoder and decoder
   will diverge during fades. Either the encoder must run the same fade, or the fade must be
   removed.
2. **Budget stop drops a frame silently.** `encode_frame_step` mutates `prev_recon` and the
   rate controller, then returns -1 when `record_muxed_frame` returns false. The packet is
   never written. The caller treats this as a hard error, so the file ends mid-stream with no
   BIDX footer. The CLI should report this as a budget-exceeded condition and still close the
   file cleanly, or the rate controller should be checked before the frame is encoded.
3. **Rate-controller target equals the cap.** `record_muxed_frame` stops when
   `bytes_written >= target`. The last frame that reaches the target is written, then the next
   frame fails. For the CLI, that means every budget-limited encode ends in error 18. The
   documented exit code summary doesn't say this.
4. **Selftest 2 may not reach its stated purpose.** With a 2,400-byte cap, the first frame's
   palette packet is 1,567 bytes. After that the budget is only ~800 bytes for three frames.
   Whether the test passes depends on how the three remaining 16x16 frames compress. This
   needs to be run, not assumed.
5. **Keyframe zeroing.** Both encoder and decoder zero `prev_recon` on keyframes, which is
   consistent. But on a keyframe with `deadzone = 0`, every non-zero pixel is coded as a
   residual against 0, so the residual range is 0..255 and the 9-bit split is used even when
   no edge wraps. This is correct, but it means keyframes are the most expensive frames.
6. **Scrub resets only the fade.** `scrub_to_frame` sets `fade.step` and `fade.duration` to
   0, but leaves `blended_pal` alone. The keyframe's 'P' packet overwrites it, so this is fine
   as long as every keyframe carries a palette packet. The encoder forces one on keyframes
   (`force_keyframe`), so it holds. The coupling should be documented.
7. **Two `main` functions.** `bvid_cli.blood` and `bvid_selftest.blood` each define
   `fn main`. They can't both be linked into one binary, so the test build needs its own entry
   point.

## Open questions

- Is the `fn(ctx: *mut u8, ...)` function-pointer typing and the `<'a>` struct lifetimes
  supported by the Blood version you're targeting? I can't check this without the toolchain.
- Do you want the selftests to run in CI, or only on your machine?
