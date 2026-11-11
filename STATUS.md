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
- Stage 0, error messages. The library has the message texts of the original, checked
  against its source by a test. The driver shows them for `-error`, and the comparison
  appends that output to `testinput2` like the RunTest script does.
- Stage 0, pattern text. The driver decodes hex patterns, expands repeats, checks the table
  and locale modifiers and reports what `push` ignores.
- Stage 1, library groundwork. The character tables of the C locale, the opcodes with their
  names and lengths and the internal flags, all checked against the sources of the original
  by tests.
- Stage 1, compiler start. The library checks the compile options and reads the items at
  the start of a pattern, such as `(*UTF)`, `(*CRLF)` and `(*LIMIT_MATCH=n)`. The driver
  calls the compiler and reports a compile error with the surroundings of its offset.
- Stage 1, parser, first part. Escape sequences, numbers and repeat counts, and the pass
  over a pattern for literals, quoted text, comments, extended mode, quantifiers, the simple
  metacharacters, back references by number and automatic callouts. Errors of these parts
  are reported with the offsets of the original.
- Stage 1, parser, groups. Capture groups, groups without capture, the branch reset group
  and the option settings such as `(?i)`, with the limits on nesting and on the number of
  groups.
- Stage 1, parser, classes. Character classes with ranges, escapes and POSIX names, nested
  classes with set operators and the extended classes of Perl.
- Stage 1, parser, verbs. Verbs such as `(*PRUNE)` with their names, and `(*ACCEPT)` with a
  quantifier.
- Stage 1, parser, assertions. Lookaheads, lookbehinds, atomic groups, script runs and the
  scan of a substring, in the symbolic and in the alphabetic form.
- Stage 1, parser, references. Back references by name and calls of groups as subroutines
  by number and by name, with the list of groups a call gives back.
- Stage 1, parser, names. Groups with names, the list of names with the rules for
  duplicates and the limits on names.

The driver echoes input, handles comments, `#if`, `#endif`, `#forbid_utf`, `#perltest`,
`#newline_default`, `#pattern` and `#subject`, and passes a prepared pattern to the compiler.
The compiler parses a pattern without conditions, callouts and Unicode properties, and
stops before the code generator. In UTF mode the names of groups are absent as well.
Everything else prints a `** Not implemented` line, so the affected tests fail in the
comparison.

## Next

- Stage 1, parser. Conditions and callouts, then the check of lookbehinds.
- Stage 1, library. The compiled pattern structure and the code generator.
- Stage 1. Pattern compiler and `pcre2_match` without UTF, aimed at `testinput1`.

## Known gaps

- The driver knows the C locale only. A pattern with another locale is refused the way the
  original refuses a locale that the system lacks.
- A repeat in an expanded pattern that does not fit into memory ends the run with exit code
  1 and without the message that the original writes to the standard error stream.
- In an expanded pattern that ends right after `]{` or a repeat count, the original scans
  on into the modifiers for a closing brace. The driver stops at the end of the pattern.
- `tables=1`, `tables=2`, `locale=C` and `stackguard` are accepted without effect until the
  compiler is there. `tables=3` is refused because `#loadtables` is absent.
- The compiler has no check of a UTF pattern for validity yet. A UTF pattern with bytes
  outside ASCII is reported as not implemented, unless the check is switched off.
- The count of open groups has 16 bits. The original lets it wrap, so that a pattern with
  65536 open groups passes its parser as balanced. The port refuses such a pattern as
  nested too deeply.
- The `-E` mode and the version banner of the driver are absent. The test suite runs
  without them.
