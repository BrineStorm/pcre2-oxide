"""group_fuzz.py <original dll> <port dll> [seed] [count]: random patterns with many groups,
matched with random options, limits and a callout function in both libraries. The return
code, the offsets, the fields of the match data, the mark, the size of the frames and what
the callouts saw must be equal."""
import ctypes
import random
import sys

P, S, U, I = ctypes.c_void_p, ctypes.c_size_t, ctypes.c_uint32, ctypes.c_int
CASELESS, DOTALL, MULTILINE, UTF, NO_START_OPTIMIZE, ANCHORED, AUTO_CALLOUT, NO_AUTO_POSSESS = (
    0x8, 0x20, 0x400, 0x00080000, 0x00010000, 0x80000000, 0x4, 0x00004000)
NOTEMPTY, NOTEMPTY_ATSTART, PARTIAL_SOFT, PARTIAL_HARD = 4, 8, 0x10, 0x20


class Block(ctypes.Structure):
    _fields_ = [
        ("version", U), ("callout_number", U), ("capture_top", U), ("capture_last", U),
        ("offset_vector", ctypes.POINTER(S)), ("mark", ctypes.c_char_p), ("subject", P),
        ("subject_length", S), ("start_match", S), ("current_position", S),
        ("pattern_position", S), ("next_item_length", S), ("callout_string_offset", S),
        ("callout_string_length", S), ("callout_string", P), ("callout_flags", U),
    ]


CALLOUT = ctypes.CFUNCTYPE(I, ctypes.POINTER(Block), P)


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
        lib.pcre2_set_callout_8.argtypes = [P, CALLOUT, P]
        lib.pcre2_get_ovector_pointer_8.restype = ctypes.POINTER(S)
        lib.pcre2_get_ovector_pointer_8.argtypes = [P]
        lib.pcre2_get_startchar_8.restype = S
        lib.pcre2_get_startchar_8.argtypes = [P]
        lib.pcre2_get_mark_8.restype = ctypes.c_char_p
        lib.pcre2_get_mark_8.argtypes = [P]
        lib.pcre2_get_match_data_heapframes_size_8.restype = S
        lib.pcre2_get_match_data_heapframes_size_8.argtypes = [P]
        for name in ("pcre2_code_free_8", "pcre2_match_data_free_8", "pcre2_match_context_free_8"):
            getattr(lib, name).argtypes = [P]

    def run(self, pattern, options, subject, start, moptions, limits, pairs, answers):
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
        seen = []

        def callout(block, _):
            b = block.contents
            top = min(b.capture_top, 6)
            seen.append((b.callout_number, b.capture_top, b.capture_last,
                         tuple(b.offset_vector[i] for i in range(2, 2 * top)),
                         b.mark, b.start_match, b.current_position, b.pattern_position,
                         b.callout_flags))
            if len(seen) > 400:
                return -55
            return answers[len(seen) % len(answers)] if answers else 0

        function = CALLOUT(callout)
        if answers is not None:
            lib.pcre2_set_callout_8(context, function, None)
        data = lib.pcre2_match_data_create_8(pairs, None)
        results = []
        for _ in range(2):
            del seen[:]
            rc = lib.pcre2_match_8(code, subject, len(subject), start, moptions, data, context)
            vector = lib.pcre2_get_ovector_pointer_8(data)
            count = min(pairs, max(rc, 1)) if rc >= 0 or rc == -2 else 0
            offsets = tuple(vector[i] for i in range(2 * count))
            fields = ctypes.string_at(data + 56, 40) if rc >= 0 or rc == -2 else b""
            mark = lib.pcre2_get_mark_8(data) if rc >= 0 or rc in (-1, -2) else None
            size = lib.pcre2_get_match_data_heapframes_size_8(data)
            results.append((rc, offsets, fields, mark, size, tuple(seen)))
        lib.pcre2_match_data_free_8(data)
        lib.pcre2_match_context_free_8(context)
        lib.pcre2_code_free_8(code)
        return tuple(results)


SIMPLE = ["a", "b", "c", "ab", ".", "\\w", "\\d", "[ab]", "[^a]", "\\s", "x", "\\b", "$", "^", "\\K",
          "a+", "b*", "\\w+", "\\w*?", "a?", "[ab]+", "a{2}", "b{1,2}?", "a*+", "\\w++", ".*", ".+?"]
VERBS = ["(*ACCEPT)", "(*COMMIT)", "(*SKIP)", "(*PRUNE)", "(*THEN)", "(*MARK:m)", "(*FAIL)",
         "(*SKIP:m)", "(*THEN:t)"]
REPEATS = ["", "", "", "", "*", "+", "?", "*?", "+?", "??", "{2}", "{1,2}", "{0,2}?", "*+", "++", "?+"]


def piece(rng, depth, state):
    """A random piece of a pattern. `state` counts the capture groups."""
    if depth > 3 or rng.random() < 0.45:
        choice = rng.random()
        if choice < 0.06 and state["groups"]:
            return "\\%d" % rng.randint(1, state["groups"])
        if choice < 0.09 and state["groups"]:
            return "(?%d)" % rng.randint(1, state["groups"])
        if choice < 0.10:
            return "(?R)?"
        if choice < 0.14:
            return rng.choice(VERBS)
        if choice < 0.17:
            return "(?C%d)" % rng.randint(0, 3)
        # A scan of a substring moves the position of its frame back, which
        # shows in the last character looked at when the frame fails.
        if choice < 0.21 and state["groups"]:
            return "(*scs:(%d)%s)" % (rng.randint(1, state["groups"]), rng.choice(["(*FAIL)", "z", "a", ".b"]))
        return rng.choice(SIMPLE)
    inner = alternation(rng, depth + 1, state, rng.choice([1, 1, 1, 1, 2, 2, 3]))
    kind = rng.random()
    repeat = rng.choice(REPEATS)
    if kind < 0.50:
        state["groups"] += 1
        return "(" + inner + ")" + repeat
    if kind < 0.60:
        return "(?:" + inner + ")" + repeat
    if kind < 0.66:
        return "(?>" + inner + ")" + repeat
    if kind < 0.72:
        return "(?=" + inner + ")"
    if kind < 0.77:
        return "(?!" + inner + ")"
    if kind < 0.81:
        return "(?<=" + rng.choice(["a", "b", "ab", "\\w", "(a)", "a|bc", "(a|b)c"]) + ")"
    if kind < 0.84:
        return "(?<!" + rng.choice(["a", "b", "ab", "\\w", "(a)"]) + ")"
    if kind < 0.88 and state["groups"]:
        return "(?(%d)%s)" % (rng.randint(1, state["groups"]), inner)
    if kind < 0.91:
        return "(?(?=" + rng.choice(["a", "(b)", "\\w(a)"]) + ")" + inner + ")"
    if kind < 0.94 and state["groups"]:
        return "(*scs:(%d)%s)" % (rng.randint(1, state["groups"]), inner)
    if kind < 0.97:
        state["groups"] += 1
        return "(?|(" + inner + ")|(" + rng.choice(SIMPLE) + "))" + repeat
    state["groups"] += 1
    return "(?<n%d>%s)%s" % (state["groups"], inner, repeat)


def sequence(rng, depth, state):
    return "".join(piece(rng, depth, state) for _ in range(rng.randint(1, 4)))


def alternation(rng, depth, state, branches):
    return "|".join(sequence(rng, depth, state) for _ in range(branches))


def random_case(rng):
    state = {"groups": 0}
    pattern = alternation(rng, 0, state, rng.choice([1, 1, 1, 2, 3]))
    options = 0
    for flag, share in ((CASELESS, 0.15), (DOTALL, 0.2), (MULTILINE, 0.15), (UTF, 0.15), (NO_START_OPTIMIZE, 0.4),
                        (ANCHORED, 0.05), (AUTO_CALLOUT, 0.1), (NO_AUTO_POSSESS, 0.2)):
        if rng.random() < share:
            options |= flag
    alphabet = "aaabbbcx1 \n"
    subject = "".join(rng.choice(alphabet) for _ in range(rng.randint(0, 20)))
    if rng.random() < 0.08:
        subject = subject * 12
    subject = subject.encode()
    moptions = 0
    for flag, share in ((NOTEMPTY, 0.1), (NOTEMPTY_ATSTART, 0.1), (PARTIAL_SOFT, 0.12), (PARTIAL_HARD, 0.12),
                        (ANCHORED, 0.05)):
        if rng.random() < share:
            moptions |= flag
    if moptions & PARTIAL_SOFT and moptions & PARTIAL_HARD:
        moptions &= ~PARTIAL_SOFT
    limits = (
        rng.choice([20000] * 10 + [0, 1, 2, 3, 4, 5, 8, 13, 20, 50, 100, 300]),
        rng.choice([None] * 10 + [0, 1, 2, 3, 4, 5, 6, 8, 12]),
        rng.choice([None] * 12 + [0, 1, 2]),
    )
    start = rng.randint(0, len(subject)) if rng.random() < 0.15 else 0
    pairs = rng.choice([1, 2, 4, 10, 10, 10])
    answers = rng.choice([None, None, None, (0,), (0,), (0, 0, 1), (0, 0, 0, 0, 1), (0, 0, 0, -1), (0, 1),
                          (0, 0, 0, 0, 0, 0, -1), (0, 0, 0, -42)])
    return pattern.encode(), options, subject, start, moptions, limits, pairs, answers


def brief(result):
    if result[0] == "compile":
        return result
    return [r[:5] + (len(r[5]),) for r in result]


def main():
    first, second = Library(sys.argv[1]), Library(sys.argv[2])
    seed = int(sys.argv[3]) if len(sys.argv) > 3 else 1
    count = int(sys.argv[4]) if len(sys.argv) > 4 else 20000
    rng = random.Random(seed)
    differences = compiled = matched = limited = called = 0
    for number in range(count):
        case = random_case(rng)
        a, b = first.run(*case), second.run(*case)
        if a[0] != "compile":
            compiled += 1
            matched += a[0][0] > 0
            limited += a[0][0] in (-47, -53, -63)
            called += bool(a[0][5])
        if a != b:
            differences += 1
            if differences <= 8:
                print("DIFFERENT", case)
                print("   ", brief(a))
                print("   ", brief(b), flush=True)
        if number % 20000 == 19999:
            print(f"... {number + 1} cases, {differences} differences", flush=True)
    print(f"{count} cases, {compiled} compiled, {matched} matched, {limited} hit a limit, "
          f"{called} with callouts, {differences} differences")
    sys.exit(1 if differences else 0)


main()
