#!/usr/bin/env python3
"""Measures the speed of a PCRE2 library through ctypes.

Usage: bench.py <library> [name filter]
       bench.py --compare <library A> <library B> [name filter]

The library is pcre2.dll of the port or libpcre2-8-0.dll of the original.
Each case compiles a pattern once and matches it against a subject many
times, and prints the time of one call. Run each library in a process of
its own, as a second library loaded into a process runs slower.

--compare runs each case for both libraries in turn, in processes of their
own, three times, and prints the best times and their ratio, so that a
busy moment of the machine counts for neither.
"""

import ctypes
import subprocess
import sys
import time

UTF = 0x00080000
CASELESS = 0x00000008

TEXT = (b"The quick brown fox jumps over the lazy dog. Lorem ipsum dolor sit amet, "
        b"consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore. ") * 40
MAIL = b"x" * 200 + b" mail john@example.com on 2026-11-13"
UTF_TEXT = ("Добрый день, мир! Grüße aus Köln. Καλημέρα κόσμε. " * 40).encode()

# Name, pattern, options, subject, DFA.
CASES = [
    ("literal", rb"zebra", 0, TEXT, False),
    ("literal-found", rb"labore\. The", 0, TEXT, False),
    ("caseless", rb"ZEBRA", CASELESS, TEXT, False),
    ("alternation", rb"zebra|giraffe|elephant", 0, TEXT, False),
    ("class-scan", rb"[0-9]{4}-[0-9]{2}", 0, TEXT, False),
    ("words", rb"\b\w+ing\b", 0, TEXT, False),
    ("date-or-mail", rb"(?<y>\d{4})-(?<m>\d\d)-(?<d>\d\d)|[a-z]+@[a-z]+\.(com|org)", 0, MAIL, False),
    ("backtrack", rb"(a|b|ab)*c", 0, b"ab" * 12, False),
    ("nested-groups", rb"((a+)(b+))+c", 0, b"aabb" * 30 + b"c", False),
    ("lazy-dot", rb"<.*?>", 0, b"x" * 300 + b"<tag>", False),
    ("greedy-dot", rb"^.*dog", 0, TEXT[:600], False),
    ("utf-letters", r"\p{L}+ые".encode(), UTF, UTF_TEXT, False),
    ("utf-caseless", "КАЛИМЕРА|köln".encode(), UTF | CASELESS, UTF_TEXT, False),
    ("dfa-alternation", rb"fox|dog|cat", 0, TEXT, True),
]


class Library:
    def __init__(self, path):
        lib = ctypes.CDLL(path)
        self.compile = lib.pcre2_compile_8
        self.compile.restype = ctypes.c_void_p
        self.compile.argtypes = [ctypes.c_char_p, ctypes.c_size_t, ctypes.c_uint32,
                                 ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_size_t),
                                 ctypes.c_void_p]
        self.data = lib.pcre2_match_data_create_from_pattern_8
        self.data.restype = ctypes.c_void_p
        self.data.argtypes = [ctypes.c_void_p, ctypes.c_void_p]
        self.match = lib.pcre2_match_8
        self.match.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_size_t, ctypes.c_size_t,
                               ctypes.c_uint32, ctypes.c_void_p, ctypes.c_void_p]
        self.dfa = lib.pcre2_dfa_match_8
        self.dfa.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_size_t, ctypes.c_size_t,
                             ctypes.c_uint32, ctypes.c_void_p, ctypes.c_void_p,
                             ctypes.POINTER(ctypes.c_int), ctypes.c_size_t]


def measure(library, pattern, options, subject, dfa):
    error, offset = ctypes.c_int(), ctypes.c_size_t()
    code = library.compile(pattern, len(pattern), options, ctypes.byref(error), ctypes.byref(offset), None)
    if not code:
        return None, error.value
    data = library.data(code, None)
    workspace = (ctypes.c_int * 1000)()
    if dfa:
        call = lambda: library.dfa(code, subject, len(subject), 0, 0, data, None, workspace, 1000)
    else:
        call = lambda: library.match(code, subject, len(subject), 0, 0, data, None)
    rc = call()
    # About half a second for each case.
    count, elapsed = 1, 0.0
    while elapsed < 0.05:
        count *= 2
        start = time.perf_counter()
        for _ in range(count):
            call()
        elapsed = time.perf_counter() - start
    count = max(1, int(count * 0.2 / elapsed))
    best = None
    for _ in range(3):
        start = time.perf_counter()
        for _ in range(count):
            call()
        each = (time.perf_counter() - start) / count
        best = each if best is None else min(best, each)
    return best, rc


def compare(first, second, wanted):
    def run(library, name):
        output = subprocess.run([sys.executable, "-I", __file__, library, name],
                                capture_output=True, text=True).stdout
        line = next(line for line in output.splitlines() if line.split()[0] == name)
        return float(line.split()[1])

    for name, *_ in CASES:
        if wanted not in name:
            continue
        a = b = float("inf")
        for _ in range(3):
            a = min(a, run(first, name))
            b = min(b, run(second, name))
        print(f"{name:16} {a:9.2f} us {b:9.2f} us  x{b / a:.2f}")


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    if sys.argv[1] == "--compare":
        compare(sys.argv[2], sys.argv[3], sys.argv[4] if len(sys.argv) > 4 else "")
        return
    library = Library(sys.argv[1])
    wanted = sys.argv[2] if len(sys.argv) > 2 else ""
    for name, pattern, options, subject, dfa in CASES:
        if wanted not in name:
            continue
        seconds, rc = measure(library, pattern, options, subject, dfa)
        if seconds is None:
            print(f"{name:16} compile error {rc}")
        else:
            print(f"{name:16} {seconds * 1e6:9.2f} us  rc {rc}")


if __name__ == "__main__":
    main()
