# Performance

Through the C interface the port takes 0.91 of the time of the original on a performance
core, as the geometric mean of the cases below. On an efficiency core it takes 0.97. It is
faster on literals, caseless searches, alternations, greedy repeats, word scans and
substitution of a literal. It is slower on compiling, on caseless UTF matching and on nested
groups, and on an efficiency core also on Unicode properties.

The original is PCRE2 10.49 as Git for Windows ships it, `libpcre2-8-0.dll`, built without
JIT. With JIT the original matches much faster. The port has no JIT.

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
| literal | `zebra`, absent | 1.79 | 1.28 | 0.71 | 0.59 | 0.77 |
| literal-found | `labore\. The` | 0.76 | 0.71 | 0.93 | | 0.92 |
| caseless | `ZEBRA` caseless, absent | 4.83 | 1.46 | 0.30 | 0.21 | 0.31 |
| alternation | `zebra\|giraffe\|elephant` | 21.6 | 13.4 | 0.62 | 0.61 | 0.69 |
| class-scan | `[0-9]{4}-[0-9]{2}` | 2.81 | 2.73 | 0.97 | 0.97 | 0.95 |
| words | `\b\w+ing\b` | 2.53 | 2.44 | 0.97 | 0.96 | 0.95 |
| date-or-mail | named groups or a mail address | 20.0 | 19.2 | 0.96 | 0.96 | 0.99 |
| backtrack | `(a\|b\|ab)*c` on 24 bytes | 0.62 | 0.64 | 1.03 | | 1.01 |
| nested-groups | `((a+)(b+))+c` | 2.05 | 2.18 | 1.06 | 1.09 | 1.09 |
| lazy-dot | `<.*?>` after 300 bytes | 0.69 | 0.71 | 1.04 | | 0.99 |
| greedy-dot | `^.*dog` on 600 bytes | 2.14 | 1.29 | 0.60 | 0.47 | 0.61 |
| utf-letters | `\p{L}+ые` | 86.6 | 82.1 | 0.95 | 0.95 | 1.16 |
| utf-caseless | `КАЛИМЕРА\|köln` caseless | 3.51 | 4.43 | 1.26 | 1.31 | 1.53 |
| dfa-alternation | `fox\|dog\|cat` with `pcre2_dfa_match()` | 0.92 | 1.00 | 1.09 | | 1.06 |
| compile-literal | `zebra` | 1.19 | 1.39 | 1.17 | 1.33 | 1.27 |
| compile-alternation | five literals | 1.86 | 2.26 | 1.21 | 1.31 | 1.29 |
| compile-date-or-mail | as date-or-mail | 2.22 | 2.99 | 1.35 | 1.47 | 1.45 |
| compile-classes | a mail address with classes | 1.86 | 2.43 | 1.30 | 1.44 | 1.42 |
| substitute-words | `\b(\w)(\w*)\b` to `$2$1`, global | 96.7 | 90.5 | 0.94 | 0.94 | 1.05 |
| substitute-literal | `dog` to `cat`, global | 9.99 | 6.55 | 0.66 | 0.64 | 0.81 |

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
  core and 1.5 times on an efficiency core. Unicode properties cost the port more on an
  efficiency core only.
- **Faster cases.** The port looks for the first code unit of a match, in one case or in
  both, in blocks of 32 bytes. A start position that fails in the simple items at the start
  of the pattern makes no frame, and neither does a branch or a repeat that fails on its
  first character. The original makes a frame for each of them.
