# Changelog

## 0.1.5

- `Regex::split` and `Regex::splitn` give the parts of a subject between the matches
- `Regex::replace_with` and `Regex::replace_all_with` take the replacement from a function
- `Regex::from_bytes` and `RegexBuilder::build_bytes` compile patterns that are no UTF-8, and
  `Regex::as_bytes` gives them back
- `Regex::searcher` searches a long UTF-8 subject from many offsets and checks it only once
- `Regex::work` measures a search in the units of `RegexBuilder::work_limit`
- `Regex::find_reader` searches a file that is larger than memory, and `Regex::stream` a text
  that comes in parts
- `RegexBuilder::failure_memory` lets patterns such as `(?:a|a)+b` fail in time that no longer
  doubles with each character
- `pcre2-oxide` needs Rust 1.88 or newer, down from 1.97
- The C interface and `pcre2grep` run on 32-bit and on big-endian targets
- Serialized patterns from `raw` work on machines of either byte order
- A search for a class such as `[0-9]{4}` passes text without it in blocks of 32 bytes
- A search that fails in a long word, number or run of a Unicode property goes on after it,
  which takes a quarter of the time or less for patterns such as `\w+@`
- The check of a UTF-8 subject takes about half the time, which makes short UTF searches faster
  than in PCRE2
- A back reference in `(*scan_substring:)` to a group that ends after the substring matches as
  in PCRE2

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
