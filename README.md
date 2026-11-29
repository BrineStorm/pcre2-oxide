# pcre2-oxide

A port of the PCRE2 regular expression library to pure Rust.

The port follows PCRE2 10.49. It compiles a pattern into the same code as the original,
gives the same matches and reports the same error numbers and offsets. It builds with Cargo
alone, without a C compiler, so cross-compilation and static builds need nothing more.

```sh
cargo add pcre2-oxide
```

## Example

```rust
//! Finds dates in a text, reads their groups by name and rewrites them.

use pcre2_oxide::Regex;

fn main() -> Result<(), pcre2_oxide::Error> {
    let date = Regex::new(r"(?<year>\d{4})-(?<month>\d\d)-(?<day>\d\d)")?;
    let text = b"Released on 2026-11-24, patched on 2026-12-01.";

    for found in date.captures_iter(text) {
        let found = found?;
        let year = found.name("year").unwrap().as_bytes();
        println!("year {}", String::from_utf8_lossy(year));
    }

    let rewritten = date.replace_all(text, b"${day}.${month}.${year}")?;
    println!("{}", String::from_utf8_lossy(&rewritten));
    Ok(())
}
```

## Scope

- `Regex` and `RegexBuilder` for subjects of bytes, with iterators and replacement.
- Most of the API of `pcre2.h` in safe Rust in the module `raw`, for code units of 8, 16
  and 32 bits. Compilation, `pcre2_match`, `pcre2_dfa_match`, UTF and Unicode properties,
  substitution, callouts, serialization and pattern conversion are all there.
- `pcre2-oxide-compat` with the interface of the `pcre2` crate 0.2.11, so that code written
  for it builds unchanged. A `[patch.crates-io]` entry with `crates/pcre2-patch` builds
  ripgrep with PCRE2 and without C.
- The C interface in `pcre2-oxide-sys`, which `pcre2-oxide-sys-cdylib` builds as a library
  that replaces `libpcre2-8`, `libpcre2-16`, `libpcre2-32` and `libpcre2-posix`.
- `pcre2grep` and the test program `pcre2test`.

The port has no JIT. Every crate but the C interface forbids `unsafe` code, and no crate has
dependencies outside the standard library.

## How the port is checked

- The test files of the original 10.49 pass byte for byte through `pcre2test` in all three
  widths, as `RunTest` and `RunGrepTest` run them without JIT. `tests/PASSING.txt` records
  every passing test.
- The compiled code of over 4000 patterns from the tests is the same as the code of the
  library of the original.
- A fuzzer compares random patterns and subjects with the libraries of the original in all
  three widths, through both matchers, substitution, conversion and the POSIX functions.
- The C interface passes its tests under Miri with both borrow models and gives the results
  of the original through `ctypes`.

[STATUS.md](STATUS.md) lists the deliberate differences from the original.

## Platforms

CI tests the library on 64-bit Linux and Windows, on 32-bit x86 Linux
(`i686-unknown-linux-musl`) and on WebAssembly (`wasm32-wasip1` under Node). The test files of
PCRE2 10.49 pass on each of them for code units of 8, 16 and 32 bits. The test of a French
locale runs on 64-bit targets alone. The crate also builds for `wasm32-unknown-unknown`, which
shares that code and has no test run of its own.

Limits and memory sizes follow the 64-bit build of PCRE2 on every target, so a heap limit
stops a search at the same point everywhere. Serialized patterns use the 64-bit little-endian
format. The C interface and `pcre2grep` build for 64-bit little-endian targets alone.
Big-endian targets are untested.

## Speed

Through the C interface the port takes 0.91 of the time of the original built without JIT,
as a geometric mean over the cases of [PERFORMANCE.md](PERFORMANCE.md). The engine relies on
inlining across crates, so a program that needs the speed sets `lto = true` and
`codegen-units = 1` in its release profile.

## Authors

The port is written by [BrineStorm](https://github.com/BrineStorm). PCRE2 itself is the work
of Philip Hazel, its maintainers and its contributors, whom [AUTHORS.md](AUTHORS.md) lists.

## Licence

BSD-3-Clause WITH PCRE2-exception, the same as the original. See [LICENCE.md](LICENCE.md)
and [AUTHORS.md](AUTHORS.md). A program that ships as a binary includes the notice of
`LICENCE.md` in its documentation. The exemption at the end of `LICENCE.md` frees software
that only contains such a binary package. The tables of Unicode are under the licence of
Unicode in `crates/pcre2/LICENCE-UNICODE.md`. `pcre2grep` also has the licences of zlib and
bzip2 for its decoders.

Building the port and running its tests is in [CONTRIBUTING.md](CONTRIBUTING.md), and how its
modules map onto the files of the original is in [ARCHITECTURE.md](ARCHITECTURE.md).
