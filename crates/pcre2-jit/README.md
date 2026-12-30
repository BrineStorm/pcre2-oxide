# pcre2-oxide-jit

A JIT compiler for [`pcre2-oxide`](https://crates.io/crates/pcre2-oxide), a port of PCRE2 to
pure Rust. It turns patterns into native code with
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

`jit()` compiles the pattern at once. `jit_when_hot()` compiles it once its searches have
scanned enough text to repay the cost, in the thread of the search. The compiler needs a thread
with more than 64 KiB of stack.

A search in native code returns the same matches as the interpreter. A pattern that the code
generator does not cover keeps matching through the interpreter, and both functions return
`JitError::Unsupported` for it. The most common ones have one of the following.

- A call of a group, such as `(?1)` or `(?R)`, that every match comes to. In other patterns
  native code leaves a search to the interpreter when it comes to the call.
- Lookbehinds of varying length, and lookarounds inside others.
- Conditions that ask about recursion or have a capture group in their lookaround.
- Patterns of more than about 80 items.
- The options `FIRSTLINE` and `NO_START_OPTIMIZE`, and `MATCH_UNSET_BACKREF` in a pattern with
  back references.
- Newline conventions with CRLF, unless the pattern has a CR or an LF.

`is_jit()` tells whether a pattern has native code. Some searches run in the interpreter with
any pattern. These are partial matches, searches of a text in parts, and searches with an
offset limit, a work limit, a timeout, a `Stop` or a memory of failures.

Native code runs on x86-64 with Windows, Linux and macOS, and on ARM64 with Linux and macOS.
Every other target uses the interpreter. The crate needs Rust 1.95.

Native code for conditions and calls of groups and its placement in memory are adapted from
[FerricPHP](https://github.com/FerricPHP/FerricPHP), where Remo Laubacher wrote them.

Licensed under the BSD licence of PCRE2 with its exception for binaries, see `LICENCE.md`.
