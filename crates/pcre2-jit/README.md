# pcre2-oxide-jit

Native code for the patterns of [`pcre2-oxide`](https://crates.io/crates/pcre2-oxide), a port
of PCRE2 to pure Rust. The code is made with
[Cranelift](https://crates.io/crates/cranelift-codegen).

```toml
[dependencies]
pcre2-oxide = "0.1"
pcre2-oxide-jit = "0.1"
```

```rust
use pcre2_oxide::Regex;
use pcre2_oxide_jit::JitExt;

let re = Regex::new(r"(\w+)@(\w+)\.com").unwrap();
// An error leaves the pattern on the interpreter.
let _ = re.jit_when_hot();
assert!(re.is_match(b"write to me@example.com").unwrap());
```

`jit()` makes the code at once. `jit_when_hot()` makes it after the searches of the pattern have
looked at enough text to pay for it.

A search in native code returns the same matches as the interpreter. A pattern that the code
generator does not cover keeps matching through the interpreter, and both functions return
`JitError::Unsupported` for it. The most common of them are these:

- Back references, recursion, and lazy, possessive or atomic groups.
- `^` and `$` in multiline mode.
- Patterns of more than about 80 items.
- The options `FIRSTLINE` and `NO_START_OPTIMIZE`.
- Newline conventions with CRLF, unless the pattern has a CR or an LF.

`is_jit()` tells whether a pattern has its code. Partial matches and searches with an offset
limit run in the interpreter with any pattern.

Native code runs on x86-64 with Windows, Linux and macOS, and on AArch64 with Linux and macOS.
Every other target uses the interpreter. The crate needs Rust 1.95.

Licensed under the BSD licence of PCRE2 with its exception for binaries, see `LICENCE.md`.
