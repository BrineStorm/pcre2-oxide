# Status

Upstream: PCRE2 10.49, tag `pcre2-10.49`.

## Done

- The library for code units of 8, 16 and 32 bits. Compiling into the code of the original,
  `pcre2_match`, `pcre2_dfa_match`, UTF and Unicode properties, substitution, callouts,
  serialization and pattern conversion.
- The test driver `pcre2test`. Every test file that the RunTest script runs without JIT
  passes in full in the three widths, with the POSIX interface of `testinput18` and
  `testinput19`. `tests/PASSING.txt` records the passing tests.
- The C interface. `pcre2-capi` has the functions of `pcre2.h` for the three widths and of
  `pcre2posix.h`, and `pcre2-dll` builds them as `pcre2.dll`. The library asks the memory
  functions of the caller for the same blocks as the original, which
  `tests/original_memory.txt` records.
- `pcre2grep`, with its own decoders for `.gz` and `.bz2` files. Every part of
  RunGrepTest.bat passes.
- The interface of the `pcre2` crate 0.2.11 in `crates/pcre2-compat`, and
  `crates/pcre2-patch` for a `[patch.crates-io]` entry. The tests of ripgrep with PCRE2 pass
  over the patch.
- The passes of the compiler run in loops with lists of their own, so a deep pattern
  compiles on a small stack.
- The speed against the original is in `PERFORMANCE.md`.

## Checks

- `tests/original_*.txt` have the answers of the library of the original for the patterns
  and subjects of its test files. The scripts `maint/original_*.py` write them, and tests
  compare the code, the study, both matchers, substitution and the memory requests.
- `maint/fuzz.py` compares random cases with the libraries of the original in the three
  widths. `tests/regressions.txt`, written by `maint/regressions.py`, collects the cases of
  reviews and fuzzing.
- `maint/abi_check.py` compares the C interface through ctypes with the libraries of the
  original.
- The tests of the C interface pass under Miri with both borrow models, with
  `cargo +nightly miri test -p pcre2-capi -p pcre2-dll` and `MIRIFLAGS=-Zmiri-tree-borrows`.
- `maint/driver_check.sh` runs every test file through the test program of the original and
  through the driver in the three widths and compares the outputs. `maint/run_test_bat.sh`
  runs RunTest.bat with the driver. Every test passes but test 3, which fails for the test
  program of the original built with MinGW in the same way.

## Next

The port is complete. The queue prepares the first release as `pcre2-oxide` 0.1.0 with a
`Regex` type in the core crate. Publishing is the decision of the author.

Every step ends with `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`,
`cargo test` and `maint/original_memory.py --check` on the release build of `pcre2.dll`, and
`tests/PASSING.txt` loses no test. A step marked `hard` goes to a separate agent. Steps 12
to 15 wait for decisions of the author and stay at the end.

1. **The final name and the `raw` module.**
   - Files: every `Cargo.toml`, `crates/pcre2/src/lib.rs`, new `crates/pcre2/src/raw.rs`,
     the 58 source files that name `pcre2_rs`, `crates/pcre2/src/posix.rs`, `README.md`.
   - Do: The package becomes `pcre2-oxide` and its library `pcre2_oxide`.
     `rust-version = "1.97"` goes into `[workspace.package]` and every crate inherits it.
     Everything the root of the crate exports today moves to `pcre2_oxide::raw`, with the
     modules `posix`, `config`, `memory`, `match_data` and `reader`. The modules of the root
     become private. The items that only the C interface and the driver need are hidden
     from the documentation, such as `compile_parts`, `match_in`, `dfa_match_in`,
     `substitute_live`, `serialize_decode_in`, `pattern_convert_into`, `reader` and the
     parts of `Code`. `posix::Regex` becomes `posix::RegexT`.
   - Check: `git grep -E "pcre2[-_]rs"` finds nothing. `cargo doc --no-deps -p pcre2-oxide`
     has no warnings and shows `raw` alone at the root.
2. **Error types.**
   - Files: new `crates/pcre2/src/regex.rs` and `crates/pcre2/src/regex/error.rs`,
     `crates/pcre2/src/compile.rs:170-184`, `crates/pcre2/src/convert.rs:45-50`.
   - Do: `Error` with `ErrorKind`, the error number, an offset and the message of the
     original, with `Display` and `std::error::Error`. `raw::CompileError` and
     `raw::ConvertError` get both traits too and convert into `Error`.
   - Check: unit tests pass a failed compile through `?` into `Box<dyn Error>`, compare the
     texts with `error_message` and check `Send + Sync + 'static`.
3. **`Regex`, compiling and searching.**
   - Files: `crates/pcre2/src/regex.rs`, new `regex/builder.rs`, `regex/pool.rs` and
     `regex/tests.rs`, `crates/pcre2/src/lib.rs`. The source is
     `crates/pcre2-compat/src/bytes.rs:18-352`.
   - Do: `Regex`, `RegexBuilder` and `Match` at the root of the crate, with `escape` and
     `version`. The builder has the options of a pattern by name, `options` and
     `extra_options` for the others, and the match, depth and heap limits. `Regex` has
     `new`, `as_str`, `code`, `is_match`, `find` and their `_at` forms over a pool of match
     data. A start past the end of the subject gives the error of the original. Checks at
     compile time require `Send + Sync` for `Regex` and for `raw::MatchData` in the three
     widths.
   - Check: unit tests for each option, for the limits, for a search from an offset and for
     a search from several threads. The results of a sample are the ones of the library of
     the original.
4. **`Regex`, captured groups.**
   - Files: new `crates/pcre2/src/regex/captures.rs`, `regex.rs`, `regex/tests.rs`,
     `crates/pcre2/src/substring.rs`. The source is
     `crates/pcre2-compat/src/bytes.rs:237-267,410-644`.
   - Do: `CaptureLocations` and `Captures` with `get`, `name` and `len`, and in `Regex`
     `captures`, `captures_read`, `captures_read_at`, `capture_names`, `captures_len` and
     `capture_locations`. A name that several groups share gives the first group that is
     set, as `pcre2_substring_get_byname()` does. Locations of another pattern are replaced
     with ones that fit.
   - Check: unit tests for groups by number and by name, unset groups, duplicate names,
     the branch reset group and reused locations, with the values of the original.
5. **`Regex`, iterators and substitution.** `hard`
   - Files: new `crates/pcre2/src/regex/iter.rs` and `regex/replace.rs`, `regex/tests.rs`,
     `crates/pcre2test/tests/substitute.rs`, `crates/pcre2test/tests/matching.rs`. The
     original is `pcre2_match_next.c:96-171` and `pcre2_substitute.c:1679-1772`.
   - Do: `find_iter` and `captures_iter` walk a subject with `next_match`, so they give the
     matches of a global search of the original, and they end after an error. `replace`,
     `replace_all` and `substitute` with options return a new vector. They call
     `raw::substitute` with `PCRE2_SUBSTITUTE_OVERFLOW_LENGTH` and repeat the call with the
     length it asks for.
   - Check: fixed cases with empty matches, CRLF, UTF and `\K` in a lookaround, with the
     values of the library of the original. A test compares `find_iter` with a loop over
     `match_pattern` and `next_match` for the 8-bit cases of `tests/original_match.txt`.
     A test runs `Regex::substitute` on the 8-bit cases of `tests/original_substitute.txt`
     and compares the results, with replacements longer and shorter than the first buffer.
6. **The compat crate over `Regex`.** `hard`
   - Files: `crates/pcre2-compat/src/bytes.rs`, `error.rs`, `lib.rs` and `Cargo.toml`.
   - Do: `pcre2-oxide-compat` wraps `pcre2_oxide::Regex`. It keeps what the `pcre2` crate
     does in its own way, which is the JIT options, `ucp` with UTF and invalid UTF, the
     panics for a start past the end and for locations that are too small, `Index` on the
     captures, the order of its iterators and the texts of its errors. The pool, the table
     of names and the search code leave the crate.
   - Check: `bytes/tests.rs`, `bytes/upstream_tests.rs` and `crates/pcre2-patch/src/tests.rs`
     pass unchanged. `maint/compat_check.sh` passes the tests of ripgrep.
7. **Documentation and doctests.**
   - Files: `crates/pcre2/src/lib.rs`, `raw.rs`, `regex.rs` and its modules, the public
     items without documentation, `crates/pcre2/Cargo.toml`,
     `crates/pcre2-compat/Cargo.toml`, new `crates/pcre2/examples/basic.rs`.
   - Do: The front page of the crate with an example, the differences from the `regex`
     crate, the `raw` interface, the three widths, the limits for patterns from outside and
     the note on link-time optimization. Examples on the methods of `Regex` and on
     `raw::compile`, `raw::match_pattern`, `raw::substitute` and `raw::dfa_match`. Doctests
     are on in the core and in the compat crate. `#![warn(missing_docs)]` in the core, with
     an exception for the modules of constants.
   - Check: `cargo test --doc -p pcre2-oxide -p pcre2-oxide-compat` and
     `cargo doc --no-deps --workspace` without warnings. Doctest executables start from the
     temporary folder of the system, so set `TMP` and `TEMP` to a folder inside `target/`
     for the test run.
8. **Licences and notices.**
   - Files: `crates/pcre2grep/src/gzip.rs:1-20`, `crates/pcre2grep/src/bzip2.rs:1-20`, new
     licence files of zlib and bzip2 in `crates/pcre2grep/`, a licence file of Unicode in
     `crates/pcre2/`, copies of `LICENCE.md` and `AUTHORS.md` in `crates/pcre2/` and
     `crates/pcre2-compat/`, the `license` fields of the core and of `pcre2grep`, new
     `crates/pcre2test/tests/packaging.rs`.
   - Do: The decoders name zlib and libbz2 as their sources, say that they are altered
     versions and point to the licence texts beside them. `pcre2grep` gets
     `BSD-3-Clause WITH PCRE2-exception AND Zlib AND bzip2-1.0.6` and the core
     `BSD-3-Clause WITH PCRE2-exception AND Unicode-3.0`.
   - Check: a test compares the copies with the files of the root byte by byte.
     `cargo package --list -p pcre2-oxide` shows the licence files.
9. **Package metadata and contents.**
   - Files: every `Cargo.toml`, `crates/pcre2/src/compile/escape.rs:1469-1505`,
     `crates/pcre2/src/compile/meta.rs:351-417`,
     `crates/pcre2/src/compile/memory_tests.rs:149-234,1015`.
   - Do: Version 0.1.0 for the core and the compat crate, with `repository`, `readme`,
     `keywords` and `categories`. `publish = false` moves from the workspace to the crates
     that stay out of crates.io. The compat crate names the version of the core.
     `examples/bench.rs` stays out of the package. The tests that read the corpora and the
     sources of the original skip their work outside the workspace.
   - Check: `cargo package -p pcre2-oxide` builds the package.
     `cargo package --list -p pcre2-oxide-compat` shows its files. `cargo test` passes in
     the unpacked package under `target/`.
10. **README and project files.**
    - Files: `README.md`, new `CHANGELOG.md`, `SECURITY.md` and `CONTRIBUTING.md`,
      `crates/pcre2test/tests/packaging.rs`.
    - Do: The README of the release with the install line, the example of
      `examples/basic.rs`, the scope with the three widths, the C interface, `pcre2grep` and
      the compat crate, a section on how the port is checked, one line on speed with the
      note on link-time optimization, and the licence note for binaries. CONTRIBUTING has
      the clone of the original and the libraries of the original that `maint/` needs.
    - Check: a test compares the example of the README with `examples/basic.rs`. The files
      have no dates.
11. **CI.**
    - Files: new `.github/workflows/ci.yml`, `crates/pcre2test/tests/cli.rs:65,84`.
    - Do: Jobs for `fmt`, `clippy`, the tests on Windows with the GNU toolchain and on Linux
      with the original cloned by its tag, a build with Rust 1.97, Miri for the crates of
      the C interface and `cargo package`. The two dead-code warnings of the Linux build
      go away.
    - Check: `cargo clippy --workspace --all-targets --target x86_64-unknown-linux-gnu -- -D warnings`
      passes. `cargo test` passes on Linux. Every job is green after the push.
12. **Packages of the C interface and of `pcre2grep`.** Waits for the name of the C
    interface crate on crates.io and for the decision whether `pcre2grep` is in the first
    release.
    - Files: `crates/pcre2-capi/Cargo.toml`, `crates/pcre2grep/Cargo.toml`,
      `crates/pcre2-dll/Cargo.toml`, `crates/pcre2test/Cargo.toml`,
      `crates/pcre2-capi/src/tests.rs:1497,1765,1772,1781`,
      `crates/pcre2-capi/src/exports.rs`, `maint/perf_guard.py:124`.
    - Do: The name, the metadata and the licence files as in steps 8 and 9. The C interface
      names one exact version of the core, as it uses the hidden items. Its tests find the
      corpora at run time, and its 82 exported functions get documentation.
    - Check: `cargo package` for each crate, `maint/abi_check.py` and `maint/perf_guard.py`.
13. **32-bit targets and wasm.** Waits for the decision whether the first release names
    them.
    - Files: `crates/pcre2/src/compile/parse_memory.rs:26`,
      `crates/pcre2/src/match_data.rs:640-802`, `crates/pcre2/src/match_data/frames.rs:155`,
      `crates/pcre2/src/match/callout.rs:76-78`, `.github/workflows/ci.yml`, `README.md`.
    - Do: The core builds for 32-bit targets. The tests that compare the sizes of memory
      requests with the 64-bit original run on 64-bit targets alone.
    - Check: CI runs the tests of the core for `i686-unknown-linux-gnu` and builds it for
      `wasm32-unknown-unknown`.
14. **Credits in the README.** Waits for the wording of the author.
    - Files: `README.md`.
    - Do: The lines about the author of the port and about how the port was made.
    - Check: the author reads the text.
15. **Release.** Waits for the word of the author.
    - Do: The repository gets the name `pcre2-oxide`. The tag `v0.1.0`, then
      `cargo publish` for the core and after it for the compat crate. A release archive
      with `pcre2.dll` and every licence file.
    - Check: `cargo publish --dry-run -p pcre2-oxide` passes before the upload. The page on
      docs.rs builds. A new project under `target/` builds with the crate from crates.io.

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
- The bytes of padding between the names and the lists of characters are zero. The
  original leaves them as the memory had them.

## Differences of the system

- `testinput3`, the test of a French locale, passes 26 of its 28 tests on Windows. The
  universal C runtime counts the superscript digits as alphanumeric, unlike the systems of
  the expected outputs. The test program of the original, built with MinGW, gives the same
  output as the driver on Windows for this file and for `wintestinput3`. On Linux with the
  `fr_FR` locale the driver passes `testinput3` in all three widths and gives the output of
  the original built there for both files, which `maint/test3_linux.sh` checks.

## Known gaps

- With `\=memory` the driver models the addresses that the heap of C gives, so that a
  request after a return that was not shown finds the stale entry of `my_malloc()` as the
  original does. The heap reuses an address depending on its history, so a long file may
  show the size of another block at such a return. The test files give the output of the
  original.
- A repeat in an expanded pattern that does not fit into memory gives the message of the
  original with the size that the driver could not get, which depends on the memory of
  the system.
- At a terminal the driver reads lines like the original built without readline.
  `-unittest` runs the unit tests of the original through the C interface and passes in
  every width. `tests/original_driver.txt`, written by
  `maint/original_driver.py`, checks the other options against the test program of the
  original.
- `pcre2_maketables()` of the C interface reads the locale of the universal C runtime on
  Windows, which programs of current compilers use. A program on the older `msvcrt.dll`
  gets the tables of the locale that the universal C runtime has.
- `pcre2grep` reads `.gz` and `.bz2` files with its own decoders, which give the data and the errors of zlib 1.4 and libbz2 1.0.8. With `-m` it leaves a file on its standard
  input after the last line it read, where the system lets it have the standard input as
  a file. On Windows it reads such a file in binary mode, where the original reads the
  standard input in text mode.
