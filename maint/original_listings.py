#!/usr/bin/env python3
"""Records the compiled patterns that the test files of the original show
something about.

The expected output of the original has the listing of the code of every
pattern with the modifier B, bincode or fullbincode, and the information
about every pattern with the modifier I or info. This script compiles those
patterns with a shared library of the original and reads the compiled
pattern from the memory of the library. Two tests of the driver print the
listing and the information for each compiled pattern and compare them with
the lines of the expected output.

Usage: original_listings.py <libpcre2-8 shared library>

The library must be the version of the original that the port follows,
built for 64 bits with a link size of 2. The script writes two files.

tests/original_listings.txt has a line for a listing with, in this order:
the name of the file with the expected output, the number of the first line
of the listing after its opening frame, the count of lines up to the closing
frame, 1 for a listing with lengths, 1 for a pattern in UTF mode, the size
of an entry of the name table, the data between the header and the code in
hex or a hyphen, and the code in hex. The data before the code is the name
table and after it the lists of characters of the classes.

tests/original_info.txt has a line for the information with, in this order:
the name of the file, the number of its first line, the count of lines, the
options that the modifiers ask for, the compile options, the overall
options, the extra options and the flags of the compiled pattern, all in
hex, its three limits, its first and last code unit, what \\R and a newline
are, the longest lookbehind, the least length of a subject, the highest
capture group, the highest back reference, the size of an entry of the name
table, the count of names, the optimization flags in hex, the bitmap of
starting code units in hex, and the name table in hex or a hyphen.

A pattern is left out when it has a modifier that this script does not
know.
"""

import ctypes
import pathlib
import struct
import sys

sys.dont_write_bytecode = True
import original_code  # noqa: E402

ROOT = pathlib.Path(__file__).resolve().parent.parent
TESTDATA = ROOT / "upstream" / "testdata"
OUTPUTS = [
    "testoutput2", "testoutput5", "testoutput6", "testoutput7", "testoutput8-8-2", "testoutput9",
    "testoutput10", "testoutput14-8", "testoutput15", "testoutput21", "testoutput22-8",
]

FRAME = b"-" * 66
DELIMITERS = b"/!\"'`%&-=_:;,@~"

PCRE2_UTF = 0x00080000
OPTIONS = dict(original_code.OPTIONS)
OPTIONS.update({
    "no_auto_possess": 0x00004000,
    "no_dotstar_anchor": 0x00008000,
    "no_start_optimize": 0x00010000,
    "use_offset_limit": 0x00800000,
    "no_utf_check": 0x40000000,
})
EXTRA_OPTIONS = {
    "allow_surrogate_escapes": 0x00000001,
    "bad_escape_is_literal": 0x00000002,
    "match_word": 0x00000004,
    "match_line": 0x00000008,
    "escaped_cr_is_lf": 0x00000010,
    "extra_alt_bsux": 0x00000020,
    "allow_lookaround_bsk": 0x00000040,
    "caseless_restrict": 0x00000080,
    "ascii_bsd": 0x00000100,
    "ascii_bss": 0x00000200,
    "ascii_bsw": 0x00000400,
    "ascii_posix": 0x00000800,
    "ascii_digit": 0x00001000,
    "python_octal": 0x00002000,
    "no_bs0": 0x00004000,
    "never_callout": 0x00008000,
    "turkish_casing": 0x00010000,
}
LETTERS = dict(original_code.LETTERS)
IGNORED_LETTERS = set("BIg")
IGNORED = (set(original_code.IGNORED) | {"memory"}) - {"B", "I", "bincode", "fullbincode", "info"}

# How the lines of the information about a pattern start.
INFO_STARTS = (
    b"Capture group count = ", b"Max back reference = ", b"Max lookbehind = ", b"Heap limit = ",
    b"Match limit = ", b"Depth limit = ", b"Named capture groups:",
    b"Contains explicit CR or LF match", b"Contains \\C", b"May match empty string", b"Options:",
    b"Compile options:", b"Overall options:", b"Extra options:", b"Optimizations: ",
    b"Duplicate name status changes", b"\\R matches ", b"Forced newline is ", b"First code unit ",
    b"Starting code units:", b"Last code unit = ", b"Subject length lower bound = ",
)
# The lines after which lines that start with two spaces go on.
INFO_LISTS = (b"Named capture groups:", b"Starting code units:")


class Modifiers:
    def __init__(self):
        self.options = 0
        self.extra = 0
        # None for no listing, 0 for a listing, 1 for one with lengths.
        self.listing = None
        self.info = False


def decode(fields):
    """The meaning of a list of modifiers, or None for a list that this
    script does not handle."""
    result = Modifiers()
    for field in fields:
        if field in ("bincode", "fullbincode"):
            result.listing = max(result.listing or 0, int(field == "fullbincode"))
        elif field == "info":
            result.info = True
        elif field in OPTIONS:
            result.options |= OPTIONS[field]
        elif field in EXTRA_OPTIONS:
            result.extra |= EXTRA_OPTIONS[field]
        elif all(letter in LETTERS or letter in IGNORED_LETTERS for letter in field):
            for letter in field:
                if letter == "x" and result.options & OPTIONS["extended"]:
                    # A second x changes extended to extended_more.
                    result.options &= ~OPTIONS["extended"]
                    result.options |= OPTIONS["extended_more"]
                elif letter in LETTERS:
                    result.options |= OPTIONS[LETTERS[letter]]
                elif letter == "B":
                    result.listing = max(result.listing or 0, 0)
                elif letter == "I":
                    result.info = True
        elif field in IGNORED:
            continue
        else:
            return None
    return result


def patterns_of(lines):
    """The patterns of an expected output. Gives the pattern, the list of its
    modifiers with the defaults for patterns at its place before them, and
    the index of the line after the pattern."""
    index = 0
    defaults = []
    while index < len(lines):
        line = lines[index]
        index += 1
        if line.startswith(b"#pattern"):
            # The defaults add up. A hyphen takes one away.
            for field in line[len(b"#pattern"):].decode("ascii").split(","):
                field = field.strip()
                if field.startswith("-"):
                    defaults = [default for default in defaults if default != field[1:]]
                elif field:
                    defaults.append(field)
            continue
        first = line[:1]
        if not first or first not in DELIMITERS or line == FRAME:
            continue
        # The pattern runs to the next delimiter that no backslash precedes.
        # It may take several lines.
        text = line[1:]
        while True:
            end = 0
            while True:
                end = text.find(first, end)
                if end < 0:
                    break
                backslashes = 0
                while end - backslashes > 0 and text[end - backslashes - 1:end - backslashes] == b"\\":
                    backslashes += 1
                if backslashes % 2 == 0:
                    break
                end += 1
            if end >= 0 or index >= len(lines):
                break
            text += b"\n" + lines[index]
            index += 1
        if end < 0:
            continue
        pattern, modifiers = text[:end], text[end + 1:]
        if modifiers.startswith(b"\\"):
            continue
        try:
            fields = [field.strip() for field in modifiers.decode("ascii").split(",")]
        except UnicodeDecodeError:
            continue
        yield pattern, defaults + [field for field in fields if field], index


def shown_of(lines):
    """The patterns of an expected output that a listing or the information
    follows. Gives the pattern, its modifiers, and the first line and the
    count of lines of the listing and of the information, each of which is
    None when the pattern has none."""
    for pattern, fields, index in patterns_of(lines):
        modifiers = decode(fields)
        if modifiers is None:
            continue
        # The size of the code can stand before the listing.
        while index < len(lines) and lines[index].startswith(b"Memory allocation"):
            index += 1
        listing = None
        if modifiers.listing is not None:
            if index >= len(lines) or lines[index] != FRAME:
                continue
            start = index + 1
            try:
                index = lines.index(FRAME, start) + 1
            except ValueError:
                continue
            listing = (start, index - start)
        info = None
        if modifiers.info:
            if index >= len(lines) or not lines[index].startswith(INFO_STARTS[0]):
                continue
            start = index
            in_list = False
            while index < len(lines):
                line = lines[index]
                if line.startswith(INFO_STARTS):
                    in_list = line.startswith(INFO_LISTS)
                elif not (in_list and line.startswith(b"  ") and line[2:3] not in (b"", b" ")):
                    break
                index += 1
            info = (start, index - start)
        if listing or info:
            yield pattern, modifiers, listing, info


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    library = ctypes.CDLL(sys.argv[1])

    library.pcre2_config_8.argtypes = [ctypes.c_uint32, ctypes.c_void_p]
    library.pcre2_compile_8.restype = ctypes.c_void_p
    library.pcre2_compile_8.argtypes = [
        ctypes.c_char_p, ctypes.c_size_t, ctypes.c_uint32,
        ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_size_t), ctypes.c_void_p,
    ]
    library.pcre2_code_free_8.argtypes = [ctypes.c_void_p]
    library.pcre2_compile_context_create_8.restype = ctypes.c_void_p
    library.pcre2_compile_context_create_8.argtypes = [ctypes.c_void_p]
    library.pcre2_set_compile_extra_options_8.argtypes = [ctypes.c_void_p, ctypes.c_uint32]
    library.pcre2_compile_context_free_8.argtypes = [ctypes.c_void_p]

    linksize = ctypes.c_uint32(0)
    library.pcre2_config_8(original_code.PCRE2_CONFIG_LINKSIZE, ctypes.byref(linksize))
    version = ctypes.create_string_buffer(64)
    library.pcre2_config_8(original_code.PCRE2_CONFIG_VERSION, version)
    if linksize.value != 2 or not version.value.decode().startswith(original_code.VERSION):
        sys.exit(f"the library has link size {linksize.value} and version {version.value.decode()}")
    if struct.calcsize("P") != 8:
        sys.exit("the script needs a 64-bit library")

    listings = []
    infos = []
    for name in OUTPUTS:
        lines = (TESTDATA / name).read_bytes().split(b"\n")
        for pattern, modifiers, listing, info in shown_of(lines):
            context = library.pcre2_compile_context_create_8(None)
            library.pcre2_set_compile_extra_options_8(context, modifiers.extra)
            errorcode = ctypes.c_int(0)
            erroroffset = ctypes.c_size_t(0)
            code = library.pcre2_compile_8(
                pattern, len(pattern), modifiers.options,
                ctypes.byref(errorcode), ctypes.byref(erroroffset), context,
            )
            library.pcre2_compile_context_free_8(context)
            if not code:
                continue
            fields = original_code.HEADER.unpack(ctypes.string_at(code, original_code.HEADER.size))
            blocksize, code_start, magic = fields[4], fields[5], fields[6]
            if magic != original_code.MAGIC_NUMBER:
                sys.exit("the layout of a compiled pattern is not the expected one")
            block = ctypes.string_at(code, blocksize)
            library.pcre2_code_free_8(code)

            if listing:
                start, count = listing
                before = block[original_code.HEADER_SIZE:code_start].hex() or "-"
                utf = int(fields[8] & PCRE2_UTF != 0)
                listings.append(
                    f"{name} {start + 1} {count} {modifiers.listing} {utf} {fields[22]} {before} "
                    f"{block[code_start:].hex()}\n"
                )
            if info:
                start, count = info
                names_end = original_code.HEADER_SIZE + fields[22] * fields[23]
                names = block[original_code.HEADER_SIZE:names_end].hex() or "-"
                numbers = " ".join(str(fields[i]) for i in range(11, 24))
                infos.append(
                    f"{name} {start + 1} {count} {modifiers.options:08x} {fields[7]:08x} "
                    f"{fields[8]:08x} {fields[9]:08x} {fields[10]:08x} {numbers} {fields[24]:08x} "
                    f"{fields[3].hex()} {names}\n"
                )

    for file, results in (("original_listings.txt", listings), ("original_info.txt", infos)):
        (ROOT / "tests" / file).write_text("".join(results), encoding="ascii", newline="\n")
        print(f"{len(results)} lines written to tests/{file}")


if __name__ == "__main__":
    main()
