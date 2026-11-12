#!/usr/bin/env python3
"""Compares the expectations of unit tests with a library of the original.

Usage: check_expectations.py <libpcre2-8 shared library> <Rust file>...

The script reads asserts whose first argument is a call with a pattern as a
byte string, such as

    assert_eq!(parse(b"(?C256)ab"), Err((ERR38, 6)));
    assert_eq!(checked_with(b"(?<=a\\C)", PCRE2_UTF), Err((ERR36, 0)));
    assert_eq!(lengths(b"(?<=a{3})"), Ok((3, FIXED)));
    assert_eq!(max_lookbehind(b"(?<=abc)|(?<=de)"), 3);

and compiles each pattern with the library. An expected error must be the
error code and offset that the library reports. For an expected success
the script prints a note when the library fails, which is fine for a
pattern that the tested pass accepts and a later pass of the original
refuses. An expected `max_lookbehind` must be what the library reports.

A call with options is checked when all of them are known by name here.
A call with extra options is skipped, because they need a compile context,
and so is a call of a helper that takes a number, such as a limit.
"""

import ctypes
import re
import sys

OPTIONS = {
    "PCRE2_ALLOW_EMPTY_CLASS": 0x00000001,
    "PCRE2_AUTO_CALLOUT": 0x00000004,
    "PCRE2_CASELESS": 0x00000008,
    "PCRE2_DUPNAMES": 0x00000040,
    "PCRE2_EXTENDED": 0x00000080,
    "PCRE2_MATCH_UNSET_BACKREF": 0x00000200,
    "PCRE2_UCP": 0x00020000,
    "PCRE2_UTF": 0x00080000,
    "PCRE2_NO_UTF_CHECK": 0x40000000,
}
PCRE2_INFO_MAXLOOKBEHIND = 15


def unescape(text):
    """The bytes of a Rust byte string literal."""
    simple = {"n": 10, "t": 9, "r": 13, "0": 0, "\\": 92, '"': 34, "'": 39}
    out = bytearray()
    i = 0
    while i < len(text):
        if text[i] != "\\":
            out.append(ord(text[i]))
            i += 1
        elif text[i + 1] == "x":
            out.append(int(text[i + 2 : i + 4], 16))
            i += 4
        else:
            out.append(simple[text[i + 1]])
            i += 2
    return bytes(out)


def options_of(text):
    """The value of an options expression, or None when a name is unknown."""
    if text is None:
        return 0
    value = 0
    for name in text.replace("\n", " ").split("|"):
        name = name.strip()
        if name == "0":
            continue
        if name not in OPTIONS:
            return None
        value |= OPTIONS[name]
    return value


def main():
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    library = ctypes.CDLL(sys.argv[1])
    library.pcre2_compile_8.restype = ctypes.c_void_p
    library.pcre2_compile_8.argtypes = [
        ctypes.c_char_p, ctypes.c_size_t, ctypes.c_uint32,
        ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_size_t), ctypes.c_void_p,
    ]
    library.pcre2_code_free_8.argtypes = [ctypes.c_void_p]
    library.pcre2_pattern_info_8.argtypes = [ctypes.c_void_p, ctypes.c_uint32, ctypes.c_void_p]

    def compile_(pattern, options, info=None):
        errorcode = ctypes.c_int(0)
        erroroffset = ctypes.c_size_t(0)
        code = library.pcre2_compile_8(
            pattern, len(pattern), options,
            ctypes.byref(errorcode), ctypes.byref(erroroffset), None,
        )
        if not code:
            return (errorcode.value, erroroffset.value)
        value = None
        if info is not None:
            out = ctypes.c_uint32(0)
            library.pcre2_pattern_info_8(code, info, ctypes.byref(out))
            value = out.value
        library.pcre2_code_free_8(code)
        return ("ok", value)

    string = r'b"((?:[^"\\]|\\.)*)"'
    call = r"(\w+)\(\s*" + string + r"\s*(?:,\s*([A-Za-z0-9_| \n]+?))?(?:,\s*(\w+))?\s*,?\s*\)"
    tail = r"(?:\s*\.map\([^)]*\))?\s*,\s*"
    expected = r"(Err\(\(ERR(\d+), (\d+)\)\)|Ok\(|items\(|(\d+)\s*\))"

    checked = skipped = different = 0
    for path in sys.argv[2:]:
        source = open(path, encoding="utf-8").read()
        for found in re.finditer(call + tail + expected, source):
            name, text, options_text, extra = found.group(1, 2, 3, 4)
            pattern = unescape(text)
            options = options_of(options_text)
            # A number as the second argument of a helper whose name does
            # not end in _with is no options value, for example a limit.
            numeric = options_text is not None and options_text.strip().isdigit()
            if numeric and not name.endswith("_with"):
                options = None
            if options is None or extra not in (None, "0"):
                skipped += 1
                continue
            checked += 1
            if found.group(6) is not None:
                want = (100 + int(found.group(6)), int(found.group(7)))
                got = compile_(pattern, options)
                if got != want:
                    different += 1
                    print(f"{path}: {name} {pattern!r} {options:#x}: the test has {want}, the library {got}")
            elif found.group(8) is not None and name == "max_lookbehind":
                got = compile_(pattern, options, PCRE2_INFO_MAXLOOKBEHIND)
                if got != ("ok", int(found.group(8))):
                    different += 1
                    print(f"{path}: {name} {pattern!r}: the test has {found.group(8)}, the library {got}")
            else:
                got = compile_(pattern, options)
                if got[0] != "ok":
                    print(f"{path}: note, {pattern!r} {options:#x} parses in the test, the library gives {got}")

    print(f"{checked} checked, {skipped} skipped, {different} different")
    sys.exit(1 if different else 0)


if __name__ == "__main__":
    main()
