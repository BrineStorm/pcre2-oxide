# Changelog

## 0.1.7

- Native code matches lazy, possessive and atomic groups, lookarounds with alternatives and
  captures, `\R`, and `^` and `$` in multiline mode
- Native code matches letters of all languages and emoji in UTF-8
- Native code matches all common back references, such as repeated ones in `(\w)\1+` and
  caseless ones in UTF-8
- Native code matches conditions such as `(?(1)a|b)` and searches patterns with calls such as
  `(?1)`
- Short searches that take turns between ten or more patterns with native code are 15 to 30%
  faster
- Searches are faster in subjects where a fixed text of the pattern is frequent
- Patterns of plain text compile 20 to 30% faster, see
  [#1](https://github.com/BrineStorm/pcre2-oxide/pull/1)
- A search that starts inside a UTF-8 text finds a multiline `^` after every kind of newline
  and keeps pairs of flags together in `\X`
- The crates also name plain BSD-3-Clause as a choice of licence, which more licence checks
  accept

Thanks to [@Remo](https://github.com/Remo) for the faster compilation and the
[FerricPHP](https://github.com/FerricPHP/FerricPHP) code behind conditions, calls of groups and
short searches, and to [@davidbuzz](https://github.com/davidbuzz) for the notes behind the fix
for `^` and `\X`.

## 0.1.6

- The new crate `pcre2-oxide-jit` compiles common 8-bit patterns into native code on x86-64
  and ARM64
- Repeated searches are faster on subjects without the fixed text of the pattern
- Searches for a pattern that starts with a lookbehind are up to four times faster
- `pcre2-oxide-compat` and the C interface need Rust 1.88 or newer, down from 1.97
- Patterns that match line feeds find every match in text with CRLF line endings
- Refactoring, optimizations and security improvements

## 0.1.5

- `Regex` can now split text, build replacements with a function and accept patterns that are
  not valid UTF-8
- Files larger than memory and texts that come in parts can be searched
- An optional memory of failures lets patterns such as `(?:a|a)+b` fail in time that no longer
  doubles with each character
- Searches for classes, long words and numbers are several times faster, and UTF-8 checks take
  about half the time
- `pcre2-oxide` needs Rust 1.88 or newer, down from 1.97
- The C interface and `pcre2grep` run on 32-bit and big-endian targets
- Fixed a back reference in `(*scan_substring:)`
- Refactoring, optimizations and security improvements

## 0.1.4

- `RegexBuilder::timeout` limits the time of each search
- `RegexBuilder::work_limit` limits the steps of each search with the same result on any
  machine
- `Regex::until` runs searches that another thread or a deadline can stop
- `raw::MatchContext` has `set_work_limit` and `set_interrupt` for the same in all widths
- Fixed a rare panic in UTF searches

## 0.1.3

- The port follows PCRE2 10.50 and passes its test files in the 8-, 16- and 32-bit libraries
- An offset limit beyond the end of the subject is an error
- Callouts can return error codes of their own from -1000 downwards
- `(*ACCEPT)` in an assertion that is called as a subroutine ends only the call
- A substitution leaves the match data of the caller as the last match left it
- A `\Q` without `\E` in a replacement ends with that replacement
- Large classes compile in the 16- and 32-bit libraries up to the size that the original allows
- The C interface gives back the settings of contexts and the subject of the last match
- The POSIX functions refuse unknown flags and null arguments
- Caseless UTF searches take about 30% less time on efficiency cores
- Refactoring, optimizations and security improvements

## 0.1.2

- `RegexBuilder::callout` calls a function of the caller at each callout of the pattern
- A single search with `Regex` costs about a third less time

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
