"""needle_fuzz.py <original dll> <port dll> [seed] [count]: patterns with a fixed text after a
class, a back reference, a group or a repeat, such as `[+-]\\d+ms`. Each pattern searches many
subjects with the same code. This checks the jumps to the text inside one search, as a pattern
of the C interface keeps nothing between its searches. Every part of a pattern also makes a
text that it matches, so that most subjects have a match or come close to one. The return
code, the offsets, the mark and the fields of the match data from the start of the match on
must be equal."""
import ctypes
import random
import sys

from match_fuzz import (ANCHORED, CASELESS, DOTALL, FIRSTLINE, I, MULTILINE, NO_START_OPTIMIZE, NOTBOL, NOTEMPTY,
                        NOTEMPTY_ATSTART, NOTEOL, PARTIAL_HARD, PARTIAL_SOFT, S, UTF, Library)

UCP, MATCH_INVALID_UTF = 0x00020000, 0x04000000
SEARCHES = 14
# A match without a limit of its own stops here, which keeps a case small.
LIMIT = 10000
# The longest filler in the subjects of a pattern with a script run, which keeps a case small.
SCRIPT_RUN_FILLER = 100

# A pattern of one item and the characters that it matches.
ITEMS = [("[+-]", "+-"), ("[A-Z]", "GXM"), ("[a-c]", "abc"), ("\\d", "0179"), ("\\w", "aZ_5m"), ("\\s", " \t\n"),
         ("[^x]", "ab 1é"), (".", "am-1"), ("\\D", "ab-m"), ("\\W", " -+"), ("\\S", "am-1"), ("[\\w-]", "a-m5"),
         ("[[:upper:]]", "QMS"), ("\\N", "s m"), ("a", "a"), ("m", "m"), ("(?i:k)", "kK"), ("é", "é"), ("\\pL", "aéβ"),
         ("\\p{Lu}", "AÉΔ"), ("[é-β]", "éβ"), ("[^a-z]", "1A é"), ("\\h", " \t"), ("(?i:ſ)", "sSſ"),
         ("\\P{L}", "1 -"), ("\\P{Lu}", "a1é"), ("\\v", "\n\r"), ("\\R", "\n\r")]
REPEATS = [("", 1, 1)] * 6 + [("+", 1, 6), ("*", 0, 4), ("?", 0, 1), ("{2}", 2, 2), ("{1,3}", 1, 3), ("{0,2}", 0, 2),
                              ("{3,}", 3, 6), ("{9}", 9, 9), ("{2,20}", 2, 12)]
MODES = ["", "", "", "?", "+"]
TEXTS = ["ms", "ing", "abc", "foo", "ERROR", "aa", "aba", "mm", "10", "x-y", "sés", "βδ", "kelvin", "Straße", "m\ns"]


def characters(rng):
    pattern, letters = rng.choice(ITEMS)
    repeat, least, most = rng.choice(REPEATS)
    count = rng.randint(least, most)
    return pattern + repeat + (rng.choice(MODES) if repeat else ""), "".join(rng.choice(letters) for _ in range(count))


class Maker:
    """Makes the parts of one pattern. `groups` has the sample text of each capture so far."""

    def __init__(self, rng):
        self.rng = rng
        self.groups = []

    def sequence(self, length, depth):
        pattern = sample = ""
        for _ in range(length):
            part, text = self.part(depth)
            pattern += part
            sample += text
        return pattern, sample

    def part(self, depth):
        rng = self.rng
        kind = rng.random()
        if kind < 0.42 or depth == 0:
            return characters(rng)
        if kind < 0.62:
            text = rng.choice(TEXTS)
            return text, text
        if kind < 0.72 and self.groups:
            number = rng.randrange(len(self.groups))
            repeat, least, most = rng.choice([("", 1, 1), ("", 1, 1), ("+", 1, 2), ("?", 0, 1), ("*", 0, 2), ("{2}", 2, 2)])
            return f"\\{number + 1}{repeat}(?:)", self.groups[number] * rng.randint(least, most)
        if kind < 0.82:
            index = len(self.groups)
            self.groups.append("")
            inner, sample = self.sequence(rng.randint(1, 2), depth - 1)
            self.groups[index] = sample
            return "(" + inner + ")", sample
        if kind < 0.92:
            branches = [self.sequence(rng.randint(1, 2), depth - 1) for _ in range(rng.randint(1, 3))]
            repeat, least, most = rng.choice([("", 1, 1)] * 3 + [("?", 0, 1), ("+", 1, 2), ("*", 0, 2), ("{2}", 2, 2)])
            opening = rng.choice(["(?:", "(?:", "(?>", "(?i:"])
            sample = "".join(rng.choice(branches)[1] for _ in range(rng.randint(least, most)))
            return opening + "|".join(branch for branch, _ in branches) + ")" + repeat, sample
        if kind < 0.96:
            ahead, sample = self.sequence(1, depth - 1)
            # The text after the assertion often begins with what it looked at.
            return f"(?={ahead})", rng.choice(["", sample])
        if kind < 0.98:
            inner, sample = self.sequence(1, depth - 1)
            other, second = characters(rng)
            shapes = [(f"(*sr:{inner})", sample), (f"(?(?={inner}){inner}|{other})", sample), (f"(?(?!q){inner})", sample)]
            if self.groups:
                number = rng.randrange(len(self.groups)) + 1
                shapes += [(f"(?({number}){inner}|{other})", rng.choice([sample, second])), (f"(?({number}){inner})", sample),
                           (f"(*scs:({number}){other})", ""), (f"(?{number})", self.groups[number - 1])]
            return rng.choice(shapes)
        return rng.choice([("(?C1)", ""), ("\\b", ""), ("\\B", ""), ("^", ""), ("$", ""), ("\\K", ""), ("(?!q)", ""), ("(?<=m)", "m"),
                           ("(*MARK:n)", ""), ("(?<!z)", ""), ("(*SKIP)", ""), ("(*PRUNE)", ""), ("(*THEN)", ""),
                           ("(*COMMIT)", ""), ("(*ACCEPT)", ""), ("\\G", "")])


def make_pattern(rng):
    """A pattern and samples of the texts that it matches."""
    maker = Maker(rng)
    branches = []
    for _ in range(rng.choice([1, 1, 1, 1, 2, 2, 3, 5])):
        if rng.random() < 0.4:
            # One character, a repeat and the text, the shape that patterns of logs have.
            (one, letters), (repeat, sample) = rng.choice(ITEMS), characters(rng)
            pattern, sample = one + repeat, rng.choice(letters) + sample
        else:
            pattern, sample = maker.sequence(rng.randint(1, 3), 2)
        text = rng.choice(TEXTS)
        tail, tail_sample = maker.sequence(rng.choice([0, 0, 0, 1, 2]), 1)
        # A lookbehind at the start, whose text a search can look for as well.
        behind = rng.choice(["=", '"', "id=", "é:", text, "worker-", "a long text before it "]) if rng.random() < 0.2 else ""
        if behind:
            text = rng.choice(["", "", text])
            pattern = f"(?<={behind})" + pattern
        branches.append((pattern + text + tail, behind + sample + text + tail_sample))
    newline = rng.choice([""] * 6 + ["(*CRLF)", "(*ANY)", "(*ANYCRLF)", "(*CR)"])
    return newline + "|".join(pattern for pattern, _ in branches), [sample for _, sample in branches]


def damaged(rng, sample):
    """The sample with a character lost, doubled, changed or in its other case."""
    if not sample:
        return sample
    at = rng.randrange(len(sample))
    letter = sample[at]
    return sample[:at] + rng.choice(["", letter * 2, rng.choice("m1 -aKé"), letter.swapcase()]) + sample[at + 1:]


def make_subject(rng, samples, longest):
    fill = rng.choice(["m", "s", "1", "a", " ", "ab1 ", "m s", "7", "\n", "é", "msmi", "E"])
    subject = ""
    for _ in range(rng.choice([1, 1, 2, 3])):
        length = min(longest, rng.choice([0, 0, 1, 2, 5, 20, 31, 32, 33, 60, 200, 700, 1100, 2500]))
        subject += "".join(rng.choice(fill) for _ in range(min(length, 40))) * (1 + length // 40)
        kind = rng.random()
        sample = rng.choice(samples)
        if kind < 0.45:
            subject += sample
        elif kind < 0.75:
            subject += damaged(rng, sample)
        elif kind < 0.85:
            subject += sample[rng.randint(0, len(sample)):]
    if rng.random() < 0.5:
        subject += "".join(rng.choice(fill) for _ in range(rng.choice([1, 3, 40])))
    subject = subject.encode()
    if rng.random() < 0.1:
        at = rng.randint(0, len(subject))
        subject = subject[:at] + rng.choice([b"\xff", b"\xc3", b"\x80"]) + subject[at:]
    return subject


def make_searches(rng, samples, longest):
    searches = []
    while len(searches) < SEARCHES:
        subject = make_subject(rng, samples, longest)
        options = 0
        for flag, share in ((NOTBOL, 0.03), (NOTEOL, 0.03), (NOTEMPTY, 0.03), (NOTEMPTY_ATSTART, 0.03),
                            (rng.choice([PARTIAL_SOFT, PARTIAL_HARD]), 0.05), (ANCHORED, 0.05)):
            if rng.random() < share:
                options |= flag
        # Several searches in one subject go on from start to start, as a loop over matches does.
        start = 0 if rng.random() < 0.7 else rng.randint(0, len(subject))
        for _ in range(rng.choice([1, 1, 1, 2, 4])):
            searches.append((subject, start, options))
            start = min(len(subject), start + rng.choice([0, 1, 2, 10]))
    return searches[:SEARCHES]


def make_case(rng):
    pattern, samples = make_pattern(rng)
    options = 0
    for flag, share in ((CASELESS, 0.2), (DOTALL, 0.2), (MULTILINE, 0.15), (UTF, 0.5), (UCP, 0.2),
                        (MATCH_INVALID_UTF, 0.15), (NO_START_OPTIMIZE, 0.05), (FIRSTLINE, 0.05)):
        if rng.random() < share:
            options |= flag
    limits = (rng.choice([LIMIT] * 12 + [1, 3, 10, 40, 200]), rng.choice([None] * 15 + [0, 2, 10]))
    longest = SCRIPT_RUN_FILLER if "(*sr:" in pattern else sys.maxsize
    return pattern.encode(), options, make_searches(rng, samples, longest), limits


def run(library, pattern, options, searches, limits):
    """The results of all searches with one compiled pattern."""
    lib = library.lib
    error, offset = I(0), S(0)
    code = lib.pcre2_compile_8(pattern, len(pattern), options, ctypes.byref(error), ctypes.byref(offset), None)
    if not code:
        return [("compile", error.value, offset.value)]
    context = lib.pcre2_match_context_create_8(None)
    lib.pcre2_set_match_limit_8(context, limits[0])
    if limits[1] is not None:
        lib.pcre2_set_depth_limit_8(context, limits[1])
    results = []
    for subject, start, moptions in searches:
        # A block of its own, as some of its fields stay from the search before.
        data = lib.pcre2_match_data_create_8(12, None)
        rc = lib.pcre2_match_8(code, subject, len(subject), start, moptions, data, context)
        vector = lib.pcre2_get_ovector_pointer_8(data)
        found = rc >= 0 or rc == -2
        offsets = tuple(vector[i] for i in range(2 * max(rc, 1))) if found else ()
        fields = ctypes.string_at(data + 56, 40) if found else b""
        mark = lib.pcre2_get_mark_8(data) if found or rc == -1 else None
        results.append((rc, offsets, fields, mark))
        lib.pcre2_match_data_free_8(data)
    lib.pcre2_match_context_free_8(context)
    lib.pcre2_code_free_8(code)
    return results


def main():
    first, second = Library(sys.argv[1]), Library(sys.argv[2])
    seed = int(sys.argv[3]) if len(sys.argv) > 3 else 1
    count = int(sys.argv[4]) if len(sys.argv) > 4 else 20000
    rng = random.Random(seed)
    differences = compiled = searched = matched = limited = 0
    # A case has many searches, so the count of patterns is smaller.
    for _ in range(max(1, count // SEARCHES)):
        pattern, options, searches, limits = make_case(rng)
        a = run(first, pattern, options, searches, limits)
        b = run(second, pattern, options, searches, limits)
        if a[0][0] != "compile":
            compiled += 1
            searched += len(a)
            matched += sum(result[0] > 0 for result in a)
            limited += sum(result[0] in (-47, -53, -63) for result in a)
        if a != b:
            differences += 1
            if differences <= 8:
                at = next(i for i, pair in enumerate(zip(a, b)) if pair[0] != pair[1])
                print("DIFFERENT", pattern, hex(options), "limits", limits, "search", at, searches[at])
                print("  original", a[at])
                print("  port    ", b[at])
    print(f"{compiled} patterns, {searched} searches, {matched} matched, {limited} hit a limit, {differences} differences")
    sys.exit(1 if differences else 0)


if __name__ == "__main__":
    main()
