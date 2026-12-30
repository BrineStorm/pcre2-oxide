# AI Disclosure

This document describes the use of AI tools in the development of this project.

## What this project contains

This is a port of the PCRE2 library to Rust. It consists of **source code** for the library,
its C interface, `pcre2grep` and the test program `pcre2test`, plus **tests**, **maintenance
scripts** and **documentation**. The library calls no AI model and ships no AI-generated data.
Its Unicode tables come from the data files of Unicode through a script.

## AI tool usage by asset type

| Asset type | AI used | Contribution and Scope | AI Tools used |
|------------|---------|------------------------|---------------|
| Library code | Yes | Ported by AI from the C sources of PCRE2 10.50, function by function. The generator of native code was also written by AI and has parts adapted from FerricPHP by Remo Laubacher, who also contributed a faster compilation of plain text. The developer set the scope, the rules and every design decision | Claude Opus 5.5, Claude Opus 5.6, Claude Fable 5.2 |
| Tests and tools | Yes | The test driver, the fuzzer and the scripts that compare the port with the original library were written by AI | Claude Opus 5.5, Claude Opus 5.6, Claude Fable 5.2 |
| Code review | Yes | Separate AI agents reviewed the code every few commits and at each milestone, and the findings were fixed in their own commits | Claude Opus 5.5, Claude Opus 5.6, Claude Fable 5.2 |
| Documentation | Yes | README, guides and code comments were written by AI and edited by the developer | Claude Opus 5.5, Claude Opus 5.6, Claude Fable 5.2 |
| Test data and licences | No | The test files, `LICENCE.md` and `AUTHORS.md` of PCRE2 are copied unchanged | |

## How the result is checked

AI output is only as good as its checks, so every claim of correctness rests on the original.

- The test files of PCRE2 10.50 pass byte for byte in all three widths.
- The compiled code of over 4000 patterns matches the code of the original library.
- A fuzzer compares random patterns and subjects with the original library several times
  a day.
- The C interface passes its tests under Miri.

Bugs that slip through these checks are welcome in the
[issues](https://github.com/BrineStorm/pcre2-oxide/issues).
