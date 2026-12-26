# pcre2-oxide-compat

The interface of the [`pcre2`](https://crates.io/crates/pcre2) crate 0.2.11 over
[`pcre2-oxide`](https://crates.io/crates/pcre2-oxide), a port of PCRE2 to pure Rust. Code
written for `pcre2` builds with this crate unchanged when the dependency keeps the old name.

```toml
[dependencies]
pcre2 = { package = "pcre2-oxide-compat", version = "0.1" }
```

A crate that depends on `pcre2` through other crates, such as ripgrep through `grep-pcre2`,
needs a `[patch.crates-io]` entry in the `Cargo.toml` of the program.

```toml
[patch.crates-io]
pcre2 = { git = "https://github.com/BrineStorm/pcre2-oxide" }
```

This crate has no JIT. `is_jit_available()` gives false, and `RegexBuilder::jit(true)` makes
`build` fail as it does over a build of PCRE2 without JIT.

Licensed under the BSD licence of PCRE2 with its exception for binaries, see `LICENCE.md`.
