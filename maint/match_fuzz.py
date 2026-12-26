"""match_fuzz.py <original dll> <port dll> [seed] [count]: random patterns that start with
simple opcodes or with a repeat, matched with random options and limits in both libraries.
The subjects of the second kind are long runs of one kind of character, as the port skips
the starts inside a run whose first one failed. The return code,
the offsets and the fields of the match data from the start of the match on must be equal."""
import ctypes
import random
import sys

P, S, U, I = ctypes.c_void_p, ctypes.c_size_t, ctypes.c_uint32, ctypes.c_int
CASELESS, DOTALL, MULTILINE, UTF, NO_START_OPTIMIZE, FIRSTLINE, ANCHORED = (
    0x8, 0x20, 0x400, 0x00080000, 0x00010000, 0x100, 0x80000000)
NOTBOL, NOTEOL, NOTEMPTY, NOTEMPTY_ATSTART, PARTIAL_SOFT, PARTIAL_HARD = 1, 2, 4, 8, 0x10, 0x20


class Library:
    def __init__(self, path):
        lib = ctypes.CDLL(path)
        self.lib = lib
        lib.pcre2_compile_8.restype = P
        lib.pcre2_compile_8.argtypes = [ctypes.c_char_p, S, U, ctypes.POINTER(I), ctypes.POINTER(S), P]
        lib.pcre2_match_data_create_8.restype = P
        lib.pcre2_match_data_create_8.argtypes = [U, P]
        lib.pcre2_match_8.argtypes = [P, ctypes.c_char_p, S, S, U, P, P]
        lib.pcre2_match_context_create_8.restype = P
        lib.pcre2_match_context_create_8.argtypes = [P]
        for name in ("pcre2_set_match_limit_8", "pcre2_set_depth_limit_8", "pcre2_set_heap_limit_8"):
            getattr(lib, name).argtypes = [P, U]
        lib.pcre2_get_ovector_pointer_8.restype = ctypes.POINTER(S)
        lib.pcre2_get_ovector_pointer_8.argtypes = [P]
        lib.pcre2_get_startchar_8.restype = S
        lib.pcre2_get_startchar_8.argtypes = [P]
        lib.pcre2_get_mark_8.restype = ctypes.c_char_p
        lib.pcre2_get_mark_8.argtypes = [P]
        for name in ("pcre2_code_free_8", "pcre2_match_data_free_8", "pcre2_match_context_free_8"):
            getattr(lib, name).argtypes = [P]

    def run(self, pattern, options, subject, start, moptions, limits, pairs):
        lib = self.lib
        error, offset = I(0), S(0)
        code = lib.pcre2_compile_8(pattern, len(pattern), options, ctypes.byref(error), ctypes.byref(offset), None)
        if not code:
            return ("compile", error.value, offset.value)
        context = lib.pcre2_match_context_create_8(None)
        match_limit, depth_limit, heap_limit = limits
        if match_limit is not None:
            lib.pcre2_set_match_limit_8(context, match_limit)
        if depth_limit is not None:
            lib.pcre2_set_depth_limit_8(context, depth_limit)
        if heap_limit is not None:
            lib.pcre2_set_heap_limit_8(context, heap_limit)
        data = lib.pcre2_match_data_create_8(pairs, None)
        results = []
        # Twice with the same block, as a buffer of frames is used again.
        for _ in range(2):
            rc = lib.pcre2_match_8(code, subject, len(subject), start, moptions, data, context)
            vector = lib.pcre2_get_ovector_pointer_8(data)
            count = min(pairs, max(rc, 1)) if rc >= 0 or rc == -2 else 0
            offsets = tuple(vector[i] for i in range(2 * count))
            # leftchar, rightchar and startchar of the block.
            fields = ctypes.string_at(data + 56, 40) if rc >= 0 or rc == -2 else b""
            mark = lib.pcre2_get_mark_8(data) if rc >= 0 or rc in (-1, -2) else None
            results.append((rc, offsets, fields, mark))
        lib.pcre2_match_data_free_8(data)
        lib.pcre2_match_context_free_8(context)
        lib.pcre2_code_free_8(code)
        return tuple(results)


def random_runs(rng):
    """A pattern whose branches start with repeats and a subject of long runs."""
    leads = ["\\w+", "\\w*", "\\d+", "\\s+", "\\s*", "[a-c]+", "[a-c]*", "[^x]+", "[^1]+", "\\w++", "\\d*+", "[ab]+?",
             "\\W+", "\\D+", "\\S*?", "(\\w+)", "((?:[a-z]+))", "(?:\\d+1)", "(\\s+\\w)", "[\\w-]+", "[^\\x80-\\xff]+",
             "[\\xe0-\\xff]+", "(\\d+)", "(?i)[A-C]+", "\\w+(*SKIP)", "(?>\\w+)", "\\R+", "\\h+", "\\N+", "(\\w+)+", "(a|\\d+)",
             "\\p{L}+", "\\p{L}*", "\\P{L}+", "\\p{Lu}+", "\\pN+", "\\p{Greek}+", "\\P{Nd}*?", "\\p{L}++",
             "\\p{Xwd}+", "(\\p{L}+)", "\\p{L}{2,}", "\\p{Ll}+?", "\\P{Xsp}+"]
    # Classes with LF and without CR, which meet the pairs of the subjects.
    lines = ["[\\t-\\x0b]+", "[\\t-\\x0b]*", "[\\x00-\\x0c]+", "[a-z]*[\\t-\\x0b]", "\\w*[^\\w\\x0c-\\x0f]", "\\d*+[\\t-\\x0b]",
             "([\\t-\\x0b]+)", "[\\t-\\x0b]{2,}", "(?i)[A-C]*[\\t-\\x0b]", "[^\\r]+", "[^x\\r]+", "\\v+"]
    pairs = rng.random() < 0.25
    if pairs:
        leads = lines + ["\\w+", "[a-c]*", "\\s+", "\\W+", "\\N+"]
    others = ["x", "a", "1", "\\d", "\\d{2}", "\\sx", "[x-z]", "[1-3]{2,4}", "[12]?", "-", "", "é", "\\s{3}a", "(b)", "(a|x)"]
    tails = ["x", "\\d", "-", "=", "!", "\\b!", "$", "\\z", "(?=!)", "(?!.)", "(?<=ab)!", "(?<!a)1", "(?<=^.{3})x", "\\Kx", "\\K",
             "(?:!|=)", "(-|=)+", "\\G!", "\\s+!", "\\w*!", "[^a]!", "(a)\\1", "(?(1)!|=)", "(?1)!", "(*ACCEPT)", "(*PRUNE)!",
             "(?C1)!", "(*sr:\\w!)", "(*scs:(1)a)", "(\\w+!)", "(?<=(?=!).)", "\\r?\\n!", "é"]
    branches = [rng.choice(leads) + rng.choice(tails)]
    for _ in range(rng.choice([0, 0, 0, 1, 1, 2, 3])):
        branches.append(rng.choice(leads if rng.random() < 0.4 else others) + rng.choice(tails))
    rng.shuffle(branches)
    pattern = "|".join(branches)
    if rng.random() < 0.1:
        pattern = "(" + pattern + ")" + rng.choice(["", "", "+", "!"])
    newline = rng.choice(["(*CRLF)", "(*ANY)", "(*ANYCRLF)"] + ([] if pairs else [""] * 6 + ["(*CR)"]))
    runs = ["abc", "a", "ab1", "123", "1", " ", "  \t", "x", "xyz", "-", "\r\n", "\n", "é", "aé", "ж",
            "αβγ", "ΑΒγ", "жд", "\u0661\u0662", "é1", "aΩ "]
    ends = ["", "", "", "!", "=", "x", "1", "-", "\r\n!", "aa", "é", " !"]
    if pairs:
        runs = ["abc", "a", "\n", "\n\t", "\t\x0b", "12", "\r\n", "x", "é"]
        ends = ["\r\n", "\r\n", "\r\nx", "\r\n!", "\n\r", "\r", "\n", "\r\n\nx", "\r\n\r\n!", "x", "!", ""]
    subject = ""
    for _ in range(rng.randint(1, 6)):
        letters = rng.choice(runs)
        subject += "".join(rng.choice(letters) for _ in range(rng.choice([1, 2, 5, 12, 40]))) + rng.choice(ends)
    return newline + pattern, subject


def random_case(rng):
    starts = ["a", "ab", "abc", "b", "x", ".", "\\w", "\\d", "\\s", "\\W", "\\D", "\\S", "[ab]", "[^a]", "a+", "\\w+",
              "[ab]+", "a{2}", "\\d{2,}", "(?i)A", "(?i)aB", ".a", "\\wb", "a\\w", "\\N", "é", "aé", "[^b]+", "a*", "a?b",
              "\\C", "\\R", "\\h", "(*MARK:m)a", "a(*MARK:n)b", "(*COMMIT)a", "a(*SKIP)b", "a(*PRUNE)b", "a(*THEN)b"]
    tails = ["", "", "c", "b+", "(b)", "(?:b|c)", "\\b", "$", "(?=b)", "\\d", "x", "[bc]", ".", "b?c", "(a)\\1", "\\Kb",
             "(?<=a)b", "b*+", "(*ACCEPT)", "(?C1)b", "(?1)", "(?R)?"]
    branches = []
    for _ in range(rng.choice([1, 1, 1, 2, 2, 3, 4])):
        branches.append(rng.choice(starts) + rng.choice(tails))
    pattern = "|".join(branches)
    if rng.random() < 0.15:
        pattern = "^" + pattern if rng.random() < 0.5 else "(" + pattern + ")" + rng.choice(["", "+", "c"])
    runs = rng.random() < 0.4
    if runs:
        pattern, subject = random_runs(rng)
    options = 0
    for flag, share in ((CASELESS, 0.2), (DOTALL, 0.2), (MULTILINE, 0.15), (UTF, 0.3),
                        (NO_START_OPTIMIZE, 0.05 if runs else 0.4),
                        (FIRSTLINE, 0.05), (ANCHORED, 0.05)):
        if rng.random() < share:
            options |= flag
    if not runs:
        alphabet = "aabbcx1 \n" + ("éж" if options & UTF else "")
        subject = "".join(rng.choice(alphabet) for _ in range(rng.randint(0, 24)))
        if rng.random() < 0.1:
            subject = subject * 20
    subject = subject.encode()
    moptions = 0
    for flag, share in ((NOTBOL, 0.05), (NOTEOL, 0.05), (NOTEMPTY, 0.1), (NOTEMPTY_ATSTART, 0.1),
                        (PARTIAL_SOFT, 0.15), (PARTIAL_HARD, 0.15), (ANCHORED, 0.05)):
        if rng.random() < share:
            moptions |= flag
    if moptions & PARTIAL_SOFT and moptions & PARTIAL_HARD:
        moptions &= ~PARTIAL_SOFT
    limits = (
        rng.choice([None] * 12 + [0, 1, 2, 3, 4, 5, 8, 20, 100] + [15, 30, 50] * runs),
        rng.choice([None] * 12 + [0, 1, 2, 3, 5]),
        rng.choice([None] * 20 + [0, 1]),
    )
    start = rng.randint(0, len(subject)) if rng.random() < 0.2 else 0
    # A start inside a character is an error of its own in UTF mode, which is fine.
    pairs = rng.choice([1, 1, 2, 4, 10])
    return pattern.encode(), options, subject, start, moptions, limits, pairs


def main():
    first, second = Library(sys.argv[1]), Library(sys.argv[2])
    seed = int(sys.argv[3]) if len(sys.argv) > 3 else 1
    count = int(sys.argv[4]) if len(sys.argv) > 4 else 20000
    rng = random.Random(seed)
    differences = compiled = matched = limited = 0
    for number in range(count):
        case = random_case(rng)
        a, b = first.run(*case), second.run(*case)
        if number < 6:
            print(case, a)
        if a[0] != "compile":
            compiled += 1
            matched += a[0][0] > 0
            limited += a[0][0] in (-47, -53, -63)
        if a != b:
            differences += 1
            if differences <= 8:
                print("DIFFERENT", case)
                print("  original", a)
                print("  port    ", b)
    print(f"{count} cases, {compiled} compiled, {matched} matched, {limited} hit a limit, {differences} differences")
    sys.exit(1 if differences else 0)


if __name__ == "__main__":
    main()
