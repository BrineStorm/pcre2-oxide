# Status

Upstream: PCRE2 10.49, tag `pcre2-10.49`, in the default configuration. The link size is 2,
the newline is LF, `\R` matches all Unicode newlines, the limits are 250 for nested
parentheses, 20000000 KiB of heap, 10000000 matches and depth 10000000, and there is no
EBCDIC.

This branch follows the development of PCRE2 10.50, the `main` branch of the original, in
`upstream/`. The tests of the original that pass are recorded anew against it. The new error
codes and messages, the check of the offset limit and the result of a fresh match data are
ported, and so are the results and the block of a callout and the changes to recursion
and assertions in `pcre2_match`, the check of a DFA restart and the changes to substitution.
The test program takes the limits of 32-bit numbers as values and knows the new outputs of the
locale test. The POSIX functions refuse unknown flags and null arguments, give the new codes
for errors of a match and leave unset a group that ends past `INT_MAX`. Glob conversion refuses glob
syntax characters as escapes and keeps an escaped `^` literal. Serialized data with no patterns
is refused, and the padding of a compiled pattern has the bytes of the original. pcre2grep
refuses numbers of options that do not fit their settings and shows file offsets past 2 GiB.
UTF-8 has no 5- and 6-byte forms. pcre2grep finds the exact bytes of Unicode newlines and
refuses surrogates in output escapes. RunGrepTest passes. Every test file passes in full, apart
from the ones for a French locale. The shortest DFA match goes on through atomic groups, a
repeat after `\C` does not go back past its start, and a change of case in a substitution
copies invalid UTF as it is. A substitution leaves the match data of its caller as the last
match left it. The files `tests/original_*.txt` are written by a live 10.50 without JIT, with
the sizes of match contexts in `tests/original_memory.txt` and the Windows answers in
`tests/original_driver.txt` corrected by hand. pcre2grep has `--lf`, and pcre2test has `-echo`
and reads every input in binary mode.
The C interface gives back the settings of contexts and the subject of the last match, which
is null for a null subject, and a kept copy of the subject ends with a zero. The unit tests of
`-unittest` are those of 10.50 without the ones for JIT.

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
  RunGrepTest.py passes.
- The interface of the `pcre2` crate 0.2.11 in `crates/pcre2-compat` over `Regex` of the
  core, and `crates/pcre2-patch` for a `[patch.crates-io]` entry. The tests of ripgrep with
  PCRE2 pass over the patch.
- The passes of the compiler run in loops with lists of their own, so a deep pattern
  compiles on a small stack.
- The speed against the original is in `PERFORMANCE.md`.
- The core crate is `pcre2-oxide`. The interface of the C library is in its module `raw`,
  and the workspace needs Rust 1.97 or newer. `Error` gives the number, the offset and the
  message of the original, with `Display` and `std::error::Error`. `Regex` and `RegexBuilder`
  compile with options and limits, find the first match from any offset and give its groups
  by number and by name. `RegexBuilder::callout` sets a callout function for all searches of the pattern. `find_iter` and `captures_iter` give the matches of a global search
  of the original. `replace` and `replace_all` give the subject itself when nothing matches,
  and `substitute` takes the raw options.
- The documentation of the core has examples on its front page, on `raw` and on the methods
  of `Regex`, and the doctests of both crates run. `examples/basic.rs` shows a search with
  named groups and a replacement.
- The README of the release shows the example of `examples/basic.rs`, which a test checks, and
  `CHANGELOG.md`, `SECURITY.md` and `CONTRIBUTING.md` are in the root.
- The README names the author of the port, and `AUTHORS.md` ends with a section on the port.
- The core and the compat crate contain copies of `LICENCE.md` and `AUTHORS.md`. The core names
  the licence of Unicode for its tables, and `pcre2grep` the licences of zlib and bzip2 for
  its decoders.
- `pcre2-oxide`, `pcre2-oxide-compat`, `pcre2-oxide-sys` and `pcre2-oxide-sys-cdylib` 0.1.2
  are ready to package. The tests that read the original and its corpora do nothing in an
  unpacked package. `pcre2grep` and `pcre2test` stay out of crates.io.
- CI runs fmt, clippy, the tests on Linux and Windows, a build with Rust 1.97, Miri for the C
  interface and `cargo package`. On Linux with the French locale `testinput3` passes in full.
- The core, the compat crate and `pcre2test` run on 32-bit targets and on wasm. On
  `i686-unknown-linux-musl` and `wasm32-wasip1` every test file passes in full in the three
  widths, and CI runs both. Wasm has no threads, so the tests of threads and of small stacks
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
  widths, and the workflow `fuzz.yml` does it on Linux for three hours every six hours. Until
  PCRE2 10.50 is out, it runs the branch `pcre2-10.50`. `tests/regressions.txt`, written by `maint/regressions.py`, collects the cases of
  reviews and fuzzing.
- `fuzz/` has libFuzzer targets for compilation, both matchers and substitution, and the
  workflow `cflite.yml` runs them each night through ClusterFuzzLite.
- `maint/abi_check.py` compares the C interface through ctypes with the libraries of the
  original.
- The tests of the C interface pass under Miri with both borrow models, with
  `cargo +nightly miri test -p pcre2-oxide-sys -p pcre2-oxide-sys-cdylib` and `MIRIFLAGS=-Zmiri-tree-borrows`.
- `maint/driver_check.sh` runs every test file through the test program of the original and
  through the driver in the three widths and compares the outputs. `maint/run_test_py.sh`
  and `maint/grep_test_py.sh` run RunTest.py and RunGrepTest.py with the driver and with
  `pcre2grep`. Every test passes in the three widths.

## Next

Version 0.1.2 of `pcre2-oxide`, `pcre2-oxide-compat`, `pcre2-oxide-sys` and
`pcre2-oxide-sys-cdylib` is on crates.io, with the tag `v0.1.2` and a release archive of
`pcre2.dll` and `pcre2grep.exe` on GitHub. The queue is empty.

Every step ends with `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`,
`cargo test` and `maint/original_memory.py --check` on the release build of `pcre2.dll`, and
`tests/PASSING.txt` loses no test.

## Deliberate differences

In these places the original reads past its data, trusts its input, grows its stack
without a bound or leaves memory as it was. The port fixes them on purpose, and tests
check the fixes.

- A deserialized pattern is checked before a matcher sees it, where the original trusts
  its code. Data with a header, a table of names or code that no compiler writes is refused
  as bad serialized data. Damage that leaves the code of another valid pattern passes, and
  a match on it returns a result or an internal error. A test accepts every pattern of the
  corpora and of the test files in all three widths and damages a sample of them.
  `pcre2fuzz --damage tests/original_match.txt <width>` damages every pattern of the
  corpus 20 times and runs every reader of code on what the check accepts, both matchers,
  substitution, the listing of code, the information and the list of callouts. No reader
  panics or hangs in any width.

- A DFA restart with a count of states that ends past the workspace is refused as a bad
  restart. The original accepts the count and reads past the workspace.
- The passes of the compiler over nested groups and the nested calls of a DFA match keep
  their levels in lists. The first levels are on the stack, and deeper ones take blocks of
  the memory functions, where the original takes more of its stack. The check of a
  deserialized pattern, which the original lacks, does the same past 64 levels.
- In an expanded pattern on the last line of a file without a newline, which ends with `]{`
  or a repeat count, the original scans on into what a longer line before left in its
  buffer. The driver stops at the end of the line.
- A change of case in a replacement reads the code units of its group alone. After `\C`
  in UTF a group can end inside a character, and the original reads the rest of the
  character past the group, past the subject too when the group ends there.
- A match after `\C` in UTF can end before the offset where its search started. The
  original asserts that this never happens. The global search of the port ends there,
  where it would go back.
- After `\C` in UTF-8 or UTF-16 a group can end before it starts. A repeated back reference
  to it moves the position past the end of the subject, and the port stops there with the
  error of the match limit. The original reads on past the subject until its limit and can
  match there.
- The bytes of padding between the names and the lists of characters are zero. The
  original leaves them as the memory had them.
- `regexec()` with `REG_STARTEND` and a negative or reversed range returns `REG_INVARG`.
  The original reads outside the string.
- With `PCRE2_NO_UTF_CHECK` on a subject that is not valid UTF, a character that runs past
  the end of the subject stops there. The original reads on past it.
- `pcre2_get_ovector_count()`, `pcre2_get_ovector_pointer()`, `pcre2_get_startchar()`,
  `pcre2_get_match_data_heapframes_size()` and `pcre2_next_match()` of the C interface
  accept a NULL match data and return zero or NULL. The original reads through the
  pointer.

## Differences of the system

- `testinput3`, the test of a French locale, passes 26 of its 28 tests on Windows. The
  universal C runtime counts the superscript digits as alphanumeric, unlike the systems of
  the expected outputs. The test program of the original, built with MinGW, gives the same
  output as the driver on Windows for this file and for `wintestinput3`. On Linux with the
  `fr_FR` locale the driver passes `testinput3` in all three widths and gives the output of
  the original built there for both files, which `maint/test3_linux.sh` checks.

## Known gaps

- With `PCRE2_MATCH_INVALID_UTF` a single search checks the subject from its start offset
  to the end, as the original does without JIT. The iterators, `replace_all` and
  `pcre2_substitute()` keep the check over their matches, while a loop of `find_at` calls
  on one subject checks it again at each call.
- The frames of a match keep the layout of the 64-bit original on every target. On a
  32-bit target a frame and the counts of the heap limit are larger than in the 32-bit
  original, and the tests of memory sizes run on 64-bit targets alone. The C interface and
  `pcre2grep` follow the 64-bit little-endian build of the original. On other targets
  `pcre2test` knows only the C locale and has no `-unittest` or `-S`.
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
- On Windows `pcre2grep` takes its arguments and the names of files in Unicode and shows
  them in UTF-8. The original takes them in the ANSI code page of the system, which
  cannot name every file.
- On Windows `pcre2grep` opens files and directories with long names. The original fails on
  a name that makes the full path longer than about 260 characters.
- `pcre2grep` reads `.gz` and `.bz2` files with its own decoders, which give the data and the errors of zlib 1.4 and libbz2 1.0.8.
