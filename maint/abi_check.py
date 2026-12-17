#!/usr/bin/env python3
"""Compares the C interface of the port with the libraries of the original.

The same calls go through ctypes to the library of the port and to the
libraries of the original, and the results must be the same. The patterns
of tests/original_code.txt are compiled and serialized, the patterns and
subjects of tests/original_match.txt matched and the cases of
tests/original_substitute.txt substituted, in all three widths, with
random conversions of globs and POSIX patterns and random cases of the
POSIX functions from fuzz.py. After each match and substitution the
fields of the match data are compared as well. The character tables of
pcre2_maketables() are compared in a few locales of the C library.

Usage: abi_check.py [port library] [directory of the original libraries]

The port library defaults to target/debug/pcre2.dll, or libpcre2.so on Linux,
built by `cargo build -p pcre2-oxide-sys-cdylib`. It can also be a directory
with a library for each width, as maint/shared_libraries.sh makes them. The
original libraries default to oracle-dll, with libpcre2-8-0.dll and the others
for Windows, or libpcre2-8.so.0 and the others for Linux.
"""

import ctypes
import pathlib
import random
import sys

sys.dont_write_bytecode = True
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from fuzz import POSIX_PAIRS, REG_STARTEND, RegexT, RegMatch, random_conversion, random_posix  # noqa: E402

ROOT = pathlib.Path(__file__).resolve().parent.parent
WINDOWS = sys.platform == "win32"
PORT_NAME = "pcre2.dll" if WINDOWS else "libpcre2.so"
WIDTH_NAME = "libpcre2-{}-0.dll" if WINDOWS else "libpcre2-{}.so.0"
POSIX_NAME = "libpcre2-posix-3.dll" if WINDOWS else "libpcre2-posix.so.3"
CORPUS = ROOT / "tests" / "original_code.txt"
MATCH_CORPUS = ROOT / "tests" / "original_match.txt"
SUBSTITUTE_CORPUS = ROOT / "tests" / "original_substitute.txt"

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


class CalloutBlock(ctypes.Structure):
    _fields_ = [
        ("version", ctypes.c_uint32),
        ("callout_number", ctypes.c_uint32),
        ("capture_top", ctypes.c_uint32),
        ("capture_last", ctypes.c_uint32),
        ("offset_vector", ctypes.POINTER(ctypes.c_size_t)),
        ("mark", ctypes.c_void_p),
        ("subject", ctypes.c_void_p),
        ("subject_length", ctypes.c_size_t),
        ("start_match", ctypes.c_size_t),
        ("current_position", ctypes.c_size_t),
        ("pattern_position", ctypes.c_size_t),
        ("next_item_length", ctypes.c_size_t),
        ("callout_string_offset", ctypes.c_size_t),
        ("callout_string_length", ctypes.c_size_t),
        ("callout_string", ctypes.c_void_p),
        ("callout_flags", ctypes.c_uint32),
    ]


CALLOUT_FN = ctypes.CFUNCTYPE(ctypes.c_int, ctypes.POINTER(CalloutBlock), ctypes.c_void_p)


class SubstituteBlock(ctypes.Structure):
    _fields_ = [
        ("version", ctypes.c_uint32),
        ("input", ctypes.c_void_p),
        ("output", ctypes.c_void_p),
        ("output_offsets", ctypes.c_size_t * 2),
        ("ovector", ctypes.POINTER(ctypes.c_size_t)),
        ("oveccount", ctypes.c_uint32),
        ("subscount", ctypes.c_uint32),
    ]


SUBSTITUTE_FN = ctypes.CFUNCTYPE(ctypes.c_int, ctypes.POINTER(SubstituteBlock), ctypes.c_void_p)
CONVERSIONS = 3000
MATCH_LIMIT = 200_000
UNSET = (1 << 64) - 1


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
        self.match_context_create = function("match_context_create", vp, vp)
        self.match_context_free = function("match_context_free", None, vp)
        self.set_match_limit = function("set_match_limit", i32, vp, u32)
        self.set_callout = function("set_callout", i32, vp, CALLOUT_FN, vp)
        self.match_data_create = function("match_data_create", vp, u32, vp)
        self.match_data_create_from_pattern = function("match_data_create_from_pattern", vp, vp, vp)
        self.match_data_free = function("match_data_free", None, vp)
        self.match = function("match", i32, vp, vp, size, size, u32, vp, vp)
        self.dfa_match = function("dfa_match", i32, vp, vp, size, size, u32, vp, vp, vp, size)
        self.get_mark = function("get_mark", vp, vp)
        self.get_ovector_count = function("get_ovector_count", u32, vp)
        self.get_ovector_pointer = function("get_ovector_pointer", ctypes.POINTER(size), vp)
        self.get_startchar = function("get_startchar", size, vp)
        self.get_match_data_size = function("get_match_data_size", size, vp)
        self.next_match = function("next_match", i32, vp, ctypes.POINTER(size), ctypes.POINTER(u32))
        self.substring_list_get = function(
            "substring_list_get", i32, vp, ctypes.POINTER(vp), ctypes.POINTER(ctypes.POINTER(size))
        )
        self.substring_list_free = function("substring_list_free", None, vp)
        self.substring_get_bynumber = function(
            "substring_get_bynumber", i32, vp, u32, ctypes.POINTER(vp), ctypes.POINTER(size)
        )
        self.substring_free = function("substring_free", None, vp)
        self.substring_copy_byname = function("substring_copy_byname", i32, vp, vp, vp, ctypes.POINTER(size))
        self.substring_length_byname = function("substring_length_byname", i32, vp, vp, ctypes.POINTER(size))
        self.substring_number_from_name = function("substring_number_from_name", i32, vp, vp)
        self.substring_nametable_scan = function(
            "substring_nametable_scan", i32, vp, vp, ctypes.POINTER(vp), ctypes.POINTER(vp)
        )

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

    def string(self, address, limit=100_000):
        """A string of code units that ends with a zero."""
        if not address:
            return None
        units = []
        array = (self.unit * limit).from_address(address)
        for unit in array:
            if unit == 0:
                break
            units.append(unit)
        return units

    def zero_terminated(self, units):
        return (self.unit * (len(units) + 1))(*units)

    def names(self, code):
        count, entry, table = ctypes.c_uint32(), ctypes.c_uint32(), ctypes.c_void_p()
        self.pattern_info(code, INFO_NAMECOUNT, ctypes.byref(count))
        self.pattern_info(code, INFO_NAMEENTRYSIZE, ctypes.byref(entry))
        self.pattern_info(code, INFO_NAMETABLE, ctypes.byref(table))
        skip = 2 if self.width == 8 else 1
        size = ctypes.sizeof(self.unit)
        return [self.string(table.value + (i * entry.value + skip) * size) for i in range(count.value)]

    def start_matching(self):
        self.calls = []

        def callout(block, _data):
            b = block.contents
            self.calls.append((
                b.version, b.callout_number, b.capture_top, b.capture_last,
                # The DFA matcher passes the offsets of the match data,
                # which the original leaves as the memory had them.
                None if self.in_dfa else [b.offset_vector[i] for i in range(2 * b.capture_top)],
                self.string(b.mark), b.subject_length, b.start_match, b.current_position,
                b.pattern_position, b.next_item_length, b.callout_string_offset,
                b.callout_string_length, self.string(b.callout_string), b.callout_flags,
                b.subject == self.subject_address,
            ))
            return 0

        self.callout = CALLOUT_FN(callout)
        self.mcontext = self.match_context_create(None)
        self.set_match_limit(self.mcontext, MATCH_LIMIT)
        self.set_callout(self.mcontext, self.callout, None)

    def match_data(self, create, *arguments):
        """A block of match data whose fields have the same values in both
        libraries. The original leaves most of them as the memory had them
        until a match writes them."""
        md = create(*arguments)
        # The pattern, the subject and the mark, then the fields from the
        # length of the subject to the interpreter, the options and the
        # return code. The flags and the count of pairs stay.
        ctypes.memset(md + 24, 0, 24)
        ctypes.memset(md + 64, 0x5a, 41)
        ctypes.memset(md + 108, 0x5a, 8)
        return md

    def block(self, md):
        """The fields of pcre2_match_data after a call. A pointer counts by
        what it points to, and the memory functions and the padding after
        the return code are left out."""
        code, subject, mark, frames = (ctypes.c_size_t * 7).from_address(md)[3:]
        where = "none" if not subject else "subject" if subject == self.subject_address else "copy"
        return bool(code), where, bool(mark), bool(frames), ctypes.string_at(md + 56, 60)

    def matched(self, md, rc):
        """The offsets, the mark and the start of a match."""
        count = self.get_ovector_count(md)
        pairs = rc if rc > 0 else count if rc == 0 else 1 if rc == -2 else 0
        vector = self.get_ovector_pointer(md)
        offsets = [vector[i] for i in range(2 * pairs)]
        start = self.get_startchar(md) if rc >= 0 or rc == -2 else None
        # The original sets the mark only for a match or a failure to match.
        mark = None
        if rc >= -2:
            address = self.get_mark(md)
            # The mark is a name in the code with its length before it.
            mark = address and (self.units(address - ctypes.sizeof(self.unit), 1), self.string(address))
        return rc, offsets, mark, start

    def strings(self, md, rc_match, captures, names):
        """Everything that the functions for captured strings give."""
        result = []
        listptr, lengths = ctypes.c_void_p(), ctypes.POINTER(ctypes.c_size_t)()
        rc = self.substring_list_get(md, ctypes.byref(listptr), ctypes.byref(lengths))
        if rc == 0:
            pointers = (ctypes.c_void_p * 70000).from_address(listptr.value)
            items = []
            for i, pointer in enumerate(pointers):
                if not pointer:
                    break
                items.append((self.units(pointer, lengths[i]), lengths[i]))
            self.substring_list_free(listptr)
            result.append(items)
        result.append(rc)
        for number in range(captures + 2):
            string, size = ctypes.c_void_p(), ctypes.c_size_t()
            rc = self.substring_get_bynumber(md, number, ctypes.byref(string), ctypes.byref(size))
            result.append((rc, self.units(string.value, size.value) if rc == 0 else None))
            if rc == 0:
                self.substring_free(string)
        # After a failure to match, the functions by name read the offsets,
        # which the original leaves as the memory had them.
        for name in names if rc_match >= 0 else []:
            name = self.zero_terminated(name)
            size = ctypes.c_size_t()
            rc = self.substring_length_byname(md, name, ctypes.byref(size))
            result.append((rc, size.value if rc == 0 else None))
            buffer, room = (self.unit * 64)(), ctypes.c_size_t(64)
            rc = self.substring_copy_byname(md, name, buffer, ctypes.byref(room))
            result.append((rc, list(buffer[:room.value]) if rc == 0 else None))
        return result

    def run_subjects(self, options, pattern, subjects):
        """Compiles a pattern and matches it against subjects with both
        matchers, the callouts and the functions that read a match."""
        buffer = self.zero_terminated(pattern)
        error, offset = ctypes.c_int(), ctypes.c_size_t()
        code = self.compile(buffer, len(pattern), options, ctypes.byref(error), ctypes.byref(offset), None)
        if not code:
            return [("error", error.value)]
        captures = ctypes.c_uint32()
        self.pattern_info(code, 4, ctypes.byref(captures))
        names = self.names(code)
        results = [[
            (self.substring_number_from_name(code, self.zero_terminated(name)),
             self.substring_nametable_scan(code, self.zero_terminated(name), None, None))
            for name in names
        ]]
        workspace = (ctypes.c_int * 1000)()
        for mopts, start, subject in subjects:
            self.calls.clear()
            self.in_dfa = False
            text = self.zero_terminated(subject)
            self.subject_address = ctypes.addressof(text)
            md = self.match_data(self.match_data_create_from_pattern, code, None)
            rc = self.match(code, text, len(subject), start, mopts, md, self.mcontext)
            result = [self.matched(md, rc), self.block(md), self.get_match_data_size(md),
                      self.strings(md, rc, captures.value, names)]
            # Global matching as the next match function steers it.
            next_start, next_options = ctypes.c_size_t(), ctypes.c_uint32()
            for _ in range(8):
                if not self.next_match(md, ctypes.byref(next_start), ctypes.byref(next_options)):
                    break
                rc = self.match(code, text, len(subject), next_start.value, next_options.value | mopts,
                                md, self.mcontext)
                result.append((next_start.value, next_options.value, self.matched(md, rc),
                               self.block(md)))
            self.match_data_free(md)
            md = self.match_data(self.match_data_create, 12, None)
            self.in_dfa = True
            rc = self.dfa_match(code, text, len(subject), start, mopts, md, self.mcontext, workspace, 1000)
            result.append(("dfa", self.matched(md, rc), self.block(md)))
            self.match_data_free(md)
            result.append(list(self.calls))
            results.append(result)
        self.code_free(code)
        return results

    def bind_more(self, lib):
        """The functions for substitution, serialization and conversion."""
        w = self.width

        def function(name, restype, *argtypes):
            f = getattr(lib, f"pcre2_{name}_{w}")
            f.restype = restype
            f.argtypes = argtypes
            return f

        vp, size, u32, i32 = ctypes.c_void_p, ctypes.c_size_t, ctypes.c_uint32, ctypes.c_int
        self.substitute = function(
            "substitute", i32, vp, vp, size, size, u32, vp, vp, vp, size, vp, ctypes.POINTER(size)
        )
        self.set_substitute_callout = function("set_substitute_callout", i32, vp, SUBSTITUTE_FN, vp)
        self.serialize_encode = function(
            "serialize_encode", i32, ctypes.POINTER(vp), i32, ctypes.POINTER(vp), ctypes.POINTER(size), vp
        )
        self.serialize_decode = function("serialize_decode", i32, ctypes.POINTER(vp), i32, vp, vp)
        self.serialize_get_number_of_codes = function("serialize_get_number_of_codes", i32, vp)
        self.serialize_free = function("serialize_free", None, vp)
        self.pattern_convert = function(
            "pattern_convert", i32, vp, size, u32, ctypes.POINTER(vp), ctypes.POINTER(size), vp
        )
        self.converted_pattern_free = function("converted_pattern_free", None, vp)
        self.convert_context_create = function("convert_context_create", vp, vp)
        self.set_glob_separator = function("set_glob_separator", i32, vp, u32)
        self.set_glob_escape = function("set_glob_escape", i32, vp, u32)

    def run_substitutions(self, options, pattern, cases):
        """Substitutions with a substitute callout that records its blocks
        and refuses the second substitution."""
        buffer = self.zero_terminated(pattern)
        error, offset = ctypes.c_int(), ctypes.c_size_t()
        code = self.compile(buffer, len(pattern), options, ctypes.byref(error), ctypes.byref(offset), None)
        if not code:
            return [("error", error.value)]
        blocks = []

        def callout(block, _data):
            b = block.contents
            blocks.append((b.version, self.units(b.input, 1), b.output_offsets[0], b.output_offsets[1],
                           [b.ovector[i] for i in range(2 * b.oveccount)], b.oveccount, b.subscount,
                           self.units(b.output, b.output_offsets[1])))
            return 1 if b.subscount == 2 else 0

        function = SUBSTITUTE_FN(callout)
        mcontext = self.match_context_create(None)
        results = []
        for subject, replacement, sopts, room in cases:
            for context in (None, mcontext):
                self.set_substitute_callout(mcontext, function, None)
                blocks.clear()
                text = self.zero_terminated(subject)
                self.subject_address = ctypes.addressof(text)
                rep = self.zero_terminated(replacement)
                out = (self.unit * (room + 1))()
                length = ctypes.c_size_t(room)
                md = self.match_data(self.match_data_create_from_pattern, code, None)
                rc = self.substitute(code, text, len(subject), 0, sopts, md, context, rep,
                                     len(replacement), out, ctypes.byref(length))
                result = list(out[:length.value]) if rc >= 0 else None
                results.append((rc, length.value, result, list(blocks), self.block(md)))
                self.match_data_free(md)
        self.match_context_free(mcontext)
        self.code_free(code)
        return results

    def round_trip(self, options, pattern):
        """The serialized form of a pattern and what decoding it gives."""
        buffer = self.zero_terminated(pattern)
        error, offset = ctypes.c_int(), ctypes.c_size_t()
        code = self.compile(buffer, len(pattern), options, ctypes.byref(error), ctypes.byref(offset), None)
        if not code:
            return None
        codes = (ctypes.c_void_p * 2)(code, code)
        data, length = ctypes.c_void_p(), ctypes.c_size_t()
        rc = self.serialize_encode(codes, 2, ctypes.byref(data), ctypes.byref(length), None)
        self.code_free(code)
        if rc < 0:
            return rc
        raw = ctypes.string_at(data.value, length.value)
        count = self.serialize_get_number_of_codes(data)
        decoded = (ctypes.c_void_p * 2)()
        rc2 = self.serialize_decode(decoded, 1, data, None)
        info = self.info(decoded[0]) if rc2 == 1 else None
        if rc2 == 1:
            self.code_free(decoded[0])
        self.serialize_free(data)
        return rc, raw, count, rc2, info, self.decode_errors()

    def decode_errors(self):
        """The errors of decoding damaged data."""
        result = []
        for data in (b"\0" * 16, b"\x50\x32\x52\x45" + b"\0" * 12):
            decoded = (ctypes.c_void_p * 1)()
            result.append(self.serialize_decode(decoded, 1, data, None))
            result.append(self.serialize_get_number_of_codes(data))
        return result

    def run_conversion(self, options, pattern, separator, escape):
        """A conversion in its three forms, the length alone, new memory and
        a buffer of the caller with and without enough room."""
        context = self.convert_context_create(None)
        settings = (self.set_glob_separator(context, separator), self.set_glob_escape(context, escape))
        text = self.zero_terminated(pattern)
        result = [settings]
        length = ctypes.c_size_t()
        result.append((self.pattern_convert(text, len(pattern), options, None, ctypes.byref(length), context),
                       length.value))
        pointer = ctypes.c_void_p()
        rc = self.pattern_convert(text, len(pattern), options, ctypes.byref(pointer), ctypes.byref(length), context)
        result.append((rc, length.value, self.string(pointer.value) if rc == 0 else None))
        if rc == 0:
            self.converted_pattern_free(pointer)
        for room in (4, 200):
            out = (self.unit * room)()
            pointer = ctypes.c_void_p(ctypes.addressof(out))
            length = ctypes.c_size_t(room)
            rc = self.pattern_convert(text, len(pattern), options, ctypes.byref(pointer), ctypes.byref(length),
                                      context)
            result.append((rc, length.value, list(out[:length.value + 1]) if rc == 0 else None))
        return result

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


def posix_run(lib, cflags, pattern, eflags, subject, so, eo):
    """A POSIX compilation and match with the message of an error."""
    preg = RegexT()
    rc = lib.pcre2_regcomp(ctypes.byref(preg), pattern, cflags)
    message = ctypes.create_string_buffer(40)
    size = lib.pcre2_regerror(rc, ctypes.byref(preg), message, 40)
    if rc != 0:
        return ("compile", rc, preg.erroffset, size, message.value)
    nsub = preg.nsub
    pmatch = (RegMatch * POSIX_PAIRS)(*[RegMatch(-2, -2)] * POSIX_PAIRS)
    if eflags & REG_STARTEND:
        pmatch[0] = RegMatch(so, eo)
    rc = lib.pcre2_regexec(ctypes.byref(preg), subject, POSIX_PAIRS, pmatch, eflags)
    # The message of a failed match has no offset after a successful
    # compilation.
    size = lib.pcre2_regerror(rc, ctypes.byref(preg), message, 40)
    lib.pcre2_regfree(ctypes.byref(preg))
    return ("match", nsub, rc, [(m.rm_so, m.rm_eo) for m in pmatch] if rc == 0 else None,
            size, message.value)


def posix_library(path):
    lib = ctypes.CDLL(str(path))
    lib.pcre2_regcomp.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_int]
    lib.pcre2_regexec.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_size_t, ctypes.c_void_p,
                                  ctypes.c_int]
    lib.pcre2_regerror.argtypes = [ctypes.c_int, ctypes.c_void_p, ctypes.c_char_p, ctypes.c_size_t]
    lib.pcre2_regerror.restype = ctypes.c_size_t
    lib.pcre2_regfree.argtypes = [ctypes.c_void_p]
    lib.pcre2_regfree.restype = None
    return lib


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


def match_corpus():
    """The patterns of tests/original_match.txt, each with its subjects as
    match options, start offset and subject."""
    patterns = {}
    current = None
    for line in MATCH_CORPUS.read_text().splitlines():
        fields = line.split(" ")
        if fields[0] == "P":
            current = patterns.setdefault((int(fields[1], 16), unhex(fields[2])), set())
        elif fields[0] == "S":
            current.add((int(fields[1], 16), int(fields[2]), unhex(fields[3])))
    return [(key, sorted(subjects)) for key, subjects in patterns.items()]


def substitute_corpus():
    """The patterns of tests/original_substitute.txt, each with its cases
    as subject, replacement, options and room of the buffer."""
    replacements, patterns = [], []
    subject = None
    for line in SUBSTITUTE_CORPUS.read_text().splitlines():
        fields = line.split(" ")
        if fields[0] == "T":
            replacements.append(unhex(fields[1]))
        elif fields[0] == "P":
            patterns.append(((int(fields[1], 16), unhex(fields[2])), []))
        elif fields[0] == "S":
            subject = unhex(fields[1])
        elif fields[0] == "R":
            patterns[-1][1].append((subject, replacements[int(fields[1])], int(fields[2], 16), int(fields[3])))
    return patterns


def unhex(text):
    return b"" if text == "-" else bytes.fromhex(text)


def first_difference(port, original, path=()):
    """The place of the first difference in two nested results."""
    if isinstance(port, (list, tuple)) and isinstance(original, (list, tuple)):
        for i, (p, o) in enumerate(zip(port, original)):
            if p != o:
                return first_difference(p, o, path + (i,))
        if len(port) != len(original):
            return path + ("length",), len(port), len(original)
    return path, port, original


TABLES_LENGTH = 1088
if WINDOWS:
    LC_CTYPE = 2
    LOCALES = ["C", "French_France.1252", "Russian_Russia.1251", "Greek_Greece.1253",
               "Polish_Poland.1250", "Japanese_Japan.932"]
else:
    LC_CTYPE = 0
    LOCALES = ["C", "fr_FR.iso88591", "ru_RU.koi8r", "el_GR.iso88597", "pl_PL.iso88592"]


def locale_tables(lib):
    make, free = lib.pcre2_maketables_8, lib.pcre2_maketables_free_8
    make.restype, make.argtypes = ctypes.c_void_p, [ctypes.c_void_p]
    free.argtypes = [ctypes.c_void_p, ctypes.c_void_p]
    tables = make(None)
    data = ctypes.string_at(tables, TABLES_LENGTH)
    free(None, tables)
    return data


def compare_locales(port_lib, original_lib, failures):
    libc = ctypes.CDLL("ucrtbase" if WINDOWS else None)
    libc.setlocale.restype, libc.setlocale.argtypes = ctypes.c_char_p, [ctypes.c_int, ctypes.c_char_p]
    for name in LOCALES:
        if libc.setlocale(LC_CTYPE, name.encode()) is None:
            print(f"locale {name} is missing")
            continue
        compare(f"maketables {name}", list(locale_tables(port_lib)), list(locale_tables(original_lib)),
                failures)
    libc.setlocale(LC_CTYPE, b"C")


def compare(label, port, original, failures):
    if port != original:
        failures.append(label)
        if len(failures) <= 10:
            path, p, o = first_difference(port, original)
            print(f"DIFF {label} at {path}\n  port:     {p}\n  original: {o}")


def main():
    port_path = pathlib.Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT / "target" / "debug" / PORT_NAME
    original_dir = pathlib.Path(sys.argv[2]) if len(sys.argv) > 2 else ROOT / "oracle-dll"
    # The libraries of the original come first. Its POSIX library then binds to
    # its own 8-bit library and not to one of the port with the same name.
    originals = {width: ctypes.CDLL(str(original_dir / WIDTH_NAME.format(width))) for width in (8, 16, 32)}
    original_posix = posix_library(original_dir / POSIX_NAME)
    if port_path.is_dir():
        ports = {width: ctypes.CDLL(str(port_path / WIDTH_NAME.format(width))) for width in (8, 16, 32)}
        port_posix = posix_library(port_path / POSIX_NAME)
    else:
        ports = dict.fromkeys((8, 16, 32), ctypes.CDLL(str(port_path)))
        port_posix = posix_library(port_path)
    failures = []
    total = matches = substitutions = 0
    for width in (8, 16, 32):
        port_lib, original_lib = ports[width], originals[width]
        port, original = Library(port_lib, width), Library(original_lib, width)
        general_port, general_original = port.general(), original.general()
        # PCRE2_CONFIG_JIT and PCRE2_CONFIG_JITTARGET. The port has no JIT, and
        # the original has it in the package for Windows.
        jit = general_original[1][3][0] == 1
        for p, o in zip(general_port, general_original):
            if jit and p[0] in (1, 2) and len(p) == 4:
                continue
            compare(f"{width}-bit general {p[0]}", p, o, failures)
        for options, pattern in corpus():
            units = encode(pattern, options, width)
            if units is None:
                continue
            total += 1
            compare(f"{width}-bit {options:08x} {pattern!r}", port.run(options, units),
                    original.run(options, units), failures)
        port.start_matching()
        original.start_matching()
        for (options, pattern), subjects in match_corpus():
            units = encode(pattern, options, width)
            if units is None:
                continue
            encoded = []
            for mopts, start, subject in subjects:
                subject = encode(subject, options, width)
                if subject is not None:
                    encoded.append((mopts, start, subject))
            matches += len(encoded)
            compare(f"{width}-bit match {options:08x} {pattern!r}",
                    port.run_subjects(options, units, encoded),
                    original.run_subjects(options, units, encoded), failures)
        port.bind_more(port_lib)
        original.bind_more(original_lib)
        for (options, pattern), cases in substitute_corpus():
            units = encode(pattern, options, width)
            encoded = []
            for subject, replacement, sopts, room in cases:
                subject, replacement = encode(subject, options, width), encode(replacement, options, width)
                if None not in (subject, replacement):
                    encoded.append((subject, replacement, sopts, room))
            substitutions += len(encoded)
            compare(f"{width}-bit substitute {options:08x} {pattern!r}",
                    port.run_substitutions(options, units, encoded),
                    original.run_substitutions(options, units, encoded), failures)
        for options, pattern in corpus():
            units = encode(pattern, options, width)
            if units is not None:
                compare(f"{width}-bit serialize {options:08x} {pattern!r}", port.round_trip(options, units),
                        original.round_trip(options, units), failures)
        rng = random.Random(width)
        for _ in range(CONVERSIONS):
            _, options, pattern, separator, escape = random_conversion(rng)
            units = encode(pattern, PCRE2_UTF, width) if width > 8 else list(pattern)
            if units is None:
                units = list(pattern)
            compare(f"{width}-bit convert {options:08x} {pattern!r}",
                    port.run_conversion(options, units, separator, escape),
                    original.run_conversion(options, units, separator, escape), failures)
    compare_locales(ports[8], originals[8], failures)
    rng = random.Random(0)
    for _ in range(CONVERSIONS):
        case = random_posix(rng)[1:]
        compare(f"posix {case}", posix_run(port_posix, *case), posix_run(original_posix, *case), failures)
    print(f"{total} patterns, {matches} subjects, {substitutions} substitutions, "
          f"{len(failures)} differences")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
