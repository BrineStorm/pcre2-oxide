# Performance

Through the C interface the port takes 0.90 of the time of the original on a performance
core, as the geometric mean of the cases below. On an efficiency core it takes 0.97. It is
faster on literals, caseless searches, alternations, greedy repeats, word scans and
substitution of a literal. It is slower on compiling and on caseless UTF matching, and on an
efficiency core also on Unicode properties and nested groups.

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
| literal | `zebra`, absent | 1.86 | 1.32 | 0.71 | 0.60 | 0.79 |
| literal-found | `labore\. The` | 0.80 | 0.73 | 0.92 | | 0.94 |
| caseless | `ZEBRA` caseless, absent | 4.92 | 1.43 | 0.29 | 0.20 | 0.32 |
| alternation | `zebra\|giraffe\|elephant` | 22.0 | 14.8 | 0.67 | 0.66 | 0.68 |
| class-scan | `[0-9]{4}-[0-9]{2}` | 2.87 | 2.61 | 0.91 | 0.90 | 0.97 |
| words | `\b\w+ing\b` | 2.67 | 2.40 | 0.90 | 0.88 | 0.96 |
| date-or-mail | named groups or a mail address | 20.5 | 19.6 | 0.96 | 0.96 | 0.99 |
| backtrack | `(a\|b\|ab)*c` on 24 bytes | 0.65 | 0.65 | 1.00 | | 1.01 |
| nested-groups | `((a+)(b+))+c` | 2.16 | 2.23 | 1.03 | 1.05 | 1.10 |
| lazy-dot | `<.*?>` after 300 bytes | 0.73 | 0.74 | 1.02 | | 1.01 |
| greedy-dot | `^.*dog` on 600 bytes | 2.27 | 1.33 | 0.59 | 0.46 | 0.64 |
| utf-letters | `\p{L}+ые` | 90.9 | 85.3 | 0.94 | 0.94 | 1.18 |
| utf-caseless | `КАЛИМЕРА\|köln` caseless | 3.58 | 4.38 | 1.23 | 1.28 | 1.53 |
| dfa-alternation | `fox\|dog\|cat` with `pcre2_dfa_match()` | 0.97 | 1.03 | 1.06 | | 1.09 |
| compile-literal | `zebra` | 1.25 | 1.46 | 1.17 | 1.34 | 1.32 |
| compile-alternation | five literals | 1.94 | 2.35 | 1.21 | 1.32 | 1.33 |
| compile-date-or-mail | as date-or-mail | 2.38 | 3.12 | 1.31 | 1.42 | 1.41 |
| compile-classes | a mail address with classes | 1.95 | 2.54 | 1.30 | 1.44 | 1.39 |
| substitute-words | `\b(\w)(\w*)\b` to `$2$1`, global | 102.3 | 99.6 | 0.97 | 0.97 | 1.07 |
| substitute-literal | `dog` to `cat`, global | 10.5 | 7.43 | 0.71 | 0.69 | 0.79 |

Each compile case includes `pcre2_code_free()`.

## Where the difference comes from

- **Groups and captures.** A group with one branch runs in the place of the backtracking
  frame that the original makes for it, with the same limits and the same use of the heap.
  A group with several branches makes a frame as in the original, and a frame costs the port
  more. `nested-groups` and `substitute-words` show what is left of the difference on an
  efficiency core.
- **Compiling.** The port runs the passes of the original and produces the same byte code,
  in up to 1.4 times its time.
- **UTF.** Caseless UTF matching takes 1.2 times the time of the original on a performance
  core and 1.5 times on an efficiency core. Unicode properties cost the port more on an
  efficiency core only.
- **Faster cases.** The port looks for the first code unit of a match, in one case or in
  both, in blocks of 32 bytes. A start position that fails in the simple items at the start
  of the pattern makes no frame, and neither does a branch or a repeat that fails on its
  first character. The original makes a frame for each of them.
