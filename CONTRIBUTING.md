# Contributing

## Building and testing

The tests read the test files of the original release, cloned into `upstream/`. Line endings
must stay as they are in the repository, so the clone turns off their conversion. The
whole workspace needs Rust 1.95.

```sh
git clone --depth 1 --branch pcre2-10.50 -c core.autocrlf=false https://github.com/PCRE2Project/pcre2 upstream
cargo test
```

`cargo test -- --nocapture` prints the count of passing tests for each test file.
`tests/PASSING.txt` records the passing tests. A recorded test that fails makes the run fail,
and the tests add new passes to the record.

A change passes these checks before it is merged.

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

On Linux `testinput3` needs the `fr_FR` locale in ISO-8859-1. `maint/test3_linux.sh` compares
it with the test program of the original built there.

## Code

- The modules follow the source files of the original, and a comment names the place in the
  original that a piece of code follows, such as `pcre2_match.c, OP_BRA`. A fix from a new
  release of PCRE2 then goes to the same place.
- The compiled code is the code of the original down to the opcodes, as the tests print it.
- The library never panics on any pattern or subject.
- The Unicode tables come from `maint/unicode_tables.py` and are never edited by hand.

## The libraries of the original

The scripts in `maint/` compare the port with the libraries of the original 10.50 through
`ctypes` and write the corpora in `tests/original_*.txt`. They need Python 3 and the
64-bit libraries of the original with a link size of 2, such as the ones in the MSYS2
package `mingw-w64-ucrt-x86_64-pcre2`. `maint/abi_check.py` and `maint/original_memory.py`
look for them in `oracle-dll/` by default, which Git ignores, and the other scripts take their
path.

- `libpcre2-8-0.dll`, `libpcre2-16-0.dll`, `libpcre2-32-0.dll` and `libpcre2-posix-3.dll`
- `pcre2test.exe` for `maint/driver_check.sh` and `maint/original_driver.py`

The header of each script gives its usage. `maint/perf_bench.py` also needs
[pyperf](https://pypi.org/project/pyperf/).
