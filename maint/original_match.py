#!/usr/bin/env python3
"""Records what the original finds for the subject lines of its tests.

Usage: original_match.py <libpcre2-8 shared library> [output file]

The patterns and subjects are the ones of the test files of the original
for Perl compatibility, for the API and for UTF-8, without and with UTF.
Each pattern is compiled by a shared library of the original twice, with
the default optimizations and without the ones that run after
the code generator. The record keeps the compiled pattern, so that a test
runs the matching engine of the port on the code of the original. The
result goes to tests/original_match.txt.

Lines of the output, each with fields that a space separates:

    P  compile options, pattern
    C  the fields of the compiled pattern that the matching reads: flags,
       overall options, extra options, optimization flags, the heap, match
       and depth limits of the pattern, first and last
       code unit, newline, \\R convention, longest lookbehind, least length,
       highest group, highest back reference, size of a name entry, count
       of names, start bitmap, name table or a hyphen, code
    S  match options, start offset, subject
    R  return code, the pairs of the vector of offsets up to the return
       code with a hyphen for an unset offset, start, leftmost and rightmost
       code unit looked at, mark or a hyphen
    K  the least match limit and the least depth limit that give the same
       result, or hyphens for a result that is an error. A limit of zero
       means that the match did not run, as when the optimizations of the
       start find that it cannot match.

Numbers in hex are options, flags and code units. Byte strings are in hex
and a hyphen stands for an empty one. A subject line is used when its
escapes are simple and it has no modifiers. Each subject is matched as it
is, and without its last code unit with a soft and with a hard partial
match.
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
INPUTS = ["testinput1", "testinput2", "testinput4", "testinput5", "testinput10"]

PCRE2_PARTIAL_SOFT = 0x10
PCRE2_PARTIAL_HARD = 0x20
PCRE2_ERROR_MATCHLIMIT = -47
PCRE2_ERROR_DEPTHLIMIT = -53
UNSET = 2**64 - 1
# The offsets of the mark and of the leftmost and the rightmost code unit in
# a match data block of a 64-bit build, which has no function for them.
MARK = 40
LEFTCHAR = 80
RIGHTCHAR = 88
STARTCHAR = 96

ESCAPES = {
    ord("a"): 7, ord("b"): 8, ord("e"): 27, ord("f"): 12,
    ord("n"): 10, ord("r"): 13, ord("t"): 9, ord("v"): 11,
}
HEX = b"0123456789abcdefABCDEF"


def encode(value, utf):
    """A character of a subject, in UTF-8 in UTF mode and as a byte
    otherwise, or None for one that this script does not handle."""
    if utf:
        return chr(value).encode("utf-8", "surrogatepass") if value <= 0x10FFFF else None
    return bytes([value]) if value <= 255 else None


def subject_of(line, utf=False):
    """The subject of a data line, decoded like the test program of the
    original does, or None for a line that this script does not handle.
    In UTF mode an octal escape above 255 and a hexadecimal escape in
    braces give a character in UTF-8, other escapes give a byte."""
    text = line.strip()
    out = bytearray()
    i = 0
    while i < len(text):
        c = text[i]
        i += 1
        if c != ord("\\"):
            out.append(c)
            continue
        if i >= len(text):
            break
        c = text[i]
        i += 1
        if c in ESCAPES:
            out.append(ESCAPES[c])
        elif c == ord("\\"):
            out.append(c)
        elif ord("0") <= c <= ord("7"):
            value = c - ord("0")
            for _ in range(2):
                if i < len(text) and ord("0") <= text[i] <= ord("7"):
                    value = value * 8 + text[i] - ord("0")
                    i += 1
            char = encode(value, utf) if value > 255 else bytes([value])
            if char is None:
                return None
            out += char
        elif c == ord("x"):
            if i < len(text) and text[i] == ord("{"):
                end = text.find(b"}", i)
                digits = text[i + 1 : end] if end > 0 else b""
                if not digits or len(digits) > 8 or any(d not in HEX for d in digits):
                    return None
                char = encode(int(digits, 16), utf)
                if char is None:
                    return None
                out += char
                i = end + 1
            else:
                value = 0
                for _ in range(2):
                    if i < len(text) and text[i] in HEX:
                        value = value * 16 + int(text[i : i + 1], 16)
                        i += 1
                out.append(value)
        elif chr(c).isalnum() or c in b"=[":
            return None
        else:
            out.append(c)
    return bytes(out)


class Library:
    def __init__(self, path):
        lib = ctypes.CDLL(path)
        original_code.check_version(lib)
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
        lib.pcre2_get_ovector_pointer_8.restype = ctypes.POINTER(sz)
        lib.pcre2_get_ovector_pointer_8.argtypes = [vp]
        lib.pcre2_get_startchar_8.restype = sz
        lib.pcre2_get_startchar_8.argtypes = [vp]
        lib.pcre2_get_mark_8.restype = vp
        lib.pcre2_get_mark_8.argtypes = [vp]
        lib.pcre2_match_context_create_8.restype = vp
        lib.pcre2_match_context_create_8.argtypes = [vp]
        lib.pcre2_match_context_free_8.argtypes = [vp]
        lib.pcre2_set_match_limit_8.argtypes = [vp, u32]
        lib.pcre2_set_depth_limit_8.argtypes = [vp, u32]
        self.lib = lib
        self.context = lib.pcre2_match_context_create_8(None)

    def compile(self, pattern, options):
        error, offset = ctypes.c_int(), ctypes.c_size_t()
        return self.lib.pcre2_compile_8(
            pattern, len(pattern), options, ctypes.byref(error), ctypes.byref(offset), None
        )

    def header(self, code):
        """The C line of a compiled pattern."""
        fields = original_code.HEADER.unpack(ctypes.string_at(code, original_code.HEADER.size))
        blocksize, code_start = fields[4], fields[5]
        block = ctypes.string_at(code, blocksize)
        names = block[original_code.HEADER_SIZE : code_start].hex() or "-"
        (bitmap, flags, overall, extra, optimization, first, last, bsr, newline, lookbehind,
         minlength, top_bracket, top_backref, entry_size, name_count) = (
            fields[3], fields[10], fields[8], fields[9], fields[24], fields[14], fields[15],
            fields[16], fields[17], fields[18], fields[19], fields[20], fields[21], fields[22],
            fields[23],
        )
        return (
            f"C {flags:x} {overall:x} {extra:x} {optimization:x} {fields[11]:x} {fields[12]:x} "
            f"{fields[13]:x} {first:x} {last:x} {newline} "
            f"{bsr} {lookbehind} {minlength} {top_bracket} {top_backref} {entry_size} "
            f"{name_count} {bitmap.hex()} {names} {block[code_start:].hex()}"
        )

    def match(self, code, subject, options, match_limit=None, depth_limit=None):
        """The return code and the R line of a match."""
        lib = self.lib
        lib.pcre2_set_match_limit_8(self.context, 10_000_000 if match_limit is None else match_limit)
        lib.pcre2_set_depth_limit_8(self.context, 10_000_000 if depth_limit is None else depth_limit)
        data = lib.pcre2_match_data_create_from_pattern_8(code, None)
        # A match that fails before it starts, as for a subject that is not
        # valid UTF-8, leaves the mark of a new block as it is, which is
        # whatever the memory had.
        ctypes.c_void_p.from_address(data + MARK).value = None
        rc = lib.pcre2_match_8(code, subject, len(subject), 0, options, data, self.context)
        ovector = lib.pcre2_get_ovector_pointer_8(data)
        startchar = lib.pcre2_get_startchar_8(data)
        if startchar != ctypes.c_size_t.from_address(data + STARTCHAR).value:
            sys.exit("the layout of a match data block is not the expected one")
        left = ctypes.c_size_t.from_address(data + LEFTCHAR).value
        right = ctypes.c_size_t.from_address(data + RIGHTCHAR).value
        # A mark can have a zero in it. Its length is in the code unit
        # before it.
        mark = lib.pcre2_get_mark_8(data)
        if mark:
            mark = ctypes.string_at(mark, ctypes.c_uint8.from_address(mark - 1).value)
        mark = mark.hex() or "-" if mark else "-"
        pairs = rc if rc > 0 else 1 if rc == -2 else 0
        offsets = " ".join(
            "-" if ovector[i] == UNSET else str(ovector[i]) for i in range(2 * pairs)
        )
        lib.pcre2_match_data_free_8(data)
        if rc < 0 and rc != -2:
            return rc, f"R {rc} {mark}"
        return rc, f"R {rc} {offsets} {startchar} {left} {right} {mark}"

    def least_limit(self, code, subject, rc, which):
        """The least limit of one kind that gives the same return code."""
        low, high = 0, 10_000_000
        while low < high:
            middle = (low + high) // 2
            limits = {"match_limit": middle} if which == "match" else {"depth_limit": middle}
            if self.match(code, subject, 0, **limits)[0] == rc:
                high = middle
            else:
                low = middle + 1
        return low


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    library = Library(sys.argv[1])
    output = pathlib.Path(sys.argv[2]) if len(sys.argv) > 2 else ROOT / "tests" / "original_match.txt"

    lines = []
    seen = set()
    counts = [0, 0]
    for name in INPUTS:
        for options, pattern, data in original_code.blocks_of((TESTDATA / name).read_bytes()):
            utf = options & original_code.OPTIONS["utf"] != 0
            subjects = [s for s in (subject_of(line, utf) for line in data) if s is not None]
            if not subjects or (options, pattern) in seen:
                continue
            seen.add((options, pattern))
            for compile_options in (options, options | original_code.PLAIN):
                code = library.compile(pattern, compile_options)
                if not code:
                    break
                counts[0] += 1
                lines.append(f"P {compile_options:x} {pattern.hex() or '-'}")
                lines.append(library.header(code))
                for subject in subjects:
                    runs = [(0, subject)]
                    if subject:
                        runs += [(PCRE2_PARTIAL_SOFT, subject[:-1]), (PCRE2_PARTIAL_HARD, subject[:-1])]
                    for match_options, text in runs:
                        counts[1] += 1
                        rc, result = library.match(code, text, match_options)
                        lines.append(f"S {match_options:x} 0 {text.hex() or '-'}")
                        lines.append(result)
                        if match_options == 0:
                            if rc in (PCRE2_ERROR_MATCHLIMIT, PCRE2_ERROR_DEPTHLIMIT) or rc < -2:
                                lines.append("K - -")
                            else:
                                lines.append(
                                    f"K {library.least_limit(code, text, rc, 'match')} "
                                    f"{library.least_limit(code, text, rc, 'depth')}"
                                )
                library.lib.pcre2_code_free_8(code)

    output.write_text("\n".join(lines) + "\n", encoding="ascii", newline="\n")
    print(f"{counts[0]} compiled patterns and {counts[1]} matches written to {output}")


if __name__ == "__main__":
    main()
