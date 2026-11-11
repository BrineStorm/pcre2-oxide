#! /usr/bin/env python3

# Writes the test vectors for the matching of extended classes,
# crates/pcre2/src/xclass/vectors.txt. A vector is the data of an OP_XCLASS
# or OP_ECLASS item that the original compiled for a pattern, with the lists
# of characters of the pattern, and the answers of the original for a set of
# characters.
#
# The script needs a shared library of the 8-bit PCRE2 of the same version
# as upstream/ on a 64-bit little-endian machine. Give its path as the
# argument. Git for Windows ships one as ucrt64/bin/libpcre2-8-0.dll.
#
# A line of the output has these fields with tabs between them.
#
#   X or E      the kind of the item, OP_XCLASS or OP_ECLASS
#   the pattern and its options, for the reader
#   the data of the item from its flags to its end, in hexadecimal
#   the lists of characters that the item refers to, or "-"
#   the characters and the answers, such as 41=1,100=0

import ctypes
import re
import struct
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "crates" / "pcre2" / "src" / "xclass" / "vectors.txt"

if len(sys.argv) != 2:
    sys.exit("usage: xclass_vectors.py <path of the libpcre2-8 shared library>")
dll = ctypes.CDLL(sys.argv[1])

size_t = ctypes.c_size_t
dll.pcre2_compile_8.restype = ctypes.c_void_p
dll.pcre2_compile_8.argtypes = [ctypes.c_char_p, size_t, ctypes.c_uint32,
                                ctypes.POINTER(ctypes.c_int), ctypes.POINTER(size_t),
                                ctypes.c_void_p]
dll.pcre2_match_data_create_from_pattern_8.restype = ctypes.c_void_p
dll.pcre2_match_data_create_from_pattern_8.argtypes = [ctypes.c_void_p, ctypes.c_void_p]
dll.pcre2_match_8.restype = ctypes.c_int
dll.pcre2_match_8.argtypes = [ctypes.c_void_p, ctypes.c_char_p, size_t, size_t,
                              ctypes.c_uint32, ctypes.c_void_p, ctypes.c_void_p]
dll.pcre2_get_ovector_pointer_8.restype = ctypes.POINTER(size_t)
dll.pcre2_get_ovector_pointer_8.argtypes = [ctypes.c_void_p]
dll.pcre2_config_8.restype = ctypes.c_int
dll.pcre2_config_8.argtypes = [ctypes.c_uint32, ctypes.c_void_p]

CASELESS = 0x00000008
UCP = 0x00020000
UTF = 0x00080000
NO_START_OPTIMIZE = 0x00010000
ALT_EXTENDED_CLASS = 0x08000000
ANCHORED = 0x80000000
NO_UTF_CHECK = 0x40000000
OPTION_NAMES = [(UTF, "utf"), (UCP, "ucp"), (CASELESS, "caseless"),
                (ALT_EXTENDED_CLASS, "alt_extended_class")]

# The layout of a compiled pattern, pcre2_real_code of pcre2_intmodedep.h.
# Three pointers of memory control, two more pointers and the bitmap of
# starting code units stand before the two sizes.
BLOCKSIZE_AT = 5 * 8 + 32
CODE_START_AT = BLOCKSIZE_AT + 8
MAGIC_AT = CODE_START_AT + 8
MAGIC_NUMBER = 0x50435245

LINK_SIZE = 2
OP_ECLASS = 113
OP_KET = 122
OP_XCLASS = 112
OP_BRA = 137
XCL_MAP = 0x02
XCL_PROP = 3
XCL_NOTPROP = 4
XCL_LIST = 0x10
ECL_MAP = 0x01
ECL_XCLASS = 5


def get(data, pos):
    return int.from_bytes(data[pos:pos + LINK_SIZE], "big")


# The number of bytes before the end of the lists of characters that an
# OP_XCLASS item refers to.
def xclass_lists(data):
    pos = 1
    if data[0] & XCL_MAP:
        pos += 32
    while data[pos] in (XCL_PROP, XCL_NOTPROP):
        pos += 3
    if data[pos] >= XCL_LIST:
        return 2 * get(data, pos + 2)
    return 0


def eclass_lists(data):
    pos = 1
    if data[0] & ECL_MAP:
        pos += 32
    size = 0
    while pos < len(data):
        if data[pos] == ECL_XCLASS:
            length = get(data, pos + 1)
            size = max(size, xclass_lists(data[pos + 1 + LINK_SIZE:pos + length]))
            pos += length
        else:
            pos += 1
    return size


def utf8(c):
    if c < 0x80:
        return bytes([c])
    if c < 0x800:
        return bytes([0xc0 | c >> 6, 0x80 | c & 0x3f])
    if c < 0x10000:
        return bytes([0xe0 | c >> 12, 0x80 | c >> 6 & 0x3f, 0x80 | c & 0x3f])
    return bytes([0xf0 | c >> 18, 0x80 | c >> 12 & 0x3f, 0x80 | c >> 6 & 0x3f, 0x80 | c & 0x3f])


PROBES = [
    0x00, 0x09, 0x0a, 0x20, 0x24, 0x2b, 0x30, 0x39, 0x41, 0x46, 0x47, 0x5a, 0x5f, 0x60, 0x61,
    0x66, 0x6b, 0x7a, 0x7e, 0x7f, 0x80, 0x85, 0x9f, 0xa0, 0xaa, 0xad, 0xb5, 0xc0, 0xd7, 0xdf,
    0xff, 0x100, 0x101, 0x17f, 0x180, 0x1c5, 0x200, 0x2b0, 0x300, 0x370, 0x391, 0x3a9, 0x3b1,
    0x3c9, 0x410, 0x44f, 0x5d0, 0x600, 0x61c, 0x660, 0x669, 0x915, 0x966, 0x1680, 0x180e,
    0x1cd0, 0x2000, 0x200a, 0x200b, 0x2028, 0x2029, 0x202f, 0x205f, 0x2066, 0x2069, 0x206a,
    0x20ac, 0x212a, 0x2160, 0x3000, 0x3042, 0x30fc, 0x4e00, 0x7ffe, 0x7fff, 0x8000, 0x8001,
    0xabcd, 0xac00, 0xd7ff, 0xd800, 0xdfff, 0xe000, 0xfeff, 0xff10, 0xff19, 0xff21, 0xff26,
    0xff41, 0xff46, 0xff47, 0xfffe, 0xffff, 0x10000, 0x10001, 0x10400, 0x1d7ce, 0x1f600,
    0x20000, 0xe0001, 0xf0000, 0x10fffe, 0x10ffff,
]


def many(first, step, count, ranges=False):
    items = []
    for i in range(count):
        c = first + step * i
        if ranges and i % 3 == 0:
            items.append("\\x{%x}-\\x{%x}" % (c, c + step // 2))
        else:
            items.append("\\x{%x}" % c)
    return "".join(items)


PATTERNS = [
    # Single characters and ranges.
    (r"[\x{100}-\x{200}]", UTF),
    (r"[^\x{100}-\x{200}]", UTF),
    (r"[a-z\x{100}\x{200}-\x{300}]", UTF),
    (r"[^a-z\x{100}\x{200}-\x{300}]", UTF),
    (r"[\x{100}\x{102}\x{104}-\x{106}\x{3b1}]", UTF),
    (r"[\x{7ffe}-\x{8001}]", UTF),
    (r"[\x{ffff}-\x{10001}_]", UTF),
    (r"[\x{10000}-\x{10ffff}]", UTF),
    (r"[\x{10400}\x{1f600}]", UTF),
    (r"[\x{100}-\x{17f}k]", UTF | CASELESS),
    (r"[\x{3b1}-\x{3c9}s]", UTF | CASELESS),
    # Properties.
    (r"[\p{Lu}\x{100}]", UTF),
    (r"[\P{Lu}\x{3b1}]", UTF),
    (r"[^\p{Lu}\x{3b1}]", UTF),
    (r"[^\P{Lu}\x{3b1}]", UTF),
    (r"[\p{L&}1]", UTF),
    (r"[\p{Greek}\p{Nd}_]", UTF),
    (r"[\p{sc:Latin}\d]", UTF),
    (r"[\p{scx:Deva}!]", UTF),
    (r"[\p{scx:Hira}\p{sc:Common}]", UTF),
    (r"[\p{L}\p{Zs}]", UTF),
    (r"[\p{Lu}\P{L}]", UTF),
    (r"[\p{Xan}-]", UTF),
    (r"[\p{Xsp}x]", UTF),
    (r"[\p{Xps}x]", UTF),
    (r"[\P{Xsp}\x{2028}]", UTF),
    (r"[\p{Xwd}-]", UTF),
    (r"[\p{Xuc}x]", UTF),
    (r"[\P{Xuc}x]", UTF),
    (r"[\p{bidiclass:R}x]", UTF),
    (r"[\p{bc:AL}\p{bc:EN}]", UTF),
    (r"[\p{White_Space}x]", UTF),
    (r"[\p{XID_Start}\p{Dash}]", UTF),
    (r"[\P{Alphabetic}\x{100}]", UTF),
    (r"[\p{Lu}\x{1000}-\x{2000}\p{Nd}]", UTF),
    (r"[\p{Lu}\d]", UCP),
    (r"[^\p{Ll}\s]", UCP),
    # POSIX classes with Unicode properties.
    (r"[[:graph:]]", UTF | UCP),
    (r"[[:print:]]", UTF | UCP),
    (r"[[:punct:]]", UTF | UCP),
    (r"[[:xdigit:]]", UTF | UCP),
    (r"[^[:punct:]]", UTF | UCP),
    (r"[[:^graph:]x]", UTF | UCP),
    (r"[[:^print:][:xdigit:]]", UTF | UCP),
    (r"[[:alpha:][:punct:]\x{2028}]", UTF | UCP),
    (r"[[:punct:]a]", UCP),
    (r"[[:^xdigit:]]", UCP),
    # Lists of characters.
    ("[" + many(0x100, 2, 40) + "]", UTF),
    ("[^" + many(0x100, 2, 40) + "]", UTF),
    ("[" + many(0x100, 0x10, 40, True) + "]", UTF),
    ("[" + many(0x7f00, 0x10, 40, True) + "]", UTF),
    ("[" + many(0xff00, 0x10, 40, True) + "]", UTF),
    ("[" + many(0x10000, 3, 30) + "]", UTF),
    ("[^" + many(0x10000, 0x1000, 30, True) + "]", UTF),
    ("[" + many(0x100, 0x333, 60, True) + many(0x10000, 0x7777, 30, True) + "]", UTF),
    ("[^" + many(0x100, 0x333, 60, True) + many(0x10000, 0x7777, 30, True) + "]", UTF),
    ("[a-f\\p{Nd}" + many(0x100, 0x333, 60, True) + many(0x10000, 0x7777, 30, True) + "]", UTF),
    ("[" + many(0x100, 0x100, 20) + r"\x{500}-\x{12000}]", UTF),
    ("[" + many(0x100, 0x100, 20) + r"\x{7000}-\x{8000}\x{ffff}]", UTF),
    ("[" + many(0x8000, 0x100, 20) + r"\x{fff0}-\x{10010}]", UTF),
    ("[" + many(0x100, 4, 30) + r"\x{1000}-\x{10ffff}]", UTF),
    ("[" + many(0x100, 0x10, 40, True) + "]", UTF | CASELESS),
    ("[" + many(0x100, 2, 2) + many(0x8000, 2, 2) + many(0x10000, 2, 2) + "]", UTF),
    ("[" + many(0x100, 2, 3) + many(0x8000, 2, 3) + many(0x10000, 2, 3) + "]", UTF),
    ("[" + many(0x100, 2, 4) + many(0x8000, 2, 4) + many(0x10000, 2, 4) + "]", UTF),
    ("[" + many(0x100, 2, 9) + many(0x8000, 2, 9) + many(0x10000, 2, 9) + "]", UTF),
    # Classes with operations on sets.
    (r"(?[ \p{Greek} & \p{Ll} ])", UTF),
    (r"(?[ [\x{100}-\x{300}] - [\x{200}-\x{210}] ])", UTF),
    (r"(?[ \p{L} ^ \p{Lu} ])", UTF),
    (r"(?[ ! \p{L} + [a-z] ])", UTF),
    (r"(?[ (\p{Greek} + \p{Cyrillic}) & ! \p{Lu} ])", UTF),
    (r"(?[ \p{Lu} & [\x{100}-\x{2000}] ])", UTF),
    (r"(?[ (" + "[" + many(0x100, 0x10, 40, True) + r"] - \p{Lu}) + [\x{10400}] ])", UTF),
    (r"[\p{Greek}&&\p{Ll}]", UTF | ALT_EXTENDED_CLASS),
    (r"[\p{L}--\p{Lu}]", UTF | ALT_EXTENDED_CLASS),
    (r"[\p{L}~~[\x{100}-\x{300}]]", UTF | ALT_EXTENDED_CLASS),
    (r"[^\p{Greek}&&\p{Ll}]", UTF | ALT_EXTENDED_CLASS),
    (r"(?[ \p{Lu} & \p{Latin} ])", UCP),
]


def vector(pattern, options):
    text = pattern.encode("ascii")
    errorcode = ctypes.c_int()
    erroroffset = size_t()
    # Without the start optimizations every answer comes from the matching
    # of the class itself.
    code = dll.pcre2_compile_8(text, len(text), options | NO_START_OPTIMIZE,
                               ctypes.byref(errorcode), ctypes.byref(erroroffset), None)
    if not code:
        sys.exit(f"** {pattern}: error {errorcode.value} at {erroroffset.value}")

    head = ctypes.string_at(code, MAGIC_AT + 4)
    blocksize, code_start, magic = struct.unpack_from("<QQI", head, BLOCKSIZE_AT)
    if magic != MAGIC_NUMBER:
        sys.exit("** The layout of a compiled pattern is not the expected one")
    block = ctypes.string_at(code, blocksize)
    compiled = block[code_start:]

    # The pattern is one class, so the item stands right after the opening
    # of the outer group and the end of the group follows it.
    start = 1 + LINK_SIZE
    if compiled[0] != OP_BRA or compiled[start] not in (OP_XCLASS, OP_ECLASS):
        return None
    length = get(compiled, start + 1)
    if compiled[start + length] != OP_KET:
        sys.exit(f"** {pattern}: something follows the class")
    data = compiled[start + 1 + LINK_SIZE:start + length]
    if compiled[start] == OP_XCLASS:
        kind, lists_size = "X", xclass_lists(data)
    else:
        kind, lists_size = "E", eclass_lists(data)
    lists = block[code_start - lists_size:code_start]

    probes = set(PROBES)
    for number in re.findall(r"\\x\{([0-9a-f]+)\}", pattern):
        c = int(number, 16)
        probes.update(p for p in (c - 1, c, c + 1) if p <= 0x10ffff)
    utf = options & UTF != 0
    match_data = dll.pcre2_match_data_create_from_pattern_8(code, None)
    answers = []
    for c in sorted(probes):
        if not utf and c > 0xff:
            continue
        subject = utf8(c) if utf else bytes([c])
        rc = dll.pcre2_match_8(code, subject, len(subject), 0, ANCHORED | NO_UTF_CHECK,
                               match_data, None)
        if rc not in (1, -1):
            sys.exit(f"** {pattern}: match error {rc} for {c:x}")
        answers.append(f"{c:x}={int(rc == 1)}")

    names = ",".join(name for bit, name in OPTION_NAMES if options & bit)
    return "\t".join([kind, f"/{pattern}/{names}", data.hex(), lists.hex() or "-",
                      ",".join(answers)])


def main():
    version = ctypes.create_string_buffer(64)
    dll.pcre2_config_8(11, version)  # PCRE2_CONFIG_VERSION
    lines = []
    skipped = []
    for pattern, options in PATTERNS:
        line = vector(pattern, options)
        if line is None:
            skipped.append(pattern)
        else:
            lines.append(line)
    OUT.parent.mkdir(exist_ok=True)
    with open(OUT, "w", encoding="ascii", newline="\n") as file:
        file.write("\n".join(lines) + "\n")
    kinds = [line[0] for line in lines]
    print(f"PCRE2 {version.value.decode()}: {kinds.count('X')} XCLASS and "
          f"{kinds.count('E')} ECLASS vectors")
    for pattern in skipped:
        print(f"no extended class in /{pattern[:60]}/")


main()
