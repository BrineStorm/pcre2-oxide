# Status

Upstream: PCRE2 10.50, tag `pcre2-10.50`, in the default configuration. The link size is 2,
the newline is LF, `\R` matches all Unicode newlines, the limits are 250 for nested
parentheses, 20000000 KiB of heap, 10000000 matches and depth 10000000, and there is no
EBCDIC.

The files `tests/original_*.txt` are written by a live 10.50 without JIT on Linux. The answers
in `tests/original_driver.txt` and the conversions of globs in `tests/original_memory.txt` are
those of a build for Windows, and the sizes of match contexts there are those of a build with JIT.

## Done

- The library for code units of 8, 16 and 32 bits. Compiling into the code of the original,
  `pcre2_match`, `pcre2_dfa_match`, UTF and Unicode properties, substitution, callouts,
  serialization and pattern conversion.
- The test driver `pcre2test`. Every test file that the RunTest script runs without JIT
  passes in full in the three widths, with the POSIX interface of `testinput18` and
  `testinput19`. `tests/PASSING.txt` records the passing tests.
- The C interface. `pcre2-oxide-sys` in `crates/pcre2-capi` has the functions of `pcre2.h`
  for the three widths and of `pcre2posix.h`, and `pcre2-oxide-sys-cdylib` in
  `crates/pcre2-dll` builds them as `pcre2.dll`. The library asks the memory
  functions of the caller for the same blocks as the original, which
  `tests/original_memory.txt` records.
- `pcre2grep`, with its own decoders for `.gz` and `.bz2` files. Every part of
  RunGrepTest.py passes. On Windows it takes its arguments and the names of files in Unicode,
  shows them in UTF-8 and opens files whose full path is longer than 260 characters.
- The interface of the `pcre2` crate 0.2.11 in `crates/pcre2-compat` over `Regex` of the
  core, and `crates/pcre2-patch` for a `[patch.crates-io]` entry. The tests of ripgrep with
  PCRE2 pass over the patch.
- The passes of the compiler run in loops with lists of their own, so a deep pattern
  compiles on a small stack.
- The speed against the original is in `PERFORMANCE.md`.
- `match/leads.rs` passes the rest of a run, also of a Unicode property, after a failed try, which the original does not do.
  `pcre2_dfa_match` tries each start, because its match limit counts over all of them.
- `match/needle.rs` finds the text that every match has, such as the `ms` of `\d+ms`, and starts tries only
  where one can reach it. The original knows the last code unit of such a text alone. The text is left out
  where a try could come to a limit.
  A pattern with a choice has a text for each branch, and a subject without them fails before the search is set up.
  The text of a lookbehind at the start of a pattern, as in `(?<=id=)\d+`, is searched too.
- The core crate is `pcre2-oxide`. The interface of the C library is in its module `raw`,
  and it needs Rust 1.88 or newer, as the interfaces do. The crate with native code needs 1.95. `Error` gives the number, the offset and the
  message of the original, with `Display` and `std::error::Error`. `Regex` and `RegexBuilder`
  compile with options and limits, find the first match from any offset, also many times in one subject with
  `Regex::searcher`, and give its groups
  by number and by name. `RegexBuilder::callout` sets a callout function for all searches of
  the pattern. `RegexBuilder::timeout`, `RegexBuilder::work_limit` and `Regex::until` end a
  long search. `RegexBuilder::failure_memory` remembers failed places, see `match/failures.rs`.
  `Regex::work` measures a search in the units of that limit. `find_iter` and
  `captures_iter` give the matches of a global search of the original, and `split` gives the
  parts between them. `stream` and `find_reader` find the same matches in a text that comes in
  parts. Patterns can be bytes that are not valid UTF-8, and a function can make the replacement.
  `replace` and `replace_all` give the subject itself when nothing matches, and `substitute`
  takes the raw options.
- The documentation of the core has examples on its front page, on `raw` and on the methods
  of `Regex`, and the doctests of both crates run. `examples/basic.rs` shows a search with
  named groups and a replacement.
- The README of the release shows the example of `examples/basic.rs`, which a test checks, and
  `CHANGELOG.md` is in the root. The other documents are in `docs` and `.github`.
- The README names the author of the port, and `AUTHORS.md` ends with a section on the port.
- The core and the compat crate contain copies of `LICENCE.md` and `AUTHORS.md`. The core names
  the licence of Unicode for its tables, and `pcre2grep` the licences of zlib and bzip2 for
  its decoders.
- `pcre2-oxide`, `pcre2-oxide-compat`, `pcre2-oxide-jit`, `pcre2-oxide-sys` and
  `pcre2-oxide-sys-cdylib` 0.1.6 are packaged. The tests that read the original and its
  corpora do nothing in an unpacked package. `pcre2grep` and `pcre2test` stay out of
  crates.io.
- CI runs fmt, clippy, the tests on Linux and Windows, a build with Rust 1.95 and one of the core and its interfaces with 1.88, Miri for the C
  interface and `cargo package`. On Linux with the French locale `testinput3` passes in full.
- The workspace runs on 32-bit and on big-endian targets, and the core, the compat crate and
  `pcre2test` run on wasm. On `i686-unknown-linux-musl` and `wasm32-wasip1` every test file
  passes in full in the three widths, and CI runs both. `platforms.yml` runs the tests once a
  week on macOS and Linux with ARM64, with musl, with MSVC and on s390x. Wasm has no threads, so the tests of threads and of small stacks
  are skipped there. The core and the compat crate build for `wasm32-unknown-unknown`.

## Checks

- `tests/original_*.txt` have the answers of the library of the original for the patterns
  and subjects of its test files. The scripts `maint/original_*.py` write them, and tests
  compare the code, the study, both matchers, substitution and the memory requests.
- `-unittest` of the driver runs the unit tests of the original through the C interface
  and passes in every width. `tests/original_driver.txt`, written by
  `maint/original_driver.py`, checks the other options against the test program of the
  original.
- `maint/fuzz.py` compares random cases with the libraries of the original in the three
  widths, and the workflow `fuzz.yml` does it on Linux for three hours every six hours. The
  cases also have start offsets, callouts, marks and subjects with broken UTF.
  `tests/regressions.txt`, written by `maint/regressions.py`, collects the cases of reviews
  and fuzzing.
- `maint/narrow_fuzz.py` runs the seven fuzzers of `maint/` that each cover one part of the
  matcher, such as the repeats of one character, the lookaheads and many searches with one pattern. `fuzz.yml` runs it after
  the random cases.
- `coverage.yml` measures once a week which lines and branches the tests reach.
- `crates/pcre2test/tests/extras/` tests what the port adds to PCRE2. On the patterns and
  subjects of the original, a search with a work limit or a function that stops it gives the
  plain result or its own error, in every width, and the memory of failures changes no match.
  The port is also compared with itself there.
  A pattern finds the same with and without its optimizations, and the iterators give the
  matches of a loop of searches.
- `fuzz/` has libFuzzer targets for compilation, both matchers, substitution, stopped
  searches, searches of a text in parts, damaged serialized patterns, the conversion of
  globs and native code, in every width and with callouts. The workflow `cflite.yml` runs them each night through ClusterFuzzLite.
  `fuzz/seeds.py` makes their first corpus from the test files of the original.
- `maint/abi_check.py` compares the C interface through ctypes with the libraries of the
  original.
- `maint/original_programs.sh` runs the C programs of the original on Linux with the port as
  their library. `maint/shared_libraries.sh` builds the port as the four shared libraries of
  the original for it, with the same names and versions of symbols. RunTest, RunGrepTest and
  `pcre2posix_test` pass in full, and CI runs them with `maint/abi_check.py`.
- `maint/programs.sh` builds GNU grep, Git, PHP, GLib, nginx, Qt, zsh, fish, lighttpd, ugrep,
  Varnish, HAProxy, Suricata, Apache httpd, ModSecurity and ripgrep with the original, runs the
  parts of their tests around PCRE2 with the original and with the port in its place, and compares
  the results of each test. For the OWASP Core Rule Set in ModSecurity it compares the rules that
  each request sets off.
  `programs.yml` does it once a week, and all are the same.
- `mutants.yml`, started by hand, changes the matcher and substitution in one place at a time
  and lists the changes that no test notices.
- `tests/rare/` has patterns for code that the test files do not reach, with the output of a
  live 10.50 in the three widths.
- The tests of the C interface pass under Miri with both borrow models, with
  `cargo +nightly miri test -p pcre2-oxide-sys -p pcre2-oxide-sys-cdylib` and `MIRIFLAGS=-Zmiri-tree-borrows`.
- `maint/driver_check.sh` runs every test file through the test program of the original and
  through the driver in the three widths and compares the outputs. `maint/run_test_py.sh`
  and `maint/grep_test_py.sh` run RunTest.py and RunGrepTest.py with the driver and with
  `pcre2grep`. Every test passes in the three widths.

## Next

Version 0.1.6 of `pcre2-oxide`, `pcre2-oxide-compat`, `pcre2-oxide-jit`, `pcre2-oxide-sys`
and `pcre2-oxide-sys-cdylib` is on crates.io, with the tag `v0.1.6` and release archives for
Windows, Linux and macOS on GitHub. It follows PCRE2 10.50.

The branch `next` has drafts for the version after it. There native code also matches
all characters in UTF, back references, multiline anchors, `\R`, lazy, atomic and
possessive groups, conditions, and lookarounds with groups and alternatives. It searches
patterns with calls of groups up to the first call.

Each change that the first run of `mutants.yml` lists as missed has a test or changes no
result.

Native code for the common patterns of 8 bits, in the crate `pcre2-oxide-jit` on Cranelift:

1. Done. The program of a pattern, and the hook through which native code runs the tries.
2. Done. The crate, its executable memory and `JitExt`, on x86-64 and AArch64.
3. Done. Code for single characters, classes, anchors, `\b`, the branches of the whole
   pattern, the end and the limits, for every newline convention. Patterns with other
   instructions stay on the interpreter, and so does one whose start may move past the LF
   of a CRLF. The options `FIRSTLINE` and `NO_START_OPTIMIZE`, an offset limit and a
   program of more than 80 instructions also leave a search to the interpreter.
4. Done. Code for repeats of a character, a type or a class, lazy, greedy and possessive,
   with their backtracking points.
5. Done. Code for groups, their branches and captures, repeated groups and `?` before a
   group.
6. Done. The oracle test runs the 8-bit test files once more with native code for the
   patterns that have it, more than 2000 of them, and the outputs stay the same.
   `tests/PASSING.txt` records these runs under the names with `-jit`.
7. Done. `maint/fuzz.py --jit` compares native code with the interpreter and the original,
   also with low limits and from later starts. The subjects lie next to pages without
   access, and a debug build checks the bounds inside the native code. The last quarter of
   `fuzz.yml` and the libFuzzer target `jit` do the same on Linux.
   `maint/jit_fuzz.py` runs many searches with one pattern and counts the ones that native
   code answers by itself.
8. Done. `crates/pcre2-jit/examples/jit_race.rs` times the port and the original, each with
   and without native code.
9. Done. Native code goes from one start position to the next by itself, skips the ones
   whose first code unit cannot start a match and the runs of a leading repeat. On the
   geometric mean of the patterns of `jit_race` a match takes 0.21 to 0.22 of the time of
   the interpreter and 0.73 to 0.79 of the time of the JIT of the original. The JIT of the
   original stays up to 1.5 times faster on some short searches and nested groups, and two
   times faster on a lazy dot. A pattern takes 0.1 to 0.7 ms to compile,
   most of it in Cranelift, and `jit_when_hot()` makes native code only for a pattern
   whose searches looked at enough text.
10. Done. Native code for patterns in UTF, also with Unicode properties. It knows the
   characters of up to two bytes in UTF-8 of each set, and asks the library about the longer
   ones where the set has only some of them. A search in a subject with invalid UTF goes to
   the interpreter.
11. Done. Native code for `\K` outside of groups. A search that refuses empty matches stays
   on the interpreter with such a pattern. The code finds the first code units of a match
   by itself where the study of the pattern has none, such as for a property.
12. Done. Native code for back references, lookaheads and lookbehinds, and so for the whole
   words of `grep -w`.
   Lookbehinds of varying length and an assertion inside another stay on the interpreter. So do back references
   without case in UTF under the restricted or the Turkish rules.
   Conditions ask about a capture or a lookaround without capture groups. The call of a
   group leaves the search to the interpreter, and a pattern that calls a group in every
   match has no native code. The code of both is adapted from FerricPHP.
13. Done. The crate is on crates.io. It has a package with a README and licences, and
   Cranelift 0.135 with long-term support, which needs Rust 1.95.

Every step ends with `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`,
`cargo deny check`, `cargo test` and `maint/original_memory.py --check` on the release build of `pcre2.dll`, and
`tests/PASSING.txt` loses no test.

## Deliberate differences

In these places the port has behavior of its own on purpose, and tests check it.

- A deserialized pattern is checked before a matcher sees it. Data with
  a header, a table of names or code that no compiler writes is refused
  as bad serialized data. Damage that leaves the code of another valid pattern passes, and
  a match on it returns a result or an internal error. A test accepts every pattern of the
  corpora and of the test files in all three widths and damages a sample of them.
  `pcre2fuzz --damage tests/original_match.txt <width>` damages every pattern of the
  corpus 20 times and runs every reader of code on what the check accepts, both matchers,
  substitution, the listing of code, the information and the list of callouts. No reader
  panics or hangs in any width.

- The passes of the compiler over nested groups and the nested calls of a DFA match keep
  their levels in lists. The first levels are on the stack, and deeper ones take blocks of
  the memory functions. The check of a deserialized pattern does the same past 64 levels.
- In an expanded pattern on the last line of a file without a newline, which ends with `]{`
  or a repeat count, the driver stops at the end of the line.
- A match after `\C` in UTF can end before the offset where its search started. The
  global search of the port ends there.
- `\C` in UTF-8 or UTF-16 together with a back reference can give another result than in the
  original, whose documentation leaves `\C` in UTF undefined. See
  [PCRE2 #1102](https://github.com/PCRE2Project/pcre2/issues/1102).
- In UTF mode with the newlines ANY or ANYCRLF, a multiline `^` at the start offset of a
  search sees a newline before that offset, and so a loop over the lines of a text finds
  each of them. See [PCRE2 #1209](https://github.com/PCRE2Project/pcre2/issues/1209).
- The bytes of padding between the names and the lists of characters are zero.
- With `PCRE2_NO_UTF_CHECK` on a subject that is not valid UTF, a character that runs past
  the end of the subject stops there.
- With `PCRE2_MATCH_INVALID_UTF` and a hard partial match, the original can keep the end of a
  scanned substring as the end of the subject after a fragment of valid UTF. In a later
  fragment `\z` and `$` then match before the end, and `/(?:(a)(*scs:(1)ax)|c)\z/` gives a
  partial match in `a\xffcd`. The port gives no match there. See
  [PCRE2 #1079](https://github.com/PCRE2Project/pcre2/issues/1079).
- `pcre2_get_ovector_count()`, `pcre2_get_ovector_pointer()`, `pcre2_get_startchar()`,
  `pcre2_get_match_data_heapframes_size()` and `pcre2_next_match()` of the C interface
  accept a NULL match data and return zero or NULL.

## Differences of the system

- `testinput3`, the test of a French locale, passes 26 of its 28 tests on Windows. The
  universal C runtime counts the superscript digits as alphanumeric, unlike the systems of
  the expected outputs. The test program of the original, built with MinGW, gives the same
  output as the driver on Windows. On Linux with the `fr_FR` locale the driver passes the
  file in all three widths and gives the output of the original built there, which
  `maint/test3_linux.sh` checks.

## Known gaps

- With `PCRE2_MATCH_INVALID_UTF` a single search checks the subject from its start offset
  to the end, as the original does without JIT. The iterators, `replace_all` and
  `pcre2_substitute()` keep the check over their matches, and so does `Regex::searcher` for
  a loop with offsets of its own. A loop of `Regex::find_at` calls checks it at each call.
- The frames of a match keep the layout of the 64-bit original on every target. On a
  32-bit target a frame and the counts of the heap limit are larger than in the 32-bit
  original, and the tests of memory sizes run on 64-bit targets alone. The C interface reports
  the sizes of the 64-bit original there too, and a callout gets a copy of the offsets.
- `pcre2test` has no `-S` on 32-bit targets. On wasm, which has no C interface, it also knows
  only the C locale and has no `-unittest`.
- With `\=memory` the driver models the addresses that the heap of C gives, so that a
  request after a return that was not shown finds the stale entry of `my_malloc()` as the
  original does. The heap reuses an address depending on its history, so even a short file
  may show the size of another block at such a return. The original itself gives such
  lines differently from run to run and from one C runtime to another. The test files give
  the output of the original.
- At a terminal the driver reads lines like the original built with its default configure
  options, which leave out readline and libedit. A build with one of them edits the line
  and keeps a history.
- `pcre2_maketables()` of the C interface on Windows reads the locale of `ucrtbase.dll`
  from the system directory, which programs of current compilers share. A build with the
  feature `msvcrt` reads that of `msvcrt.dll` for the programs of MinGW that use it. A
  program with a static C runtime, the debug runtime or its own copy of the runtime has a
  locale of its own, which the port does not see.
- `pcre2grep` reads `.gz` and `.bz2` files with its own decoders, which give the data and the errors of zlib 1.4 and libbz2 1.0.8.
