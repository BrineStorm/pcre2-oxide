# pcre2-oxide-sys-cdylib

A dynamic library with the C interface of PCRE2 10.50, built from
[`pcre2-oxide`](https://crates.io/crates/pcre2-oxide), a port of PCRE2 to pure Rust.

`cargo build --release` in the folder of the crate gives `pcre2.dll` on Windows,
`libpcre2.so` on Linux and `libpcre2.dylib` on macOS. The one library has the functions of
`libpcre2-8`, `libpcre2-16`, `libpcre2-32` and `libpcre2-posix`, so the source of a C program
written for the original builds with it unchanged. The port has no JIT, and its JIT
functions behave as in a build of PCRE2 without JIT. The library
builds for 32-bit and for big-endian targets too. Its sizes and serialized patterns follow the
64-bit build of the original on each of them.

Matching is fastest with link-time optimization and one unit of code generation, which a build
of the downloaded crate gets with
`CARGO_PROFILE_RELEASE_LTO=true CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 cargo build --release`.

On Linux the script `maint/shared_libraries.sh` of the
[repository](https://github.com/BrineStorm/pcre2-oxide) builds `libpcre2-8.so.0`,
`libpcre2-16.so.0`, `libpcre2-32.so.0` and `libpcre2-posix.so.3`, with the symbol versions of
the original. A program that is already built with the original then runs with the port, for
example with `LD_LIBRARY_PATH` set to the folder of the libraries.

On Windows `pcre2_maketables()` reads the locale of the universal C runtime. For a program
of MinGW that uses `msvcrt.dll`, `cargo build --release --features msvcrt` gives a library
that reads the locale of `msvcrt.dll`.

Licensed under the BSD licence of PCRE2 with its exception for binaries, see `LICENCE.md`. The
library includes data of the Unicode Character Database, under the licence in
`LICENCE-UNICODE.md`.
