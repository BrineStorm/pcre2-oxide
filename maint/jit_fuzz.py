"""jit_fuzz.py <pcre2fuzz> [--seed S] [--count N] [--jobs J] [--minutes M] [--least SHARE] [--patterns FILE]:
native code against the interpreter over many searches with one pattern. The patterns are the
ones of needle_fuzz.py and the native ones of fuzz.py, with subjects that they match or nearly
match. A file can add patterns of its own, one on a line.

A run fails on a difference, and also when native code itself answers less than SHARE of the
searches of the patterns that have it. Code that leaves every search to the interpreter agrees
with it as well. So does a run where few patterns have native code, and it fails too. pcre2fuzz
leaves out a search in a long subject that takes the interpreter more than the budget of work of
its line, and a run fails when that happens to more than LEFT_OUT of the searches. The findings
go to target/fuzz/jit.txt."""
import argparse
import concurrent.futures
import os
import pathlib
import random
import subprocess
import sys
import time

import fuzz
import needle_fuzz

BATCH = 1500
# A batch takes seconds.
HANG = 300
# The budgets of work for the searches in long subjects, in the units of the work limit of the port.
# A search of many tries that each pass over the subject many times would take minutes. Most lines
# get the low budget, which keeps a batch short.
WORK = [500_000] * 3 + [4_000_000]
# The least share of the patterns that have native code.
LEAST_NATIVE = 0.4
# The share of the searches that may be left out as over the budget.
LEFT_OUT = 0.005
FINDINGS = pathlib.Path(__file__).resolve().parent.parent / "target" / "fuzz" / "jit.txt"


UTF, MATCH_INVALID_UTF, NO_UTF_CHECK = 0x00080000, 0x04000000, 0x40000000
# ENDANCHORED, DOLLAR_ENDONLY, UNGREEDY, NO_AUTO_POSSESS, and MULTILINE alone and with ALT_CIRCUMFLEX.
MORE_OPTIONS = [0x20000000, 0x00000010, 0x00040000, 0x00004000, 0x00000400, 0x00200400]
NEWLINES = ["(*CR)", "(*LF)", "(*NUL)", "(*BSR_ANYCRLF)", "(*BSR_UNICODE)"] * 4 + ["(*CRLF)", "(*ANYCRLF)"]
# These options leave a pattern without native code, so few cases keep them.
INTERPRETED = needle_fuzz.NO_START_OPTIMIZE | needle_fuzz.FIRSTLINE
# The parts of the native patterns in UTF.
UTF_ATOMS = [a for a in fuzz.NATIVE_ATOMS if a != "\\x{e9}"] + [
    "\u00e9", "\u20ac", "b\u00e9", "\U0001f600", "\\p{L}", "\\P{L}", "\\p{Lu}", "\\p{Greek}", "\\h", "\\H", "\\v",
    "\\V", "[^\u00e9\u20ac]", "[a\u20ac]", "[\u00e0-\u00ff]", "[^ab]", "[^\\w-]", "[\\p{L}1]", "[[:^alpha:]]", "(?i:k)",
]


def captured_items(rng, atoms):
    """Items in a row with a capture for each, which show where every repeat ended."""
    # The sets of nearly all characters go past what the next item takes, so that repeats give back.
    most = [".", "\\D", "\\S", "\\N", "[^ab]", "\\H"]
    items = []
    for _ in range(rng.choice([2, 2, 3])):
        atom = rng.choice(most if rng.random() < 0.5 else atoms)
        items.append(atom + rng.choice(["*", "+", "{1,}"] if rng.random() < 0.5 else fuzz.NATIVE_QUANTIFIERS))
    return "".join(f"({item})" for item in items) + rng.choice(["", "", "$", "\\b", "x"])


def look_branch(rng, behind, atoms):
    """A branch of an assertion, of a fixed length in a lookbehind."""
    if not behind and rng.random() < 0.4:
        return fuzz.random_native_pattern(rng, 1, atoms)
    quantifiers = ["", "", "", "{2}"] if behind else ["", "", "+", "*", "?", "*?", "{1,3}"]
    items = []
    for _ in range(rng.choice([1, 1, 2, 3])):
        item = rng.choice(atoms) + rng.choice(quantifiers)
        if rng.random() < 0.3:
            other = rng.choice(["", "", "|" + rng.choice(atoms)])
            item = rng.choice(["(", "(", "(?:"]) + item + other + ")"
        items.append(item)
    return "".join(items)


def with_looks(rng, make, atoms):
    """Parts with assertions between them, some of which are the condition of a group."""
    pattern = ""
    for _ in range(rng.choice([1, 1, 2])):
        kind = rng.choice(["=", "!", "<=", "<!"])
        branches = [look_branch(rng, "<" in kind, atoms) for _ in range(rng.choice([1, 1, 2, 3]))]
        look = f"(?{kind}{'|'.join(branches)})"
        part = make(rng, atoms=atoms)
        other = rng.choice(atoms)
        pattern += rng.choice([look + part, part + look, f"(?:{part}{look})+", f"(?:{look}{part}|{other})",
                               f"(?{look}{part}|{other})", f"(?:(?{look}{part}|{other}))+"])
    return pattern


def condition(rng, part, count, named, atoms):
    """A group with a condition on a capture, or one that only defines a group."""
    if rng.random() < 0.2:
        return f"(?(DEFINE)({rng.choice(atoms)}))" + part
    capture = "<n>" if named and rng.random() < 0.8 else rng.randint(1, count)
    group = f"(?({capture}){part}" + rng.choice(["", "|", f"|{rng.choice(atoms)}"]) + ")"
    return group + rng.choice(["", "", "", "?", "+", "{2}"])


def with_references(rng, atoms):
    """Captures with references to them, some of which stand before their group."""
    count = rng.choice([1, 2, 2, 3])
    # Some of the groups have one name, and a reference to it takes the first one that is set.
    named = rng.random() < 0.25
    parts = []
    for _ in range(count):
        items = [rng.choice(atoms) + rng.choice(["", "", "+", "*", "?", "+?", "{2}"]) for _ in range(rng.choice([1, 1, 2]))]
        parts.append(f"({'?<n>' if named else ''}{rng.choice(['', '|']).join(items)})"
                     + rng.choice(["", "", "", "?", "+", "|"] if named else ["", "", "", "?", "+"]))
    for _ in range(rng.choice([1, 1, 2, 3])):
        part = "\\k<n>" if named and rng.random() < 0.8 else f"\\g{{{rng.randint(1, count)}}}"
        if rng.random() < 0.5:
            part += rng.choice(fuzz.NATIVE_QUANTIFIERS)
        part = rng.choice([part, part, f"(?:{part}|{rng.choice(atoms)})", f"(?={part})", f"(?!{part})", rng.choice(atoms) + part,
                           condition(rng, part, count, named, atoms)])
        parts.insert(rng.choice([len(parts), len(parts), rng.randint(0, len(parts))]), part)
    pattern = "".join(parts)
    if named:
        pattern = f"(?J)(?:{pattern})"
    if rng.random() < 0.5:
        return pattern
    opening, end = rng.choice([("(?:", ")+"), ("(?:", ")+?"), ("(?:", ")*+"), ("(?>", ")+")])
    if rng.random() < 0.5:
        return opening + pattern + end
    return f"{opening}{pattern}|{rng.choice(atoms)}{end}{rng.choice(atoms)}"


def short_subject(rng, utf):
    length = rng.choice([0, 1, 2, 3, 5, 9, 16, 17, 33, 70])
    if not utf:
        units = b"aabbccxx1 \n\r_\xe9" + (b"\x0b\x0c\x85" if rng.random() < 0.3 else b"")
        return bytes(rng.choice(units) for _ in range(length))
    letters = "aabbccxx1 \n\r_" + ("\x0b\x0c\x85\u2028\u2029" if rng.random() < 0.3 else "")
    if rng.random() < 0.6:
        letters += "\u00e9\u00e9\u20ac\u03bbK\u212a\u00a0\U0001f600"
    if rng.random() < 0.3:
        # Characters whose cases have other lengths or are more than two.
        letters += "AsS\u017f\u023a\u2c65\u2c65\u00c9"
    subject = "".join(rng.choice(letters) for _ in range(length)).encode()
    if rng.random() < 0.06:
        at = rng.randint(0, len(subject))
        subject = subject[:at] + rng.choice([b"\xc3", b"\xa9", b"\xff", b"\xf0\x9f"]) + subject[at:]
    return subject


def has_a_result(subject, start, options):
    """Whether a search without the check of UTF has a defined result."""
    if options & MATCH_INVALID_UTF:
        return True
    try:
        subject.decode()
    except UnicodeDecodeError:
        return False
    return subject[start:start + 1] == b"" or subject[start] & 0xC0 != 0x80


def series(rng, own):
    """A line for pcre2fuzz with a pattern and its searches."""
    pattern, options, searches, (match_limit, depth_limit) = needle_fuzz.make_case(rng)
    if rng.random() < 0.8:
        options &= ~INTERPRETED
    kind = rng.random()
    if own and kind < 0.3:
        pattern = rng.choice(own)
    elif kind < 0.55:
        utf = options & UTF != 0
        atoms = UTF_ATOMS if utf else fuzz.NATIVE_ATOMS
        make = captured_items if rng.random() < 0.3 else fuzz.random_native_pattern
        pattern = make(rng, atoms=atoms)
        if rng.random() < 0.2:
            pattern += "\\K" + make(rng, atoms=atoms)
        if rng.random() < 0.35:
            pattern = with_looks(rng, make, atoms) + rng.choice(["", pattern])
        if rng.random() < 0.2:
            pattern = with_references(rng, atoms)
        if rng.random() < 0.12:
            pattern = rng.choice(NEWLINES) + pattern
        if rng.random() < 0.15:
            options |= rng.choice(MORE_OPTIONS)
        pattern = pattern.encode()
        half = len(searches) // 2
        searches = searches[:half]
        for _ in range(half):
            subject = short_subject(rng, utf)
            start = rng.randint(0, len(subject)) if rng.random() < 0.2 else 0
            searches.append((subject, start, 0))
    depth_limit = needle_fuzz.LIMIT if depth_limit is None else depth_limit
    fields = [f"S {options:x}", pattern.hex() or "-", str(match_limit), str(depth_limit), str(rng.choice(WORK))]
    for subject, start, match_options in searches:
        if options & (UTF | MATCH_INVALID_UTF) and rng.random() < 0.3 and has_a_result(subject, start, options):
            match_options |= NO_UTF_CHECK
        fields.append(f"{subject.hex() or '-'}:{start}:{match_options:x}")
    return " ".join(fields)


def run(program, seed, own):
    rng = random.Random(seed)
    lines = [series(rng, own) for _ in range(BATCH)]
    counts = dict.fromkeys(("compiled", "native", "searches", "answered", "utf searches", "utf answered",
                            "left out"), 0)
    try:
        done = subprocess.run([program, "--jit"], input="\n".join(lines) + "\n", stdout=subprocess.PIPE,
                              stderr=subprocess.DEVNULL, text=True, timeout=HANG)
        output, end = done.stdout, f"exit {done.returncode}"
    except subprocess.TimeoutExpired as error:
        # Each answer comes at once, so the line after the last answer is the one that hangs. The
        # answers so far are bytes on some systems.
        output, end = error.stdout or "", "hang"
        if isinstance(output, bytes):
            output = output.decode()
    findings = []
    answers = output.splitlines()
    if end != "exit 0" or len(answers) < len(lines):
        # After all the answers the end itself went wrong, and the last line stands for the batch.
        findings.append((f"{end} in batch {seed}", lines[min(len(answers), len(lines) - 1)]))
    for line, answer in zip(lines, answers):
        words = answer.split()
        if words[0] == "C":
            continue
        counts["compiled"] += 1
        if words[0] != "S":
            findings.append((answer, line))
        elif words[1] != "-":
            counts["native"] += 1
            counts["answered"] += int(words[1])
            counts["searches"] += int(words[2])
            counts["left out"] += int(words[3])
            if int(line.split(" ")[1], 16) & (UTF | MATCH_INVALID_UTF):
                counts["utf answered"] += int(words[1])
                counts["utf searches"] += int(words[2])
    return counts, findings


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("program")
    parser.add_argument("--seed", type=int, default=int(time.time()))
    parser.add_argument("--count", type=int, default=6000, help="patterns, without --minutes")
    parser.add_argument("--jobs", type=int, default=os.cpu_count() or 1)
    parser.add_argument("--minutes", type=float, default=0)
    parser.add_argument("--least", type=float, default=0.45)
    parser.add_argument("--patterns", type=pathlib.Path)
    options = parser.parse_args()
    program = str(pathlib.Path(options.program).resolve())
    own = options.patterns.read_bytes().splitlines() if options.patterns else []
    end = time.monotonic() + options.minutes * 60
    batches = max(1, options.count // BATCH)
    seed, found, total, pending = options.seed * 1000, 0, {}, set()
    FINDINGS.parent.mkdir(parents=True, exist_ok=True)
    with (concurrent.futures.ProcessPoolExecutor(options.jobs) as pool,
          FINDINGS.open("w", encoding="utf-8", newline="\n") as file):
        while True:
            while len(pending) < options.jobs and (batches > 0 or time.monotonic() < end):
                pending.add(pool.submit(run, program, seed, own))
                seed += 1
                batches -= 1
            if not pending:
                break
            done, pending = concurrent.futures.wait(pending, return_when=concurrent.futures.FIRST_COMPLETED)
            for future in done:
                counts, findings = future.result()
                for name, count in counts.items():
                    total[name] = total.get(name, 0) + count
                for answer, line in findings:
                    found += 1
                    file.write(f"{answer}\n{line}\n\n")
                    fields = line.split(" ")
                    if found <= 8:
                        pattern = bytes.fromhex(fields[2].replace("-", "")) if fields[0] == "S" else ""
                        print("DIFFERENT", pattern, fields[1], answer)
    share = total["answered"] / max(1, total["searches"])
    utf_share = total["utf answered"] / max(1, total["utf searches"])
    print(f"{total['compiled']} patterns, {total['native']} with native code, {total['searches']} searches, "
          f"{share:.0%} answered by native code, {utf_share:.0%} in UTF, {total['left out']} left out, "
          f"{found} differences")
    few = share < options.least or utf_share < options.least / 2
    if few:
        print(f"native code answers less than {options.least:.0%} of the searches, or half of that in UTF")
    many = total["left out"] > LEFT_OUT * (total["searches"] + total["left out"])
    if many:
        print(f"more than {LEFT_OUT:.1%} of the searches are left out as over the budget of work")
    rare = total["native"] < LEAST_NATIVE * total["compiled"]
    if rare:
        print(f"less than {LEAST_NATIVE:.0%} of the patterns have native code")
    sys.exit(1 if found or few or many or rare else 0)


if __name__ == "__main__":
    main()
