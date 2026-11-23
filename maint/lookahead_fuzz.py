"""lookahead_fuzz.py <original dll> <port dll> [families]: every pattern of a small family of
lookaheads whose branch starts with simple opcodes. The lookahead stands after a repeat that
backs off or steps forward, at the start of the pattern, after a character and in a group.
The families: `places` runs each place with each kind of lookahead and each branch, with
partial matching and automatic callouts. `after` adds what follows the lookahead and
callouts that fail. `limits` runs with small limits. `accept` returns the code of (*ACCEPT)
from a callout, which makes the match read the frame of an earlier (*ACCEPT). `room` puts
the frames near the end of their buffer. The return code, the offsets, the fields of the
match data with the last character looked at, the mark, the size of the frames and what the
callouts saw must be equal in both libraries.

lookahead_fuzz.py <original dll> --rows prints the rows of the unit tests
lookaheads_that_fail_at_once_match_like_the_original in crates/pcre2/src/match.rs and
a_backtrack_shows_in_the_flags_after_a_lookahead_that_failed_at_once in
crates/pcre2/src/match/callout.rs with the answers of the original."""
import itertools
import pathlib
import sys

source = pathlib.Path(__file__).with_name("group_fuzz.py").read_text().replace("\nmain()\n", "\n")
group_fuzz = {}
exec(compile(source, "group_fuzz.py", "exec"), group_fuzz)

UTF, NO_START_OPTIMIZE, AUTO_CALLOUT, NO_AUTO_POSSESS = 0x00080000, 0x00010000, 0x4, 0x00004000
PARTIAL_SOFT, PARTIAL_HARD = 0x10, 0x20

# What stands before the lookahead: nothing, a character, repeats that back off, repeats
# that step forward, a possessive one and groups.
HEADS = ["", "a", r"\w+", r"\w*", r"\w+?", r"\w*?", "a+", "a*?", "[ab]+", "[ab]*?", r"\w{2,}", "a{1,2}?",
         ".+", ".*?", "(?i)A+", r"\w++", "(a)", "(?:x|a)", "(?>a+)", "(?:a|(?C3))+?"]
LOOKS = ["(?=%s)", "(?!%s)", "(?=%s|9)", "(?!%s|9)", "(*napla:%s)", "(?=(%s))", "(?!(?!%s))", "(?=%s)(?!%s)",
         "(?<=%s)", "(?<!%s)", "(?(?=%s)|x)", "(?(?!%s)|x)", "(?:(?=%s)x|(?!%s)|b)", "(?=%s)?", "(?!%s)*"]
BODIES = [r"\d", "b", "bc", "b1", "[b1]", "[^b]", ".", r"\D", r"\w\d", "(?i)B", "b+", r"\d+1", "b{2}", "b?", "",
          r"\d$", r"b\b", "(?C5)b", "b(?C5)", "(*MARK:m)b", "b(*MARK:m)", "b(*ACCEPT)", "b(*COMMIT)1", r"\x{e9}",
          "..", r"\s", "[^1]+b"]
AFTERS = ["", "b", r"\d", "(?C7)", "(*MARK:n)", ".", "(b)"]
TAILS = ["|", "", "|a"]
SUBJECTS = [b"ab", b"a1", b"aab1", b"ab1", b"abb", b"aa", b"a", b"b", b"1", b"aaa1b", b"abc1", b"", b"aB",
            b"a\xc3\xa9", b"aa b"]
OPTIONS = [NO_AUTO_POSSESS, 0, NO_AUTO_POSSESS | AUTO_CALLOUT, NO_AUTO_POSSESS | UTF,
           NO_AUTO_POSSESS | NO_START_OPTIMIZE]
MATCH_OPTIONS = [0, PARTIAL_SOFT, PARTIAL_HARD]
NO_LIMITS = (None, None, None)


class Counts:
    def __init__(self, first, second):
        self.first, self.second = first, second
        self.total = 0
        self.start()

    def start(self):
        self.cases = self.matched = self.limited = self.differences = 0

    def run(self, pattern, options, subject, moptions, limits, answers=(0,)):
        self.cases += 1
        args = (pattern, options, subject, 0, moptions, limits, 4, answers)
        a, b = self.first.run(*args), self.second.run(*args)
        if a[0] != "compile":
            self.matched += a[0][0] > 0
            self.limited += a[0][0] in (-47, -53, -63)
        if a != b:
            self.differences += 1
            if self.differences <= 6:
                print("DIFFERENT", pattern, hex(options), subject, hex(moptions), limits, answers)
                print("   ", group_fuzz["brief"](a))
                print("   ", group_fuzz["brief"](b), flush=True)
        return a

    def report(self, name):
        print(f"{name}: {self.cases} cases, {self.matched} matched, {self.limited} stopped by a limit, "
              f"{self.differences} differences", flush=True)
        self.total += self.differences
        self.start()


def look(form, body):
    return form.replace("%s", body)


def places(counts):
    for head, form, body in itertools.product(HEADS, LOOKS, BODIES):
        pattern = (head + look(form, body) + "|").encode()
        for options, subject, moptions in itertools.product(OPTIONS, SUBJECTS, MATCH_OPTIONS):
            counts.run(pattern, options, subject, moptions, NO_LIMITS)


def after(counts):
    for head, form, body, rest, tail in itertools.product(
            HEADS[:10], LOOKS[:4], BODIES[:9] + BODIES[17:21], AFTERS, TAILS):
        pattern = (head + look(form, body) + rest + tail).encode()
        for options, subject in itertools.product(OPTIONS[:3], SUBJECTS[:9]):
            counts.run(pattern, options, subject, 0, NO_LIMITS, (0, 0, 0, 1))
            counts.run(pattern, options, subject, PARTIAL_SOFT, NO_LIMITS)


def limits(counts):
    small = ([(n, None, None) for n in range(1, 13)] + [(None, n, None) for n in range(1, 9)]
             + [(4, 3, None), (5, 4, None), (6, 3, None), (None, None, 0), (None, None, 1)])
    for head, form, body in itertools.product(HEADS[:14], LOOKS[:4], BODIES[:7]):
        pattern = (head + look(form, body)).encode()
        for subject, limit in itertools.product(SUBJECTS[:6], small):
            counts.run(pattern, NO_AUTO_POSSESS, subject, 0, limit)


def accept(counts):
    # The frame of the (*ACCEPT) is the fifth one. The frame of the branch of the lookahead
    # after the group is the fifth one too, and the original writes it over the other. The
    # heads are the ones without a group.
    for head, form, body in itertools.product(HEADS[:16], LOOKS[:4], BODIES[:9]):
        pattern = ("(?:(?:(?=(a)(*ACCEPT))zz|(?:a|x)" + head + look(form, body) + "|q)|a)(?=(?C1)x)").encode()
        for options, subject, answers in itertools.product(
                OPTIONS[:2], [b"aac", b"aab1", b"aa1", b"a1", b"aaab", b"ab"], [(-999,), (0, -999)]):
            counts.run(pattern, options, subject, 0, NO_LIMITS, answers)
    # A repeat that backs off before a simple opcode writes over the frame of the (*ACCEPT)
    # with each try, and so does a group whose branch fails in its simple opcodes.
    for rest in ["a*b", "a+?b", "[ab]*b", "[ab]+?1", r"\w*b", r"\w{1,3}?b", "a*(?:b|1)", "(?:b|a1)"]:
        pattern = ("(?:(?:(?=(a)(*ACCEPT))zz|(?:a|x)" + rest + "|q)|a)(?=(?C1)x)").encode()
        for options, subject, answers in itertools.product(
                OPTIONS[:2], [b"aac", b"aab1", b"aa1", b"a1", b"aaab", b"ab"], [(-999,), (0, -999)]):
            counts.run(pattern, options, subject, 0, NO_LIMITS, answers)


def room(counts):
    # Each of the groups before the lookahead leaves one frame, and the frame of the
    # lookahead or the one of its branch is the first without room. The buffer must grow
    # in the same matches, which its size shows.
    sizes = set()
    for groups, head, form, tail in itertools.product(
            range(4), ["a+", "a+?", "a", r"\w{2,}"], ["(?=%s)", "(?!%s)"], [b"aaxx", b"aa1x", b"aa"]):
        for depth in range(60, 175):
            pattern = ("^(?:b|c){%d}" % depth + head + look(form, r"\d") + "(z)?" * groups).encode()
            for limit in (NO_LIMITS, (None, None, 20)):
                answer = counts.run(pattern, NO_AUTO_POSSESS, b"b" * depth + tail, 0, limit)
                sizes.add((groups, answer[0][4]))
    for groups in range(4):
        print(f"    {groups} groups: sizes of the frames", sorted(size for g, size in sizes if g == groups))


# The rows of the unit tests. The subjects fail the lookahead on its first opcode, on its
# last one and at the end of the subject.
ROWS = [
    (r"\w+(?=\d)", NO_AUTO_POSSESS, ["ab", "ab1", "a1b", "ab "]),
    (r"\w+(?=\d\d)", NO_AUTO_POSSESS, ["a1b", "ab12", "ab1"]),
    (r"\w+(?=\d+x)", NO_AUTO_POSSESS, ["a1y", "a12x"]),
    (r"\w+(?=\d|-)", NO_AUTO_POSSESS, ["ab-", "ab!"]),
    (r"\w+?(?=\d)", NO_AUTO_POSSESS, ["ab1", "ab"]),
    (r"[ab]+(?=c)", NO_AUTO_POSSESS, ["abd", "abc"]),
    (r"a+(?=b)", NO_AUTO_POSSESS, ["aac", "aab"]),
    (r"a+(?!b)", NO_AUTO_POSSESS, ["aab", "aa", "ab"]),
    (r"\w+(?!bc)", NO_AUTO_POSSESS, ["abc", "abd", "ab"]),
    (r"\w+(?!\w|-)", NO_AUTO_POSSESS, ["ab-", "ab!"]),
    (r"a+?(?!b)", NO_AUTO_POSSESS, ["aab", "aac"]),
    (r"(?=\d)\w", 0, ["a1", "a"]),
    (r"a(?!b)", 0, ["ab", "ac", "a", "abac"]),
    (r"(?!a|b)\w", 0, ["abc", "ab"]),
    (r"\w+(?=\d(*ACCEPT))", NO_AUTO_POSSESS, ["ab1", "ab"]),
]
LEAST = [(r"\w+(?=\d)", b"ab1"), (r"\w+(?=\d)", b"abc"), (r"\w+?(?!\d)", b"a12"), ("a(?!b)", b"ac"),
         ("a(?!b)", b"ab")]
MARKS = [(r"(*MARK:A)\w+(?=\d)", b"ab1"), (r"(*MARK:A)\w+(?=\d)", b"ab"), (r"\w+(?=\d)(*MARK:B)", b"ab1"),
         (r"\w+(?!\d(*MARK:B))(*MARK:C)", b"a1"), (r"a(?!b(*MARK:B))(*MARK:C)", b"ac"),
         (r"a(?!b(*MARK:B))(*MARK:C)", b"ab")]
CALLOUTS = [(r"(?C1)\w+(?=\d(?C2))(?C3)", b"ab c1"), (r"(?C1)\w+(?!\d(?C2))(?C3)", b"a1 b"),
            (r"a(?!b)(?C1)", b"abac"), (r"\w+?(?=\d)(?C1)", b"ab1")]


def rows(original):
    library = group_fuzz["Library"](original)

    def answer(pattern, options, subject, moptions=0, limit=NO_LIMITS, answers=None):
        return library.run(pattern.encode(), options, subject, 0, moptions, limit, 4, answers)[0]

    def quoted(text):
        return 'b"%s"' % text if "\\" not in text else 'br"%s"' % text

    for pattern, options, subjects in ROWS:
        for subject in subjects:
            found = []
            # An empty branch shows the last character looked at. Without it a soft
            # partial match shows.
            for rc, offsets, fields, *_ in (
                    answer(pattern + "|", options, subject.encode()),
                    answer(pattern + "|", options, subject.encode(), PARTIAL_HARD),
                    answer(pattern, options, subject.encode(), PARTIAL_SOFT)):
                if rc < 0 and rc != -2:
                    found.append(f"({rc}, 0, 0, 0)")
                else:
                    found.append(f"({rc}, {offsets[0]}, {offsets[1]}, {int.from_bytes(fields[32:40], 'little')})")
            print(f'            (r"{pattern}", {options:#x}, "{subject}", [{", ".join(found)}]),')
    print()
    for pattern, subject in LEAST:
        rc = answer(pattern, 0, subject)[0]
        least = []
        for kind in range(3):
            limit = lambda n: tuple(n if i == kind else None for i in range(3))  # noqa: E731
            n = next(n for n in range(1000) if answer(pattern, 0, subject, 0, limit(n))[0] == rc)
            least.append(f"({n}, {answer(pattern, 0, subject, 0, limit(n - 1))[0]})")
        print(f'            ({quoted(pattern)}, b"{subject.decode()}", {rc}, [{", ".join(least)}]),')
    print()
    for pattern, subject in MARKS:
        rc, _, _, mark, *_ = answer(pattern, 0, subject)
        name = "None" if mark is None else 'Some(b"%s")' % mark.decode()
        print(f'            ({quoted(pattern)}, b"{subject.decode()}", {rc}, {name}),')
    print()
    for pattern, subject in CALLOUTS:
        seen = answer(pattern, 0, subject, answers=(0,))[5]
        found = ", ".join(f"({s[0]}, {s[6]}, {s[5]}, {s[8]})" for s in seen)
        print(f'            ({quoted(pattern)}, b"{subject.decode()}", &[{found}]),')


def main():
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    if sys.argv[2] == "--rows":
        return rows(sys.argv[1])
    counts = Counts(group_fuzz["Library"](sys.argv[1]), group_fuzz["Library"](sys.argv[2]))
    for family in (places, after, limits, accept, room):
        if len(sys.argv) < 4 or family.__name__ in sys.argv[3].split(","):
            family(counts)
            counts.report(family.__name__)
    sys.exit(1 if counts.total else 0)


main()
