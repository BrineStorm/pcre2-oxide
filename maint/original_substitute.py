#!/usr/bin/env python3
"""Records what the original makes of substitutions.

Usage: original_substitute.py <libpcre2-8 shared library> [output file]

The replacement strings are the ones of the `replace` modifiers in the test
files of the original, and some more that force the case of letters. Each
one is applied to a few patterns and subjects by a shared library of the
original, with several sets of options and sizes of the buffer. The result
goes to tests/original_substitute.txt.

Lines of the output, each with fields that a space separates:

    T  a replacement string. The lines are numbered from zero.
    P  compile options, pattern
    S  subject
    R  number of the replacement, options, size of the buffer, return code,
       the length that is passed back with a hyphen for an unset one, and
       the result for a return code that is no error

Numbers in hex are options. Byte strings are in hex and a hyphen stands for
an empty one.
"""

import ctypes
import pathlib
import re
import sys

sys.dont_write_bytecode = True
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import original_code  # noqa: E402

ROOT = pathlib.Path(__file__).resolve().parent.parent
TESTDATA = ROOT / "upstream" / "testdata"
INPUTS = ["testinput2", "testinput5", "testinput10"]
UNSET = 2**64 - 1

UTF = 0x00080000
UCP = 0x00020000
DUPNAMES = 0x00000040
CASELESS = 0x00000008

GLOBAL = 0x00000100
EXTENDED = 0x00000200
UNSET_EMPTY = 0x00000400
UNKNOWN_UNSET = 0x00000800
OVERFLOW_LENGTH = 0x00001000
LITERAL = 0x00008000
REPLACEMENT_ONLY = 0x00020000

# The options of a substitution with the size of its buffer.
RUNS = [
    (0, 256),
    (GLOBAL | EXTENDED, 256),
    (GLOBAL | EXTENDED | UNKNOWN_UNSET | UNSET_EMPTY, 256),
    (GLOBAL | EXTENDED | UNSET_EMPTY | OVERFLOW_LENGTH, 12),
    (EXTENDED | UNKNOWN_UNSET | REPLACEMENT_ONLY, 9),
    (GLOBAL | LITERAL, 40),
]

PATTERNS = [
    (0, rb"(a)(b)?(c)", [b"xacy acabc", b"none"]),
    (0, rb"(?<n>\w+)@(?<d>\w+)?", [b"joe@site and ANN@ end"]),
    (DUPNAMES, rb"(?<A>a)|(?<A>b)(?<B>c)?", [b"xaybcz b"]),
    (0, rb"\w+|^$", [b"foo Bar", b""]),
    (0, rb"(*MARK:hello)a(b)?|(*MARK:Bye)z", [b"ab a z"]),
    (0, rb"x*", [b"axxb"]),
    (
        UTF,
        rb"(\x{e9}A|\x{df}.|\x{1c6}\x{1c5})(\d)?",
        [b"\xc3\xa9A1 \xc3\x9f\xc3\xbc \xc7\x86\xc7\x85"],
    ),
    (UCP | CASELESS, rb"([\xe0-\xff]+)(z)?", [b"a\xe9\xff\xb5\xc0 \xdfz"]),
    (DUPNAMES, rb"(?<A>a)|(?<A>b)|(?<A>c)", [b"xcz b a"]),
    (DUPNAMES, rb"(?<A>z)?(?:(?<B>q)|(?<B>r))?(?<C>c)", [b"c rc"]),
]

EXTRA = [
    rb"\U$1\E!",
    rb"\u\L$0 x\EY",
    rb"\l\U$0\E-\u$1",
    rb"\L${1:+\UYes\E:no}Z",
    rb"<\u${n}|\U${d:-none}\Eq>",
    rb"\Uabc\Q\E$1\Edef\E$1",
    rb"\l\Uz\x{e9}\x{ff}",
    rb"[$`|$&|$'|$_|$+]",
    rb"\u\x{1c6}\U\x{df}",
    rb"${*MARK}\U${*MARK}",
    rb"$<n>$<A>\g<1>\g<n>",
    rb"\b\v\e\n\cA\o{101}\0\x41",
    # Names of groups that repeat, at the limit of the length of a name
    # and past it.
    rb"<${A}|${B}>",
    b"xx${" + b"a" * 127 + b"}",
    b"${" + b"a" * 128 + b"}",
    b"${" + b"a" * 129 + b"}",
    # Texts of conditions with quoted parts, nested texts and an end in
    # the middle of an escape.
    rb"${1:+\Qa}b\E:c}",
    rb"${1:+\Q\}x}",
    b"${1:+\\Qa\\",
    rb"${1:+a$",
    b"${1:+a\\",
    rb"${1:+<${2}>:no}",
    rb"${1:-${2:-d}x}",
    rb"${1:+\Lx:\Uy}z",
    rb"${1:-",
    rb"${1:+",
    rb"${1:",
    # Changes of case and \g at the end of the replacement.
    rb"a\u\L",
    rb"b\l\U",
    rb"\l\Ux",
    rb"\g",
    rb"\gx",
    rb"\g<1x>",
    rb"\g<n",
]


def replacements():
    """The replacement strings of the test files, without the size of the
    buffer that can start one, and the extra ones."""
    found = []
    for name in INPUTS:
        data = (TESTDATA / name).read_bytes()
        for text in re.findall(rb"replace=([^,\r\n]*)", data):
            text = re.sub(rb"^\[\d*\]", b"", text)
            if text not in found:
                found.append(text)
    return found + [text for text in EXTRA if text not in found]


def hexed(data):
    return data.hex() or "-"


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    lib = ctypes.CDLL(sys.argv[1])
    original_code.check_version(lib)
    output = (
        pathlib.Path(sys.argv[2])
        if len(sys.argv) > 2
        else ROOT / "tests" / "original_substitute.txt"
    )
    vp, sz, u32 = ctypes.c_void_p, ctypes.c_size_t, ctypes.c_uint32
    lib.pcre2_compile_8.restype = vp
    lib.pcre2_compile_8.argtypes = [
        ctypes.c_char_p, sz, u32, ctypes.POINTER(ctypes.c_int), ctypes.POINTER(sz), vp,
    ]
    lib.pcre2_code_free_8.argtypes = [vp]
    lib.pcre2_substitute_8.argtypes = [
        vp, ctypes.c_char_p, sz, sz, u32, vp, vp, ctypes.c_char_p, sz, ctypes.c_char_p,
        ctypes.POINTER(sz),
    ]

    texts = replacements()
    lines = [f"T {hexed(text)}" for text in texts]
    count = 0
    for options, pattern, subjects in PATTERNS:
        error, offset = ctypes.c_int(), ctypes.c_size_t()
        code = lib.pcre2_compile_8(
            pattern, len(pattern), options, ctypes.byref(error), ctypes.byref(offset), None
        )
        if not code:
            sys.exit(f"the pattern {pattern!r} does not compile")
        lines.append(f"P {options:x} {hexed(pattern)}")
        for subject in subjects:
            lines.append(f"S {hexed(subject)}")
            for number, text in enumerate(texts):
                for run_options, size in RUNS:
                    buffer = ctypes.create_string_buffer(size)
                    length = ctypes.c_size_t(size)
                    rc = lib.pcre2_substitute_8(
                        code, subject, len(subject), 0, run_options, None, None, text, len(text),
                        buffer, ctypes.byref(length),
                    )
                    passed = "-" if length.value == UNSET else str(length.value)
                    line = f"R {number} {run_options:x} {size} {rc} {passed}"
                    if rc >= 0:
                        line += f" {hexed(buffer.raw[: length.value])}"
                    lines.append(line)
                    count += 1
                    # A buffer that the result just fills, with and without
                    # room for the zero at its end.
                    if run_options == GLOBAL | EXTENDED and rc >= 0:
                        for exact in (length.value + 1, length.value):
                            buffer = ctypes.create_string_buffer(max(exact, 1))
                            given = ctypes.c_size_t(exact)
                            rc2 = lib.pcre2_substitute_8(
                                code, subject, len(subject), 0, run_options, None, None, text,
                                len(text), buffer, ctypes.byref(given),
                            )
                            passed = "-" if given.value == UNSET else str(given.value)
                            line = f"R {number} {run_options:x} {exact} {rc2} {passed}"
                            if rc2 >= 0:
                                line += f" {hexed(buffer.raw[: given.value])}"
                            lines.append(line)
                            count += 1
        lib.pcre2_code_free_8(code)

    output.write_text("\n".join(lines) + "\n", encoding="ascii", newline="\n")
    print(f"{len(texts)} replacements and {count} substitutions written to {output}")


if __name__ == "__main__":
    main()
