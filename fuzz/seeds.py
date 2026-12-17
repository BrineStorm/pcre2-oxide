#!/usr/bin/env python3
"""Writes the first corpus of the fuzz targets.

usage: seeds.py <directory>

The patterns, subjects and replacements come from the test files of the
original through the files in tests/. Each target gets a zip file with the
name that ClusterFuzzLite looks for. fuzz_targets/common.rs describes the form
of an input.
"""

import pathlib
import struct
import sys
import zipfile

TESTS = pathlib.Path(__file__).resolve().parent.parent / "tests"
# Longer inputs slow the fuzzer down.
LONGEST = 600


def text(field):
    return b"" if field == "-" else bytes.fromhex(field)


def patterns(name):
    """The options of each pattern, the pattern and its searches."""
    found = []
    for line in (TESTS / name).read_text().splitlines():
        fields = line.split(" ")
        if fields[0] == "P":
            found.append((int(fields[1], 16), text(fields[2]), []))
        elif fields[0] == "S":
            found[-1][2].append((int(fields[1], 16), int(fields[2]), text(fields[3])))
    return found


def replacements():
    """The options of each substitution, the pattern, the subject and the
    replacement."""
    templates, pattern, subject = [], None, b""
    for line in (TESTS / "original_substitute.txt").read_text().splitlines():
        fields = line.split(" ")
        if fields[0] == "T":
            templates.append(text(fields[1]))
        elif fields[0] == "P":
            pattern = int(fields[1], 16), text(fields[2])
        elif fields[0] == "S":
            subject = text(fields[1])
        else:
            yield pattern, int(fields[2], 16), subject, templates[int(fields[1])]


def pack(options, match_options, start, number, *parts):
    """An input, or nothing when a part has a zero byte or is too long. The
    number of the input chooses the width and what the callouts do."""
    if any(0 in part for part in parts[:-1]) or sum(map(len, parts)) > LONGEST:
        return None
    callouts = number // 3 * 37 % 256 if number % 2 else 0
    head = struct.pack("<IIHBB", options, match_options, start, number % 3, callouts)
    return head + b"\0".join(parts)


def write(directory, target, inputs):
    inputs = sorted(set(inputs) - {None})
    path = directory / f"{target}_seed_corpus.zip"
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as archive:
        for number, data in enumerate(inputs):
            archive.writestr(f"{number:05}", data)
    print(f"{path.name}: {len(inputs)} inputs")


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    directory = pathlib.Path(sys.argv[1])
    searches, damaged, globs = [], [], []
    found = patterns("original_match.txt") + patterns("original_dfa.txt")
    for number, (options, pattern, subjects) in enumerate(found):
        # The shortest, the longest and one between reach most of a pattern.
        subjects.sort(key=lambda search: len(search[2]))
        for pick in {0, len(subjects) // 2, len(subjects) - 1} if subjects else ():
            match_options, start, subject = subjects[pick]
            at = number + pick
            searches.append(pack(options, match_options, start, at, pattern, subject))
        if subjects:
            _, start, subject = subjects[-1]
            change = struct.pack("<HB", 136 + number * 7 % 400, number % 256)
            damaged.append(pack(options, 0, start, number, pattern, subject, change))
        # PCRE2_CONVERT_POSIX_BASIC, PCRE2_CONVERT_POSIX_EXTENDED and
        # PCRE2_CONVERT_GLOB.
        kind = (4, 8, 16)[number % 3]
        globs.append(pack(0, kind, 0, number // 3, pattern))
    replaced = []
    for number, (pattern, options, subject, template) in enumerate(replacements()):
        replaced.append(pack(pattern[0], options, 0, number, pattern[1], template, subject))
    write(directory, "compile_match", searches)
    write(directory, "substitute", replaced)
    write(directory, "stops", replaced[::4])
    write(directory, "serialize", damaged)
    write(directory, "convert", globs)


if __name__ == "__main__":
    main()
