# pcre2-oxide-sys-cdylib

A dynamic library with the C interface of PCRE2 10.49, built from
[`pcre2-oxide`](https://crates.io/crates/pcre2-oxide), a port of PCRE2 to pure Rust.

`cargo build --release` in the folder of the crate gives `pcre2.dll` on Windows,
`libpcre2.so` on Linux and `libpcre2.dylib` on macOS. The one library has the functions of
`libpcre2-8`, `libpcre2-16`, `libpcre2-32` and `libpcre2-posix`, so the source of a C program
written for the original builds with it unchanged. The port has no JIT, and its JIT
functions behave as in a build of PCRE2 without JIT.

Licensed under the BSD licence of PCRE2 with its exception for binaries, see `LICENCE.md`.
