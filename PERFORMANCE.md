# Performance

Through the C interface the port takes 0.93 of the time of the original on a performance
core, as the geometric mean of the cases below. On an efficiency core it takes 0.96. It is
faster on literals, caseless searches, alternations, greedy repeats, word scans and
substitution of a literal. It is slower on compiling, on caseless UTF matching, on Unicode
properties and on DFA matching, and on an efficiency core also on nested groups.

The port follows PCRE2 10.50. The original is PCRE2 10.49 as Git for Windows ships it,
`libpcre2-8-0.dll`. It has JIT, which the benchmarks leave off. With JIT the original
matches much faster. The port has no JIT.

## Method

`maint/perf_bench.py` calls `pcre2.dll` of the port and `libpcre2-8-0.dll` of the original
the same way through `ctypes`, with [pyperf](https://pypi.org/project/pyperf/). pyperf runs
each case in 20 processes, calibrates the loops and reports the mean. Both runs were pinned
to the same core, on mains power. On battery the clock drifts between the
runs and the ratios move by up to a third. On the test machine logical core 0 is a
performance core and logical core 4 an efficiency core.

A call from Python costs about 0.6 µs, which the case `call` measures with a match without
a pattern. The column "Without the call" takes that cost off both times. It is left out where the work of
the call is under 0.5 µs, as the estimate is too rough there.

```
python maint/perf_bench.py target/release/pcre2.dll --affinity=0 -o port.json
python maint/perf_bench.py <path>/libpcre2-8-0.dll --affinity=0 -o original.json
python -m pyperf compare_to original.json port.json --table
```

The last column repeats the runs with `--affinity=4` and gives the ratio of the port to the
original on the efficiency core.

`maint/perf_guard.py` compares the port with an earlier revision of itself. It builds both in
three code layouts and times them in one process, which shows a change of a few percent.

## Results

Times in µs per call. A ratio below 1 means the port is faster. The text is 6 KB of English
prose, and the UTF text is 3 KB of Russian, German and Greek.

| Case | Pattern | Original | Port | Port / original | Without the call | Efficiency core |
|---|---|---|---|---|---|---|
| literal | `zebra`, absent | 1.84 | 1.36 | 0.74 | 0.62 | 0.80 |
| literal-found | `labore\. The` | 0.79 | 0.75 | 0.94 | | 0.93 |
| caseless | `ZEBRA` caseless, absent | 4.84 | 1.50 | 0.31 | 0.22 | 0.32 |
| alternation | `zebra\|giraffe\|elephant` | 22.3 | 13.9 | 0.62 | 0.61 | 0.68 |
| class-scan | `[0-9]{4}-[0-9]{2}` | 2.84 | 2.64 | 0.93 | 0.91 | 0.97 |
| words | `\b\w+ing\b` | 2.62 | 2.38 | 0.91 | 0.88 | 0.96 |
| date-or-mail | named groups or a mail address | 20.6 | 19.3 | 0.94 | 0.94 | 1.01 |
| backtrack | `(a\|b\|ab)*c` on 24 bytes | 0.64 | 0.65 | 1.02 | | 1.01 |
| nested-groups | `((a+)(b+))+c` | 2.14 | 2.19 | 1.02 | 1.03 | 1.10 |
| lazy-dot | `<.*?>` after 300 bytes | 0.72 | 0.74 | 1.04 | | 1.02 |
| greedy-dot | `^.*dog` on 600 bytes | 2.20 | 1.35 | 0.61 | 0.47 | 0.63 |
| utf-letters | `\p{L}+ые` | 89.9 | 96.3 | 1.07 | 1.07 | 1.18 |
| utf-caseless | `КАЛИМЕРА\|köln` caseless | 3.57 | 4.66 | 1.30 | 1.36 | 1.13 |
| dfa-alternation | `fox\|dog\|cat` with `pcre2_dfa_match()` | 0.96 | 1.09 | 1.13 | | 1.07 |
| compile-literal | `zebra` | 1.24 | 1.48 | 1.20 | 1.36 | 1.33 |
| compile-alternation | five literals | 1.92 | 2.50 | 1.31 | 1.43 | 1.31 |
| compile-date-or-mail | as date-or-mail | 2.28 | 3.15 | 1.38 | 1.51 | 1.41 |
| compile-classes | a mail address with classes | 1.92 | 2.54 | 1.32 | 1.45 | 1.41 |
| substitute-words | `\b(\w)(\w*)\b` to `$2$1`, global | 103.1 | 102.3 | 0.99 | 0.99 | 1.05 |
| substitute-literal | `dog` to `cat`, global | 10.6 | 7.09 | 0.67 | 0.65 | 0.79 |

Each compile case includes `pcre2_code_free()`.

## Where the difference comes from

- **Groups and captures.** A group with one branch runs in the place of the backtracking
  frame that the original makes for it, with the same limits and the same use of the heap.
  A group with several branches makes a frame as in the original, and a frame costs the port
  more. `nested-groups` shows what is left of the difference, and `substitute-words` too on an
  efficiency core.
- **Compiling.** The port runs the passes of the original and produces the same byte code,
  in up to 1.5 times its time.
- **UTF.** Caseless UTF matching takes 1.3 times the time of the original on a performance
  core and 1.1 times on an efficiency core. Unicode properties take up to 1.2 times the time.
- **Faster cases.** The port looks for the first code unit of a match, in one case or in
  both, in blocks of 32 bytes. A start position that fails in the simple items at the start
  of the pattern makes no frame, and neither does a branch or a repeat that fails on its
  first character. The original makes a frame for each of them.
