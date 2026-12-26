# pcre2-oxide-sys

The C interface of PCRE2 10.50 over [`pcre2-oxide`](https://crates.io/crates/pcre2-oxide), a
port of PCRE2 to pure Rust. It exports the functions of `pcre2.h` for code units of 8, 16 and
32 bits, as in `pcre2_compile_8`, and the POSIX functions of `pcre2posix.h`. Each function
takes the arguments and gives the results of the original, and it requests the same blocks
from the memory functions of the caller.

A Rust program can link it in to give C code in the same binary the functions of PCRE2. To
build a library that replaces `libpcre2-8` and the other libraries of the original, use
[`pcre2-oxide-sys-cdylib`](https://crates.io/crates/pcre2-oxide-sys-cdylib).

It exports the same symbols as the `pcre2-sys` crate, so the two cannot be linked into
one binary. The package has no `pcre2.h`, so C code uses the header from PCRE2 10.50.

This crate has no JIT. `pcre2_jit_compile()` gives the error of a build of PCRE2 without JIT.
This crate has `unsafe` code, because every exported function trusts the pointers of the
caller as `pcre2.h` describes them.

Licensed under the BSD licence of PCRE2 with its exception for binaries, see `LICENCE.md`.
