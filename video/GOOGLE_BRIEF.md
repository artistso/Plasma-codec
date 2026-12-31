# Brief: help checking a Blood (blood-lang) codebase against the current toolchain

I'm building a .bvid video codec CLI in **Blood**, a pre-alpha language (upstream: github.com/anomalyco/blood, latest release v0.0.28). I can't install the toolchain in my environment: blood-lang.org doesn't respond to TLS, and the release binaries aren't downloadable. I need help to check the code against the real language.

**What I'm asking:**
1. Is there a working Blood install path I can use without blood-lang.org (a package manager, Nix flake, Docker image, or prebuilt binary URL)?
2. Does Blood 0.0.28 support any of the following? If not, what's the idiomatic replacement?
   - Lifetime parameters on structs and functions (`struct Foo<'a>`). The upstream guide says "no lifetime syntax."
   - Raw pointers (`*mut u8`) and `unsafe` blocks outside FFI.
   - Named-parameter function types as type aliases (`type F = fn(ctx: *mut u8, data: &[u8]) -> i64;`).
   - `core::slice::from_raw_parts_mut`, or any equivalent for building a slice from a pointer.
   - `fn main(argc: i32, argv: *const *const u8) -> i32`, or the standard way to read command-line arguments.
   - Fixed-size array fields in structs (`[u8; 256]`) and taking `&mut arr[0]` for a pointer.
3. For a byte-stream codec with file I/O callbacks (write/read/seek on a file descriptor), what's the recommended pattern in Blood: a trait/interface, an effect (`needs`), or a plain function that takes a buffer? Please point to an example in the upstream repo if one exists.

**What I have:**
- About 10 Blood modules (CLI, mux/demux, rate control, pipeline, seek index, scrub reader, self-tests). Some are in `video/` in the repo `artistso/Plasma-codec`, branch `arena/82ab4d3e-plasma-codec`.
- The modules were written in a C-like dialect and use the constructs listed in question 2, so I expect they need porting, not just fixes.

**What I need back:** a list of which constructs are valid in 0.0.28, the replacement for each invalid one, and the install method (if one exists). A short example of the callback/I/O pattern would help most.
