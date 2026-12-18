# Performance

Through the C interface the port takes 0.91 of the time of the original on a performance
core, as the geometric mean of the cases below. On an efficiency core it takes 0.97. It is
faster on literals, caseless searches, alternations, greedy repeats, word scans and
substitution of a literal. It is slower on compiling, on caseless UTF matching, on nested
groups and on DFA matching, and on an efficiency core also on Unicode properties.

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
| literal | `zebra`, absent | 1.87 | 1.37 | 0.73 | 0.60 | 0.81 |
| literal-found | `labore\. The` | 0.80 | 0.77 | 0.96 | | 0.94 |
| caseless | `ZEBRA` caseless, absent | 4.95 | 1.44 | 0.29 | 0.19 | 0.32 |
| alternation | `zebra\|giraffe\|elephant` | 23.4 | 13.2 | 0.57 | 0.55 | 0.64 |
| class-scan | `[0-9]{4}-[0-9]{2}` | 2.91 | 2.70 | 0.93 | 0.90 | 0.97 |
| words | `\b\w+ing\b` | 2.77 | 2.52 | 0.91 | 0.88 | 1.00 |
| date-or-mail | named groups or a mail address | 21.1 | 20.6 | 0.98 | 0.98 | 1.02 |
| backtrack | `(a\|b\|ab)*c` on 24 bytes | 0.66 | 0.67 | 1.02 | | 1.03 |
| nested-groups | `((a+)(b+))+c` | 2.21 | 2.34 | 1.06 | 1.07 | 1.10 |
| lazy-dot | `<.*?>` after 300 bytes | 0.74 | 0.76 | 1.03 | | 1.02 |
| greedy-dot | `^.*dog` on 600 bytes | 2.25 | 1.37 | 0.61 | 0.46 | 0.61 |
| utf-letters | `\p{L}+ые` | 93.0 | 88.3 | 0.95 | 0.95 | 1.23 |
| utf-caseless | `КАЛИМЕРА\|köln` caseless | 3.66 | 4.68 | 1.28 | 1.32 | 1.15 |
| dfa-alternation | `fox\|dog\|cat` with `pcre2_dfa_match()` | 0.99 | 1.06 | 1.08 | | 1.08 |
| compile-literal | `zebra` | 1.27 | 1.47 | 1.16 | 1.27 | 1.32 |
| compile-alternation | five literals | 1.97 | 2.43 | 1.23 | 1.32 | 1.32 |
| compile-date-or-mail | as date-or-mail | 2.36 | 3.16 | 1.34 | 1.44 | 1.45 |
| compile-classes | a mail address with classes | 1.97 | 2.58 | 1.31 | 1.43 | 1.41 |
| substitute-words | `\b(\w)(\w*)\b` to `$2$1`, global | 104.4 | 107.3 | 1.03 | 1.03 | 1.10 |
| substitute-literal | `dog` to `cat`, global | 10.7 | 7.82 | 0.73 | 0.72 | 0.82 |

Each compile case includes `pcre2_code_free()`.

## Where the difference comes from

- **Groups and captures.** A group with one branch runs in the place of the backtracking
  frame that the original makes for it, with the same limits and the same use of the heap.
  A group with several branches makes a frame as in the original, and a frame costs the port
  more. `nested-groups` and `substitute-words` show what is left of the difference.
- **Compiling.** The port runs the passes of the original and produces the same byte code,
  in up to 1.5 times its time.
- **UTF.** Caseless UTF matching takes 1.3 times the time of the original on a performance
  core and 1.15 times on an efficiency core. Unicode properties take 0.95 and 1.2 times the time.
- **Faster cases.** The port looks for the first code unit of a match, in one case or in
  both, in blocks of 32 bytes, and also for one of a few ranges such as digits. When a pattern
  starts with a repeat such as `\w+` and fails in a run of word characters, the search goes on
  after the run. A start position that fails in the simple items at the start
  of the pattern makes no frame, and neither does a branch or a repeat that fails on its
  first character. The original makes a frame for each of them.

## Memory

`maint/memory.sh` runs the test program of PCRE2 on each of its test files in each width, once
with the library of the original and once with the port in its place, under the DHAT tool of
valgrind on Linux. The workflow `memory.yml` runs it on each push. Over the 90 runs with the
same output, the port takes 1.00 of the peak heap of the original, 1.02 of its total heap and
1.20 of its peak resident size, as geometric means. The resident size is larger since the
library of the port is about twice the size of the original one.

The total heap of `testinput8` is about twice that of the original in 8 and 16 bits. Its
patterns with groups nested deeper than 256 levels take blocks of the heap in the code
generator of the port, where the original uses its stack. The peak heap stays the same.
