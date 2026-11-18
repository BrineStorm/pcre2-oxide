# Performance

Through the C interface the port takes 1.07 times the time of the original on a performance
core, as the geometric mean of the cases below. On an efficiency core it takes 1.19 times.
It is faster on caseless searches, class scans and greedy repeats. It is slower on patterns
with many groups and captures, on compiling and on substitution with captures.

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
| literal | `zebra`, absent | 1.82 | 2.06 | 1.13 | 1.19 | 1.30 |
| literal-found | `labore\. The` | 0.79 | 0.84 | 1.06 | | 1.05 |
| caseless | `ZEBRA` caseless, absent | 4.82 | 2.03 | 0.42 | 0.34 | 0.48 |
| alternation | `zebra\|giraffe\|elephant` | 21.7 | 21.0 | 0.97 | 0.97 | 1.08 |
| class-scan | `[0-9]{4}-[0-9]{2}` | 2.83 | 2.60 | 0.92 | 0.90 | 0.97 |
| words | `\b\w+ing\b` | 2.60 | 3.20 | 1.23 | 1.29 | 1.31 |
| date-or-mail | named groups or a mail address | 20.2 | 22.4 | 1.11 | 1.11 | 1.19 |
| backtrack | `(a\|b\|ab)*c` on 24 bytes | 0.64 | 0.65 | 1.02 | | 1.01 |
| nested-groups | `((a+)(b+))+c` | 2.13 | 3.20 | 1.51 | 1.69 | 1.83 |
| lazy-dot | `<.*?>` after 300 bytes | 0.71 | 0.76 | 1.07 | | 1.08 |
| greedy-dot | `^.*dog` on 600 bytes | 2.16 | 1.38 | 0.64 | 0.52 | 0.72 |
| utf-letters | `\p{L}+ые` | 89.3 | 108.6 | 1.22 | 1.22 | 1.55 |
| utf-caseless | `КАЛИМЕРА\|köln` caseless | 3.50 | 4.42 | 1.26 | 1.31 | 1.56 |
| dfa-alternation | `fox\|dog\|cat` with `pcre2_dfa_match()` | 0.95 | 1.02 | 1.07 | | 1.10 |
| compile-literal | `zebra` | 1.30 | 1.45 | 1.11 | 1.20 | 1.30 |
| compile-alternation | five literals | 2.14 | 2.33 | 1.09 | 1.12 | 1.32 |
| compile-date-or-mail | as date-or-mail | 2.49 | 3.11 | 1.25 | 1.32 | 1.46 |
| compile-classes | a mail address with classes | 2.01 | 2.72 | 1.35 | 1.49 | 1.43 |
| substitute-words | `\b(\w)(\w*)\b` to `$2$1`, global | 101.4 | 158.4 | 1.56 | 1.56 | 1.77 |
| substitute-literal | `dog` to `cat`, global | 10.2 | 12.8 | 1.25 | 1.26 | 1.42 |

Each compile case includes `pcre2_code_free()`.

## Where the difference comes from

- **Groups and captures.** Each pass through a group makes a backtracking frame, as in the
  original, and a frame costs the port more. `substitute-words` runs 960 matches with two
  captures each, so it shows the same difference as `nested-groups`.
- **Compiling.** The port runs the passes of the original and produces the same byte code,
  in 1.1 to 1.5 times its time.
- **Faster cases.** The port looks for the first code unit of a match, in one case or in
  both, in blocks of 32 bytes. A branch or a repeat that fails on its first character makes
  no frame, where the original makes one.
