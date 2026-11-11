# Status

Upstream: PCRE2 10.49, tag `pcre2-10.49`.

## Done

- Repository skeleton, licence and authors files of the original.
- Stage 0, first step. Cargo workspace, the main loop of the test driver and the comparison
  with the expected output of the original, counted by tests and recorded in
  `tests/PASSING.txt`.
- Stage 0, library groundwork. The constants of `pcre2.h`, checked against the header by a
  test, the build-time defaults and the compile and match contexts.
- Stage 0, modifiers. The driver decodes the modifier lists of patterns, `#pattern` and
  `#subject`, with the messages of the original for invalid ones.

The driver echoes input, handles comments, `#if`, `#endif`, `#forbid_utf`, `#perltest`,
`#newline_default`, `#pattern` and `#subject`, and reads a pattern line up to the checks of
its modifiers. Everything else prints a `** Not implemented` line, so the affected tests fail
in the comparison.

## Next

- Stage 1, driver side. Hex and expanded patterns, the call of the compiler and the report
  of compile errors.
- Stage 1. Pattern compiler and `pcre2_match` without UTF, aimed at `testinput1`.

## Known gaps

- `testoutput2` ends with the output of a second run, `pcre2test -error` with a list of
  error numbers. The comparison lacks that run, so `testinput2` cannot pass as a whole yet.
- The `-E` mode and the version banner of the driver are absent. The test suite runs
  without them.
