# bvid_cli.blood review notes

Status: source saved verbatim (indentation restored). Not compiled or run: the Blood
toolchain and the sibling modules (`bvid_posix_fd`, `bvid_stream_io`, `bvid_seek_index`,
`bvid_scrub`, `bvid_rate_control`, `bvid_pipeline`) are not in this repo.

## Bugs / risks found by reading

1. **Silent u64 -> u32 truncation in `scrub`.** `target_frame` is parsed as u64 and then
   cast with `as u32`. `scrub x.bvid 4294967296 out.rgb24` wraps to frame 0 and succeeds.
   Fix: reject values above `u32::MAX` (return 2).
2. **Same truncation in `encode`.** `fps` and `gop` are cast `as u32` without range checks.
   Fix: reject values above `u32::MAX`. `frame_idx as u32` also wraps for more than 4G frames,
   which the 16384-keyframe cap doesn't prevent.
3. **Budget underflow when `target_bytes <= footer_reserve`.** The code falls back to
   `packet_budget = target_bytes`, so the packet budget ignores the BIDX footer reserve. The
   footer could then overflow the target. Fix: return an error code when the target is too small.
4. **Partial output left on failure.** `encode` creates `<out.bvid>` before it knows the
   encode will succeed, and does not remove it on error 16–19. Scrub's output is also left
   half-written on a write error (36). Consider unlink-on-failure.
5. **Docs/code mismatch.** The exit-code summary mentions a "50 MB cap" for encode. No such
   check exists in this file, so it must live in the rate controller or the pipeline. Confirm.
   Also, the summary says "unsupported resolution" returns 1, but the code returns 2.
6. **Unexplained magic numbers.** `8` passed to `write_next_bvid_frame` (block size?),
   `6, 10` to `init_gop_controller`, `1537` palette packet size, `+ 32768` and `+ 8192` slack,
   and `* 16` for `KeyframeSeekEntry` size. The last one is only correct if that struct is
   exactly 16 bytes. Add a `static_assert`-style check or a named constant.
7. **Memory use.** The arena is about 20 MB per process (both modes allocate the full worst
   case regardless of the actual resolution). That's fine for the spec, but scrub only needs
   the decode buffers and not the encoder's `low_pkt`/`high_pkt`. Fine for now.

## Things that look right

- Argument counts: encode needs argc == 9 and scrub needs argc == 5, which matches the 7 and
  3 positional args.
- The arena offsets and the `total_bytes` sum match, with 256 bytes of alignment slack.
- Error codes are unique per failure site within each subcommand (10–19 and 30–36).
- `read_exact_frame` distinguishes clean EOF from truncation, and encode rejects files
  whose size is not a whole number of frames.

## Open questions for you

- Is the Blood toolchain available somewhere, or should I write a test harness?
- Do you have the sibling `.blood` modules? Without them, nothing can be type-checked.
- Should I apply fixes 1–4 now? They're small, but I'd want the sibling module signatures first.
