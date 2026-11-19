#!/usr/bin/env python3
"""Records what the original compiles deep patterns to.

The test files of the original have no pattern in which the passes after
the parser go deep: a lookbehind after hundreds of groups, a chain of
groups that call one another, groups far inside one another, a long row of
optional groups after a repeat. This script builds such patterns, compiles
each in the three widths, without options and in UTF mode, by the shared
libraries of the original with their default optimizations and reads the
compiled pattern from the memory of a library. The result goes to
tests/original_deep.txt, which a test compares with the port.

Usage: original_deep.py <libpcre2-8 shared library> [output file]

The libraries of 16 and 32 bits are the ones beside the given one with
-16 and -32 in place of -8 in the name. They must be the version of the
original that the port follows, built for 64 bits with a link size of 2.
The script checks both.

A line of the output has the width, the options in hex, the pattern in
hex and the result. A result that starts with E is an error code and its offset. A
result that starts with C has, in this order: the flags and the overall
options in hex, the highest capture group, the highest back reference, the
longest lookbehind, the least length of a match, the first and the last
code unit in hex, the map of the code units that can start a match in hex
or a hyphen without a map, and the code. The code of 8 bits is in hex.
The code of 16 and 32 bits is its length in bytes and its FNV-1a hash of 64
bits in hex, with a colon between them, which keeps the file small.
"""

import ctypes
import pathlib
import struct
import sys

sys.dont_write_bytecode = True
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import original_code  # noqa: E402

ROOT = original_code.ROOT
FIRSTMAPSET = 0x00000040
UTF = 0x00080000


def fnv1a(data):
    """The FNV-1a hash of 64 bits."""
    value = 0xCBF29CE484222325
    for byte in data:
        value = ((value ^ byte) * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    return value


def chain(count, tail="(a)"):
    """Groups that each call the next one."""
    return "".join(f"((?{group + 1})a)" for group in range(1, count)) + tail


def nested(count, inside, before="(?:", after="x|y)"):
    """Groups inside one another, each at the start of its first branch."""
    for _ in range(count):
        inside = before + inside + after
    return inside


def patterns():
    """The patterns that have no limit of the original at their edge."""
    # A lookbehind after many groups, which measures none of them.
    yield "(a)" * 300 + "(?<=x)y"
    yield "(a)" * 1000 + "(?<=x)y"

    # The least length through calls, references and groups inside one
    # another, and the code units that can start a match of the last ones.
    for count in (34, 44, 100, 200):
        yield chain(count)
    yield "(a)" + "".join(f"((?{group})a)" for group in range(1, 40))
    yield "(a)" + "".join(f"(\\{group}a)" for group in range(1, 40))
    yield chain(40, "((?1)a)")
    for count in (40, 100):
        yield nested(count, "[ab]")
        yield nested(count, "a|b", "(", ")")

    # A repeat before optional groups and before groups inside one
    # another. The first ones use up the depth of the checks.
    for count in (34, 100):
        yield "a+" + "(?:b)?" * count + "c+d"
        yield "x+" + "(?:b)?" * count + "xc+d"
        yield "a+" + nested(count, "b", "(?:", "c|d)") + "c+d"
    # The depth of the checks runs out among the last repeats.
    for count in (23, 24):
        yield ("x+" + "(?:b)?" * 40 + "x") * count + "c+d" * 80

    # Lookbehinds with calls, references and groups inside one another.
    for count in (34, 100):
        yield chain(count) + "(?<=(?1))z"
        yield "(?<=" + nested(count, "a|bc") + ")z"
    yield "(a)" + "".join(f"(\\{group}a)" for group in range(1, 40)) + "(?<=\\39)z"
    yield "(?<=a(?=b" * 40 + "(?<=cd)" + "))" * 40
    # A call from the end of the chain back into it is a recursion.
    yield chain(40, "((?1)a)") + "(?<=(?1))z"
    yield chain(40, "((?20)a)") + "(?<=(?3))z"


def edges(compiled):
    """Pairs of patterns on the two sides of a limit of the original."""
    # The count of groups that the search for the least length scans. Past
    # it the pattern has no least length of its groups.
    yield edge(
        compiled,
        lambda count: chain(40) + "(?:b)" * count,
        lambda fields: fields[19] < 40,
    )
    # The count of groups that the search for the starting code units
    # scans. Past it the pattern has no map of them.
    yield edge(
        compiled,
        lambda count: nested(40, "[ab]") + "|(?:c)" * count,
        lambda fields: not fields[10] & FIRSTMAPSET,
    )


def edge(compiled, pattern, past):
    """The pattern with the highest count that is within a limit and the
    one after it. `past` tells from the header that a pattern is past the
    limit."""
    if not past(compiled(pattern(0))):
        for count in range(1, 1100):
            if past(compiled(pattern(count))):
                return pattern(count - 1), pattern(count)
    sys.exit("a limit of the original is not where it is expected")


def open_library(path, width):
    """A library of a width with its compile functions, after the checks of
    its version and link size."""
    library = ctypes.CDLL(str(path))
    config = getattr(library, f"pcre2_config_{width}")
    config.argtypes = [ctypes.c_uint32, ctypes.c_void_p]
    compile_function = getattr(library, f"pcre2_compile_{width}")
    compile_function.restype = ctypes.c_void_p
    compile_function.argtypes = [
        ctypes.c_char_p, ctypes.c_size_t, ctypes.c_uint32,
        ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_size_t), ctypes.c_void_p,
    ]
    getattr(library, f"pcre2_code_free_{width}").argtypes = [ctypes.c_void_p]

    linksize = ctypes.c_uint32(0)
    config(original_code.PCRE2_CONFIG_LINKSIZE, ctypes.byref(linksize))
    # The version is a string of code units of the width.
    version = ctypes.create_string_buffer(64 * width // 8)
    config(original_code.PCRE2_CONFIG_VERSION, version)
    text = version.raw.decode({8: "latin-1", 16: "utf-16-le", 32: "utf-32-le"}[width])
    if linksize.value != 2 or not text.startswith(original_code.VERSION):
        sys.exit(f"{path} has link size {linksize.value} and version {text.split(chr(0))[0]}")
    return library


def results_of(library, width, options):
    """The lines of the output for a width and options."""
    compile_function = getattr(library, f"pcre2_compile_{width}")
    code_free = getattr(library, f"pcre2_code_free_{width}")
    encoding = {8: "ascii", 16: "utf-16-le", 32: "utf-32-le"}[width]

    def compiled(pattern):
        """The fields of the header of a pattern with its code at their
        end, or the error code and its offset."""
        text = pattern.encode(encoding)
        errorcode = ctypes.c_int(0)
        erroroffset = ctypes.c_size_t(0)
        code = compile_function(
            text, len(pattern), options, ctypes.byref(errorcode), ctypes.byref(erroroffset), None
        )
        if not code:
            return errorcode.value, erroroffset.value
        fields = original_code.HEADER.unpack(ctypes.string_at(code, original_code.HEADER.size))
        if fields[6] != original_code.MAGIC_NUMBER:
            sys.exit("the layout of a compiled pattern is not the expected one")
        block = ctypes.string_at(code, fields[4])
        code_free(code)
        return fields + (block[fields[5] :],)

    chosen = list(patterns())
    for pair in edges(compiled):
        chosen.extend(pair)

    results = []
    for pattern in chosen:
        fields = compiled(pattern)
        if len(fields) == 2:
            result = f"E {fields[0]} {fields[1]}"
        else:
            bitmap = fields[3].hex() if fields[10] & FIRSTMAPSET else "-"
            code = fields[-1]
            code = code.hex() if width == 8 else f"{len(code)}:{fnv1a(code):016x}"
            result = (
                f"C {fields[10]:08x} {fields[8]:08x} {fields[20]} {fields[21]} {fields[18]} "
                f"{fields[19]} {fields[14]:x} {fields[15]:x} {bitmap} {code}"
            )
        results.append(f"{width} {options:08x} {pattern.encode('ascii').hex()} {result}\n")
    return results


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    path = pathlib.Path(sys.argv[1])
    output = pathlib.Path(sys.argv[2]) if len(sys.argv) > 2 else ROOT / "tests" / "original_deep.txt"
    if struct.calcsize("P") != 8:
        sys.exit("the script needs a 64-bit library")

    results = []
    for width in (8, 16, 32):
        name = path.name if width == 8 else path.name.replace("pcre2-8", f"pcre2-{width}")
        library = open_library(path.with_name(name), width)
        for options in (0, UTF):
            results.extend(results_of(library, width, options))

    output.write_text("".join(results), encoding="ascii", newline="\n")
    print(f"{len(results)} patterns written to {output}")


if __name__ == "__main__":
    main()
