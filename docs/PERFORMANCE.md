# Performance

Through the C interface the port takes 0.70 of the time of the original on a performance
core, as the geometric mean of the cases below. On an efficiency core it takes 0.74. It is
faster on literals, caseless searches, alternations, classes, greedy repeats, UTF matching
and substitution of a literal. It is slower on compiling, on nested groups, on DFA
matching and on substitution with captures.

The port follows PCRE2 10.50. The original is PCRE2 10.49 as Git for Windows ships it,
`libpcre2-8-0.dll`. It has JIT, which the benchmarks leave off. With JIT the original
matches much faster. The benchmarks leave out the native code of `pcre2-oxide-jit` too.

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
| literal | `zebra`, absent | 1.91 | 1.22 | 0.64 | 0.48 | 0.71 |
| literal-found | `labore\. The` | 0.81 | 0.76 | 0.94 | | 1.00 |
| caseless | `ZEBRA` caseless, absent | 4.94 | 1.52 | 0.31 | 0.22 | 0.35 |
| alternation | `zebra\|giraffe\|elephant` | 21.9 | 13.8 | 0.63 | 0.62 | 0.71 |
| class-scan | `[0-9]{4}-[0-9]{2}` | 2.87 | 0.81 | 0.28 | | 0.23 |
| words | `\b\w+ing\b` | 2.66 | 2.59 | 0.97 | 0.96 | 1.09 |
| date-or-mail | named groups or a mail address | 20.6 | 3.41 | 0.17 | 0.14 | 0.17 |
| backtrack | `(a\|b\|ab)*c` on 24 bytes | 0.65 | 0.66 | 1.02 | | 1.03 |
| nested-groups | `((a+)(b+))+c` | 2.18 | 2.26 | 1.03 | 1.05 | 1.14 |
| lazy-dot | `<.*?>` after 300 bytes | 0.73 | 0.75 | 1.04 | | 1.12 |
| greedy-dot | `^.*dog` on 600 bytes | 2.22 | 1.37 | 0.61 | 0.48 | 0.65 |
| utf-letters | `\p{L}+ые` | 89.7 | 12.5 | 0.14 | 0.13 | 0.17 |
| utf-caseless | `КАЛИМЕРА\|köln` caseless | 3.58 | 2.66 | 0.74 | 0.69 | 0.86 |
| dfa-alternation | `fox\|dog\|cat` with `pcre2_dfa_match()` | 0.97 | 1.04 | 1.07 | | 1.11 |
| compile-literal | `zebra` | 1.25 | 1.45 | 1.16 | 1.30 | 1.20 |
| compile-alternation | five literals | 1.93 | 2.08 | 1.08 | 1.11 | 1.12 |
| compile-date-or-mail | as date-or-mail | 2.31 | 3.17 | 1.38 | 1.50 | 1.40 |
| compile-classes | a mail address with classes | 1.95 | 2.61 | 1.34 | 1.48 | 1.30 |
| substitute-words | `\b(\w)(\w*)\b` to `$2$1`, global | 100.7 | 114.4 | 1.14 | 1.14 | 1.16 |
| substitute-literal | `dog` to `cat`, global | 10.3 | 8.02 | 0.78 | 0.76 | 0.86 |

Each compile case includes `pcre2_code_free()`.

## Where the difference comes from

- **Groups and captures.** A group with one branch runs in the place of the backtracking
  frame that the original makes for it, with the same limits and the same use of the heap.
  A group with several branches makes a frame as in the original, and a frame costs the port
  more. `nested-groups` and `substitute-words` show what is left of the difference.
- **Compiling.** The port runs the passes of the original and produces the same byte code,
  in up to 1.5 times its time.
- **UTF.** The port checks a UTF-8 subject with the check of the Rust standard library,
  which reads whole words of ASCII at once, and goes on after a run of a Unicode property.
- **Faster cases.** The port looks for the first code unit of a match, in one case or in
  both, in blocks of 32 bytes, and also for one of a few ranges such as digits. When a pattern
  starts with a repeat such as `\w+` and fails in a run of word characters, the search goes on
  after the run. A start position that fails in the simple items at the start
  of the pattern makes no frame, and neither does a branch or a repeat that fails on its
  first character. The original makes a frame for each of them.

## Memory

`maint/memory.sh` runs the test program of PCRE2 on each of its test files in each width, once
with the library of the original and once with the port in its place, under the DHAT tool of
valgrind on Linux. The workflow `memory.yml`, started by hand, runs it. Over the 90 runs with the
same output, the port takes 1.00 of the peak heap of the original, 1.02 of its total heap and
1.20 of its peak resident size, as geometric means. The resident size is larger since the
library of the port is about twice the size of the original one.

The total heap of `testinput8` is about twice that of the original in 8 and 16 bits. Its
patterns with groups nested deeper than 256 levels take blocks of the heap in the code
generator of the port, where the original uses its stack. The peak heap stays the same.
