"""repeat_fuzz.py <original 8-bit dll> <port dll> [widths]: every pattern of a small family of
repeats of one character or of one character type, matched in both libraries in the widths
of 8, 16 and 32 bits. A repeat is greedy, possessive or lazy, with each kind of count, and
the subjects fail it at the start, in the middle and at the end, with partial matching and
with empty matches refused. The return code, the offsets and the fields of the match data,
with the last character looked at, must be equal. The libraries of the original for 16 and
32 bits stand next to the 8-bit one.

repeat_fuzz.py <original 8-bit dll> --rows prints the rows of the unit test
repeats_of_one_code_unit_match_like_the_original in crates/pcre2/src/match.rs with the answers
of the original, first for 8 bits and then for 16 bits."""
import ctypes
import itertools
import pathlib
import sys

P, S, U, I = ctypes.c_void_p, ctypes.c_size_t, ctypes.c_uint32, ctypes.c_int
UTF, UCP, NO_AUTO_POSSESS = 0x00080000, 0x00020000, 0x00004000
NOTEMPTY, NOTEMPTY_ATSTART, PARTIAL_SOFT, PARTIAL_HARD = 4, 8, 0x10, 0x20

# A capital letter from 256 on, its small letter and a letter whose low byte is a digit.
A, SMALL_A, DIGIT = chr(0x100), chr(0x101), chr(0x131)

ATOMS = ["b", "(?i)b", r"\d", r"\D", r"\w", r"\W", r"\s", r"\S", ".", r"\x{100}", r"(?i)\x{100}"]
COUNTS = ["*", "+", "?", "{2}", "{2,}", "{0,2}", "{2,3}"]
KINDS = ["", "+", "?"]
TAILS = ["", "c", "b", r"\d", "!", "$", r"\Z", "(?m)$"]
ENDS = ["", "|"]
OPTIONS = [0, NO_AUTO_POSSESS, UCP, UTF]
MATCH_OPTIONS = [0, PARTIAL_SOFT, PARTIAL_HARD, NOTEMPTY, PARTIAL_SOFT | NOTEMPTY_ATSTART]
SUBJECTS = [
    "", "b", "bb", "bbb", "bbbc", "bc", "c", "xbbc", "bbx", "abbb", "abbx", "bBb", "Bbc", "aBB",
    "1", "12", "123x", "12 ", "x1", "a1!", "  ", " \t!", "ab!", "abc!", "--", "-1", "b\nb",
    A + A, A + "c", "b" + A, SMALL_A + A + "b", "a" + A + A, "1" + A, A + A + "1",
    DIGIT + DIGIT + "x",
]

# The rows of the unit test: the width, the pattern, its options and the subjects, which
# fail the repeat at the start, in the middle and at the end.
ROWS = [
    (8, "b+c", NO_AUTO_POSSESS, ["xb", "bbx", "bb"]),
    (8, "b++c", 0, ["bbx", "bb"]),
    (8, "(?i)b+c", NO_AUTO_POSSESS, ["xB", "bBx", "Bb"]),
    (8, "b{2,}c", NO_AUTO_POSSESS, ["bx", "bbbx", "b", "bbb"]),
    (8, "b{2}c", 0, ["bx", "b", "bb"]),
    (8, "b{1,2}", NO_AUTO_POSSESS, ["b", "bb"]),
    (8, "b+b", NO_AUTO_POSSESS, ["b", "bb"]),
    (8, "(?i)b{2,}c", NO_AUTO_POSSESS, ["Bx", "B"]),
    (8, r"\d+x", NO_AUTO_POSSESS, ["a1", "12y", "12"]),
    (8, r"\D+x", NO_AUTO_POSSESS, ["1a", "ab1", "ab"]),
    (8, r"\w{2,3}!", NO_AUTO_POSSESS, ["-a", "a-", "abcd!", "a", "abc"]),
    (8, r"\w{2,3}+!", 0, ["a-", "abcd!", "ab", "abc"]),
    (8, r"\d{1,2}", NO_AUTO_POSSESS, ["1", "12"]),
    (8, r"\d+\d", NO_AUTO_POSSESS, ["1", "12"]),
    (16, r"\x{100}+c", NO_AUTO_POSSESS, ["x" + A, A + A + "x", A + A]),
    (16, r"(?i)\x{100}+c", NO_AUTO_POSSESS | UCP, ["x" + SMALL_A, SMALL_A + A + "x", A + SMALL_A]),
    (16, r"(?i)\x{100}+c", NO_AUTO_POSSESS, [A + SMALL_A + "x", A + A]),
    (16, r"\x{100}{2,}c", NO_AUTO_POSSESS, [A + "x", A, A + A + A]),
    (16, r"\x{100}{2}c", 0, [A + "x", A, A + A]),
    (16, r"\d+x", NO_AUTO_POSSESS, [DIGIT + "1", "1" + DIGIT, "12"]),
    (16, r"\D+x", NO_AUTO_POSSESS, ["1" + A, A + DIGIT + "1", A + DIGIT]),
    (16, r"\W{2,3}!", NO_AUTO_POSSESS, ["a" + A, A + "a", A + A + A + A + "!", A + A]),
    (16, r"\w{2,3}+!", 0, ["a" + A, "ab" + A, "ab"]),
]


def units(text, width, utf):
    """The count and the bytes of the code units of a text in a width, or None when a
    character has no room in a code unit."""
    if utf:
        encoded = text.encode({8: "utf-8", 16: "utf-16-le", 32: "utf-32-le"}[width])
        return len(encoded) // (width // 8), encoded
    points = [ord(c) for c in text]
    if any(point >= 1 << min(width, 16) for point in points):
        return None
    return len(points), b"".join(point.to_bytes(width // 8, "little") for point in points)


class Library:
    """The functions of one width in one library."""

    def __init__(self, path, width):
        lib = ctypes.CDLL(str(path))
        self.width = width

        def function(name, restype, *argtypes):
            f = getattr(lib, f"pcre2_{name}_{width}")
            f.restype = restype
            f.argtypes = argtypes
            return f

        self.compile = function("compile", P, ctypes.c_char_p, S, U, ctypes.POINTER(I), ctypes.POINTER(S), P)
        self.match = function("match", I, P, ctypes.c_char_p, S, S, U, P, P)
        self.ovector = function("get_ovector_pointer", ctypes.POINTER(S), P)
        self.code_free = function("code_free", None, P)
        self.data = function("match_data_create", P, U, P)(4, None)

    def run(self, pattern, options, subjects):
        """The answers for each subject and each set of match options."""
        error, offset = I(0), S(0)
        length, text = units(pattern, self.width, False)
        code = self.compile(text, length, options, ctypes.byref(error), ctypes.byref(offset), None)
        if not code:
            return ("compile", error.value, offset.value)
        answers = []
        for length, subject in subjects:
            for moptions in MATCH_OPTIONS:
                answers.append(self.answer(code, subject, length, moptions))
        self.code_free(code)
        return answers

    def answer(self, code, subject, length, moptions):
        data = self.data
        rc = self.match(code, subject, length, 0, moptions, data, None)
        if rc < 0 and rc != -2:
            return (rc,)
        vector = self.ovector(data)
        # The size of the frames, the length of the subject, the start offset, leftchar,
        # rightchar and startchar of the block.
        return (rc, tuple(vector[i] for i in range(2 * max(rc, 1))), ctypes.string_at(data + 56, 48))


def sibling(path, width):
    """The library of the original for a width, next to the 8-bit one."""
    path = pathlib.Path(path)
    return path.with_name(path.name.replace("pcre2-8", f"pcre2-{width}"))


def rows(original):
    libraries = {width: Library(sibling(original, width), width) for width in sorted({row[0] for row in ROWS})}
    for width, pattern, options, subjects in ROWS:
        for subject in subjects:
            encoded = [units(subject, width, False)]
            or_empty = libraries[width].run(pattern + "|", options, encoded)
            alone = libraries[width].run(pattern, options, encoded)
            answers = []
            # An empty branch shows the last character looked at. Without it a soft
            # partial match shows.
            for answer in (or_empty[MATCH_OPTIONS.index(0)], or_empty[MATCH_OPTIONS.index(PARTIAL_HARD)],
                           alone[MATCH_OPTIONS.index(PARTIAL_SOFT)]):
                if len(answer) == 1:
                    answers.append(f"({answer[0]}, 0, 0, 0)")
                else:
                    rc, offsets, fields = answer
                    right = int.from_bytes(fields[32:40], "little")
                    answers.append(f"({rc}, {offsets[0]}, {offsets[1]}, {right})")
            text = "".join(c if c < chr(0x7f) else "%su{%x}" % (chr(0x5c), ord(c)) for c in subject)
            print(f'            (r"{pattern}", {options:#x}, "{text}", [{", ".join(answers)}]),')


def main():
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    if sys.argv[2] == "--rows":
        return rows(sys.argv[1])
    widths = [int(width) for width in sys.argv[3].split(",")] if len(sys.argv) > 3 else [8, 16, 32]
    total = 0
    for width in widths:
        first, second = Library(sibling(sys.argv[1], width), width), Library(sys.argv[2], width)
        patterns = cases = compiled = matched = partial = differences = 0
        for atom, count, kind, tail, end in itertools.product(ATOMS, COUNTS, KINDS, TAILS, ENDS):
            pattern = atom + count + kind + tail + end
            for options in OPTIONS:
                utf = options & UTF != 0
                subjects = [s for s in (units(text, width, utf) for text in SUBJECTS) if s]
                patterns += 1
                a, b = first.run(pattern, options, subjects), second.run(pattern, options, subjects)
                if a[0] != "compile":
                    compiled += 1
                    cases += len(a)
                    matched += sum(answer[0] > 0 for answer in a)
                    partial += sum(answer[0] == -2 for answer in a)
                if a == b:
                    continue
                differences += 1
                if differences > 6:
                    continue
                print("DIFFERENT", width, pattern, hex(options))
                if a[0] == "compile" or b[0] == "compile":
                    print("   ", a[:3], b[:3])
                    continue
                index = next(i for i, (x, y) in enumerate(zip(a, b)) if x != y)
                print("   ", subjects[index // len(MATCH_OPTIONS)][1], hex(MATCH_OPTIONS[index % len(MATCH_OPTIONS)]))
                print("    original", a[index])
                print("    port    ", b[index], flush=True)
        print(f"{width} bits: {patterns} patterns, {compiled} compiled, {cases} cases, {matched} matched, "
              f"{partial} partial, {differences} differences", flush=True)
        total += differences
    sys.exit(1 if total else 0)


main()
