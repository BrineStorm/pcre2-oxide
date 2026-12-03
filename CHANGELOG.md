# Changelog

## Unreleased

- `RegexBuilder::callout` calls a function of the caller at each callout of the pattern
- A single search with `Regex` costs about a third less time
- A callout can search with the same `Regex` at any depth

## 0.1.1

- The README opens with badges and links to the documentation, the releases and the guides

## 0.1.0

- A port of PCRE2 10.49 to pure Rust that passes the test files of the original in the 8-,
  16- and 32-bit libraries
- `Regex` and `RegexBuilder` search subjects of bytes, with iterators over matches and
  captures and replacement in the syntax of PCRE2
- The module `raw` has the functions of `pcre2.h` in safe Rust
- `pcre2-oxide-compat` has the interface of the `pcre2` crate 0.2.11
- `pcre2-oxide-sys` has the C interface of `pcre2.h` and `pcre2posix.h` for C code in a Rust
  program
- `pcre2-oxide-sys-cdylib` builds a library that replaces `libpcre2-8` and the other
  libraries of the original
