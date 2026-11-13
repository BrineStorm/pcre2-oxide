# Performance

Through the C interface the port takes 1.11 times the time of the original, as the geometric
mean of the cases below. It is faster on caseless searches, alternations of literals, class
scans and greedy repeats. It is slower on patterns with many groups and captures, on
compiling and on substitution with captures.

The original is PCRE2 10.49 as Git for Windows ships it, `libpcre2-8-0.dll`, built without
JIT. With JIT the original matches much faster. The port has no JIT.

## Method

`maint/perf_bench.py` calls `pcre2.dll` of the port and `libpcre2-8-0.dll` of the original
the same way through `ctypes`, with [pyperf](https://pypi.org/project/pyperf/). pyperf runs
each case in 20 processes, calibrates the loops and reports the mean. Both runs were pinned
to the same core.

A call from Python costs about 0.6 µs, which the case `call` measures with a match without
a pattern. The last column takes that cost off both times. It is left out where the work of
the call is under 0.5 µs, as the estimate is too rough there.

```
python maint/perf_bench.py target/release/pcre2.dll --affinity=0 -o port.json
python maint/perf_bench.py <path>/libpcre2-8-0.dll --affinity=0 -o original.json
python -m pyperf compare_to original.json port.json --table
```

## Results

Times in µs per call. A ratio below 1 means the port is faster. The text is 6 KB of English
prose, and the UTF text is 3 KB of Russian, German and Greek.

| Case | Pattern | Original | Port | Port / original | Without the call |
|---|---|---|---|---|---|
| literal | `zebra`, absent | 1.91 | 2.18 | 1.14 | 1.20 |
| literal-found | `labore\. The` | 0.83 | 0.89 | 1.07 | |
| caseless | `ZEBRA` caseless, absent | 5.02 | 2.15 | 0.43 | 0.35 |
| alternation | `zebra\|giraffe\|elephant` | 22.8 | 20.1 | 0.88 | 0.88 |
| class-scan | `[0-9]{4}-[0-9]{2}` | 2.96 | 2.74 | 0.93 | 0.90 |
| words | `\b\w+ing\b` | 2.72 | 3.38 | 1.24 | 1.30 |
| date-or-mail | named groups or a mail address | 20.9 | 22.8 | 1.09 | 1.10 |
| backtrack | `(a\|b\|ab)*c` on 24 bytes | 0.68 | 0.68 | 1.01 | |
| nested-groups | `((a+)(b+))+c` | 2.21 | 3.36 | 1.52 | 1.70 |
| lazy-dot | `<.*?>` after 300 bytes | 0.75 | 0.81 | 1.08 | |
| greedy-dot | `^.*dog` on 600 bytes | 2.25 | 1.45 | 0.65 | 0.51 |
| utf-letters | `\p{L}+ые` | 93.1 | 115.3 | 1.24 | 1.24 |
| utf-caseless | `КАЛИМЕРА\|köln` caseless | 3.68 | 4.57 | 1.24 | 1.29 |
| dfa-alternation | `fox\|dog\|cat` with `pcre2_dfa_match()` | 1.00 | 1.08 | 1.08 | |
| compile-literal | `zebra` | 1.28 | 1.62 | 1.27 | 1.49 |
| compile-alternation | five literals | 1.99 | 2.68 | 1.35 | 1.49 |
| compile-date-or-mail | as date-or-mail | 2.35 | 3.47 | 1.48 | 1.64 |
| compile-classes | a mail address with classes | 1.97 | 2.93 | 1.49 | 1.69 |
| substitute-words | `\b(\w)(\w*)\b` to `$2$1`, global | 104.7 | 180.6 | 1.72 | 1.73 |
| substitute-literal | `dog` to `cat`, global | 10.6 | 13.7 | 1.29 | 1.31 |

Each compile case includes `pcre2_code_free()`.

## Where the difference comes from

- **Groups and captures.** Each pass through a group makes a backtracking frame, as in the
  original, and a frame costs the port more. `substitute-words` runs 960 matches with two
  captures each, so it shows the same difference as `nested-groups`.
- **Compiling.** The port runs the passes of the original and produces the same byte code,
  in about 1.5 times its time.
- **Faster cases.** The port looks for the first code unit of a match, in one case or in
  both, in blocks of 32 bytes. A branch or a repeat that fails on its first character makes
  no frame, where the original makes one.
