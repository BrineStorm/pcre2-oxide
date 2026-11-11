# Status

Upstream: PCRE2 10.49, tag `pcre2-10.49`.

## Done

- Repository skeleton, licence and authors files of the original.
- Stage 0, first step. Cargo workspace, the main loop of the test driver and the comparison
  with the expected output of the original, counted by tests and recorded in
  `tests/PASSING.txt`.

- Stage 0, library groundwork. The constants of `pcre2.h`, checked against the header by a
  test, the build-time defaults and the compile and match contexts.

The driver echoes input, handles comments, `#if`, `#endif`, `#forbid_utf`, `#perltest` and
`#newline_default`, and reads a pattern up to its closing delimiter. Everything else prints
a `** Not implemented` line, so the affected tests fail in the comparison.

## Next

- Stage 0. Pattern and subject modifiers in the driver, `#pattern` and `#subject`.
- Stage 1. Pattern compiler and `pcre2_match` without UTF, aimed at `testinput1`.

## Known gaps

- `testoutput2` ends with the output of a second run, `pcre2test -error` with a list of
  error numbers. The comparison lacks that run, so `testinput2` cannot pass as a whole yet.
- The `-E` mode and the version banner of the driver are absent. The test suite runs
  without them.
