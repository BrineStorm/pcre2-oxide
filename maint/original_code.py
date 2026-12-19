#!/usr/bin/env python3
"""Records the code that the original compiles patterns to.

The patterns are the ones of the test files of the original. Each is
compiled by a shared library of the original, and the compiled pattern is
read from the memory of the library. The result goes to
tests/original_code.txt, which a test compares with the code of the port.

Usage: original_code.py [--auto-possess] <libpcre2-8 shared library> [output file]

The library must be the version of the original that the port follows,
built for 64 bits with a link size of 2. The script checks both.

The patterns are compiled without the optimizations that run after the code
generator. With --auto-possess the automatic possessification runs, and the
result goes to tests/original_possess.txt. A line of the output has the options in hex, the pattern in hex
and the result. A result that starts with E is an error code and its
offset. A result that starts with C has, in this order: the flags and the
overall options in hex, the highest capture group, the highest back
reference, the longest lookbehind, the size of an entry of the name table,
the count of names, the data between the header and the code in hex or a
hyphen, and the code in hex.
"""

import ctypes
import pathlib
import struct
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
TESTDATA = ROOT / "upstream" / "testdata"
INPUTS = ["testinput1", "testinput2", "testinput4", "testinput5"]

PCRE2_CONFIG_LINKSIZE = 3
PCRE2_CONFIG_VERSION = 11
VERSION = "10.50"


def check_version(lib, width=8):
    """Stops the script when the library is another version than the corpus.

    The corpora in tests/ come from the version of upstream/. A library of
    another version gives other answers, and a corpus made with it would make
    the tests fail or push the port towards that version.
    """
    config = getattr(lib, f"pcre2_config_{width}")
    config.argtypes = [ctypes.c_uint32, ctypes.c_void_p]
    version = ctypes.create_string_buffer(64)
    config(PCRE2_CONFIG_VERSION, version)
    text = version.value.decode()
    if not text.startswith(VERSION):
        sys.exit(f"the library has version {text}, the corpus needs {VERSION}")

# The header of a compiled pattern, pcre2_real_code of pcre2_intmodedep.h,
# without the padding at its end.
HEADER = struct.Struct("<24sQQ32sQQIIIIIIIIIIHHHHHHHHI")
HEADER_SIZE = 152
MAGIC_NUMBER = 0x50435245

OPTIONS = {
    "allow_empty_class": 0x00000001,
    "alt_bsux": 0x00000002,
    "auto_callout": 0x00000004,
    "caseless": 0x00000008,
    "dollar_endonly": 0x00000010,
    "dotall": 0x00000020,
    "dupnames": 0x00000040,
    "extended": 0x00000080,
    "firstline": 0x00000100,
    "match_unset_backref": 0x00000200,
    "multiline": 0x00000400,
    "never_ucp": 0x00000800,
    "never_utf": 0x00001000,
    "no_auto_capture": 0x00002000,
    "ucp": 0x00020000,
    "ungreedy": 0x00040000,
    "utf": 0x00080000,
    "never_backslash_c": 0x00100000,
    "alt_circumflex": 0x00200000,
    "alt_verbnames": 0x00400000,
    "extended_more": 0x01000000,
    "literal": 0x02000000,
    "match_invalid_utf": 0x04000000,
    "alt_extended_class": 0x08000000,
    "endanchored": 0x20000000,
    "anchored": 0x80000000,
}
LETTERS = {
    "i": "caseless",
    "m": "multiline",
    "n": "no_auto_capture",
    "s": "dotall",
    "x": "extended",
}
# Modifiers of the test program that do not change the compiled code.
IGNORED = {
    "B", "I", "g", "aftertext", "allaftertext", "allcaptures", "allusedtext", "altglobal",
    "bincode", "fullbincode", "global", "info", "mark", "startchar",
}
# The optimizations after the code generator are switched off.
NO_AUTO_POSSESS = 0x00004000
NO_DOTSTAR_ANCHOR = 0x00008000
NO_START_OPTIMIZE = 0x00010000
PLAIN = NO_AUTO_POSSESS | NO_DOTSTAR_ANCHOR | NO_START_OPTIMIZE


def options_of(modifiers):
    """The options for a modifier string, or None when it has a modifier
    that this script does not handle."""
    options = 0
    for field in modifiers.split(","):
        field = field.strip()
        if not field:
            continue
        if field in OPTIONS:
            options |= OPTIONS[field]
        elif field in IGNORED:
            continue
        elif all(letter in LETTERS or letter in IGNORED for letter in field):
            if "xx" in field:
                options |= OPTIONS["extended_more"]
            for letter in field:
                if letter in LETTERS:
                    options |= OPTIONS[LETTERS[letter]]
        else:
            return None
    return options


def patterns_of(data):
    """The patterns of a test file with their options."""
    for options, pattern, _ in blocks_of(data):
        yield options, pattern


def blocks_of(data):
    """The patterns of a test file with their options and the subject lines
    that follow each, up to the next empty line."""
    lines = data.split(b"\n")
    index = 0
    while index < len(lines):
        line = lines[index]
        index += 1
        first = line[:1]
        if not first or first.isalnum() or first.isspace() or first in b"#\\":
            continue
        # The pattern runs to the next delimiter that no backslash precedes.
        # It may take several lines.
        text = line[1:]
        while True:
            end = 0
            while True:
                end = text.find(first, end)
                if end < 0:
                    break
                backslashes = 0
                while end - backslashes > 0 and text[end - backslashes - 1 : end - backslashes] == b"\\":
                    backslashes += 1
                if backslashes % 2 == 0:
                    break
                end += 1
            if end >= 0 or index >= len(lines):
                break
            text += b"\n" + lines[index]
            index += 1
        if end < 0:
            continue
        pattern, modifiers = text[:end], text[end + 1 :]
        if modifiers.startswith(b"\\"):
            continue
        try:
            options = options_of(modifiers.decode("ascii"))
        except UnicodeDecodeError:
            options = None
        subjects = []
        while index < len(lines) and lines[index].strip():
            subjects.append(lines[index])
            index += 1
        if options is not None:
            yield options, pattern, subjects


def main():
    arguments = sys.argv[1:]
    possess = bool(arguments) and arguments[0] == "--auto-possess"
    if possess:
        arguments = arguments[1:]
    if not arguments:
        sys.exit(__doc__)
    library = ctypes.CDLL(arguments[0])
    default = "original_possess.txt" if possess else "original_code.txt"
    output = pathlib.Path(arguments[1]) if len(arguments) > 1 else ROOT / "tests" / default
    plain = PLAIN & ~NO_AUTO_POSSESS if possess else PLAIN

    library.pcre2_config_8.argtypes = [ctypes.c_uint32, ctypes.c_void_p]
    library.pcre2_compile_8.restype = ctypes.c_void_p
    library.pcre2_compile_8.argtypes = [
        ctypes.c_char_p, ctypes.c_size_t, ctypes.c_uint32,
        ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_size_t), ctypes.c_void_p,
    ]
    library.pcre2_code_free_8.argtypes = [ctypes.c_void_p]

    linksize = ctypes.c_uint32(0)
    library.pcre2_config_8(PCRE2_CONFIG_LINKSIZE, ctypes.byref(linksize))
    version = ctypes.create_string_buffer(64)
    library.pcre2_config_8(PCRE2_CONFIG_VERSION, version)
    if linksize.value != 2 or not version.value.decode().startswith(VERSION):
        sys.exit(f"the library has link size {linksize.value} and version {version.value.decode()}")
    if struct.calcsize("P") != 8:
        sys.exit("the script needs a 64-bit library")

    seen = set()
    results = []
    for name in INPUTS:
        for options, pattern in patterns_of((TESTDATA / name).read_bytes()):
            if (options, pattern) in seen:
                continue
            seen.add((options, pattern))

            errorcode = ctypes.c_int(0)
            erroroffset = ctypes.c_size_t(0)
            code = library.pcre2_compile_8(
                pattern, len(pattern), options | plain,
                ctypes.byref(errorcode), ctypes.byref(erroroffset), None,
            )
            if not code:
                result = f"E {errorcode.value} {erroroffset.value}"
            else:
                fields = HEADER.unpack(ctypes.string_at(code, HEADER.size))
                blocksize, code_start, magic = fields[4], fields[5], fields[6]
                if magic != MAGIC_NUMBER:
                    sys.exit("the layout of a compiled pattern is not the expected one")
                block = ctypes.string_at(code, blocksize)
                library.pcre2_code_free_8(code)
                before = block[HEADER_SIZE:code_start].hex() or "-"
                result = (
                    f"C {fields[10]:08x} {fields[8]:08x} {fields[20]} {fields[21]} {fields[18]} "
                    f"{fields[22]} {fields[23]} {before} {block[code_start:].hex()}"
                )
            results.append(f"{options:08x} {pattern.hex() or '-'} {result}\n")

    output.write_text("".join(results), encoding="ascii", newline="\n")
    print(f"{len(results)} patterns written to {output}")


if __name__ == "__main__":
    main()
