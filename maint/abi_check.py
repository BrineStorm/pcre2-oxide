#!/usr/bin/env python3
"""Compares the C interface of the port with the libraries of the original.

The same calls go through ctypes to the library of the port and to the
libraries of the original, and the results must be the same. The patterns
are the ones of tests/original_code.txt, compiled in all three widths.

Usage: abi_check.py [port library] [directory of the original libraries]

The port library defaults to target/debug/pcre2.dll, built by
`cargo build -p pcre2-capi`. The original libraries default to oracle-dll,
with libpcre2-8-0.dll, libpcre2-16-0.dll and libpcre2-32-0.dll.
"""

import ctypes
import pathlib
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
CORPUS = ROOT / "tests" / "original_code.txt"

PCRE2_UTF = 0x00080000
INFO_FIRSTBITMAP = 7
INFO_JITSIZE = 10
INFO_NAMECOUNT = 17
INFO_NAMEENTRYSIZE = 18
INFO_NAMETABLE = 19
INFO_LAST = 26
POINTER_INFOS = {INFO_FIRSTBITMAP, INFO_NAMETABLE}
CONFIG_LAST = 16

UNIT_TYPES = {8: ctypes.c_uint8, 16: ctypes.c_uint16, 32: ctypes.c_uint32}

ENUMERATE_BLOCK_FIELDS = [
    ("version", ctypes.c_uint32),
    ("pattern_position", ctypes.c_size_t),
    ("next_item_length", ctypes.c_size_t),
    ("callout_number", ctypes.c_uint32),
    ("callout_string_offset", ctypes.c_size_t),
    ("callout_string_length", ctypes.c_size_t),
    ("callout_string", ctypes.c_void_p),
]


class EnumerateBlock(ctypes.Structure):
    _fields_ = ENUMERATE_BLOCK_FIELDS


ENUMERATE_FN = ctypes.CFUNCTYPE(ctypes.c_int, ctypes.POINTER(EnumerateBlock), ctypes.c_void_p)


class Library:
    """The functions of one width in one library."""

    def __init__(self, lib, width):
        self.width = width
        self.unit = UNIT_TYPES[width]

        def function(name, restype, *argtypes):
            f = getattr(lib, f"pcre2_{name}_{width}")
            f.restype = restype
            f.argtypes = argtypes
            return f

        vp, size, u32, i32 = ctypes.c_void_p, ctypes.c_size_t, ctypes.c_uint32, ctypes.c_int
        self.compile = function(
            "compile", vp, vp, size, u32, ctypes.POINTER(i32), ctypes.POINTER(size), vp
        )
        self.code_free = function("code_free", None, vp)
        self.code_copy = function("code_copy", vp, vp)
        self.pattern_info = function("pattern_info", i32, vp, u32, vp)
        self.callout_enumerate = function("callout_enumerate", i32, vp, ENUMERATE_FN, vp)
        self.config = function("config", i32, u32, vp)
        self.error_message = function("get_error_message", i32, i32, vp, size)

    def units(self, address, count):
        if not address:
            return None
        return list((self.unit * count).from_address(address))

    def info(self, code):
        """Every piece of information about a pattern, with the contents
        of the map and of the table of names in place of their addresses."""
        result = []
        for what in range(INFO_LAST + 1):
            size = self.pattern_info(None, what, None)
            if what in POINTER_INFOS:
                field = ctypes.c_void_p()
            elif size == 8:
                field = ctypes.c_size_t()
            else:
                field = ctypes.c_uint32()
            rc = self.pattern_info(code, what, ctypes.byref(field))
            value = field.value
            if what == INFO_FIRSTBITMAP:
                value = value and bytes((ctypes.c_uint8 * 32).from_address(value))
            elif what == INFO_NAMETABLE:
                count, entry = ctypes.c_uint32(), ctypes.c_uint32()
                self.pattern_info(code, INFO_NAMECOUNT, ctypes.byref(count))
                self.pattern_info(code, INFO_NAMEENTRYSIZE, ctypes.byref(entry))
                value = self.units(value, count.value * entry.value) if count.value else None
            result.append((what, size, rc, value))
        return result

    def callouts(self, code):
        found = []

        def callback(block, _data):
            b = block.contents
            string = self.units(b.callout_string, b.callout_string_length + 1)
            found.append(
                (b.version, b.pattern_position, b.next_item_length, b.callout_number,
                 b.callout_string_offset, b.callout_string_length, string)
            )
            return 0

        rc = self.callout_enumerate(code, ENUMERATE_FN(callback), None)
        return rc, found

    def run(self, options, pattern):
        """Compiles a pattern and gives everything that can be compared."""
        buffer = (self.unit * (len(pattern) + 1))(*pattern)
        error, offset = ctypes.c_int(), ctypes.c_size_t()
        code = self.compile(buffer, len(pattern), options, ctypes.byref(error), ctypes.byref(offset), None)
        if not code:
            return ("error", error.value, offset.value)
        copy = self.code_copy(code)
        self.code_free(code)
        try:
            return ("code", error.value, self.info(copy), self.callouts(copy))
        finally:
            self.code_free(copy)

    def general(self):
        """The build settings and the error messages."""
        result = []
        for what in range(CONFIG_LAST + 2):
            buffer = (ctypes.c_uint32 * 64)()
            result.append((what, self.config(what, None), self.config(what, buffer), list(buffer)))
        for number in list(range(-70, 1)) + list(range(100, 202)):
            buffer = (self.unit * 256)()
            result.append((number, self.error_message(number, buffer, 256), list(buffer)))
            small = (self.unit * 8)()
            result.append((number, self.error_message(number, small, 8), list(small)))
        return result


def encode(pattern, options, width):
    """The code units of a pattern from the corpus, which has bytes."""
    if width == 8:
        return list(pattern)
    if options & PCRE2_UTF:
        try:
            text = pattern.decode("utf-8")
        except UnicodeDecodeError:
            return None
        if width == 16:
            data = text.encode("utf-16-le", "surrogatepass")
            return [int.from_bytes(data[i:i + 2], "little") for i in range(0, len(data), 2)]
        return [ord(c) for c in text]
    return list(pattern)


def corpus():
    seen = set()
    for line in CORPUS.read_text().splitlines():
        options, pattern = line.split(" ", 2)[:2]
        key = (int(options, 16), b"" if pattern == "-" else bytes.fromhex(pattern))
        if key not in seen:
            seen.add(key)
            yield key


def compare(label, port, original, failures):
    if port != original:
        failures.append(label)
        if len(failures) <= 10:
            print(f"DIFF {label}\n  port:     {port}\n  original: {original}")


def main():
    port_path = pathlib.Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT / "target" / "debug" / "pcre2.dll"
    original_dir = pathlib.Path(sys.argv[2]) if len(sys.argv) > 2 else ROOT / "oracle-dll"
    port_lib = ctypes.CDLL(str(port_path))
    failures = []
    total = 0
    for width in (8, 16, 32):
        original_lib = ctypes.CDLL(str(original_dir / f"libpcre2-{width}-0.dll"))
        port, original = Library(port_lib, width), Library(original_lib, width)
        general_port, general_original = port.general(), original.general()
        # The original is built with JIT, which the port lacks.
        for p, o in zip(general_port, general_original):
            if p[0] in (1, 2) and len(p) == 4:
                continue
            compare(f"{width}-bit general {p[0]}", p, o, failures)
        for options, pattern in corpus():
            units = encode(pattern, options, width)
            if units is None:
                continue
            total += 1
            compare(f"{width}-bit {options:08x} {pattern!r}", port.run(options, units),
                    original.run(options, units), failures)
    print(f"{total} patterns, {len(failures)} differences")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
