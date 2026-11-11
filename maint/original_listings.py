#!/usr/bin/env python3
"""Records the compiled patterns whose listings the test files of the
original show.

The expected output of the original has the listing of the code of every
pattern with the modifier B, bincode or fullbincode. This script compiles
those patterns with a shared library of the original and reads the compiled
pattern from the memory of the library. A test of the driver prints the
listing of each compiled pattern and compares it with the lines of the
expected output.

Usage: original_listings.py <libpcre2-8 shared library> [output file]

The library must be the version of the original that the port follows,
built for 64 bits with a link size of 2.

A line of the output has, in this order: the name of the file with the
expected output, the number of the first line of the listing after its
opening frame, the count of lines up to the closing frame, 1 for a listing
with lengths, 1 for a pattern in UTF mode, the size of an entry of the name
table, the data between the header and the code in hex or a hyphen, and the
code in hex. The data before the code is the name table and after it the
lists of characters of the classes.

A pattern is left out when it has a modifier that this script does not
know, or when defaults for patterns are in force at its place.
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
IGNORED = set(original_code.IGNORED) | {"memory"}


def modifiers_of(text, listing):
    """The options, the extra options and the kind of listing for a modifier
    string. `listing` is the kind that the defaults for patterns ask for.
    None for a string that this script does not handle, or that asks for no
    listing."""
    options = 0
    extra = 0
    for field in text.split(","):
        field = field.strip()
        if not field:
            continue
        if field in ("bincode", "fullbincode"):
            listing = max(listing or 0, int(field == "fullbincode"))
        elif field in OPTIONS:
            options |= OPTIONS[field]
        elif field in EXTRA_OPTIONS:
            extra |= EXTRA_OPTIONS[field]
        elif all(letter in LETTERS or letter in IGNORED_LETTERS for letter in field):
            if "xx" in field:
                options |= OPTIONS["extended_more"]
            for letter in field:
                if letter in LETTERS:
                    options |= OPTIONS[LETTERS[letter]]
                elif letter == "B":
                    listing = max(listing or 0, 0)
        elif field in IGNORED:
            continue
        else:
            return None
    if listing is None:
        return None
    return options, extra, listing


def listings_of(lines):
    """The patterns of an expected output that a listing follows. Gives the
    pattern, its modifiers, the index of the first line of the listing and
    the count of its lines."""
    index = 0
    # The kind of listing that the defaults for patterns ask for. Defaults
    # that this script does not know hide the patterns after them.
    listing = None
    unknown = False
    while index < len(lines):
        line = lines[index]
        index += 1
        if line.startswith(b"#pattern"):
            unknown = False
            for field in line[len(b"#pattern"):].decode("ascii").split(","):
                field = field.strip()
                if field in ("bincode", "fullbincode"):
                    listing = int(field == "fullbincode")
                elif field in ("-bincode", "-fullbincode"):
                    listing = None
                elif field and field.lstrip("-") not in IGNORED:
                    unknown = True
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
        # The size of the code can stand before the listing.
        while index < len(lines) and lines[index].startswith(b"Memory allocation"):
            index += 1
        if end < 0 or index >= len(lines) or lines[index] != FRAME:
            continue
        start = index + 1
        try:
            count = lines.index(FRAME, start) - start + 1
        except ValueError:
            continue
        pattern, modifiers = text[:end], text[end + 1:]
        if not unknown and not modifiers.startswith(b"\\"):
            yield pattern, modifiers, listing, start, count


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    library = ctypes.CDLL(sys.argv[1])
    output = pathlib.Path(sys.argv[2]) if len(sys.argv) > 2 else ROOT / "tests" / "original_listings.txt"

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

    results = []
    skipped = 0
    for name in OUTPUTS:
        lines = (TESTDATA / name).read_bytes().split(b"\n")
        for pattern, modifiers, listing, start, count in listings_of(lines):
            try:
                decoded = modifiers_of(modifiers.decode("ascii"), listing)
            except UnicodeDecodeError:
                decoded = None
            if decoded is None:
                skipped += 1
                continue
            options, extra, full = decoded

            context = library.pcre2_compile_context_create_8(None)
            library.pcre2_set_compile_extra_options_8(context, extra)
            errorcode = ctypes.c_int(0)
            erroroffset = ctypes.c_size_t(0)
            code = library.pcre2_compile_8(
                pattern, len(pattern), options,
                ctypes.byref(errorcode), ctypes.byref(erroroffset), context,
            )
            library.pcre2_compile_context_free_8(context)
            if not code:
                skipped += 1
                continue
            fields = original_code.HEADER.unpack(ctypes.string_at(code, original_code.HEADER.size))
            blocksize, code_start, magic = fields[4], fields[5], fields[6]
            if magic != original_code.MAGIC_NUMBER:
                sys.exit("the layout of a compiled pattern is not the expected one")
            block = ctypes.string_at(code, blocksize)
            library.pcre2_code_free_8(code)
            before = block[original_code.HEADER_SIZE:code_start].hex() or "-"
            utf = int(fields[8] & PCRE2_UTF != 0)
            results.append(
                f"{name} {start + 1} {count} {full} {utf} {fields[22]} {before} "
                f"{block[code_start:].hex()}\n"
            )

    output.write_text("".join(results), encoding="ascii", newline="\n")
    print(f"{len(results)} listings written to {output}, {skipped} patterns left out")


if __name__ == "__main__":
    main()
