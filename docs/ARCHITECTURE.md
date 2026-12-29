# Architecture

How the port maps onto PCRE2 10.50. The modules follow the files of the original, so a fix
from a new version of PCRE2 goes into the module with the same name.

## Main differences

In the port column green is the same as the original, and yellow gives the same results with
another design inside.

```mermaid
flowchart LR
  subgraph C["Original, C"]
    o1["Opcodes and layout from HACKING"]
    o2["match limit, depth limit, heap limit"]
    o3["Recursion on the C stack"]
    o4["The C sources built three times with macros"]
    o5["The pcre2 crate wraps the C code"]
    o6["pcre2test runs as a process for each test file"]
    o7["sljit compiles a pattern to machine code"]
  end
  subgraph R["Port, Rust"]
    p1["The same opcodes, layout, error codes and offsets"]
    p2["The same limits, triggered at the same points"]
    p3["Lists that grow with the depth"]
    p4["One generic implementation over U: CodeUnit"]
    p5["Regex, and the API of the pcre2 crate 0.2.11"]
    p6["The driver runs as a function inside the test process"]
    p7["Cranelift compiles a pattern to machine code in pcre2-oxide-jit"]
  end
  o1 -- "compiled code" --> p1
  o2 -- "limits" --> p2
  o3 -- "deep patterns" --> p3
  o4 -- "widths 8, 16, 32" --> p4
  o5 -- "Rust API" --> p5
  o6 -- "test driver" --> p6
  o7 -- "JIT" --> p7
  classDef c fill:#e8edff,stroke:#3d5bd9,color:#1b2230
  classDef same fill:#e2f4e9,stroke:#1f8a4c,color:#1b2230
  classDef other fill:#fbf0d6,stroke:#9a6a00,color:#1b2230
  class o1,o2,o3,o4,o5,o6,o7 c
  class p1,p2 same
  class p3,p4,p5,p6,p7 other
```

## Crates

| Crate | Folder | Role |
|---|---|---|
| pcre2-oxide | crates/pcre2 | The core. Regex for Rust, the functions of pcre2.h in module raw |
| pcre2-oxide-compat | crates/pcre2-compat | The API of the pcre2 crate 0.2.11 |
| pcre2 (patch) | crates/pcre2-patch | The compat crate under the name pcre2 for [patch.crates-io] |
| pcre2-oxide-jit | crates/pcre2-jit | Native code for patterns, made with Cranelift |
| pcre2-oxide-sys | crates/pcre2-capi | The C ABI of pcre2.h and pcre2posix.h, with unsafe like pcre2-oxide-jit |
| pcre2-oxide-sys-cdylib | crates/pcre2-dll | Builds the C ABI as pcre2.dll or libpcre2.so |
| pcre2test | crates/pcre2test | The test driver and the fuzzer |
| pcre2grep | crates/pcre2grep | pcre2grep with its own gzip and bzip2 decoders |

## Compiling a pattern

| Stage | Original, pcre2_compile.c | Port, compile/ |
|---|---|---|
| Parse into META codes | parse_regex() | parse.rs and the other parse_ files, meta.rs |
| Lengths of lookbehinds | check_lookbehinds() | lookbehind.rs |
| Pass 1, length of the code | compile_regex() with lengthptr | generate.rs |
| Pass 2, opcodes | compile_regex(), compile_branch() | generate.rs, class.rs, repeat.rs, cgroup.rs |
| Possessive repeats | pcre2_auto_possess.c | auto_possess.rs |
| Anchoring, first and required code unit | end of pcre2_compile() | anchor.rs |
| Minimum length, start bits | pcre2_study.c | study.rs, study/ |

## Matching

pcre2_match.c maps to match.rs and match/. The loop over start positions is the same. The
engine in match/engine.rs keeps the backtracking frames of the original in a heap vector with
the same layout, so the three limits trigger where they do in the original. The opcodes are
split into files by group, such as repeat_char.rs, assert.rs and recurse.rs.

## Native code

The crate pcre2-oxide-jit turns a compiled pattern into machine code with Cranelift, where the
original uses sljit. The core makes a program of the opcodes, and the code generator emits one
function from it. A match runs each try in that function and keeps the start positions, the
limits and the vector of offsets of the interpreter, so it returns the same results. A pattern
or a match that the code does not cover runs in the interpreter, such as a call of a
group that every match comes to, a lookbehind of varying length or a partial match. So does a
search in UTF that comes to a character whose properties the code does not know.

| Part | File |
|---|---|
| The hook for native code and the short call | crates/pcre2/src/match/native.rs, direct.rs, direct/lean.rs |
| The program of a pattern | crates/pcre2/src/match/program.rs |
| Code for each group of opcodes | crates/pcre2-jit/src/emit/ |
| Backtracking in the code | crates/pcre2-jit/src/emit/tries.rs |
| The call into the code, executable memory | crates/pcre2-jit/src/call.rs, exec.rs |

`jit()` compiles at once, as pcre2_jit_compile() does. `jit_when_hot()` waits until the
searches of the pattern have looked at 64 KiB of text, and more for a large pattern.

## Files of the original

| Original, src/ | Port, crates/pcre2/src/ |
|---|---|
| pcre2_compile.c, pcre2_compile_class.c, pcre2_compile_cgroup.c | compile.rs, compile/ |
| pcre2_auto_possess.c | auto_possess.rs |
| pcre2_study.c | study.rs, study/ |
| pcre2_match.c, pcre2_match_next.c | match.rs, match/, match_next.rs |
| pcre2_dfa_match.c | dfa_match.rs, dfa_match/ |
| pcre2_match_data.c | match_data.rs, match_data/ |
| pcre2_substitute.c, pcre2_substring.c | substitute.rs, substring.rs |
| pcre2_serialize.c | serialize.rs, with code_check.rs for loaded code |
| pcre2_convert.c | convert.rs |
| pcre2_context.c, pcre2_config.c, pcre2_pattern_info.c | context.rs, config.rs, pattern_info.rs |
| pcre2_ucd.c | ucd.rs, ucd/, generated by a script |
| pcre2_xclass.c, pcre2_extuni.c, pcre2_script_run.c | xclass.rs, extuni.rs, script_run.rs |
| pcre2_tables.c, pcre2_maketables.c | tables.rs |
| pcre2_valid_utf.c, pcre2_ord2utf.c | utf.rs, code_unit.rs |
| pcre2_newline.c, pcre2_find_bracket.c, pcre2_error.c | newline.rs, find_bracket.rs, error.rs |
| pcre2posix.c | posix.rs |
| pcre2_jit_compile.c, sljit | the crate pcre2-oxide-jit, made another way |
| pcre2test.c, pcre2grep.c | the crates pcre2test and pcre2grep |
| | regex.rs and regex/ with the Regex type, only in the port |

## Checks

cargo test runs every test file of the original through the driver and compares the output
with testoutputN byte for byte. tests/PASSING.txt lists the passing tests. The corpora
tests/original_*.txt contain the answers of the original library for its own patterns, and
the scripts in maint/ write them and run the fuzzer against the original. See the README for
the platforms.
