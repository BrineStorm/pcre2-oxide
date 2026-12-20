#!/usr/bin/env python3
"""Writes tests/regressions.txt, the cases that the reviews and the fuzzing
found, with the answers of the original.

Usage: regressions.py <libpcre2-8 shared library>

A case is a pattern with compile options and a subject with match options,
or a pattern conversion, as in maint/fuzz.py. The original answers through
its shared library. The test `regressions` of the driver runs the cases on
the port and compares the answers. A case from target/fuzz/findings.txt can
be added to RAW as it is printed there.
"""

import pathlib
import sys

sys.dont_write_bytecode = True
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import fuzz  # noqa: E402

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "tests" / "regressions.txt"

UTF, UCP, CASELESS, MULTILINE, FIRSTLINE = 0x80000, 0x20000, 0x8, 0x400, 0x100
PARTIAL_HARD, PARTIAL_SOFT = 0x20, 0x10
NO_AUTO_POSSESS = 0x4000
AUTO_CALLOUT, MATCH_INVALID_UTF = 0x4, 0x4000000
GLOB, GLOB_NO_WILD_SEPARATOR, POSIX_BASIC = 0x10, 0x30, 0x04

CASES = [
    # Repeats of \R, \h and the lazy dot near the end of the subject.
    (0, rb"x\r\R{0,2}\nz", 0, b"x\r\nz"),
    (0, rb"a.+?b", 0, b"ax\nb"),
    (0, rb"(*CRLF)a.+?(?<=\r)", PARTIAL_HARD, b"ax\r"),
    (0, rb"a\R*", PARTIAL_HARD, b"a\r"),
    (0, rb"a\h{2}|a", 0, b"a x"),
    (0, rb"a\R{2}|a", 0, b"a\nx"),
    # Caseless negative classes with and without UTF.
    (UTF | CASELESS, rb"a[^\x{e9}]+", 0, "abÉ".encode()),
    (UCP | CASELESS, rb"a[^\xe9]+", 0, b"ab\xc9"),
    # \C, (*ACCEPT) and nested lookbehinds.
    (UTF, rb"[^a]+\C", 0, "ĀĀ".encode()),
    (0, rb"(a(*ACCEPT)|)*+b", 0, b"ab"),
    (0, rb"a(?!b(*ACCEPT)c)", 0, b"ab"),
    (UTF, rb"(?<=(?<=ab)c)d", 0, b"abcd"),
    (0, rb"(?<=(?<=ab)c)d", 0, b"abcd"),
    (UTF, rb"(?<=[^\x{100}]b?)c", 0, "Āxc".encode()),
    # A group that ends before it starts, after \C in UTF mode.
    (UTF, rb"\C([^a]+)(?=\x{2028})\1", 0, " ".encode()),
    (UTF | CASELESS, rb"a\C([^a]+)(?=\x{2028})\1*", 0, "a ".encode()),
    (UTF, rb"\C(*sr:[^a]+)(?=\x{2028})", 0, " ".encode()),
    # A repeated reference to such a group steps forward until the limit.
    (UTF, rb"(?:(\C{1,3})+?)?\1?^", 0, "\U0001f600\U0001f600".encode()),
    (UTF, rb"(?:(\C{1,3})+?)?\1?^", PARTIAL_HARD, "\U0001f600\U0001f600".encode()),
    (UTF | CASELESS, rb"(?:(\C{1,3})+?)?\1?^", 0, "\U0001f600\U0001f600".encode()),
    (UTF | CASELESS, rb"(?:(\C{1,3})+?)?\1*^", 0, "\U0001f600\U0001f600".encode()),
    (UTF, rb"(?:(\C{1,3})+?)?\1*?^", 0, "\U0001f600\U0001f600".encode()),
    (UTF | 0x10, rb"(?:(\C{1,3})+?)?\1?$", 0, "\U0001f600\U0001f600".encode()),
    (UTF, rb"a\C\x{100}", 0, "aĀ".encode()),
    (UTF, rb"a\C\x{100}", 0, "abĀ".encode()),
    # Deep nesting for the study.
    (0, rb"(?:a?){0,400}b", 0, b"aab"),
    (0, rb"(?:a|b)" * 1000 + rb"c", 0, b"a" * 1000 + b"c"),
    (0, rb"(?:a|b)" * 1001 + rb"c", 0, b"a" * 1001 + b"c"),
    (0, rb"a*" + rb"(?:b|c)" * 500 + rb"d", 0, b"a" + b"b" * 500 + b"d"),
    # The optimizations of the start.
    (0, rb"^(*MARK:A)\d+C", 0, b"1" * 4999 + b"C"),
    (0, rb"^(*MARK:A)\d+C", 0, b"1" * 5000 + b"C"),
    (0, rb"^(*MARK:A)\d+C", 0, b"1" * 5000),
    (MULTILINE, rb"(*CRLF)^a", 0, b"x\r\na"),
    (MULTILINE, rb"(*CRLF)^a", 0, b"x\ra\r\na"),
    (MULTILINE, rb"(*ANYCRLF)^b", 0, b"a\r\nb"),
    (FIRSTLINE, rb"b", 0, b"a\nb"),
    (FIRSTLINE, rb"a\nb|c", 0, b"x\nc"),
    (0, rb"abcd", PARTIAL_HARD, b"xab"),
    (0, rb"[xy]abc", PARTIAL_SOFT, b"zzya"),
    (0, rb"(?=x)\R", 0, b"x\n"),
    (UCP, rb"[kK]x", 0, "Kx".encode()),
    (UCP | UTF, rb"[kK]x", 0, "Kx".encode()),
    (CASELESS, rb"(?=(*sr:a))\w", 0, b"A"),
    (CASELESS, rb"(?-i:a)b|A", 0, b"aB"),
    # The automatic possessification with UCP.
    (UCP, rb"_+\w", 0, b"___"),
    (UCP, rb"\t+\s", 0, b"\t\t\t"),
    (0, rb"\x85+$", 0, b"\x85\x85"),
    (UCP | UTF, rb"[a-z]+[\p{L}\d]", 0, b"abc"),
    # Capture groups of one branch, which have no frame of their own. A
    # branch sets groups and fails, with calls, repeats and (*ACCEPT).
    (0, rb"((a+)(b+))+c\d|aabb", 0, b"aabbaabbc"),
    (0, rb"(a)(b)(c)(d)\d|(a)(b)", 0, b"abcd"),
    (0, rb"(?>(a)(b)+)(c)x|abbc", 0, b"abbc"),
    (0, rb"(a(b)?)(?1)(c)x|abab", 0, b"aacx"),
    (0, rb"((a)(?2)(b))\1(c)x|aab", 0, b"aabaabc"),
    (0, rb"(?:(a)(b))+?(c)x|abab", 0, b"ababcx"),
    (0, rb"(a)(b)(c)", PARTIAL_HARD, b"ab"),
    (0, rb"((a)(b)(*ACCEPT))(c)|(a)", 0, b"abc"),
    (0, rb"(?>(a)bc(d))(*scs:(1)(*FAIL))|a", 0, b"abcd"),
    # A pattern of one branch, which runs in the first frame of each try.
    # A try sets a group and fails, and a later try matches without it.
    (0, rb"(a)??(?:bx|(c))", 0, b"abc"),
    (0, rb"(?:x|(a)y)??.(c)", 0, b"ab c"),
    (0, rb"(a)?(b)?c", 0, b"abxbc"),
    (0, rb"(?:(a)b)(*THEN)x|.(c)", 0, b"abc"),
    (0, rb"(?:(a)(?:b)(*THEN)c)x|ab(c)", 0, b"abc"),
    # Greedy and possessive repeats of one character and of a type of the
    # tables, which find their run in one scan, at the end of the subject.
    (NO_AUTO_POSSESS, rb"b+c", PARTIAL_SOFT, b"xb"),
    (0, rb"b{2}c", PARTIAL_HARD, b"bb"),
    (NO_AUTO_POSSESS | CASELESS, rb"b{2,}c", PARTIAL_HARD, b"B"),
    (NO_AUTO_POSSESS, rb"\w{2,3}!", PARTIAL_SOFT, b"-a"),
    (0, rb"\w{2,3}+!", 0, b"abcd!"),
    (NO_AUTO_POSSESS, rb"\D+x|", PARTIAL_HARD, b"ab"),
    # Lookaheads whose first branch fails or matches in its simple opcodes,
    # which have no frames of their own, after repeats and in a frame.
    (NO_AUTO_POSSESS, rb"\w+(?=\d)", 0, b"ab1c"),
    (NO_AUTO_POSSESS, rb"\w+(?=\d\d)", PARTIAL_SOFT, b"ab1"),
    (NO_AUTO_POSSESS, rb"\w+?(?=\d+x)", 0, b"a12x"),
    (NO_AUTO_POSSESS, rb"a+(?!b)", 0, b"aab"),
    (NO_AUTO_POSSESS, rb"\w+(?!bc)(.)", 0, b"abcd"),
    (NO_AUTO_POSSESS, rb"[ab]+?(?!c|d)(.)", PARTIAL_HARD, b"abda"),
    (0, rb"(?=\d)\w+|(?!a)(.)", 0, b"ab1"),
    (0, rb"(a)(?!b)|(?=(a)b).", 0, b"ab"),
    (NO_AUTO_POSSESS, rb"\w+(?=\d(*ACCEPT)x)", 0, b"ab1"),
    # A reference in a scan of a substring to a group after the substring.
    (0, rb"(\w)(.)(*scs:(1)\2\h)", PARTIAL_HARD, b"xx-"),
    (CASELESS, rb"(\w)(.)(*scs:(1)\2)", 0, b"xX-"),
    (UTF | CASELESS, rb"(\w)(.)(*scs:(1)\2)", 0, b"xX-"),
    # Pattern conversion, with the extra unit of a negative class.
    ("V", GLOB_NO_WILD_SEPARATOR, b"[!a]", ord("/"), ord("\\")),
    ("V", GLOB, b"**/a[.-0]*", ord("/"), ord("\\")),
    ("V", POSIX_BASIC, rb"^a\(b\)*\1+", ord("/"), ord("\\")),
    # A character of two UTF-16 code units under a repeat that may match
    # nothing, before the start map.
    ("W", 16, UTF, [0xD83D, 0xDE1D, ord("?"), ord("b")], 0, [ord("x"), ord("x"), ord("b")]),
    ("W", 16, UTF, [0xD83D, 0xDDE6, ord("*"), ord("a")], 0, [ord("x"), ord("a")]),
    # A 32-bit literal 0xffffffff after a repeat that might become
    # possessive.
    ("W", 32, 0, [ord("."), ord("*"), 0xFFFFFFFF], 0, [ord("x"), 0xFFFFFFFF]),
    ("W", 32, 0, [ord("\\"), ord("W"), ord("*"), 0xFFFFFFFF], 0, [ord("x"), 0xFFFFFFFF]),
    # Start offsets, callouts, marks and subjects with broken UTF.
    *[
        ("E", width, copts, list(pattern), 0, list(subject), start, 1)
        for width in [8, 16, 32]
        for copts, pattern, subject, start in [
            (AUTO_CALLOUT, rb"(?<n>(a)|b)(?&n(<n>))(*MARK:m)c", b"xabcbac", 2),
            (0, rb"(\w(b*))(*scs:(1,2)(?C1)b)(?C'ab').", b"aabbc", 1),
            (0, rb"(?(DEFINE)(?<n>a|b))(?C7)(?&n){2,200}(*PRUNE:p)x", b"ab" * 40 + b"x", 3),
            (MATCH_INVALID_UTF, rb"(?C1).\b", b"a\xffb\x80", 1),
        ]
    ],
]

RAW = [
    # A reference to a group that ends before it starts, from the fuzzing.
    "80010 282a73723a283f3c6e3e5c437b312c337d622a2b7c5c787b65397d7b327d292b3f622a2b7c5c787b"
    "31663630307d2a5c787b31663630307d2a3f293f5c313f5e282a5052554e4529 2 "
    "2020f09f9880ceb1635f78785fc3a9f09f9880cc81",
]


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    library = fuzz.Library(sys.argv[1])
    lines = [
        "# Cases that the reviews and the fuzzing found, with the answers of the original.",
        "# Written by maint/regressions.py. The format is in the module fuzz of the driver.",
    ]
    for case in CASES:
        lines.append(f"# {fuzz.describe(case)}"[:100])
        lines.append(f"{fuzz.line_of(case)}\t{library.answer(case)}")
    for line in RAW:
        lines.append(f"{line}\t{library.answer(parse(line))}")
    OUTPUT.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    print(f"{len(CASES) + len(RAW)} cases written to {OUTPUT}")


def parse(line):
    """A case from its line in the input format of pcre2fuzz."""
    fields = line.split(" ")
    unhex = lambda field: b"" if field == "-" else bytes.fromhex(field)  # noqa: E731
    if fields[0] == "V":
        return ("V", int(fields[1], 16), unhex(fields[2]), int(fields[3], 16),
                int(fields[4], 16))
    return (int(fields[0], 16), unhex(fields[1]), int(fields[2], 16), unhex(fields[3]))


if __name__ == "__main__":
    main()
