# Performance

Through the C interface the port takes the time of the original on a performance core, as
the geometric mean of the cases below. On an efficiency core it takes 1.03 times. It is
faster on literals, caseless searches, alternations, greedy repeats and substitution of a
literal. It is slower on patterns with many groups and captures, on compiling and on
substitution with captures.

The original is PCRE2 10.49 as Git for Windows ships it, `libpcre2-8-0.dll`, built without
JIT. With JIT the original matches much faster. The port has no JIT.

## Method

`maint/perf_bench.py` calls `pcre2.dll` of the port and `libpcre2-8-0.dll` of the original
the same way through `ctypes`, with [pyperf](https://pypi.org/project/pyperf/). pyperf runs
each case in 20 processes, calibrates the loops and reports the mean. Both runs were pinned
to the same core. On the test machine logical core 0 is a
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
| literal | `zebra`, absent | 2.02 | 1.55 | 0.77 | 0.64 | 0.71 |
| literal-found | `labore\. The` | 0.88 | 0.87 | 0.98 | | 0.68 |
| caseless | `ZEBRA` caseless, absent | 5.29 | 1.77 | 0.34 | 0.24 | 0.31 |
| alternation | `zebra\|giraffe\|elephant` | 23.9 | 19.3 | 0.81 | 0.80 | 0.68 |
| class-scan | `[0-9]{4}-[0-9]{2}` | 3.09 | 3.10 | 1.00 | 0.99 | 0.97 |
| words | `\b\w+ing\b` | 2.81 | 3.08 | 1.09 | 1.11 | 1.14 |
| date-or-mail | named groups or a mail address | 21.7 | 22.7 | 1.05 | 1.05 | 1.06 |
| backtrack | `(a\|b\|ab)*c` on 24 bytes | 0.69 | 0.73 | 1.05 | | 1.10 |
| nested-groups | `((a+)(b+))+c` | 2.29 | 3.14 | 1.37 | 1.50 | 1.72 |
| lazy-dot | `<.*?>` after 300 bytes | 0.78 | 0.84 | 1.07 | | 1.09 |
| greedy-dot | `^.*dog` on 600 bytes | 2.37 | 1.53 | 0.65 | 0.50 | 0.65 |
| utf-letters | `\p{L}+ые` | 96.0 | 101.8 | 1.06 | 1.06 | 1.20 |
| utf-caseless | `КАЛИМЕРА\|köln` caseless | 3.91 | 4.64 | 1.19 | 1.22 | 1.37 |
| dfa-alternation | `fox\|dog\|cat` with `pcre2_dfa_match()` | 1.22 | 1.13 | 0.92 | 0.80 | 1.09 |
| compile-literal | `zebra` | 1.58 | 1.64 | 1.04 | 1.04 | 1.31 |
| compile-alternation | five literals | 2.23 | 2.64 | 1.19 | 1.25 | 1.32 |
| compile-date-or-mail | as date-or-mail | 2.57 | 3.69 | 1.44 | 1.57 | 1.46 |
| compile-classes | a mail address with classes | 2.20 | 3.42 | 1.55 | 1.77 | 1.58 |
| substitute-words | `\b(\w)(\w*)\b` to `$2$1`, global | 113.2 | 179.4 | 1.59 | 1.59 | 1.62 |
| substitute-literal | `dog` to `cat`, global | 11.2 | 9.15 | 0.81 | 0.80 | 1.02 |

Each compile case includes `pcre2_code_free()`.

## Where the difference comes from

- **Groups and captures.** Each pass through a group makes a backtracking frame, as in the
  original, and a frame costs the port more. `substitute-words` runs 960 matches with two
  captures each, so it shows the same difference as `nested-groups`.
- **Compiling.** The port runs the passes of the original and produces the same byte code,
  in up to 1.6 times its time.
- **Faster cases.** The port looks for the first code unit of a match, in one case or in
  both, in blocks of 32 bytes. A start position that fails in the simple items at the start
  of the pattern makes no frame, and neither does a branch or a repeat that fails on its
  first character. The original makes a frame for each of them.
