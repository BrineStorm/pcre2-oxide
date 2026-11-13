#!/usr/bin/env python3
"""Compares the limits of a match between two PCRE2 libraries: the least
match limit and the least depth limit that let each match run to its end,
the result at each limit, the size of the frames afterwards and the least
heap limit. The counts of frames must be the same for a library that
counts a frame without making it.

Usage: limits_check.py <library A> <library B> [seed] [random cases]
"""
import ctypes
import random
import sys

MATCHLIMIT, DEPTHLIMIT, HEAPLIMIT = -47, -53, -63
UTF, CASELESS, DOTALL, MULTILINE = 0x00080000, 0x8, 0x20, 0x400
PARTIAL_SOFT, PARTIAL_HARD = 0x10, 0x20


class Library:
    def __init__(self, path):
        lib = ctypes.CDLL(path)
        self.lib = lib
        P, S, U, I = ctypes.c_void_p, ctypes.c_size_t, ctypes.c_uint32, ctypes.c_int
        lib.pcre2_compile_8.restype = P
        lib.pcre2_compile_8.argtypes = [ctypes.c_char_p, S, U, ctypes.POINTER(I), ctypes.POINTER(S), P]
        lib.pcre2_match_data_create_from_pattern_8.restype = P
        lib.pcre2_match_data_create_from_pattern_8.argtypes = [P, P]
        lib.pcre2_match_8.argtypes = [P, ctypes.c_char_p, S, S, U, P, P]
        lib.pcre2_match_context_create_8.restype = P
        lib.pcre2_match_context_create_8.argtypes = [P]
        for name in ("pcre2_set_match_limit_8", "pcre2_set_depth_limit_8", "pcre2_set_heap_limit_8"):
            getattr(lib, name).argtypes = [P, U]
        lib.pcre2_get_match_data_heapframes_size_8.restype = S
        lib.pcre2_get_match_data_heapframes_size_8.argtypes = [P]
        lib.pcre2_get_ovector_pointer_8.restype = ctypes.POINTER(S)
        lib.pcre2_get_ovector_pointer_8.argtypes = [P]
        lib.pcre2_get_ovector_count_8.restype = U
        lib.pcre2_get_ovector_count_8.argtypes = [P]
        lib.pcre2_get_startchar_8.restype = S
        lib.pcre2_get_startchar_8.argtypes = [P]
        lib.pcre2_match_data_free_8.argtypes = [P]
        lib.pcre2_code_free_8.argtypes = [P]
        lib.pcre2_match_context_free_8.argtypes = [P]

    def run(self, pattern, options, subject, moptions):
        """Everything that the limits show for one pattern and subject."""
        lib = self.lib
        error, offset = ctypes.c_int(), ctypes.c_size_t()
        code = lib.pcre2_compile_8(pattern, len(pattern), options, ctypes.byref(error), ctypes.byref(offset), None)
        if not code:
            return ("compile", error.value, offset.value)

        def match(match_limit=None, depth_limit=None, heap_limit=None):
            context = lib.pcre2_match_context_create_8(None)
            if match_limit is not None:
                lib.pcre2_set_match_limit_8(context, match_limit)
            if depth_limit is not None:
                lib.pcre2_set_depth_limit_8(context, depth_limit)
            if heap_limit is not None:
                lib.pcre2_set_heap_limit_8(context, heap_limit)
            data = lib.pcre2_match_data_create_from_pattern_8(code, None)
            rc = lib.pcre2_match_8(code, subject, len(subject), 0, moptions, data, context)
            count = lib.pcre2_get_ovector_count_8(data)
            vector = lib.pcre2_get_ovector_pointer_8(data)
            pairs = tuple(vector[i] for i in range(2 * min(count, max(rc, 1)))) if rc >= 0 or rc == -2 else ()
            result = (rc, pairs, lib.pcre2_get_match_data_heapframes_size_8(data))
            lib.pcre2_match_data_free_8(data)
            lib.pcre2_match_context_free_8(context)
            return result

        free = match()
        found = [free]
        for kind, code_of_limit in (("match_limit", MATCHLIMIT), ("depth_limit", DEPTHLIMIT),
                                    ("heap_limit", HEAPLIMIT)):
            # The least limit that does not stop the match.
            low, high = 0, 1
            while match(**{kind: high})[0] == code_of_limit and high < 1 << 24:
                high *= 2
            while low < high:
                middle = (low + high) // 2
                if match(**{kind: middle})[0] == code_of_limit:
                    low = middle + 1
                else:
                    high = middle
            found.append((kind, low, match(**{kind: low}), match(**{kind: max(low - 1, 0)})))
        lib.pcre2_code_free_8(code)
        return tuple(found)


TEXT = (b"The quick brown fox jumps over the lazy dog. Lorem ipsum dolor sit amet, "
        b"consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore. ")

FIXED = [
    (rb"zebra|giraffe|elephant", 0, TEXT),
    (rb"\w+\d", 0, TEXT),
    (rb"^\w+\d", 0, b"a" * 300 + b"."),
    (rb"^[a-z0-9]+\d", 0, b"a" * 300 + b"."),
    (rb"^a+a\d", 0, b"a" * 300 + b"."),
    (rb"^\w+?\d", 0, b"a" * 300 + b"."),
    (rb"^(?:\w)+\d", 0, b"a" * 300 + b"."),
    (rb"^(\w)+\d", 0, b"a" * 300 + b"."),
    (rb"^(a)(a)(a)(a)\w+\d", 0, b"a" * 300 + b"."),
    (rb"the cat|the dog|the fox|the cow", 0, TEXT),
    (rb"(?:Lorem )?ipsum (?:\w+ ){3}sat", 0, TEXT),
    (rb"\b\w+ing\b", 0, TEXT),
    (rb"(\w+) \1", 0, TEXT),
    (rb"q.*?[xyz]", 0, TEXT),
    (rb"((a+)(b+))+c", 0, b"aabb" * 30 + b"c"),
    (rb"(a|b|ab)*c", 0, b"ab" * 8 + b"c"),
    (rb"(a|b|ab)*c", 0, b"ab" * 8 + b"d"),
    (rb".*dog.*dolor.*zzz", DOTALL, TEXT),
    (rb"(?i)THE\s+\w+\s+BROWN|quick.*lazy\d", 0, TEXT),
    (rb"x*y*z*\d", 0, b"xxxxyyyyzzzz" * 5),
    (rb"(?:x|y|z)+\d", 0, b"xyzxyzxyz" * 5),
    (rb"[^,]*,[^,]*,\d", 0, b"aaa,bbb,ccc,ddd,eee," * 3),
    (rb"(?=\w+\d)\w+", 0, TEXT),
    (rb"(?!\w+\d)\w+ing", 0, TEXT),
    (rb"(?>\w+)\d|\w+,", 0, TEXT),
    (rb"\d+|\w+@|[A-Z]\w+\.", 0, TEXT),
    (rb"(*COMMIT)\w+\d|x", 0, TEXT),
    (rb"\w+(*PRUNE)\d|x", 0, TEXT),
    (rb"\w+(*SKIP)\d|x", 0, TEXT),
    (rb"(?:\w+(*THEN)\d|\w+,)", 0, TEXT),
    ("\\p{L}+ые|д.н".encode(), UTF, "Добрый день, мир! Grüße aus Köln. Καλημέρα κόσμε. ".encode() * 3),
    ("(?i)КАЛИМЕРА|köln|grü.e\\d".encode(), UTF, "Добрый день, мир! Grüße aus Köln. Καλημέρα κόσμε. ".encode() * 3),
    (rb"^(?:a|ab|abc|abcd)+e", 0, b"abcd" * 6 + b"f"),
    (rb"\N+\R\N+x", 0, b"line one\r\nline two\nline three\r\n"),
    (rb"(?m)^\w+ \w+$", 0, b"one\ntwo three\nfour five six\n"),
    (rb"a.c|a..d|\w\w\we", 0, b"abcabdabeaxxdaxxe"),
    (rb"(?s)a.+?c.+?e", 0, b"abcde" * 10),
    (rb"\D+\d|\S+\s\W|\w+\W\W", 0, TEXT),
]


def random_case(rng):
    atoms = [b"a", b"b", b"ab", b".", b"\\w", b"\\d", b"[ab]", b"[^a]", b"\\s", b"x", b"(?:a|b)", b"(a)", b"(ab|a)",
             b"\\b", b"(?=a)", b"(?!b)", b"\\D", b"[a-c]", b"(?i)A", b"\\N"]
    repeats = [b"", b"", b"", b"*", b"+", b"?", b"*?", b"+?", b"{2}", b"{1,3}", b"*+", b"{2,}?"]
    parts = []
    for _ in range(rng.randint(2, 6)):
        parts.append(rng.choice(atoms) + rng.choice(repeats))
        if rng.random() < 0.2:
            parts.append(b"|")
    pattern = b"".join(parts)
    subject = bytes(rng.choice(b"aabbab xc1\n") for _ in range(rng.randint(0, 40)))
    return pattern, rng.choice([0, 0, 0, CASELESS, DOTALL, MULTILINE]), subject


def main():
    first, second = Library(sys.argv[1]), Library(sys.argv[2])
    rng = random.Random(int(sys.argv[3]) if len(sys.argv) > 3 else 1)
    count = int(sys.argv[4]) if len(sys.argv) > 4 else 3000
    cases = [(p, o, s, m) for p, o, s in FIXED for m in (0, PARTIAL_SOFT, PARTIAL_HARD)]
    for _ in range(count):
        pattern, options, subject = random_case(rng)
        cases.append((pattern, options, subject, rng.choice([0, 0, PARTIAL_SOFT, PARTIAL_HARD])))
    differences = 0
    for pattern, options, subject, moptions in cases:
        a = first.run(pattern, options, subject, moptions)
        b = second.run(pattern, options, subject, moptions)
        if a != b:
            differences += 1
            if differences <= 10:
                print("DIFFERENT", pattern, hex(options), subject[:60], hex(moptions))
                print("   ", a)
                print("   ", b)
    print(f"{len(cases)} cases, {differences} differences")


if __name__ == "__main__":
    main()
