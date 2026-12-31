# Blood toolchain check (upstream anomalyco/blood, v0.0.28)

## Install attempts

- `curl -fsSL https://blood-lang.org/install.sh`: TLS handshake fails from the sandbox
  (blood-lang.org is not on the allowed host list).
- GitHub release binaries (`blood-0.0.28-linux-x86_64.tar.gz`): the release CDN
  (`release-assets.githubusercontent.com`) drops the connection, so the binary and its
  SHA256SUMS cannot be downloaded.
- Source tarball via codeload.github.com: works (57 MB). But the bootstrap needs a pinned
  seed compiler (`.github/release/seed.json`, v0.0.27) that is only published as a release
  asset, so it can't be fetched either. The Linux release build also requires Clang 16+ and an
  AlmaLinux 8 sysroot. The sandbox has only gcc 12.

Conclusion: Blood cannot be built or run in this sandbox.

## Syntax checked against upstream docs and std

Mismatches between the modules in this thread and upstream Blood 0.0.28:

1. **Lifetimes.** `docs/guide/ownership.md` says Blood has "no lifetime syntax". Our modules
   use `<'a>` on structs and functions (`BvidStreamWriter<'a>`, `BvidScrubReader<'a>`,
   `open_bvid_writer<'a>`, and others). These will not parse.
2. **Raw pointers and `unsafe`.** No mention of `*mut` or `unsafe` in `docs/guide`. Raw pointers
   may only exist at the FFI boundary. Every module here relies on `*mut u8` and `unsafe`
   blocks, including `MemStreamCtx` and the callback contexts.
3. **Function-pointer types.** `type ByteWriteFn = fn(ctx: *mut u8, data: &[u8]) -> i64;`
   uses named parameters in an `fn(...)` type. Upstream writes function types as `A -> B`
   (see `docs/guide/language.md`), and stored `fn(T) -> R` cannot capture. The callback
   pattern in `bvid_stream_io` and `bvid_scrub` needs redesign.
4. **Entry point.** `fn main(argc: i32, argv: *const *const u8) -> i32` does not match the
   upstream form (`pub fn main() -> u8`, with effects in `needs { ... }` and `fails { ... }`).
   Command-line arguments come from the `std` CLI library, not raw argv.
5. **`core::slice::from_raw_parts_mut`.** Used in `bvid_cli` and the self-tests. It does not
   appear anywhere in the upstream source.
6. **Effects.** Upstream functions declare what they use with `needs`, and failures with
   `fails`. None of the modules here do, and the file I/O calls don't go through `std`.
7. **Fixed-size array literals, `[T; N]` struct fields, and `&mut arr[0]` coercions.** These
   are used throughout the self-tests. Their behavior in 0.0.28 was not checked.

## What this means

The modules in this thread were written against a C-like dialect with lifetimes and raw
pointers. Upstream Blood 0.0.28 is a different language. Porting will mean rewriting the I/O
boundary and the callback design, not fixing a few compile errors.

Upstream notes that the language is pre-alpha and will change without compatibility before 1.0.

## Next step

To check the code for real, one of these is needed:
- Run the install on a machine with network access, then `blood check` on one module, and
  paste the output here. That will confirm or rule out the mismatches above.
- Or provide the seed binary and a Clang 16+ install, and the sandbox can attempt the bootstrap.
