#!/usr/bin/env python3
"""Records the least length of a match that the original finds for patterns.

The patterns are the ones of the test files of the original. Each is
compiled by a shared library of the original with its default
optimizations, and the least length is read from the compiled pattern in
the memory of the library. The result goes to tests/original_minlength.txt,
which a test compares with the least length of the port.

Usage: original_minlength.py <libpcre2-8 shared library> [output file]

The library must be the version of the original that the port follows,
built for 64 bits with a link size of 2. The script checks both.

A line of the output has the options in hex, the pattern in hex and the
result. A result of E is a pattern that the original refuses. A result
that starts with L has the least length and then the letter M when the
original made a map of the code units that can start a match, or a hyphen.
Such a map makes the least length one or more.
"""

import ctypes
import pathlib
import struct
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import original_code  # noqa: E402

ROOT = original_code.ROOT
TESTDATA = original_code.TESTDATA

# The flag of a compiled pattern that has a map of starting code units.
FIRSTMAPSET = 0x00000040


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    library = ctypes.CDLL(sys.argv[1])
    if len(sys.argv) > 2:
        output = pathlib.Path(sys.argv[2])
    else:
        output = ROOT / "tests" / "original_minlength.txt"

    library.pcre2_config_8.argtypes = [ctypes.c_uint32, ctypes.c_void_p]
    library.pcre2_compile_8.restype = ctypes.c_void_p
    library.pcre2_compile_8.argtypes = [
        ctypes.c_char_p, ctypes.c_size_t, ctypes.c_uint32,
        ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_size_t), ctypes.c_void_p,
    ]
    library.pcre2_code_free_8.argtypes = [ctypes.c_void_p]

    linksize = ctypes.c_uint32(0)
    library.pcre2_config_8(original_code.PCRE2_CONFIG_LINKSIZE, ctypes.byref(linksize))
    version = ctypes.create_string_buffer(64)
    library.pcre2_config_8(original_code.PCRE2_CONFIG_VERSION, version)
    if linksize.value != 2 or not version.value.decode().startswith(original_code.VERSION):
        sys.exit(f"the library has link size {linksize.value} and version {version.value.decode()}")
    if struct.calcsize("P") != 8:
        sys.exit("the script needs a 64-bit library")

    seen = set()
    results = []
    for name in original_code.INPUTS:
        data = (TESTDATA / name).read_bytes()
        for options, pattern in original_code.patterns_of(data):
            if (options, pattern) in seen:
                continue
            seen.add((options, pattern))

            errorcode = ctypes.c_int(0)
            erroroffset = ctypes.c_size_t(0)
            code = library.pcre2_compile_8(
                pattern, len(pattern), options,
                ctypes.byref(errorcode), ctypes.byref(erroroffset), None,
            )
            if not code:
                result = "E"
            else:
                fields = original_code.HEADER.unpack(
                    ctypes.string_at(code, original_code.HEADER.size)
                )
                library.pcre2_code_free_8(code)
                if fields[6] != original_code.MAGIC_NUMBER:
                    sys.exit("the layout of a compiled pattern is not the expected one")
                mapped = "M" if fields[10] & FIRSTMAPSET else "-"
                result = f"L {fields[19]} {mapped}"
            results.append(f"{options:08x} {pattern.hex() or '-'} {result}\n")

    output.write_text("".join(results), encoding="ascii", newline="\n")
    print(f"{len(results)} patterns written to {output}")


if __name__ == "__main__":
    main()
