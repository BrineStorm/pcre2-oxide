"""used_fuzz.py <original dll> <port dll>: every pattern of a small family around the last
character looked at: groups of one branch inside atomic groups and assertions, then an item
that moves the position back or fails, then a branch that matches. The results and the
fields of the match data must be equal in both libraries."""
import itertools
import pathlib
import sys

source = pathlib.Path(__file__).with_name("group_fuzz.py").read_text().replace("\nmain()\n", "\n")
group_fuzz = {}
exec(compile(source, "group_fuzz.py", "exec"), group_fuzz)

PREFIXES = ["", "x?", "(x)?"]
WRAPS = ["%s", "(?>%s)", "(?=%s)abcd", "(?:%s)", "(%s)", "(?>(?>%s))", "(?>%s|q)", "(?!%s(*FAIL))", "(?>%s)+", "(%s)+?"]
INNERS = ["(a)bc(d)", "(a)(b)cd", "a(b)(c)d", "(a(b))cd", "(a)bcd", "abc(d)", "(a)b(?>c(d))", "(a)(?=bc(d))bcd"]
AFTERS = ["", "(e)", "e", "(e)(f)", "(?>(e))", "e(f)"]
MOVERS = ["(*scs:(1)(*FAIL))", "(*scs:(1)z)", "(*scs:(2)(*FAIL))", "(*FAIL)", "\\d", "(*scs:(1)a)\\d", "(?<=z)", "(z)"]
TAILS = ["|a", "|ab", "|x?a(b)?", ""]
SUBJECTS = [b"abcdef", b"xabcdefg", b"abcdabcdef"]


def main():
    first, second = group_fuzz["Library"](sys.argv[1]), group_fuzz["Library"](sys.argv[2])
    cases = differences = compiled = 0
    for prefix, wrap, inner, after, mover, tail in itertools.product(PREFIXES, WRAPS, INNERS, AFTERS, MOVERS, TAILS):
        pattern = (prefix + wrap % inner + after + mover + tail).encode()
        for subject in SUBJECTS:
            for moptions in (0, 0x10):
                cases += 1
                args = (pattern, 0, subject, 0, moptions, (20000, None, None), 10, None)
                a, b = first.run(*args), second.run(*args)
                compiled += a[0] != "compile"
                if a != b:
                    differences += 1
                    if differences <= 6:
                        print("DIFFERENT", pattern, subject, hex(moptions))
                        print("   ", group_fuzz["brief"](a))
                        print("   ", group_fuzz["brief"](b), flush=True)
    print(f"{cases} cases, {compiled} compiled, {differences} differences")
    sys.exit(1 if differences else 0)


main()
