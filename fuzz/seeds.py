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
import zlib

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


def pack(options, match_options, start, *parts):
    """An input, or nothing when a part has a zero byte or is too long. The
    checksum of the input chooses the width, the start of one input in four and
    what the callouts of one input in two do."""
    if any(0 in part for part in parts[:-1]) or sum(map(len, parts)) > LONGEST:
        return None
    body = b"\0".join(parts)
    free = zlib.crc32(body, options ^ match_options)
    callouts = free >> 8 & 255 if free & 1 else 0
    if free & 6 == 0:
        start = free >> 16 & 15
    return struct.pack("<IIHBB", options, match_options, start, (free >> 20) % 252, callouts) + body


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
            searches.append(pack(options, match_options, start, pattern, subject))
        if subjects:
            _, start, subject = subjects[-1]
            change = struct.pack("<HB", 136 + number * 7 % 400, number % 256)
            damaged.append(pack(options, 0, start, pattern, subject, change))
        # PCRE2_CONVERT_POSIX_BASIC, PCRE2_CONVERT_POSIX_EXTENDED and
        # PCRE2_CONVERT_GLOB.
        kind = (4, 8, 16)[number % 3]
        # The start is the escape character, a backslash here.
        globs.append(pack(0, kind, 92 + 256 * (number % 3), pattern))
    replaced = []
    for pattern, options, subject, template in replacements():
        replaced.append(pack(pattern[0], options, 0, pattern[1], template, subject))
    write(directory, "search", searches)
    write(directory, "replace", replaced)
    write(directory, "limits", replaced[::4])
    write(directory, "stream", searches)
    write(directory, "jit", searches)
    write(directory, "serialize", damaged)
    write(directory, "convert", globs)


if __name__ == "__main__":
    main()
