# Review: rate-control selftest, combined main, scrub selftest (MemStreamCtx)

Status: read only, not saved, not compiled. No Blood toolchain in the sandbox, so no
exit code in this batch has been observed.

## Definite errors in the code as written

1. **Wrong pointer type in `MemStreamCtx` setup.** `buf: &mut backing[0]` produces a
   reference to a single byte, but the field is `*mut u8`. It should be a pointer to the
   first element of the backing array (`backing.as_mut_ptr()` or the equivalent in Blood).
2. **Double mutable borrow of `io_pkt_buf`.** The writer struct stores `packet_buf:
   &mut io_pkt_buf`, and the same buffer is then passed again as `&mut io_pkt_buf` to
   `open_bvid_writer`. Only one live `&mut` is allowed at a time.
3. **Same problem with `read_pkt_buf`.** It is stored in `scrub.inner.packet_buf` and also
   passed to `open_bvid_scrub_reader`, and then `open_bvid_scrub_reader` creates another
   `BvidStreamReader` over it internally.
4. **`mem` is aliased through a raw pointer.** `raw_mem` is taken from `&mut mem`, and then
   `mem.len` is read directly while the callbacks write through `raw_mem`. Reads after the
   callbacks run should go through the same raw pointer, or be re-read after the writes
   finish.
5. **`header: file_hdr` moves the header.** It is used by value in the reader struct after
   having been borrowed earlier. This only compiles if `BvidFileHeader` is `Copy`, which the
   earlier code doesn't declare.

## Logic that needs a real run to confirm

6. **Pressure test (`run_bvid_ratecontrol_selftest`).** The first packet is at least
   26 + 1,537 + 4 = 1,567 bytes. Only about 800 bytes are left for three frames under a
   2,400-byte cap. Whether `saw_pressure_step` and the cap logic pass depends on those
   actual sizes.
7. **Scrub test.** The sequential-read stop check and the two scrub comparisons are
   plausible on paper. They depend on the same encoder-decoder luma match the earlier tests
   assume, and that match hasn't been observed.

## Things that hold up on reading

- The BIDX footer for 2 keyframes is 2 * 12 + 16 = 40 bytes, matching the test.
- The keyframe offsets are recorded before each packet is written, so they point at the
  packet's first byte.
- `open_bvid_scrub_reader` sets `data_end` to the footer start, so the bounded reader never
  parses footer bytes.
- The exit-code ranges (201..242) don't overlap the earlier ranges (1..50 and 101..151).

## Summary

Five of these are compile-level errors that would stop the test build. They are fixable by
hand. The logic-level questions can't be settled until the code runs.
