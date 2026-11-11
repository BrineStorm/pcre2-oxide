# pcre2-rs

A port of the PCRE2 regular expression library to pure Rust. Work in progress.

The port follows PCRE2 10.49 and aims for identical behaviour, including the compiled pattern
format, error codes and error offsets. Correctness is checked against the test suite of the
original.

## Status

See [STATUS.md](STATUS.md).

## Scope

- The 8-bit library with pattern compilation, `pcre2_match`, `pcre2_dfa_match`, UTF-8 and
  Unicode properties, substitution, callouts, serialization and pattern conversion.
- A test driver compatible with `pcre2test`.

JIT is outside the scope of the port.

## Running the tests

The test data comes from the original repository, cloned into `upstream/`.

```sh
git clone --depth 1 --branch pcre2-10.49 -c core.autocrlf=false https://github.com/PCRE2Project/pcre2 upstream
cargo test
```

## Licence

BSD-3-Clause WITH PCRE2-exception, the same as the original. See [LICENCE.md](LICENCE.md) and
[AUTHORS.md](AUTHORS.md).
