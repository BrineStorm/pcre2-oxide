"""substitute_fuzz.py <original dll> <port dll> [seed] [count]: random global
substitutions in both libraries, with random options and limits. The return
code, the length and the text must be equal."""

import ctypes
import random
import sys

P, SZ, U32 = ctypes.c_void_p, ctypes.c_size_t, ctypes.c_uint32
CASELESS, MULTILINE, DOTALL, FIRSTLINE, UTF, UCP = 0x8, 0x400, 0x20, 0x100, 0x80000, 0x20000
GLOBAL, EXTENDED, OVERFLOW = 0x100, 0x200, 0x1000
NOTBOL, NOTEOL, NOTEMPTY, NOTEMPTY_ATSTART, ANCHORED, NO_UTF_CHECK = 1, 2, 4, 8, 0x80000000, 0x40000000


class Library:
    def __init__(self, path):
        lib = ctypes.CDLL(path)
        self.lib = lib
        lib.pcre2_compile_8.restype = P
        lib.pcre2_compile_8.argtypes = [ctypes.c_char_p, SZ, U32, ctypes.POINTER(ctypes.c_int), ctypes.POINTER(SZ), P]
        lib.pcre2_match_context_create_8.restype = P
        lib.pcre2_match_context_create_8.argtypes = [P]
        for name in ("pcre2_set_match_limit_8", "pcre2_set_depth_limit_8", "pcre2_set_heap_limit_8"):
            getattr(lib, name).argtypes = [P, U32]
        lib.pcre2_substitute_8.restype = ctypes.c_int
        lib.pcre2_substitute_8.argtypes = [P, ctypes.c_char_p, SZ, SZ, U32, P, P, ctypes.c_char_p, SZ, ctypes.c_char_p, ctypes.POINTER(SZ)]
        lib.pcre2_match_context_free_8.argtypes = [P]
        lib.pcre2_code_free_8.argtypes = [P]

    def run(self, pattern, coptions, subject, start, options, limits, replacement, size):
        lib = self.lib
        error, offset = ctypes.c_int(), SZ()
        code = lib.pcre2_compile_8(pattern, len(pattern), coptions, ctypes.byref(error), ctypes.byref(offset), None)
        if not code:
            return ("compile", error.value, offset.value)
        context = None
        if limits:
            context = lib.pcre2_match_context_create_8(None)
            for name, value in limits.items():
                getattr(lib, f"pcre2_set_{name}_limit_8")(context, value)
        out = ctypes.create_string_buffer(size + 1)
        length = SZ(size)
        rc = lib.pcre2_substitute_8(code, subject, len(subject), start, options, None, context, replacement, len(replacement), out, ctypes.byref(length))
        text = out.raw[: length.value] if rc >= 0 else b""
        if context:
            lib.pcre2_match_context_free_8(context)
        lib.pcre2_code_free_8(code)
        return (rc, length.value, text)


ATOMS = [b"a", b"b", b"ab", b".", b"\\w", b"\\d", b"\\s", b"[ab]", b"[^a]", b"\\b", b"^", b"$", b"(a)", b"(a|b)",
         b"(?:ab|a)", b"a*", b"b+", b"a?", b"\\w*", b"\\w+?", b"(?=a)", b"(?<=b)", b"(?!b)", b"\\K", b"x", b"\\x{e9}",
         b"\\R", b"\\N", b"(?i)a", b"\\X", b"(*SKIP)", b"\\G", b"(?m)^", b"(?m)$", b"\\A", b"\\z", b"\\Z", b"\\1"]
STARTS = [b"", b"", b"", b"(*CRLF)", b"(*ANYCRLF)", b"(*CR)", b"(*ANY)", b"(*NOTEMPTY)", b"(*NOTEMPTY_ATSTART)",
          b"(*LIMIT_MATCH=20)", b"(*LIMIT_DEPTH=3)", b"(*LIMIT_HEAP=1)"]
PIECES = [b"a", b"b", b"ab", b" ", b"\n", b"\r\n", b"\r", b"x", b"1", b"A", b"\xc3\xa9", b"\xc3\x89", b"aa", b"bbb", b"", b"_"]
BAD = [b"\xff", b"\xc3", b"\x80"]
REPLACEMENTS = [b"#", b"", b"<$0>", b"$1", b"[${1:-no}]", b"\\U$0"]


def case(rng):
    pattern = rng.choice(STARTS) + b"".join(rng.choice(ATOMS) for _ in range(rng.randint(1, 4)))
    if rng.random() < 0.2:
        pattern += b"|" + rng.choice(ATOMS)
    coptions = 0
    for bit, chance in ((CASELESS, 0.2), (MULTILINE, 0.3), (DOTALL, 0.2), (FIRSTLINE, 0.1), (UTF, 0.4), (UCP, 0.15)):
        if rng.random() < chance:
            coptions |= bit
    subject = b"".join(rng.choice(PIECES) for _ in range(rng.randint(0, 12)))
    if rng.random() < 0.05:
        cut = rng.randint(0, len(subject))
        subject = subject[:cut] + rng.choice(BAD) + subject[cut:]
    options = GLOBAL if rng.random() < 0.9 else 0
    for bit, chance in ((NOTBOL, 0.1), (NOTEOL, 0.1), (NOTEMPTY, 0.1), (NOTEMPTY_ATSTART, 0.1), (ANCHORED, 0.08),
                        (EXTENDED, 0.5), (OVERFLOW, 0.2), (NO_UTF_CHECK, 0.05)):
        if rng.random() < chance:
            options |= bit
    if options & NO_UTF_CHECK and coptions & UTF:
        # A subject that is not valid UTF is not defined without the check.
        try:
            subject.decode("utf-8")
        except UnicodeDecodeError:
            options &= ~NO_UTF_CHECK
    limits = {}
    if rng.random() < 0.3:
        limits[rng.choice(["match", "depth", "heap"])] = rng.choice([0, 1, 2, 3, 5, 10, 30])
    start = rng.randint(0, len(subject) + 1) if rng.random() < 0.15 else 0
    if start and coptions & UTF and (b"(*ANY" in pattern or b"\\X" in pattern):
        # `^` and \X look back to the start of the subject, so such a case
        # skips the check of UTF.
        try:
            subject[:start].decode("utf-8")
            subject[start:].decode("utf-8")
            options |= NO_UTF_CHECK
        except UnicodeDecodeError:
            start = 0
    size = rng.choice([200, 200, 200, 8, 3, 0])
    return pattern, coptions, subject, start, options, limits, rng.choice(REPLACEMENTS), size


def main():
    original, port = Library(sys.argv[1]), Library(sys.argv[2])
    seed = int(sys.argv[3]) if len(sys.argv) > 3 else 1
    count = int(sys.argv[4]) if len(sys.argv) > 4 else 20000
    rng = random.Random(seed)
    differ = ran = errors = 0
    for _ in range(count):
        args = case(rng)
        a = original.run(*args)
        if a[0] == "compile":
            continue
        b = port.run(*args)
        ran += 1
        errors += a[0] < 0
        if a != b:
            differ += 1
            if differ <= 10:
                print("DIFF", args, a, b)
    print(f"{ran} substitutions, {errors} with an error, {differ} differ")
    sys.exit(1 if differ else 0)


main()
