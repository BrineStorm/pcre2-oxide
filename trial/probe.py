"""probe.py NAME=PROGRAM... compares greps with -P against the first program."""
import os, subprocess, sys

GREPS = [a.split("=", 1) for a in sys.argv[1:]]
P = "-P"
CASES = [  # (arguments, input)
    ([P, r"a(?i)b|c"], "C\naB\nc\n"),
    ([P, "-o", r"(?<=Host: |host=)x"], "Host: x\nhost=x\nx\n"),
    ([P, r"(?<w>\w+) \1"], "the the\nthe cat\n"),
    ([P, r"(?P<w>\w+) (?P=w)"], "the the\nthe cat\n"),
    ([P, r"^\d$"], "1\n\u0661\n"),
    ([P, r"^\D$"], "1\n\u0661\n"),
    ([P, r"^[\d]$"], "1\n\u0661\n"),
    ([P, r"^[[:digit:]]$"], "1\n\u0661\n"),
    ([P, r"^[[:alpha:]]$"], "a\n\u00e9\n1\n"),
    ([P, r"^[[:xdigit:]]$"], "a\n\uff21\n1\n"),
    ([P, r"^\w$"], "a\n\u00e9\n\u0661\n-\n"),
    ([P, r"^a\sb$"], "a b\na\u00a0b\na\u2003b\n"),
    ([P, r"\bé"], "é\naé\n"),
    ([P, "-i", "É"], "é\nÉ\ne\n"),
    ([P, "-i", "straße"], "STRASSE\nSTRAẞE\n"),
    ([P, "-i", "k"], "\u212a\nK\n"),
    ([P, "-i", r"(a)\1"], "aA\nab\n"),
    ([P, r"^\h$"], "\t\nh\n\u00a0\n"),
    ([P, r"^a\vb$"], "a\x0bb\navb\n"),
    ([P, r"^\pL$"], "a\n\u0416\n1\n"),
    ([P, r"^\p{Greek}+$"], "αβγ\nabc\n"),
    ([P, r"^\X$"], "e\u0301\nab\n"),
    ([P, r"^\R?$"], "\n\r\na\n"),
    ([P, r"^\N$"], "a\nab\n"),
    ([P, r"^\C\C$"], "é\nab\n"),
    ([P, "-o", r"foo\Kbar"], "foobar\nbar\n"),
    ([P, "-w", "-o", r"foo\Kbar"], "foobar\nfoobarx\n"),
    ([P, "-x", r"foo\Kbar"], "foobar\nxfoobar\n"),
    ([P, "-o", r"(?=a\K)"], "a\n"),
    ([P, "-o", r"(?>a+)b"], "aaab\n"),
    ([P, "-o", r"a++b"], "aaab\n"),
    ([P, "-o", r"a|ab"], "ab\n"),
    ([P, "-x", r"a|ab"], "ab\n"),
    ([P, "-w", "-o", r"a|ab"], "ab\n"),
    ([P, "-w", "-o", r"foo|foobar"], "foobar foo\n"),
    ([P, "-w", r""], "\na\n a\n"),
    ([P, "-x", r""], "\na\n"),
    ([P, r""], "\na\n"),
    ([P, "-w", r"-a-"], "-a-\nx-a-\n"),
    ([P, "-w", r"(\w)\1"], "aa\naab\n"),
    ([P, "-x", r"(?x)ab #c"], "ab\n"),
    ([P, "-w", r"(?x)ab #c"], "ab\n"),
    ([P, "-w", r"a)|(b"], "a\nb\n"),
    ([P, "-x", r"a)|(b"], "a\nb\n"),
    ([P, "-o", r"\((?:[^()]++|(?R))*\)"], "x(a(b)c)y\n"),
    ([P, "-o", r"(?(?=a)ab|cd)"], "ab cd ad\n"),
    ([P, "-o", r"(?|(a)|(b))\1"], "aa bb ab\n"),
    ([P, "-o", r"(?i:a)b"], "Ab AB\n"),
    ([P, "-o", r"a(*SKIP)(*F)|b"], "ab\n"),
    ([P, "-o", r"(*COMMIT)b"], "ab\n"),
    ([P, "(*UTF)a"], "a\n"),
    ([P, "(*UCP)a"], "a\n"),
    ([P, "-x", "(*UCP)a"], "a\n"),
    ([P, "-w", "(*UCP)a"], "a\n"),
    ([P, "(*LIMIT_MATCH=1)a+b"], "aaab\n"),
    ([P, "-o", r"\Qa.b\E"], "a.b axb\n"),
    ([P, "-o", r"x*"], "axxb\n"),
    ([P, "-o", r"x*|b"], "axxb\n"),
    ([P, "-o", r"x*?"], "axxb\n"),
    ([P, "-o", r"\b"], "ab cd\n"),
    ([P, "-c", r"x*"], "axxb\n\n"),
    ([P, "-v", r"\d"], "1\na\n"),
    ([P, "-ob", r"é"], "aéb é\n"),
    ([P, "--color=always", r"\d+"], "a12b3\n"),
    ([P, "-m1", r"\d"], "1\n2\n"),
    ([P, r"((m+)*)+$"], "m" * 45 + "n\n"),
    ([P, r"(a|b)*c"], "ab" * 50000 + "\n"),
    ([P, r"(x+x+)+y"], "x" * 40 + "\n"),
    ([P, r"^a{70000}"], "a\n"),
    # Errors.
    ([P, "("], "a\n"), ([P, ")"], "a\n"), ([P, "["], "a\n"), ([P, "*a"], "a\n"),
    ([P, "a**"], "a\n"), ([P, r"\1"], "a\n"), ([P, "[b-a]"], "a\n"), ([P, "a\\"], "a\n"),
    ([P, "(?<=a+)b"], "ab\n"), ([P, "[[:foo:]]"], "a\n"), ([P, "[:space:]"], "a\n"),
    ([P, r"\p{Foo}"], "a\n"), ([P, "(?<n>a)(?<n>b)"], "ab\n"), ([P, "(?z)"], "a\n"),
    ([P, "a{2,1}"], "a\n"), ([P, r"\x{110000}"], "a\n"), ([P, "(?P>x)"], "a\n"),
    ([P, "a{,2}b"], "aab\na{,2}b\n"), ([P, "a{1,2"], "a{1,2\n"),
    # Broken UTF-8.
    ([P, "-a", "b"], b"a\xffb\n"), ([P, "-a", "a.b"], b"a\xffb\na\xc3\xa9b\n"),
    ([P, "-a", "^b"], b"\xffb\n"), ([P, "-a", "a$"], b"a\xff\na\n"),
    ([P, "-a", "-o", r"\w+"], b"ab\xffcd\n"), ([P, "-a", "[^x]"], b"\xff\n"),
    ([P, "-a", "-v", "b"], b"a\xffb\na\xff\n"), ([P, "-a", "-c", ""], b"\xff\n\xfe\n"),
    ([P, "-a", r"(?<=a)b"], b"\xffab\n"), ([P, "-a", "-x", "a"], b"a\xff\na\n"),
    ([P, "-a", "-w", "a"], b"a\xff\nba\n"), ([P, "-a", "-o", "é"], b"\xc3\xc3\xa9\n"),
    ([P, "b"], b"a\xffb\n"),
    ([P, "-a", ".*$"], b"caf\xe9\n"), ([P, "-a", "x|$"], b"caf\xe9\n"),
    ([P, "-a", r"^.*$"], b"caf\xe9\n"), ([P, "-a", r"^caf$"], b"caf\xe9\n"),
    ([P, "-a", r"f$"], b"caf\xe9\n"), ([P, "-a", r"(?<=f)$"], b"caf\xe9\n"),
    ([P, "-a", r"(?<!f)$"], b"caf\xe9\n"), ([P, "-a", r"\b$"], b"caf\xe9\n"),
    ([P, "-a", r"\Gx*$"], b"caf\xe9\n"), ([P, "-a", r".*x?$"], b"caf\xe9\n"),
    ([P, "-a", "-o", r"\w+|$"], b"caf\xe9\n"), ([P, "-a", r"[^a]*$"], b"caf\xe9\n"), ([P, "-a", "-x", "x*"], b"caf\xe9\n"),
    ([P, "-a", "-w", "x*"], b"caf\xe9\n"), ([P, "-a", "-v", "x|$"], b"caf\xe9\n"),
    ([P, "-a", "-c", "$"], b"\xe2\x82\n\x80\x80\x80\x80\x80\ncaf\xc3\xa9\n"),
    ([P, "-a", "-o", "f|$"], b"caf\xe9\n"), ([P, "-a", "x|$"], b"caf\xe9\xe9\n"),
    ([P, "-a", r"\z"], b"caf\xe9\n"), ([P, "-a", r"\s*$"], b"caf\xe9\n"),
    # Records that end with a NUL.
    ([P, "-z", "-o", "a.b"], b"a\nb\0a.b\0"), ([P, "-z", "^b"], b"a\nb\0"),
    ([P, "-z", "a$"], b"a\nb\0"), ([P, "-z", "b$"], b"a\nb\n\0"),
    ([P, "-z", r"b\Z"], b"a\nb\n\0"), ([P, "-z", r"b\z"], b"a\nb\n\0"),
    ([P, "-z", "-x", "a"], b"a\nb\0a\0"), ([P, "-z", "-x", "a\\nb"], b"a\nb\0a\0"),
    ([P, "-z", "(?m)^b"], b"a\nb\0"), ([P, "-z", "(?s)a.b"], b"a\nb\0"),
    ([P, "-z", "-w", "b"], b"a\nb\0"), ([P, "-z", r"a\sb"], b"a\nb\0"),
    ([P, "a\\nb"], "a\nb\n"), ([P, r"a\0b"], b"a\0b\n"), ([P, "-a", r"a\0b"], b"a\0b\n"),
    ([P, "a$"], "a\r\na\n"), ([P, r"a\r$"], "a\r\na\n"),
]

def run(program, args, data, locale):
    env = {"PATH": os.environ["PATH"], "LC_ALL": locale, "TERM": "xterm"}
    try:
        r = subprocess.run([program, *args], input=data, capture_output=True, env=env, timeout=20)
    except subprocess.TimeoutExpired:
        return ("timeout", b"", b"")
    err = r.stderr.replace(program.encode() + b":", b"grep:")
    return (r.returncode, r.stdout, err)

names = [n for n, _ in GREPS]
same = {n: 0 for n in names[1:]}
text = {n: 0 for n in names[1:]}
total = 0
for locale in ("C.UTF-8", "C"):
    for args, data in CASES:
        data = data.encode() if isinstance(data, str) else data
        got = [run(p, args, data, locale) for _, p in GREPS]
        total += 1
        lines = []
        for name, g in zip(names[1:], got[1:]):
            ok = g[:2] == got[0][:2]
            same[name] += ok
            text[name] += g == got[0]
            if g != got[0]:
                lines.append(f"   {name:6} {'message' if ok else 'DIFFERS'} {g[0]} {g[1][:60]!r} {g[2][:110]!r}")
        if lines:
            print(locale, args, data[:40])
            print(f"   {names[0]:6}         {got[0][0]} {got[0][1][:60]!r} {got[0][2][:110]!r}")
            print("\n".join(lines))
for n in same:
    print(f"TOTAL {n}: output and status as in {names[0]} {same[n]}/{total}, message too {text[n]}/{total}")
