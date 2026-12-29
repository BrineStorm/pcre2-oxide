#!/usr/bin/env python3
"""Compares the port with the original on random patterns and subjects.

Usage: fuzz.py <libpcre2-8 shared library> [--batches N] [--minutes M] [--seed S]
               [--now] [--always] [--busy] [--profile P] [--jit]

--now starts at once in quiet hours and keeps on until they end. Later quiet
hours are kept. --always works through all quiet hours. --minutes stops
after the first batch that ends past M minutes. --busy runs the batches one
after another at normal priority, as on a machine of CI. --profile takes
pcre2fuzz from the build of the Cargo profile P, target/debug by default.
--jit gives the patterns native code, compares it with the interpreter too,
and makes most patterns from the parts that the code generator covers.

The library is a DLL of Windows or a shared object of Linux, and the other
libraries of the original lie next to it with the names of their system.

Each batch has random cases. A case is a pattern with compile options and a
subject with match options. The original compiles and matches it through
its shared library, with pcre2_match() and with pcre2_dfa_match(). A share
of the cases are glob and POSIX patterns, which go through
pcre2_pattern_convert() instead, and another share goes through the POSIX
interface of libpcre2-posix, which lies next to libpcre2-8. When
libpcre2-16 and libpcre2-32 lie there too, a share of the cases goes through
them, with code units above 255 in the subjects. A share of the cases has the
constructs, the options, the start offsets and the callouts that the plain
cases lack, in all widths. The port does the same in the program pcre2fuzz, which the script copies from
its build to target/fuzz first, so that a new build can replace the
original file while the script runs.

A case that takes the original more than SLOW seconds leaves the batch and
counts in the log, since the port may well take longer than the time out
of a batch there. Such patterns rerun from one start many times, as a
(*SKIP) with a name that no mark has does, and the match limit counts each
run anew.

Differences, panics, crashes and cases that take too long go to
target/fuzz/findings.txt, with the case in the input format of pcre2fuzz.
A summary of each batch goes to target/fuzz/log.txt. Before the original
gets a case, the case goes to target/fuzz/current.txt, so that the last
case can be made again without the whole run.

Without --always the script does not work from midnight to 10 in the
morning. In that time it waits.
"""

import ctypes
import datetime
import os
import pathlib
import random
import re
import shutil
import subprocess
import sys
import time

sys.dont_write_bytecode = True

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUT = ROOT / "target" / "fuzz"
WINDOWS = os.name == "nt"
EXE = ".exe" if WINDOWS else ""
BUILT = ROOT / "target" / "debug" / f"pcre2fuzz{EXE}"
PROGRAM = OUT / f"pcre2fuzz{EXE}"
BATCH = 2000
# The pause after a batch, in seconds. A batch takes a fraction of a second,
# so the script uses a small share of one core and leaves the machine quiet.
PAUSE = 3
# The priority class of the script and of pcre2fuzz on Windows, idle.
IDLE_PRIORITY = 0x00000040
# The arguments of pcre2fuzz.
ARGUMENTS = []
# The patterns that had native code in the runs of a batch, for --jit.
NATIVE = []
# The least share of the cases of a run that have native code. Without native code a run agrees
# with the interpreter and tests nothing.
LEAST_NATIVE = 0.4
# Arguments of subprocess.run() for pcre2fuzz, the idle priority on Windows.
PRIORITY = {}
TIMEOUT = 120
SLOW = 1.0
LIMIT = 100_000
# The limits of the rich cases, where deep recursion can make each step slow.
RICH_LIMIT = 10_000
# The limit on the compiled size of a rich pattern, in bytes, which keeps a
# case small.
RICH_COMPILED = 1 << 22
DFA_WORKSPACE = 1000
QUIET_HOURS = (0, 10)

UTF = 0x00080000
UCP = 0x00020000
COMPILE_OPTIONS = [
    0x00000008,  # caseless
    0x00000400,  # multiline
    0x00000020,  # dotall
    0x00000080,  # extended
    0x00040000,  # ungreedy
    0x00000200,  # match_unset_backref
    0x00002000,  # no_auto_capture
    0x00000010,  # dollar_endonly
    0x00004000,  # no_auto_possess
    0x00010000,  # no_start_optimize
    0x00008000,  # no_dotstar_anchor
]
MATCH_OPTIONS = [
    0x00000001,  # notbol
    0x00000002,  # noteol
    0x00000004,  # notempty
    0x00000008,  # notempty_atstart
    0x80000000,  # anchored
    0x20000000,  # endanchored
    0x00000010,  # partial_soft
    0x00000020,  # partial_hard
]

# Items that a quantifier may follow, and items that stand alone.
ATOMS = [
    "a", "b", "c", "x", "a", "b", ".", "\\d", "\\D", "\\w", "\\W", "\\s", "\\S", "\\h", "\\v",
    "\\R", "[abc]", "[^a]", "[a-c]", "[[:alpha:]]", "[\\d_]", "\\n", "\\x{e9}", "\\1", "\\2",
    "(?1)", "\\C",
]
LONE_ATOMS = [
    "\\b", "\\B", "^", "$", "\\A", "\\z", "\\Z", "\\G", "\\K", "(*SKIP)", "(*PRUNE)",
    "(*COMMIT)", "(*THEN)", "(*FAIL)", "(*ACCEPT)", "(*MARK:m)", "(?R)",
]
UNICODE_ATOMS = [
    "\\p{L}", "\\P{Lu}", "\\p{Greek}", "\\X", "[\\x{100}-\\x{200}]", "[^\\x{e9}\\x{100}]",
    "\\x{1f600}", "\\N{U+3B1}", "[\\p{N}a]", "\\p{Xwd}",
]
QUANTIFIERS = ["", "", "", "*", "+", "?", "{2}", "{1,3}", "{0,}", "*?", "+?", "??", "*+", "++"]
GROUPS = ["(", "(?:", "(?=", "(?!", "(?<=", "(?<!", "(?>", "(?|", "(?i:", "(*sr:", "(?<n>"]
# The parts with native code, for --jit.
NATIVE_SHARE = 0.8
NATIVE_ATOMS = [
    "a", "b", "c", "x", "ab", "abc", ".", "\\d", "\\D", "\\w", "\\W", "\\s", "\\S", "\\N",
    "[abc]", "[^a]", "[a-c]", "[[:alpha:]]", "[\\d_]", "\\n", "\\r", "[^\\n]", "\\x{e9}", "\\R",
]
NATIVE_LONE_ATOMS = ["\\b", "\\B", "^", "$", "\\A", "\\z", "\\Z", "\\G"]
NATIVE_QUANTIFIERS = [
    "", "", "", "", "*", "+", "?", "{2}", "{1,3}", "{2,}", "{0}", "*?", "+?", "??", "{1,3}?", "*+",
    "++", "?+",
]
NATIVE_GROUPS = ["(", "(", "(?:", "(?:", "(?|", "(?i:", "(?s:", "(?m:", "(?<n>", "(?>", "(?>"]
# Most patterns have no native code with the conventions that have a CRLF.
NATIVE_STARTS = ["(*CR)", "(*LF)", "(*NUL)", "(*BSR_ANYCRLF)", "(*BSR_UNICODE)"] * 4 + [
    "(*CRLF)", "(*ANYCRLF)", "(*ANY)",
]
# Newlines of one byte that the units of the subjects lack.
MORE_NEWLINES = [b"\x0b", b"\x0c", b"\x85"]

# What the rich cases add to the above.
RICH_OPTIONS = [
    0x00000001,  # allow_empty_class
    0x00000002,  # alt_bsux
    0x00000040,  # dupnames
    0x00000100,  # firstline
    0x00200000,  # alt_circumflex
    0x00400000,  # alt_verbnames
    0x01000000,  # extended_more
    0x02000000,  # literal
    0x08000000,  # alt_extended_class
]
MATCH_INVALID_UTF = 0x04000000
NO_UTF_CHECK = 0x40000000
RICH_STARTS = [
    "(*CRLF)", "(*CR)", "(*ANYCRLF)", "(*ANY)", "(*NUL)", "(*BSR_ANYCRLF)", "(*NOTEMPTY)",
    "(*LIMIT_MATCH=50)", "(*LIMIT_DEPTH=9)",
]
RICH_ATOMS = [
    "(?1)", "(?2)", "(?-1)", "(?+1)", "(?&n)", "(?1(1))", "(?1(2))", "(?2(1,2))", "(?R(1))",
    "(?1(1,<n>))", "(?&n(1))", "(?-1(-1))", "(?P>n(<n>))", "\\g{-1}", "\\k<n>", "\\3",
    "[^\\n]", "[[:^space:]x]", "[a-z--[aeb]]", "(?[ [a-c] - [b] ])", "\\N", "[]", "[^]",
    "\\Qa.\\E", "\\o{141}",
]
RICH_LONE_ATOMS = [
    "(?C)", "(?C7)", "(?C'ab')", "(?C{x})", "(*MARK:n)", "(*PRUNE:p)", "(*SKIP:m)", "(*THEN:t)",
    "(*COMMIT:c)", "(*ACCEPT:a)", "(*F:f)", "(?i)", "(?s)", "(?m)", "(?x) ", "(?^)", "(?U)",
    "[[:<:]]", "[[:>:]]", "(?#c)",
]
RICH_GROUPS = [
    "(*scs:(1)", "(*scs:(2)", "(*scs:(<n>)", "(*scs:(1,2)", "(*scs:(-1)", "(*napla:", "(*naplb:",
    "(?(1)", "(?(2)", "(?(<n>)", "(?(R)", "(?(R1)", "(?(DEFINE)", "(?(?=a)", "(?(?<!b)",
    "(?(?C3)(?!a)", "(*asr:", "(?*", "(?<*", "(?P<m>", "(?s-i:",
]
RICH_FIRST = [
    "(?<n>(a)|b)", "(?<n>a(b)?)", "(?<n>\\w)(.)", "(?<n>.+?)(b)?", "(?<n>(a*))", "(?<n>a|(?:(b)))*",
    "(?:(?<n>a)|(b|_))+", "(?<n>(?C1)\\w(b*))", "(?=(?<n>(.)))", "(?(DEFINE)(?<n>(a|b)+))",
]
RICH_QUANTIFIERS = [
    "{2,4}+", "{3}", "{0}", "{0,1}", "{,3}", "{5,}?", "{40}", "{0,90}", "{30,200}?", "{64,}",
    "{256}", "{0,700}+",
]
# Bytes that are no UTF-8 alone, whole broken characters and surrogates.
BROKEN_UTF = [b"\x80", b"\xff", b"\xc3", b"\xe2\x82", b"\xf0\x9f\x98", b"\xed\xa0\x80",
              b"\xc0\x80", b"\xf4\x90\x80\x80"]
SUBJECT_UNITS = ["a", "b", "c", "x", "\n", "\r", " ", "1", "_", "é", "Ā", "α", "😀", "́"]

# The share of pattern conversions and of POSIX cases among the cases.
CONVERT_SHARE = 0.1
POSIX_SHARE = 0.05
WIDE_SHARE = 0.1
RICH_SHARE = 0.4
# How many callouts a match of a rich case may take.
CALLOUTS = 300
POSIX_PAIRS = 10
REG_STARTEND = 0x80
REG_FLAGS = [0x1, 0x2, 0x10, 0x20, 0x200, 0x1000]  # icase newline dotall nosub ungreedy nospec
REG_UTF, REG_UCP = 0x40, 0x400
REG_EXEC_FLAGS = [0x4, 0x8, 0x100]  # notbol noteol notempty
CONVERT_UTF = 0x01
CONVERT_TYPES = [
    0x10,  # glob
    0x30,  # glob_no_wild_separator
    0x50,  # glob_no_starstar
    0x04,  # posix_basic
    0x08,  # posix_extended
]
CONVERT_UNITS = [
    "a", "b", "/", "\\", ".", "*", "**", "**/", "?", "[", "]", "[!", "[^", "-", ":", "(", ")",
    "|", "+", "{", "}", "$", "^", "`", "%", "[:alpha:]", "[:punct:]", "[:x:]", "\\(", "\\1",
    "é", "😀",
]
SEPARATORS = "/\\."
ESCAPES = ["\\", "`", "!", "%", ""]
# The answer for a separator or an escape that the library refuses, such as "!".
BAD_GLOB_SETTING = "E bad glob setting"


def random_pattern(rng, utf, depth=0):
    """A random pattern, mostly valid, sometimes broken."""
    atoms = ATOMS + (UNICODE_ATOMS if utf else [])
    parts = []
    for _ in range(rng.randint(1, 4 - depth)):
        if depth < 2 and rng.random() < 0.25:
            item = rng.choice(GROUPS) + random_pattern(rng, utf, depth + 1)
            if rng.random() < 0.3:
                item += "|" + random_pattern(rng, utf, depth + 1)
            item += ")"
        elif rng.random() < 0.15:
            parts.append(rng.choice(LONE_ATOMS))
            continue
        else:
            item = rng.choice(atoms)
        parts.append(item + rng.choice(QUANTIFIERS))
    pattern = "".join(parts)
    if rng.random() < 0.05:
        # A broken pattern tests the error codes and offsets.
        cut = rng.randrange(len(pattern) + 1)
        pattern = pattern[:cut] + rng.choice("()[]{}\\*+?|") + pattern[cut:]
    return pattern


def random_native_pattern(rng, depth=0, atoms=NATIVE_ATOMS):
    """A random valid pattern from the parts with native code."""
    parts = []
    for _ in range(rng.randint(1, 4 - depth)):
        if depth < 3 and rng.random() < 0.35:
            branches = [random_native_pattern(rng, depth + 1, atoms) for _ in range(rng.choice([1, 1, 2, 3]))]
            if rng.random() < 0.1:
                branches.append("")
            parts.append(rng.choice(NATIVE_GROUPS) + "|".join(branches) + ")"
                         + rng.choice(NATIVE_QUANTIFIERS))
        elif rng.random() < 0.12:
            parts.append(rng.choice(NATIVE_LONE_ATOMS))
        elif rng.random() < 0.06:
            parts.append(rng.choice(["(\\w)", "([ab]+)", "(a*)", "(a)?"]) + "\\1"
                         + rng.choice(NATIVE_QUANTIFIERS))
        else:
            parts.append(rng.choice(atoms) + rng.choice(NATIVE_QUANTIFIERS))
    return "".join(parts)


def without_c_walk(pattern, utf, width=8):
    r"""The pattern with . for \C when \C and a back reference meet in UTF-8 or UTF-16.

    The port and the original can differ there, as docs/STATUS.md lists among the
    deliberate differences. In UTF-32 \C matches a whole character.
    """
    if utf and width != 32 and re.search(r"\\[1-9]", pattern):
        return pattern.replace("\\C", ".")
    return pattern


def random_conversion(rng):
    """A glob or a POSIX pattern with the options and glob settings."""
    utf = rng.random() < 0.3
    options = rng.choice(CONVERT_TYPES) | (CONVERT_UTF if utf else 0)
    units = CONVERT_UNITS if utf else CONVERT_UNITS[:-2]
    pattern = "".join(rng.choice(units) for _ in range(rng.randint(0, 10))).encode("utf-8")
    if rng.random() < 0.1:
        # A byte of any value, invalid UTF at times.
        cut = rng.randrange(len(pattern) + 1)
        pattern = pattern[:cut] + bytes([rng.randrange(256)]) + pattern[cut:]
    separator = ord(rng.choice(SEPARATORS))
    escape = ord(rng.choice(ESCAPES) or "\0")
    return ("V", options, pattern, separator, escape)


def random_posix(rng):
    """A pattern and a subject for regcomp() and regexec()."""
    utf = rng.random() < 0.3
    cflags = (REG_UTF | (REG_UCP if rng.random() < 0.5 else 0)) if utf else 0
    for flag in REG_FLAGS:
        if rng.random() < (0.03 if flag == 0x1000 else 0.1):
            cflags |= flag
    eflags = 0
    for flag in REG_EXEC_FLAGS:
        if rng.random() < 0.07:
            eflags |= flag
    pattern = without_c_walk(random_pattern(rng, utf), utf).encode("utf-8")
    units = SUBJECT_UNITS if utf else SUBJECT_UNITS[:9]
    subject = "".join(rng.choice(units) for _ in range(rng.randint(0, 12))).encode("utf-8")
    so, eo = -1, -1
    if rng.random() < 0.2:
        eflags |= REG_STARTEND
        so = rng.randint(0, len(subject))
        eo = rng.randint(so, len(subject))
    return ("X", cflags, pattern, eflags, subject, so, eo)


def encode_wide(text, width, utf):
    """The code units of a text in a library of 16 or 32 bits."""
    if width == 16 and utf:
        data = text.encode("utf-16-le", "surrogatepass")
        return [int.from_bytes(data[i:i + 2], "little") for i in range(0, len(data), 2)]
    return [ord(c) for c in text]


# Code units at the edges of what the wide libraries and their tables
# handle: the values that the compiler uses for itself, the ends of Unicode
# and of the surrogates, and characters with special cases.
WIDE_EDGES = [0xffffffff, 0xfffffffe, 0x80000000, 0x7fffffff, 0x110000, 0x10ffff, 0xd800,
              0xdfff, 0xffff, 0x10000, 0x100, 0xff, 0x80, 0x85, 0x2028, 0x130, 0x131,
              0x212a, 0x17f, 0x3c2]

# Characters outside the Basic Multilingual Plane, two code units in UTF-16.
ASTRAL = ["\U0001F600", "\U0001F1E6", "\U00010000", "\U0010FFFF", "\U0001D11E"]


def random_wide(rng, width):
    copts, pattern, mopts, subject = random_match(rng, width)
    utf = copts & UTF != 0
    text, subject_text = pattern.decode("utf-8"), subject.decode("utf-8", "replace")
    if utf and rng.random() < 0.4:
        # A character of two UTF-16 code units, often under a repeat that
        # may match nothing.
        c = rng.choice(ASTRAL)
        piece = c + rng.choice(["", "?", "*", "+", "{0,2}", "??", "*+"])
        text = piece + text if rng.random() < 0.5 else text + piece
        at = rng.randrange(len(subject_text) + 1)
        subject_text = subject_text[:at] + c + subject_text[at:]
    pattern = encode_wide(text, width, utf)
    subject = encode_wide(subject_text, width, utf)
    if not utf and rng.random() < 0.4:
        # A code unit above 255, which only these widths have. In 32 bits
        # it can also reach the values that the compiler uses for itself.
        top = 0xffff if width == 16 else rng.choice([0x10ffff, 0xffffffff])
        edges = [unit for unit in WIDE_EDGES if 256 <= unit <= top]
        unit = rng.choice(edges) if rng.random() < 0.5 else rng.randrange(256, top + 1)
        subject.insert(rng.randrange(len(subject) + 1), unit)
        if rng.random() < 0.5:
            pattern.insert(rng.randrange(len(pattern) + 1), unit)
        if rng.random() < 0.3:
            escape = [ord(c) for c in f"\\x{{{unit:x}}}"]
            at = rng.randrange(len(pattern) + 1)
            pattern[at:at] = escape
    return ("W", width, copts, pattern, mopts, subject)


def random_wide_conversion(rng, width):
    _, options, pattern, separator, escape = random_conversion(rng)
    utf = options & CONVERT_UTF != 0
    # A byte that is no UTF-8 becomes a lone surrogate, which is no UTF.
    pattern = encode_wide(pattern.decode("utf-8", "surrogateescape"), width, utf)
    if not utf and rng.random() < 0.3:
        top = 0xffff if width == 16 else 0xffffffff
        pattern.insert(rng.randrange(len(pattern) + 1), rng.randrange(256, top + 1))
    return (f"V{width}", options, pattern, separator, escape)


def rich_pattern(rng, utf, depth=0):
    """A pattern with the constructs that random_pattern() leaves out."""
    parts = []
    for _ in range(rng.randint(1, 4 - depth)):
        roll = rng.random()
        if depth < 3 and roll < 0.35:
            item = rng.choice(RICH_GROUPS if rng.random() < 0.6 else GROUPS)
            item += rich_pattern(rng, utf, depth + 1)
            while rng.random() < 0.3:
                item += "|" + rich_pattern(rng, utf, depth + 1)
            item += ")"
        elif roll < 0.5:
            parts.append(rng.choice(RICH_LONE_ATOMS if rng.random() < 0.6 else LONE_ATOMS))
            continue
        elif roll < 0.65:
            item = rng.choice(RICH_ATOMS)
        else:
            item = rng.choice(ATOMS + (UNICODE_ATOMS if utf else []))
        parts.append(item + rng.choice(RICH_QUANTIFIERS if rng.random() < 0.12 else QUANTIFIERS))
    return "".join(parts)


def starts_character(subject, start, width):
    """Whether the subject is valid UTF and a character or its end is at the start."""
    if width == 8:
        try:
            bytes(subject).decode("utf-8")
        except UnicodeDecodeError:
            return False
    if start >= len(subject):
        return True
    unit = subject[start]
    return not (unit & 0xc0 == 0x80 if width == 8 else width == 16 and 0xdc00 <= unit <= 0xdfff)


def random_rich(rng, width):
    """A case with a start offset and callouts. Its pattern often starts
    with two groups, so that the calls and the scans have some to name."""
    copts, _, mopts, subject = random_match(rng, width)
    utf = copts & UTF != 0
    for option in RICH_OPTIONS:
        if rng.random() < 0.04:
            copts |= option
    if rng.random() < 0.2:
        copts |= 0x00000004  # auto_callout
    text = rich_pattern(rng, utf)
    if rng.random() < 0.8:
        text = rng.choice(RICH_FIRST) + text
    while rng.random() < 0.08:
        text = rng.choice(RICH_STARTS) + text
    text = without_c_walk(text, utf, width)
    if rng.random() < 0.2:
        # Enough text for the large repeats.
        subject = subject[:8] * rng.randint(2, 60) + subject
    broken = utf and rng.random() < 0.4
    if broken:
        copts |= MATCH_INVALID_UTF
        if mopts & 0x20 and "(*scs:" in text:
            # After a hard partial match in a scanned substring the original
            # keeps the end of the substring for the later fragments, which
            # docs/STATUS.md lists among the deliberate differences. See
            # https://github.com/PCRE2Project/pcre2/issues/1079
            mopts = mopts & ~0x20 | 0x10
    if width == 8:
        pattern = list(text.encode("utf-8"))
        if broken:
            for _ in range(rng.randint(0, 3)):
                at = rng.randrange(len(subject) + 1)
                subject = subject[:at] + rng.choice(BROKEN_UTF) + subject[at:]
        subject = list(subject)
    else:
        pattern = encode_wide(text, width, utf)
        subject = encode_wide(subject.decode("utf-8", "replace"), width, utf)
        if broken:
            for _ in range(rng.randint(0, 3)):
                unit = rng.choice([0xd800, 0xdfff, 0xdbff, 0x110000 if width == 32 else 0xdc00])
                subject.insert(rng.randrange(len(subject) + 1), unit)
    start = 0
    if rng.random() < 0.5:
        # An offset past the end is an error.
        start = rng.randint(0, len(subject) + (rng.random() < 0.05))
    if utf and start and ("(*ANY" in text or "\\X" in text):
        # `^` and \X look back to the start of the subject, so such a case
        # skips the check of UTF.
        if broken or not starts_character(subject, start, width):
            start = 0
        else:
            mopts |= NO_UTF_CHECK
    return ("E", width, copts, pattern, mopts, subject, start, int(rng.random() < 0.7))


def random_case(rng, wide=False, jit=False):
    if jit and rng.random() < NATIVE_SHARE:
        return random_match(rng, native=True)
    if wide and rng.random() < RICH_SHARE:
        return random_rich(rng, rng.choice([8, 8, 8, 16, 32]))
    if rng.random() < CONVERT_SHARE:
        if wide and rng.random() < WIDE_SHARE:
            return random_wide_conversion(rng, rng.choice([16, 32]))
        return random_conversion(rng)
    if rng.random() < POSIX_SHARE:
        return random_posix(rng)
    if wide and rng.random() < WIDE_SHARE:
        return random_wide(rng, rng.choice([16, 32]))
    return random_match(rng)


def random_match(rng, width=8, native=False):
    utf = not native and rng.random() < 0.4
    copts = UTF | (UCP if rng.random() < 0.5 else 0) if utf else 0
    for option in COMPILE_OPTIONS:
        if rng.random() < 0.1:
            copts |= option
    mopts = 0
    for option in MATCH_OPTIONS:
        if rng.random() < 0.07:
            mopts |= option
    if mopts & 0x30 == 0x30:
        mopts &= ~0x10
    if native:
        start = rng.choice(NATIVE_STARTS) if rng.random() < 0.15 else ""
        pattern = (start + random_native_pattern(rng)).encode("utf-8")
    else:
        pattern = without_c_walk(random_pattern(rng, utf), utf, width).encode("utf-8")
    units = SUBJECT_UNITS if utf else SUBJECT_UNITS[:9]
    most = 40 if native and rng.random() < 0.2 else 12
    units = [unit.encode("utf-8") for unit in units]
    if native and rng.random() < 0.3:
        units += MORE_NEWLINES
    subject = b"".join(rng.choice(units) for _ in range(rng.randint(0, most)))
    if not utf and rng.random() < 0.2:
        subject += bytes([rng.randrange(256)])
    return copts, pattern, mopts, subject


class RegexT(ctypes.Structure):
    """regex_t of pcre2posix.h."""
    _fields_ = [
        ("code", ctypes.c_void_p), ("match_data", ctypes.c_void_p), ("endp", ctypes.c_char_p),
        ("nsub", ctypes.c_size_t), ("erroffset", ctypes.c_size_t), ("cflags", ctypes.c_int),
    ]


class RegMatch(ctypes.Structure):
    """regmatch_t of pcre2posix.h."""
    _fields_ = [("rm_so", ctypes.c_int), ("rm_eo", ctypes.c_int)]


class CalloutBlock(ctypes.Structure):
    """pcre2_callout_block of pcre2.h."""
    _fields_ = [
        ("version", ctypes.c_uint32), ("number", ctypes.c_uint32),
        ("capture_top", ctypes.c_uint32), ("capture_last", ctypes.c_uint32),
        ("offset_vector", ctypes.POINTER(ctypes.c_size_t)), ("mark", ctypes.c_void_p),
        ("subject", ctypes.c_void_p), ("subject_length", ctypes.c_size_t),
        ("start_match", ctypes.c_size_t), ("current_position", ctypes.c_size_t),
        ("pattern_position", ctypes.c_size_t), ("next_item_length", ctypes.c_size_t),
        ("string_offset", ctypes.c_size_t), ("string_length", ctypes.c_size_t),
        ("string", ctypes.c_void_p), ("flags", ctypes.c_uint32),
    ]


CALLOUT = ctypes.CFUNCTYPE(ctypes.c_int, ctypes.POINTER(CalloutBlock), ctypes.c_void_p)


class Wide:
    """The library of the original for one width."""

    def __init__(self, path, width):
        lib = ctypes.CDLL(path)
        vp, sz, u32 = ctypes.c_void_p, ctypes.c_size_t, ctypes.c_uint32
        self.unit = {8: ctypes.c_uint8, 16: ctypes.c_uint16, 32: ctypes.c_uint32}[width]

        def function(name, restype, *argtypes):
            f = getattr(lib, f"{name}_{width}")
            f.restype = restype
            f.argtypes = list(argtypes)
            return f

        def context(limit):
            made = function("pcre2_match_context_create", vp, vp)(None)
            for name in ["match", "depth"]:
                function(f"pcre2_set_{name}_limit", ctypes.c_int, vp, u32)(made, limit)
            return made

        self.compile = function("pcre2_compile", vp, vp, sz, u32, ctypes.POINTER(ctypes.c_int),
                                ctypes.POINTER(sz), vp)
        self.code_free = function("pcre2_code_free", None, vp)
        self.data_create = function("pcre2_match_data_create_from_pattern", vp, vp, vp)
        self.data_free = function("pcre2_match_data_free", None, vp)
        self.match = function("pcre2_match", ctypes.c_int, vp, vp, sz, sz, u32, vp, vp)
        self.dfa = function("pcre2_dfa_match", ctypes.c_int, vp, vp, sz, sz, u32, vp, vp,
                            ctypes.POINTER(ctypes.c_int), sz)
        self.ovector = function("pcre2_get_ovector_pointer", ctypes.POINTER(sz), vp)
        self.ovector_count = function("pcre2_get_ovector_count", u32, vp)
        self.context, self.rich_context = context(LIMIT), context(RICH_LIMIT)
        self.compile_context = function("pcre2_compile_context_create", vp, vp)(None)
        function("pcre2_set_max_pattern_compiled_length", ctypes.c_int, vp, sz)(
            self.compile_context, RICH_COMPILED)
        self.workspace = (ctypes.c_int * DFA_WORKSPACE)()
        self.width = width
        self.convert_context = function("pcre2_convert_context_create", vp, vp)
        self.convert_context_free = function("pcre2_convert_context_free", None, vp)
        self.set_separator = function("pcre2_set_glob_separator", ctypes.c_int, vp, u32)
        self.set_escape = function("pcre2_set_glob_escape", ctypes.c_int, vp, u32)
        self.pattern_convert = function("pcre2_pattern_convert", ctypes.c_int, vp, sz, u32,
                                        ctypes.POINTER(vp), ctypes.POINTER(sz), vp)
        self.converted_free = function("pcre2_converted_pattern_free", None, vp)
        self.get_mark = function("pcre2_get_mark", vp, vp)
        self.get_startchar = function("pcre2_get_startchar", sz, vp)
        self.set_callout = function("pcre2_set_callout", ctypes.c_int, vp, vp, vp)
        self.callout = CALLOUT(self.count_callout)
        self.calls = self.hash = 0

    def add(self, value):
        self.hash = (self.hash * 31 + value) & 0xffffffff

    def count_callout(self, block, _):
        """Adds what a callout gets to the hash, which then chooses the
        result. The function callout() in fuzz.rs does the same."""
        block = block.contents
        self.calls += 1
        if self.calls > CALLOUTS:
            return -37
        for value in [block.number, block.flags, block.capture_top, block.capture_last,
                      block.start_match, block.current_position, block.pattern_position,
                      block.next_item_length, block.string_offset, block.string_length]:
            self.add(value)
        for i in range(2, 2 * block.capture_top):
            self.add(block.offset_vector[i])
        for unit in self.text_at(block.mark):
            self.add(unit)
        return 1 if self.hash % 11 == 0 else -1 if self.hash % 97 == 0 else 0

    def text_at(self, address):
        units = []
        if address:
            text = ctypes.cast(address, ctypes.POINTER(self.unit))
            while text[len(units)] != 0:
                units.append(text[len(units)])
        return units

    def extra(self, rc, data):
        """The start character and the mark, where a match sets them, and
        the callouts."""
        text = f" s{self.get_startchar(data)}" if rc >= -28 and rc != -1 else ""
        if rc >= -2:
            mark = self.text_at(self.get_mark(data))
            text += " m" + "".join(f"{u:0{self.width // 4}x}" for u in mark)
        text += f" c{self.calls} {self.hash:x}"
        self.calls = self.hash = 0
        return text

    def run_rich(self, copts, pattern, mopts, subject, start, callouts):
        units = (self.unit * max(len(pattern), 1))(*pattern)
        text = (self.unit * max(len(subject), 1))(*subject)
        error, offset = ctypes.c_int(), ctypes.c_size_t()
        code = self.compile(units, len(pattern), copts, ctypes.byref(error),
                            ctypes.byref(offset), self.compile_context)
        if not code:
            return f"C {error.value} {offset.value}"
        context = self.rich_context
        self.set_callout(context, self.callout if callouts else None, None)
        data = self.data_create(code, None)
        rc = self.match(code, text, len(subject), start, mopts, data, context)
        matched = self.result(rc, data) + self.extra(rc, data)
        self.data_free(data)
        data = self.data_create(code, None)
        rc = self.dfa(code, text, len(subject), start, mopts, data, context, self.workspace,
                      DFA_WORKSPACE)
        dfa = self.result(rc, data) + self.extra(rc, data)
        self.data_free(data)
        self.code_free(code)
        return f"M {matched} ; D {dfa}"

    def convert(self, options, pattern, separator, escape):
        context = self.convert_context(None)
        if self.set_separator(context, separator) != 0 or self.set_escape(context, escape) != 0:
            self.convert_context_free(context)
            return BAD_GLOB_SETTING
        units = (self.unit * max(len(pattern), 1))(*pattern)
        buffer, length = ctypes.c_void_p(), ctypes.c_size_t()
        rc = self.pattern_convert(units, len(pattern), options, ctypes.byref(buffer),
                                  ctypes.byref(length), context)
        self.convert_context_free(context)
        if rc != 0:
            return f"V {rc} {length.value}"
        converted = ctypes.cast(buffer, ctypes.POINTER(self.unit))[:length.value]
        self.converted_free(buffer)
        digits = self.width // 4
        return f"V 0 {''.join(f'{u:0{digits}x}' for u in converted) or '-'}"

    def result(self, rc, data):
        count = self.ovector_count(data)
        pairs = 1 if rc == -2 else count if rc == 0 else max(rc, 0)
        ovector = self.ovector(data)
        offsets = ["-" if ovector[i] == 2**64 - 1 else str(ovector[i]) for i in range(2 * pairs)]
        return " ".join([str(rc)] + offsets)

    def run(self, copts, pattern, mopts, subject):
        units = (self.unit * max(len(pattern), 1))(*pattern)
        text = (self.unit * max(len(subject), 1))(*subject)
        error, offset = ctypes.c_int(), ctypes.c_size_t()
        code = self.compile(units, len(pattern), copts, ctypes.byref(error),
                            ctypes.byref(offset), None)
        if not code:
            return f"C {error.value} {offset.value}"
        data = self.data_create(code, None)
        rc = self.match(code, text, len(subject), 0, mopts, data, self.context)
        matched = self.result(rc, data)
        self.data_free(data)
        data = self.data_create(code, None)
        rc = self.dfa(code, text, len(subject), 0, mopts, data, self.context, self.workspace,
                      DFA_WORKSPACE)
        dfa = self.result(rc, data)
        self.data_free(data)
        self.code_free(code)
        return f"M {matched} ; D {dfa}"


def sibling(path, name, version):
    """Another library of the original next to libpcre2-8, named as MinGW
    and as CMake on Linux name them."""
    if path.lower().endswith(".dll"):
        file = f"libpcre2-{name}-{version}.dll"
    else:
        file = f"libpcre2-{name}.so.{version}"
    return pathlib.Path(path).with_name(file)


class Library:
    def __init__(self, path):
        lib = ctypes.CDLL(path)
        vp, sz, u32 = ctypes.c_void_p, ctypes.c_size_t, ctypes.c_uint32
        lib.pcre2_compile_8.restype = vp
        lib.pcre2_compile_8.argtypes = [
            ctypes.c_char_p, sz, u32, ctypes.POINTER(ctypes.c_int), ctypes.POINTER(sz), vp,
        ]
        lib.pcre2_code_free_8.argtypes = [vp]
        lib.pcre2_match_data_create_from_pattern_8.restype = vp
        lib.pcre2_match_data_create_from_pattern_8.argtypes = [vp, vp]
        lib.pcre2_match_data_free_8.argtypes = [vp]
        lib.pcre2_match_8.argtypes = [vp, ctypes.c_char_p, sz, sz, u32, vp, vp]
        lib.pcre2_dfa_match_8.argtypes = [
            vp, ctypes.c_char_p, sz, sz, u32, vp, vp, ctypes.POINTER(ctypes.c_int), sz,
        ]
        lib.pcre2_get_ovector_pointer_8.restype = ctypes.POINTER(sz)
        lib.pcre2_get_ovector_pointer_8.argtypes = [vp]
        lib.pcre2_get_ovector_count_8.restype = u32
        lib.pcre2_get_ovector_count_8.argtypes = [vp]
        lib.pcre2_match_context_create_8.restype = vp
        lib.pcre2_match_context_create_8.argtypes = [vp]
        lib.pcre2_set_match_limit_8.argtypes = [vp, u32]
        lib.pcre2_set_depth_limit_8.argtypes = [vp, u32]
        lib.pcre2_convert_context_create_8.restype = vp
        lib.pcre2_convert_context_create_8.argtypes = [vp]
        lib.pcre2_convert_context_free_8.argtypes = [vp]
        lib.pcre2_set_glob_separator_8.argtypes = [vp, u32]
        lib.pcre2_set_glob_escape_8.argtypes = [vp, u32]
        lib.pcre2_pattern_convert_8.argtypes = [
            ctypes.c_char_p, sz, u32, ctypes.POINTER(vp), ctypes.POINTER(sz), vp,
        ]
        lib.pcre2_converted_pattern_free_8.argtypes = [vp]
        self.lib = lib
        posix = ctypes.CDLL(str(sibling(path, "posix", 3)))
        posix.pcre2_regcomp.argtypes = [ctypes.POINTER(RegexT), ctypes.c_char_p, ctypes.c_int]
        posix.pcre2_regexec.argtypes = [
            ctypes.POINTER(RegexT), ctypes.c_char_p, sz, ctypes.POINTER(RegMatch), ctypes.c_int,
        ]
        posix.pcre2_regfree.argtypes = [ctypes.POINTER(RegexT)]
        self.posix = posix
        self.wide = {}
        wide = {width: sibling(path, width, 0) for width in [16, 32]}
        if all(library.exists() for library in wide.values()):
            self.wide = {width: Wide(str(wide[width]), width) for width in wide}
            self.wide[8] = Wide(path, 8)
        self.context = lib.pcre2_match_context_create_8(None)
        lib.pcre2_set_match_limit_8(self.context, LIMIT)
        lib.pcre2_set_depth_limit_8(self.context, LIMIT)
        self.workspace = (ctypes.c_int * DFA_WORKSPACE)()

    def result(self, rc, data):
        count = self.lib.pcre2_get_ovector_count_8(data)
        pairs = 1 if rc == -2 else count if rc == 0 else max(rc, 0)
        ovector = self.lib.pcre2_get_ovector_pointer_8(data)
        offsets = ["-" if ovector[i] == 2**64 - 1 else str(ovector[i]) for i in range(2 * pairs)]
        return " ".join([str(rc)] + offsets)

    def convert(self, options, pattern, separator, escape):
        lib = self.lib
        context = lib.pcre2_convert_context_create_8(None)
        if (lib.pcre2_set_glob_separator_8(context, separator) != 0
                or lib.pcre2_set_glob_escape_8(context, escape) != 0):
            lib.pcre2_convert_context_free_8(context)
            return BAD_GLOB_SETTING
        buffer, length = ctypes.c_void_p(), ctypes.c_size_t()
        rc = lib.pcre2_pattern_convert_8(pattern, len(pattern), options, ctypes.byref(buffer),
                                         ctypes.byref(length), context)
        lib.pcre2_convert_context_free_8(context)
        if rc != 0:
            return f"V {rc} {length.value}"
        converted = ctypes.string_at(buffer, length.value)
        lib.pcre2_converted_pattern_free_8(buffer)
        return f"V 0 {converted.hex() or '-'}"

    def posix_run(self, cflags, pattern, eflags, subject, so, eo):
        posix = self.posix
        preg = RegexT()
        rc = posix.pcre2_regcomp(ctypes.byref(preg), pattern, cflags)
        if rc != 0:
            return f"X C {rc} {preg.erroffset}"
        pmatch = (RegMatch * POSIX_PAIRS)(*[RegMatch(-2, -2)] * POSIX_PAIRS)
        if eflags & REG_STARTEND:
            pmatch[0] = RegMatch(so, eo)
        rc = posix.pcre2_regexec(ctypes.byref(preg), subject, POSIX_PAIRS, pmatch, eflags)
        posix.pcre2_regfree(ctypes.byref(preg))
        if rc != 0:
            return f"X {rc}"
        return " ".join([f"X {rc}"] + [f"{m.rm_so} {m.rm_eo}" for m in pmatch])

    def answer(self, case):
        if case[0] == "V":
            return self.convert(*case[1:])
        if case[0] == "X":
            return self.posix_run(*case[1:])
        if case[0] == "W":
            return self.wide[case[1]].run(*case[2:])
        if case[0] == "E":
            return self.wide[case[1]].run_rich(*case[2:])
        if case[0] in ("V16", "V32"):
            return self.wide[int(case[0][1:])].convert(*case[1:])
        return self.run(*case)

    def run(self, copts, pattern, mopts, subject):
        lib = self.lib
        error, offset = ctypes.c_int(), ctypes.c_size_t()
        code = lib.pcre2_compile_8(pattern, len(pattern), copts, ctypes.byref(error),
                                   ctypes.byref(offset), None)
        if not code:
            return f"C {error.value} {offset.value}"
        data = lib.pcre2_match_data_create_from_pattern_8(code, None)
        rc = lib.pcre2_match_8(code, subject, len(subject), 0, mopts, data, self.context)
        matched = self.result(rc, data)
        lib.pcre2_match_data_free_8(data)
        data = lib.pcre2_match_data_create_from_pattern_8(code, None)
        rc = lib.pcre2_dfa_match_8(code, subject, len(subject), 0, mopts, data, self.context,
                                   self.workspace, DFA_WORKSPACE)
        dfa = self.result(rc, data)
        lib.pcre2_match_data_free_8(data)
        lib.pcre2_code_free_8(code)
        return f"M {matched} ; D {dfa}"


def line_of(case):
    if case[0] == "V":
        _, options, pattern, separator, escape = case
        return f"V {options:x} {pattern.hex() or '-'} {separator:x} {escape:x}"
    if case[0] in ("V16", "V32"):
        kind, options, pattern, separator, escape = case
        digits = int(kind[1:]) // 4
        units = "".join(f"{u:0{digits}x}" for u in pattern) or "-"
        return f"{kind} {options:x} {units} {separator:x} {escape:x}"
    if case[0] == "X":
        _, cflags, pattern, eflags, subject, so, eo = case
        return f"X {cflags:x} {pattern.hex() or '-'} {eflags:x} {subject.hex() or '-'} {so} {eo}"
    if case[0] in ("W", "E"):
        kind, width, copts, pattern, mopts, subject, *rest = case
        digits = width // 4

        def units(values):
            return "".join(f"{u:0{digits}x}" for u in values) or "-"

        fields = [f"{kind}{width}", f"{copts:x}", units(pattern), f"{mopts:x}", units(subject)]
        return " ".join(fields + [str(field) for field in rest])
    copts, pattern, mopts, subject = case
    return f"{copts:x} {pattern.hex() or '-'} {mopts:x} {subject.hex() or '-'}"


def describe(case):
    """The pattern and the subject or the kind of conversion, for a finding."""
    if case[0] == "V":
        return f"conversion {case[2]!r} with options {case[1]:x}"
    if case[0] in ("V16", "V32"):
        return f"{case[0][1:]}-bit conversion {case[2]!r} with options {case[1]:x}"
    if case[0] == "X":
        return f"POSIX {case[2]!r} on {case[4]!r}"
    if case[0] in ("W", "E"):
        def text(units):
            return ascii("".join(chr(u) if u < 0xd800 else f"\\u{u:x}" for u in units))

        return f"{case[1]}-bit {text(case[3])} on {text(case[5])}"
    return f"{case[1]!r} on {case[3]!r}"


def run_port(cases):
    """The answers of the port, or None when the program crashed or took
    too long."""
    text = "".join(line_of(case) + "\n" for case in cases)
    try:
        done = subprocess.run([str(PROGRAM), *ARGUMENTS], input=text.encode(), capture_output=True,
                              timeout=TIMEOUT, **PRIORITY)
    except subprocess.TimeoutExpired:
        return None
    answers = done.stdout.decode(errors="replace").splitlines()
    if done.returncode != 0 or len(answers) != len(cases):
        return None
    native = re.match(rb"(\d+) patterns with native code", done.stderr)
    if native:
        NATIVE.append(int(native.group(1)))
    return answers


def culprits(cases):
    """The cases that crash the port or take too long, found by halving."""
    if run_port(cases) is not None:
        return []
    if len(cases) == 1:
        return cases
    middle = len(cases) // 2
    return culprits(cases[:middle]) + culprits(cases[middle:])


def wait_for_working_hours(log, allowed_until=None, always=False):
    if always:
        return
    start, end = QUIET_HOURS
    now = datetime.datetime.now()
    if allowed_until is not None and now < allowed_until:
        return
    if start <= now.hour < end:
        resume = now.replace(hour=end, minute=0, second=0, microsecond=0)
        log(f"quiet hours, waiting until {resume:%H:%M}")
        time.sleep((resume - now).total_seconds())


def refresh_program():
    if BUILT.exists() and (not PROGRAM.exists() or BUILT.stat().st_mtime > PROGRAM.stat().st_mtime):
        shutil.copy2(BUILT, PROGRAM)


def main():
    global BUILT
    args = sys.argv[1:]
    if not args:
        sys.exit(__doc__)
    if "--profile" in args:
        profile = args[args.index("--profile") + 1]
        BUILT = ROOT / "target" / ("debug" if profile == "dev" else profile) / f"pcre2fuzz{EXE}"
    busy = "--busy" in args
    jit = "--jit" in args
    if jit:
        ARGUMENTS.append("--jit")
    if WINDOWS and not busy:
        kernel = ctypes.windll.kernel32
        kernel.SetPriorityClass(kernel.GetCurrentProcess(), IDLE_PRIORITY)
        PRIORITY["creationflags"] = IDLE_PRIORITY
    minutes = float(args[args.index("--minutes") + 1]) if "--minutes" in args else None
    deadline = time.monotonic() + minutes * 60 if minutes is not None else None
    library = Library(args[0])
    batches = int(args[args.index("--batches") + 1]) if "--batches" in args else None
    seed = int(args[args.index("--seed") + 1]) if "--seed" in args else int(time.time())
    rng = random.Random(seed)
    OUT.mkdir(parents=True, exist_ok=True)
    findings = (OUT / "findings.txt").open("a", encoding="utf-8")
    current = (OUT / "current.txt").open("w", encoding="utf-8")

    def note(case):
        # The process may die inside the original, so each case is flushed.
        current.seek(0)
        current.write(line_of(case) + "\n")
        current.truncate()
        current.flush()

    def log(text):
        with (OUT / "log.txt").open("a", encoding="utf-8") as f:
            f.write(f"{datetime.datetime.now():%Y-%m-%d %H:%M:%S} {text}\n")

    allowed_until = None
    if "--now" in args:
        start, end = QUIET_HOURS
        now = datetime.datetime.now()
        if start <= now.hour < end:
            allowed_until = now.replace(hour=end, minute=0, second=0, microsecond=0)
    always = "--always" in args
    log(f"start, seed {seed}" + (", no quiet hours" if always else
                                 f", quiet hours waived until {allowed_until:%H:%M}" if allowed_until else ""))
    number = ran = native = 0
    while (batches is None or number < batches) and (deadline is None or time.monotonic() < deadline):
        wait_for_working_hours(log, allowed_until, always)
        refresh_program()
        NATIVE.clear()
        number += 1
        cases = [random_case(rng, bool(library.wide), jit) for _ in range(BATCH)]
        kept, expected = [], []
        for case in cases:
            note(case)
            begin = time.monotonic()
            answer = library.answer(case)
            if time.monotonic() - begin <= SLOW:
                kept.append(case)
                expected.append(answer)
        slow = len(cases) - len(kept)
        cases = kept
        answers = run_port(cases)
        found = 0
        if answers is None:
            bad = culprits(cases)
            for case in bad:
                findings.write(f"CRASH OR HANG {describe(case)}\n  {line_of(case)}\n")
                found += 1
            kept = [i for i, case in enumerate(cases) if case not in bad]
            cases = [cases[i] for i in kept]
            expected = [expected[i] for i in kept]
            answers = run_port(cases)
            if answers is None:
                # The cases fail together alone.
                findings.write("CRASH OR HANG of a batch\n"
                               + "".join(f"  {line_of(case)}\n" for case in cases))
                found += 1
                answers = []
        for case, theirs, ours in zip(cases, expected, answers):
            if theirs != ours:
                findings.write(f"DIFF {describe(case)}\n  {line_of(case)}\n"
                               f"  theirs: {theirs}\n  ours:   {ours}\n")
                found += 1
        findings.flush()
        if NATIVE:
            ran += len(cases)
            native += NATIVE[-1]
        log(f"batch {number}: {len(cases)} cases, {found} findings"
            + (f", {slow} slow in the original" if slow else "")
            + (f", {NATIVE[-1]} patterns with native code" if NATIVE else ""))
        if not busy:
            time.sleep(PAUSE)
    if jit and native < LEAST_NATIVE * ran:
        sys.exit(f"only {native} of {ran} cases have native code")


if __name__ == "__main__":
    main()
