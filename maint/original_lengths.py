"""Writes tests/original_lengths.txt, the least max_pattern_compiled_length
with which the original compiles each pattern of tests/original_code.txt,
in the three widths of code units.

The limit is the size of the block of a compiled pattern before its code,
plus the length of the code that the first run of the code generator
counts. So the file checks the count of the first run, which no other file
shows. Each line has the compile options, the pattern in hex and the limit
for 8, 16 and 32 bits, with a hyphen where the pattern does not compile in
that width or is no valid UTF-8 for a wider one.

Usage: python -I maint/original_lengths.py <folder with libpcre2-8-0.dll,
libpcre2-16-0.dll and libpcre2-32-0.dll of the original>
"""
import ctypes
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import original_code  # noqa: E402

ROOT = pathlib.Path(__file__).resolve().parent.parent
CORPUS = ROOT / "tests" / "original_code.txt"
OUTPUT = ROOT / "tests" / "original_lengths.txt"

P, S, U, I = ctypes.c_void_p, ctypes.c_size_t, ctypes.c_uint32, ctypes.c_int
PCRE2_UTF = 0x00080000
# PCRE2_ERROR_PATTERN_COMPILED_SIZE_TOO_BIG
TOO_BIG = 201
HIGHEST = 1 << 24


class Library:
    """The compile functions of one width of the original."""

    def __init__(self, folder, width):
        lib = ctypes.CDLL(str(pathlib.Path(folder) / f"libpcre2-{width}-0.dll"))
        original_code.check_version(lib, width)
        self.width = width
        self.unit = {8: ctypes.c_uint8, 16: ctypes.c_uint16, 32: ctypes.c_uint32}[width]

        def function(name, result, arguments):
            fn = getattr(lib, f"{name}_{width}")
            fn.restype = result
            fn.argtypes = arguments
            return fn

        create = function("pcre2_compile_context_create", P, [P])
        self.set_limit = function("pcre2_set_max_pattern_compiled_length", I, [P, S])
        self.compile_ = function(
            "pcre2_compile", P, [P, S, U, ctypes.POINTER(I), ctypes.POINTER(S), P]
        )
        self.free = function("pcre2_code_free", None, [P])
        self.context = create(None)

    def units(self, pattern, options):
        """The code units of a pattern, or None for bad UTF-8."""
        if self.width == 8 or not options & PCRE2_UTF:
            return list(pattern)
        try:
            text = pattern.decode("utf-8")
        except UnicodeDecodeError:
            return None
        if self.width == 32:
            return [ord(c) for c in text]
        data = text.encode("utf-16-le", "surrogatepass")
        return [data[i] | data[i + 1] << 8 for i in range(0, len(data), 2)]

    def compiles(self, buffer, length, options, limit):
        """Whether the pattern compiles under the limit, and the error."""
        self.set_limit(self.context, limit)
        error, offset = I(0), S(0)
        code = self.compile_(
            buffer, length, options, ctypes.byref(error), ctypes.byref(offset), self.context
        )
        if code:
            self.free(code)
            return True, 0
        return False, error.value

    def least(self, pattern, options):
        """The least limit under which the pattern compiles, or "-"."""
        units = self.units(pattern, options)
        if units is None:
            return "-"
        buffer = (self.unit * max(len(units), 1))(*units)
        if not self.compiles(buffer, len(units), options, HIGHEST)[0]:
            return "-"
        low, high = 0, HIGHEST
        while low < high:
            middle = (low + high) // 2
            ok, error = self.compiles(buffer, len(units), options, middle)
            if ok:
                high = middle
            elif error == TOO_BIG:
                low = middle + 1
            else:
                raise SystemExit(f"error {error} under a limit for {pattern!r}")
        return str(low)


def main():
    if len(sys.argv) != 2:
        raise SystemExit(__doc__)
    libraries = [Library(sys.argv[1], width) for width in (8, 16, 32)]
    seen = set()
    lines = []
    for line in CORPUS.read_bytes().splitlines():
        fields = line.split(b" ")
        if len(fields) < 2:
            continue
        key = (fields[0], fields[1])
        if key in seen:
            continue
        seen.add(key)
        options = int(fields[0], 16)
        pattern = b"" if fields[1] == b"-" else bytes.fromhex(fields[1].decode())
        limits = [library.least(pattern, options) for library in libraries]
        lines.append(f"{fields[0].decode()} {fields[1].decode()} {' '.join(limits)}\n")
    OUTPUT.write_text("".join(lines), encoding="ascii", newline="\n")
    print(f"{len(lines)} patterns written to {OUTPUT}")


if __name__ == "__main__":
    main()
