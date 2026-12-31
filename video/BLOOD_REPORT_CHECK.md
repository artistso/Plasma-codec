# Check of an external Blood report against upstream v0.0.28

The report cites `artistso/bloodtype` at commit 3933fa0 (paths under /home/antigravity),
which I can't access. Its claims were checked against the upstream v0.0.28 source instead.

## Confirmed in v0.0.28
- `tools/install/install.sh` and `install.ps1` exist.
- `std.sys.Fs` has `open`, `read_at`, and `write_at` with the signatures the report gives,
  including `fails { std.sys.IoError }`.
- Example mains use `pub fn main() -> u8 needs { ... }`.
- `std/copy.blood` declares `service std.Unsafe {}`, and `std/ffi/cfn.blood` says raw
  pointer `from_raw` needs `std.Unsafe`, so raw pointers exist only behind that capability.

## Contradicted or not found in v0.0.28 (after correction)
- **Install source:** the 0.0.28 README quick start still uses
  `curl -fsSL https://blood-lang.org/install.sh | sh`. The report says blood-lang.org is not
  the official installer. That may be true of a newer snapshot, but it's not true of v0.0.28.
- **`std.os.args()`:** correction. My first grep searched for `fn args`, which misses the
  qualified name. v0.0.28 defines `pub fn std.os.args() -> Vec<str> needs { std.sys.Env }`
  at `std/os.blood:512`, plus `args_bytes()` and `arg_bytes(i)`. It returns the user's
  arguments, not the program name, which matches the report.
- **`unsafe` in std:** the word appears only in comments and identifiers, not as unsafe
  blocks. This supports the report's claim that unsafe blocks aren't used in ordinary code.
- **`from_raw_parts`:** zero occurrences in std.

## Version issue
The report targets a snapshot (bloodtype at 3933fa0, SKILL.md for v0.0.23) that differs from
the v0.0.28 release. Before porting, pick one version and check every API against it.
