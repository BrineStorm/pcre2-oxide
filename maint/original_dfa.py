#!/usr/bin/env python3
"""Records what the DFA matcher of the original finds for the subject
lines of its tests.

Usage: original_dfa.py <libpcre2-8 shared library> [output file]

The patterns and subjects are the ones of the test files of the original
for DFA matching, without and with UTF. Each pattern is compiled by a
shared library of the original twice, with the default optimizations and
without the ones that run after the code generator. The record keeps the
compiled pattern, so that a test runs the DFA matcher of the port on the
code of the original. The result goes to tests/original_dfa.txt.

Lines of the output, each with fields that a space separates:

    P  compile options, pattern
    C  the fields of the compiled pattern, as in tests/original_match.txt
    S  match options, start offset, subject
    R  return code, the pairs of the vector of offsets, start, leftmost and
       rightmost code unit looked at. The pairs are as many as the return
       code says, the whole vector for a return code of zero and one pair
       for a partial match. An error has the return code alone.
    K  the least match limit, the least depth limit and the least heap
       limit that give the same result, or hyphens for a result that is an
       error.

Numbers in hex are options, flags and code units. Byte strings are in hex
and a hyphen stands for an empty one. A subject line is used when its
escapes are simple and it has no modifiers. Each subject is matched as it
is, for all its matches and for the shortest one, and without its last
code unit with a soft and with a hard partial match. After a hard partial
match the last code unit is matched as a restart. The matches of a pattern
share one workspace of 1000 integers, like in the test program of the
original, and the vector of offsets has room for 10 pairs.

A few patterns of this script come after the ones of the test files. They
nest calls of groups and assertions deeply enough to take heap memory.
"""

import ctypes
import pathlib
import sys

sys.dont_write_bytecode = True
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import original_code  # noqa: E402
import original_match  # noqa: E402

ROOT = original_code.ROOT
TESTDATA = original_code.TESTDATA
INPUTS = ["testinput6", "testinput7"]

PCRE2_PARTIAL_SOFT = 0x10
PCRE2_PARTIAL_HARD = 0x20
PCRE2_DFA_RESTART = 0x40
PCRE2_DFA_SHORTEST = 0x80
PCRE2_ERROR_PARTIAL = -2
WORKSPACE = 1000
PAIRS = 10
LIMITS = {"match": 10_000_000, "depth": 10_000_000, "heap": 20_000_000}

# Patterns with their options and subjects that take heap memory for
# nested calls, which the test files hardly do.
DEEP = [
    (0, rb"^(a(?1)?b)$", [b"a" * n + b"b" * n for n in (1, 2, 3, 4, 7, 12, 40)]),
    (0, rb"\((?:[^()]++|(?R))*\)", [b"(" * n + b"x" + b")" * n for n in (1, 3, 5, 9, 30)]),
    (0, rb"(?=(?=(?=(?=(?=(?=(?=(?=(?=a)))))))))a", [b"a", b"b"]),
    (0, rb"(?>a(?>b(?>c(?>d(?>e(?>f(?>g(?>h))))))))", [b"abcdefgh", b"abcdefg"]),
    (0, rb"^(?:(a)|b)*+(?<=(?<!(?<=x)c)b)$", [b"abab", b"aba"]),
    (0, rb"(a|(?R))*z", [b"aaaz", b"aaa"]),
    (0, rb"(?:a(?R)?)+", [b"a" * 6, b"a" * 14]),
]


class Library(original_match.Library):
    def __init__(self, path):
        super().__init__(path)
        vp, sz, u32 = ctypes.c_void_p, ctypes.c_size_t, ctypes.c_uint32
        self.lib.pcre2_match_data_create_8.restype = vp
        self.lib.pcre2_match_data_create_8.argtypes = [u32, vp]
        self.lib.pcre2_set_heap_limit_8.argtypes = [vp, u32]
        self.lib.pcre2_dfa_match_8.argtypes = [
            vp, ctypes.c_char_p, sz, sz, u32, vp, vp, ctypes.POINTER(ctypes.c_int), sz,
        ]

    def dfa_match(self, code, subject, options, workspace, offset=0, **limits):
        """The return code and the R line of a DFA match."""
        lib = self.lib
        lib.pcre2_set_match_limit_8(self.context, limits.get("match", LIMITS["match"]))
        lib.pcre2_set_depth_limit_8(self.context, limits.get("depth", LIMITS["depth"]))
        lib.pcre2_set_heap_limit_8(self.context, limits.get("heap", LIMITS["heap"]))
        data = lib.pcre2_match_data_create_8(PAIRS, None)
        rc = lib.pcre2_dfa_match_8(
            code, subject, len(subject), offset, options, data, self.context, workspace, WORKSPACE
        )
        ovector = lib.pcre2_get_ovector_pointer_8(data)
        startchar = lib.pcre2_get_startchar_8(data)
        left = ctypes.c_size_t.from_address(data + original_match.LEFTCHAR).value
        right = ctypes.c_size_t.from_address(data + original_match.RIGHTCHAR).value
        pairs = rc if rc > 0 else PAIRS if rc == 0 else 1 if rc == PCRE2_ERROR_PARTIAL else 0
        offsets = " ".join(str(ovector[i]) for i in range(2 * pairs))
        lib.pcre2_match_data_free_8(data)
        if pairs == 0:
            return rc, f"R {rc}"
        return rc, f"R {rc} {offsets} {startchar} {left} {right}"

    def least_dfa_limit(self, code, subject, rc, which):
        """The least limit of one kind that gives the same return code."""
        workspace = (ctypes.c_int * WORKSPACE)()
        low, high = 0, LIMITS[which]
        while low < high:
            middle = (low + high) // 2
            if self.dfa_match(code, subject, 0, workspace, **{which: middle})[0] == rc:
                high = middle
            else:
                low = middle + 1
        return low


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    library = Library(sys.argv[1])
    output = pathlib.Path(sys.argv[2]) if len(sys.argv) > 2 else ROOT / "tests" / "original_dfa.txt"

    lines = []
    seen = set()
    counts = [0, 0]

    def run(code, workspace, options, text):
        counts[1] += 1
        rc, result = library.dfa_match(code, text, options, workspace)
        lines.append(f"S {options:x} 0 {text.hex() or '-'}")
        lines.append(result)
        return rc

    def blocks():
        for name in INPUTS:
            for options, pattern, data in original_code.blocks_of((TESTDATA / name).read_bytes()):
                utf = options & original_code.OPTIONS["utf"] != 0
                subjects = (original_match.subject_of(line, utf) for line in data)
                yield options, pattern, [s for s in subjects if s is not None]
        yield from DEEP

    for options, pattern, subjects in blocks():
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
            workspace = (ctypes.c_int * WORKSPACE)()
            for subject in subjects:
                rc = run(code, workspace, 0, subject)
                if rc < 0 and rc != -1:
                    lines.append("K - - -")
                else:
                    least = (library.least_dfa_limit(code, subject, rc, w) for w in LIMITS)
                    lines.append("K " + " ".join(str(limit) for limit in least))
                run(code, workspace, PCRE2_DFA_SHORTEST, subject)
                if subject:
                    run(code, workspace, PCRE2_PARTIAL_SOFT, subject[:-1])
                    rc = run(code, workspace, PCRE2_PARTIAL_HARD, subject[:-1])
                    if rc == PCRE2_ERROR_PARTIAL:
                        run(code, workspace, PCRE2_DFA_RESTART, subject[-1:])
            library.lib.pcre2_code_free_8(code)

    output.write_text("\n".join(lines) + "\n", encoding="ascii", newline="\n")
    print(f"{counts[0]} compiled patterns and {counts[1]} matches written to {output}")


if __name__ == "__main__":
    main()
