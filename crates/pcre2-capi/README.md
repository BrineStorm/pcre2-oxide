# pcre2-oxide-sys

The C interface of PCRE2 10.49 over [`pcre2-oxide`](https://crates.io/crates/pcre2-oxide), a
port of PCRE2 to pure Rust. It exports the functions of `pcre2.h` for code units of 8, 16 and
32 bits, as in `pcre2_compile_8`, and the POSIX functions of `pcre2posix.h`. Each function
takes the arguments and gives the results of the original, and it asks the memory functions
of the caller for the same blocks.

A Rust program can link it in to give C code in the same binary the functions of PCRE2. To
build a library that replaces `libpcre2-8` and the other libraries of the original, use
[`pcre2-oxide-sys-cdylib`](https://crates.io/crates/pcre2-oxide-sys-cdylib).

It exports the same symbols as the `pcre2-sys` crate, so the two cannot link into one
binary. The package has no `pcre2.h`, and C code takes the header of PCRE2 10.49.

The port has no JIT. `pcre2_jit_compile()` gives the error of a build of PCRE2 without JIT.
This is the only crate of the port with `unsafe` code, and every exported function trusts
the pointers of the caller as `pcre2.h` describes them.

Licensed under the BSD licence of PCRE2 with its exception for binaries, see `LICENCE.md`.
