# What the port adds to PCRE2

The port gives the results of PCRE2 10.50. This file lists what it has beyond the original.
[STATUS.md](STATUS.md) has the exact differences in behaviour and the known gaps, and
[PERFORMANCE.md](PERFORMANCE.md) compares the speed.

## Safety

- The library, its Rust interface and `pcre2grep` are free of `unsafe` code. Only the crates
  of the C interface and the one with native code use it.
- A deserialized pattern is checked before its first use, and damaged data gives an error.
  The original trusts the data.
- Deeply nested groups and nested calls of the DFA matcher use the heap past the first
  levels, so they do not exhaust the stack.
- With `PCRE2_NO_UTF_CHECK` a search of invalid UTF stays inside the subject.
- Five functions of the C interface that read match data accept a null pointer.

## Interface

- `Regex` and `RegexBuilder` give Rust programs iterators over matches and captures, groups
  by name, replacement and errors with the numbers and offsets of PCRE2.
- A subject can be split at the matches, and a Rust function can make the replacement of each
  match.
- A text can be searched while it comes in, from a reader or part by part. The matches are the
  ones of the whole text, and the search keeps only the text that it still needs. With the
  partial matches of the original the caller has to join the parts, and some patterns give
  other results, as `pcre2partial` explains.
- A callout can be a Rust closure.
- A search can have a timeout, and another thread can stop it while it runs. In the original
  the caller has to do this in a callout.
- A work limit counts the steps of the whole search. The match limit of PCRE2 counts anew at
  each start position, so the time of a search under it grows with the subject. The work of a
  usual search can be measured to choose the limit.
- A search can remember the places where the rest of the pattern failed, in a memory of a
  chosen size. A pattern such as `(?:a|a)+b`, whose time doubles with each character in PCRE2,
  then comes to its end. It is off by default and has no effect on patterns with back
  references, recursion, conditions or verbs.
- `raw` has the 8-, 16- and 32-bit libraries as one generic interface.
- `pcre2-oxide-compat` replaces the `pcre2` crate without changes to the code that uses it.

## Building

- Cargo builds everything without a C compiler, and the library runs on WebAssembly.
- The crates have no dependencies outside the standard library.

## Speed

- Replacing all matches of a caseless pattern takes time in proportion to the length of the
  subject. In the original it grows with the square of the length when one case of the first
  character is absent. On a subject of 400 KB of the letter `a` the port took 0.03 seconds
  and PCRE2 10.49 took 3 seconds.
- With `PCRE2_MATCH_INVALID_UTF` the same replacement checks the subject once for all the
  matches. On 100 KB the port took 0.007 seconds and PCRE2 10.49 took 2 seconds.
- Both cases compare the matchers without JIT.

## pcre2grep on Windows

- Arguments and file names are in Unicode, so every file can be named.
- Files with a full path longer than 260 characters open.
- `.gz` and `.bz2` files are read without zlib and libbz2.
