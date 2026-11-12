#!/usr/bin/env python3
"""Records what the original finds about where a match can start.

The patterns are the ones of the test files of the original. Each is
compiled by a shared library of the original with its default
optimizations, and the results of the passes after the code generator and
of the study are read from the compiled pattern in the memory of the
library. The result goes to tests/original_study.txt, which a test compares
with the port.

Usage: original_study.py <libpcre2-8 shared library> [output file]

The library must be the version of the original that the port follows,
built for 64 bits with a link size of 2. The script checks both.

A line of the output has the options in hex, the pattern in hex and the
result. A result of E is a pattern that the original refuses. A result that
starts with S has, in this order: the least length of a match, the flags of
the start of a match in hex, the first and the last code unit in hex, A for
an anchored pattern or a hyphen, and the map of the code units that can
start a match in hex, or a hyphen without a map.
"""

import ctypes
import pathlib
import struct
import sys

sys.dont_write_bytecode = True
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import original_code  # noqa: E402

ROOT = original_code.ROOT
TESTDATA = original_code.TESTDATA

# The flags of the start of a match: FIRSTSET, FIRSTCASELESS, FIRSTMAPSET,
# LASTSET, LASTCASELESS and STARTLINE.
START_FLAGS = 0x000003F0
FIRSTMAPSET = 0x00000040
ANCHORED = 0x80000000


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    library = ctypes.CDLL(sys.argv[1])
    output = pathlib.Path(sys.argv[2]) if len(sys.argv) > 2 else ROOT / "tests" / "original_study.txt"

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
                flags = fields[10] & START_FLAGS
                anchored = "A" if fields[8] & ANCHORED else "-"
                bitmap = fields[3].hex() if flags & FIRSTMAPSET else "-"
                result = (
                    f"S {fields[19]} {flags:x} {fields[14]:x} {fields[15]:x} {anchored} {bitmap}"
                )
            results.append(f"{options:08x} {pattern.hex() or '-'} {result}\n")

    output.write_text("".join(results), encoding="ascii", newline="\n")
    print(f"{len(results)} patterns written to {output}")


if __name__ == "__main__":
    main()
