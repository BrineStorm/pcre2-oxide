#!/usr/bin/env python3
"""Records the requests that the original sends to the memory functions of
the caller, call by call.

Usage:
  original_memory.py [oracle directory] [output file]
  original_memory.py --check <port library> [corpus file] [--failures] [--kinds a,b]

The first form runs the libraries libpcre2-8-0.dll, libpcre2-16-0.dll and
libpcre2-32-0.dll of the oracle directory (oracle-dll by default) and writes
tests/original_memory.txt. The second runs the library of the port, which
has the three widths, and compares it with the corpus kind by kind. A
request that fails ends the process of the port while it has its global
allocator, so the cases that make a request fail run only with --failures.
With --kinds the comparison counts only the kinds of calls that are named,
such as the ones that already take the requests of the original, and the
exit code tells whether all of their cases are equal.

The calls get a general context with memory functions that note each call.
A line of the output has the width, the kind of the call, the name of the
case, the events and the result, separated by tabs. An event is +N for a
request of N bytes, +N! for a request that the case makes fail, -N for a
block of N bytes given back and -null for a call of the function that frees
with a null pointer. The result is ok, the return code of the call, or E
with the error code and offset of a compilation.

The cases are a fixed set of calls of every kind with the thresholds of the
original, and the patterns of tests/original_code.txt, each compiled and
freed, all of them in 8 bits and every tenth in 16 and 32 bits.
"""

import ctypes
import pathlib
import struct
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import original_code  # noqa: E402

ROOT = pathlib.Path(__file__).resolve().parent.parent
CODE_CORPUS = ROOT / "tests" / "original_code.txt"

P, S, U, I = ctypes.c_void_p, ctypes.c_size_t, ctypes.c_uint32, ctypes.c_int
MALLOC = ctypes.CFUNCTYPE(P, S, P)
FREE = ctypes.CFUNCTYPE(None, P, P)
CALLOUT = ctypes.CFUNCTYPE(I, P, P)
GUARD = ctypes.CFUNCTYPE(I, U, P)

UTF, CASELESS, AUTO_CALLOUT = 0x00080000, 0x00000008, 0x00000004
COPY_SUBJECT = 0x00004000
GLOBAL, MATCHED = 0x00000100, 0x00010000
INFO_SIZE = 22

crt = ctypes.CDLL("ucrtbase.dll")
crt.malloc.restype, crt.malloc.argtypes = P, [S]
crt.free.restype, crt.free.argtypes = None, [P]


class Tracer:
    """The functions of one width of a library, with memory functions that
    note every call."""

    def __init__(self, lib, width):
        self.width = width
        self.unit = {8: ctypes.c_uint8, 16: ctypes.c_uint16, 32: ctypes.c_uint32}[width]
        self.events = []
        self.sizes = {}
        self.fail_after = None
        self.count = 0
        self.lines = []
        self.malloc_c = MALLOC(self.malloc)
        self.free_c = FREE(self.free)
        suffix = f"_{width}"

        def fn(name, restype, *argtypes):
            function = getattr(lib, "pcre2_" + name + suffix)
            function.restype, function.argtypes = restype, list(argtypes)
            setattr(self, name, function)

        fn("general_context_create", P, MALLOC, FREE, P)
        fn("general_context_copy", P, P)
        fn("general_context_free", None, P)
        for kind in ("compile", "match", "convert"):
            fn(f"{kind}_context_create", P, P)
            fn(f"{kind}_context_copy", P, P)
            fn(f"{kind}_context_free", None, P)
        fn("set_heap_limit", I, P, U)
        fn("set_callout", I, P, CALLOUT, P)
        fn("set_substitute_callout", I, P, CALLOUT, P)
        fn("set_character_tables", I, P, P)
        fn("set_compile_recursion_guard", I, P, GUARD, P)
        self.callout_c = CALLOUT(lambda _block, _data: 0)
        self.guard_c = GUARD(lambda _depth, _data: 0)
        fn("compile", P, P, S, U, ctypes.POINTER(I), ctypes.POINTER(S), P)
        fn("code_free", None, P)
        fn("code_copy", P, P)
        fn("code_copy_with_tables", P, P)
        fn("match_data_create", P, U, P)
        fn("match_data_create_from_pattern", P, P, P)
        fn("match_data_free", None, P)
        fn("match", I, P, P, S, S, U, P, P)
        fn("dfa_match", I, P, P, S, S, U, P, P, ctypes.POINTER(I), S)
        fn("substitute", I, P, P, S, S, U, P, P, P, S, P, ctypes.POINTER(S))
        fn("substring_get_bynumber", I, P, U, ctypes.POINTER(P), ctypes.POINTER(S))
        fn("substring_free", None, P)
        fn("substring_list_get", I, P, ctypes.POINTER(P), ctypes.POINTER(P))
        fn("substring_list_free", None, P)
        fn("serialize_encode", I, ctypes.POINTER(P), I, ctypes.POINTER(P), ctypes.POINTER(S), P)
        fn("serialize_decode", I, ctypes.POINTER(P), I, P, P)
        fn("serialize_free", None, P)
        fn("pattern_convert", I, P, S, U, ctypes.POINTER(P), ctypes.POINTER(S), P)
        fn("converted_pattern_free", None, P)
        fn("maketables", P, P)
        fn("maketables_free", None, P, P)
        fn("pattern_info", I, P, U, P)

    def malloc(self, size, _data):
        self.count += 1
        if self.fail_after is not None and self.count > self.fail_after:
            self.events.append(f"+{size}!")
            return None
        block = crt.malloc(size)
        self.sizes[block] = size
        self.events.append(f"+{size}")
        return block

    def free(self, block, _data):
        if block:
            self.events.append(f"-{self.sizes.pop(block, '?')}")
            crt.free(block)
        else:
            self.events.append("-null")

    def units(self, text):
        """A string in the width of the library and its length."""
        if isinstance(text, str):
            if self.width == 8:
                values = list(text.encode("utf-8"))
            elif self.width == 16:
                data = text.encode("utf-16-le")
                values = [int.from_bytes(data[i:i + 2], "little") for i in range(0, len(data), 2)]
            else:
                values = [ord(c) for c in text]
        else:
            values = list(text)
        return (self.unit * (len(values) + 1))(*values), len(values)

    def step(self, kind, name, call, fail=None, result=None):
        """Runs a call and keeps its events. `result` turns what the call
        returns into the text of the result."""
        self.events.clear()
        self.count = 0
        self.fail_after = fail
        value = call()
        self.fail_after = None
        events = " ".join(self.events) if self.events else "-"
        shown = result(value) if result else "ok"
        self.lines.append(f"{self.width}\t{kind}\t{name}\t{events}\t{shown}")
        return value


def rc(value):
    return f"rc {value}"


def run_cases(t, failures):
    """The fixed set of calls. Cases whose name has "memory for" make a
    request fail."""
    error, offset = I(0), S(0)

    def compiled(name, pattern, options=0, context=None, fail=None, kind="compile"):
        text, length = t.units(pattern)
        context = ccontext if context is None else context

        def result(code):
            return "ok" if code else f"E{error.value}@{offset.value}"

        return t.step(kind, name, lambda: t.compile(
            text, length, options, ctypes.byref(error), ctypes.byref(offset), context), fail, result)

    def failing(budgets):
        return budgets if failures else []

    general = t.step("context", "general context", lambda: t.general_context_create(t.malloc_c, t.free_c, None))
    copies = [t.step("context", "general context copy", lambda: t.general_context_copy(general))]
    ccontext = t.step("context", "compile context", lambda: t.compile_context_create(general))
    copies.append(t.step("context", "compile context copy", lambda: t.compile_context_copy(ccontext)))
    mcontext = t.step("context", "match context", lambda: t.match_context_create(general))
    copies.append(t.step("context", "match context copy", lambda: t.match_context_copy(mcontext)))
    vcontext = t.step("context", "convert context", lambda: t.convert_context_create(general))
    copies.append(t.step("context", "convert context copy", lambda: t.convert_context_copy(vcontext)))
    t.step("context", "free general context copy", lambda: t.general_context_free(copies[0]))
    t.step("context", "free compile context copy", lambda: t.compile_context_free(copies[1]))
    t.step("context", "free match context copy", lambda: t.match_context_free(copies[2]))
    t.step("context", "free convert context copy", lambda: t.convert_context_free(copies[3]))
    t.step("context", "free null context", lambda: t.compile_context_free(None))

    names = lambda n: "".join(f"(?<n{i}>a)" for i in range(n))
    keep = []
    code = compiled("(a)(b)c|d+", "(a)(b)c|d+")
    for name, pattern, options in [
        ("20 names", names(20), 0),
        ("21 names", names(21), 0),
        ("41 names", names(41), 0),
        ("81 names", names(81), 0),
        ("1023 literals", "a" * 1023, 0),
        ("1024 literals", "a" * 1024, 0),
        ("255 literals with auto callouts", "a" * 255, AUTO_CALLOUT),
        ("(*UTF) and 1023 literals", "(*UTF)" + "a" * 1023, 0),
        ("lookbehind after 127 groups", "(a)" * 127 + "(?<=b)", 0),
        ("lookbehind after 128 groups", "(a)" * 128 + "(?<=b)", 0),
        ("lookbehind after 200 groups", "(a)" * 200 + "(?<=b)", 0),
        ("classes", "[a-z\\d]+[^x]", 0),
        ("utf class of 1 range", "[a-z]", UTF),
        ("utf class of 3 ranges", "[a-c\\x{100}-\\x{200}x]", UTF),
        ("2 utf classes", "[a-c][\\x{100}-\\x{200}x-z\\x{400}]", UTF),
        ("utf class of 8 wide characters",
         "[\\x{100}\\x{110}\\x{120}\\x{130}\\x{140}\\x{150}\\x{160}\\x{170}]", UTF),
        ("caseless utf class", "[a-f\\x{400}-\\x{410}k]", UTF | CASELESS),
        ("negated utf class", "[^a]", UTF),
        ("utf class of \\d", "[\\d]", UTF),
        ("utf class of a property", "[\\pL]", UTF),
        ("call with arguments", "(a)(b)(?1(2,1))(?R)", 0),
        ("two calls with arguments", "(a)(b)(c)(?1(2))(?2(3,1,2))", 0),
        ("scan substring", "(a)(?<n>b)(*scs:(1,<n>)c)", 0),
        ("scan substring after 100 groups", "(a)" * 100 + "(*scs:(1)c)", 0),
        ("extended class", "(?[ [a-z] & [^aeiou] ])+", 0),
        ("utf extended class", "(?[ [\\x{100}-\\x{200}] - [\\x{150}] ])+", UTF),
        ("40 nested groups", "(" * 40 + "a" + ")" * 40, 0),
        ("250 nested groups", "(" * 250 + "a" + ")" * 250, 0),
    ]:
        keep.append(compiled(name, pattern, options))
    for name, pattern, options in [
        ("error, unmatched", "(a", 0),
        ("error after 21 names", names(21) + "(", 0),
        ("error after a utf class", "[a-c\\x{100}-\\x{200}x](", UTF),
        ("error after 2 utf classes", "[\\x{100}-\\x{200}x][\\x{300}y]{2,1}", UTF),
        ("error after 1100 literals", "a" * 1100 + "(", 0),
        ("error after a call with arguments", "(a)(b)(?1(2,1))(?<=a+)", 0),
        ("error in a lookbehind after 128 groups", "(a)" * 128 + "(?<=b+)", 0),
    ]:
        compiled(name, pattern, options)
    for budget in failing(range(4)):
        compiled(f"21 names, memory for {budget} blocks", names(21), fail=budget)
    for budget in failing(range(3)):
        compiled(f"1100 literals, memory for {budget} blocks", "a" * 1100, fail=budget)
    for budget in failing(range(4)):
        compiled(f"2 utf classes, memory for {budget} blocks",
                 "[a-c\\x{100}-\\x{200}x][\\x{300}-\\x{310}y]", UTF, fail=budget)
    for budget in failing(range(3)):
        compiled(f"lookbehind after 128 groups, memory for {budget} blocks", "(a)" * 128 + "(?<=b)",
                 fail=budget)
    keep.append(compiled("no context", "(a)(b)c|d+", context=ctypes.c_void_p(None)))
    guarded = t.compile_context_create(general)
    t.set_compile_recursion_guard(guarded, t.guard_c, None)
    keep.append(compiled("with a recursion guard", "((a)(?:b|c))+", context=guarded))
    caller_tables = t.maketables(general)
    table_context = t.compile_context_create(general)
    t.set_character_tables(table_context, caller_tables)
    keep.append(compiled("with tables of the caller", "(a)\\w+", context=table_context))
    keep.append(compiled("with the same tables again", "[[:alpha:]]", context=table_context))

    md = t.step("matchdata", "from a pattern", lambda: t.match_data_create_from_pattern(code, general))
    small = [
        t.step("matchdata", "0 pairs", lambda: t.match_data_create(0, general)),
        t.step("matchdata", "70000 pairs", lambda: t.match_data_create(70000, general)),
    ]
    md_code = t.step("matchdata", "from a pattern, no context",
                     lambda: t.match_data_create_from_pattern(code, None))
    abc, abc_length = t.units("abc")
    for name, subject, options in [
        ("abc", "abc", 0),
        ("abc again", "abc", 0),
        ("abc, bad option", "abc", UTF),
        ("abc, copy of the subject", "abc", COPY_SUBJECT),
        ("abc, copy of the subject again", "abc", COPY_SUBJECT),
        ("abc after a copy", "abc", 0),
        ("xyz, copy of the subject, no match", "xyz", COPY_SUBJECT),
    ]:
        text, length = t.units(subject)
        t.step("match", name, lambda: t.match(code, text, length, 0, options, md, None), result=rc)
    t.step("match", "abc, bad offset", lambda: t.match(code, abc, abc_length, 9, 0, md, None), result=rc)
    with_callout = compiled("a(?C1)b(?C\"x\")c", "a(?C1)b(?C\"x\")c", kind="match")
    keep.append(with_callout)
    t.set_callout(mcontext, t.callout_c, None)
    t.step("match", "callouts of the caller",
           lambda: t.match(with_callout, abc, abc_length, 0, 0, md, mcontext), result=rc)
    star = compiled("a*", "a*", kind="match")
    empty, _ = t.units("")
    t.step("match", "empty subject, copy", lambda: t.match(star, empty, 0, 0, COPY_SUBJECT, md, None), result=rc)
    t.step("match", "abc after an empty copy", lambda: t.match(code, abc, abc_length, 0, 0, md, None), result=rc)
    t.step("match", "match data of the pattern",
           lambda: t.match(code, abc, abc_length, 0, 0, md_code, None), result=rc)

    loop = compiled("(?:a|b)+c", "(?:a|b)+c", kind="match")
    subject, subject_length = t.units("ab" * 3000 + "c")
    datas = []

    def fresh(name):
        block = t.step("matchdata", name, lambda: t.match_data_create_from_pattern(loop, general))
        datas.append(block)
        return block

    md2 = fresh("for 6001 units")
    t.step("match", "6001 units", lambda: t.match(loop, subject, subject_length, 0, 0, md2, None), result=rc)
    for limit in (100, 10, 0):
        t.set_heap_limit(mcontext, limit)
        block = fresh(f"for heap limit {limit}")
        t.step("match", f"6001 units, heap limit {limit}",
               lambda: t.match(loop, subject, subject_length, 0, 0, block, mcontext), result=rc)
    t.set_heap_limit(mcontext, 20000000)
    big = compiled("300 groups", "(a)" * 300, kind="match")
    md6 = t.step("matchdata", "300 groups", lambda: t.match_data_create_from_pattern(big, general))
    datas.append(md6)
    many, many_length = t.units("a" * 300)
    t.step("match", "300 groups", lambda: t.match(big, many, many_length, 0, 0, md6, None), result=rc)
    for budget in failing(range(3)):
        block = t.match_data_create_from_pattern(loop, general)
        t.step("match", f"6001 units, memory for {budget} blocks",
               lambda: t.match(loop, subject, subject_length, 0, 0, block, None), fail=budget, result=rc)
        t.match_data_free(block)

    ws = (I * 1000)()
    t.step("dfa", "abc", lambda: t.dfa_match(code, abc, abc_length, 0, 0, md, None, ws, 1000), result=rc)
    t.step("dfa", "abc, copy of the subject",
           lambda: t.dfa_match(code, abc, abc_length, 0, COPY_SUBJECT, md, None, ws, 1000), result=rc)
    t.step("dfa", "abc after a copy", lambda: t.dfa_match(code, abc, abc_length, 0, 0, md, None, ws, 1000),
           result=rc)
    nested = compiled("9 nested assertions", "(?=" * 9 + "a" + ")" * 9 + "a", kind="dfa")
    a, _ = t.units("a")
    t.step("dfa", "9 nested assertions", lambda: t.dfa_match(nested, a, 1, 0, 0, md, None, ws, 1000), result=rc)
    recursive = compiled("a(?R)?b", "a(?R)?b", kind="dfa")
    deep, deep_length = t.units("a" * 40 + "b" * 40)
    t.step("dfa", "recursion 40 deep",
           lambda: t.dfa_match(recursive, deep, deep_length, 0, 0, md, None, ws, 1000), result=rc)
    t.step("dfa", "recursion 40 deep, match context",
           lambda: t.dfa_match(recursive, deep, deep_length, 0, 0, md, mcontext, ws, 1000), result=rc)
    t.set_heap_limit(mcontext, 100)
    t.step("dfa", "recursion 40 deep, heap limit 100",
           lambda: t.dfa_match(recursive, deep, deep_length, 0, 0, md, mcontext, ws, 1000), result=rc)
    t.set_heap_limit(mcontext, 20000000)
    for budget in failing(range(3)):
        t.step("dfa", f"recursion 40 deep, memory for {budget} blocks",
               lambda: t.dfa_match(recursive, deep, deep_length, 0, 0, md, None, ws, 1000), fail=budget,
               result=rc)

    out = (t.unit * 200)()
    xabcx, xabcx_length = t.units("xabcx")
    replacement, replacement_length = t.units("<$1>")

    def substitute(name, options, data, context, fail=None):
        length = S(200)
        t.step("substitute", name, lambda: t.substitute(
            code, xabcx, xabcx_length, 0, options, data, context, replacement, replacement_length, out,
            ctypes.byref(length)), fail, rc)

    substitute("no match data", 0, None, None)
    substitute("no match data, match context", 0, None, mcontext)
    substitute("global, no match data", GLOBAL, None, None)
    substitute("with match data", 0, md, None)
    t.step("match", "xabcx", lambda: t.match(code, xabcx, xabcx_length, 0, 0, md, None), result=rc)
    substitute("matched", MATCHED, md, None)
    substitute("matched, global", MATCHED | GLOBAL, md, None)
    substitute("no match data, copy of the subject", COPY_SUBJECT, None, None)
    substitute("with match data, copy of the subject", COPY_SUBJECT, md, None)
    for budget in failing(range(3)):
        substitute(f"no match data, memory for {budget} blocks", 0, None, mcontext, budget)
    t.set_substitute_callout(mcontext, t.callout_c, None)
    substitute("callouts of the caller", GLOBAL, md, mcontext)

    t.step("match", "xabcx", lambda: t.match(code, xabcx, xabcx_length, 0, 0, md, None), result=rc)
    string, length = P(), S()
    for number in (0, 1, 9):
        t.step("substring", f"get {number}", lambda: t.substring_get_bynumber(
            md, number, ctypes.byref(string), ctypes.byref(length)), result=rc)
        if number != 9:
            t.step("substring", "free", lambda: t.substring_free(string))
    t.step("substring", "free null", lambda: t.substring_free(None))
    strings, lengths = P(), P()
    t.step("substring", "list", lambda: t.substring_list_get(md, ctypes.byref(strings), ctypes.byref(lengths)),
           result=rc)
    t.step("substring", "free the list", lambda: t.substring_list_free(strings))
    t.step("substring", "list without lengths", lambda: t.substring_list_get(md, ctypes.byref(strings), None),
           result=rc)
    t.step("substring", "free the list", lambda: t.substring_list_free(strings))

    copy = t.step("copy", "code", lambda: t.code_copy(code))
    with_tables = t.step("copy", "code with tables", lambda: t.code_copy_with_tables(code))
    copy3 = t.step("copy", "copy of the copy with tables", lambda: t.code_copy(with_tables))
    t.step("copy", "free the copy with tables", lambda: t.code_free(with_tables))
    t.step("copy", "free its copy", lambda: t.code_free(copy3))
    t.step("copy", "free the copy", lambda: t.code_free(copy))
    for budget in failing(range(3)):
        made = t.step("copy", f"code with tables, memory for {budget} blocks",
                      lambda: t.code_copy_with_tables(code), fail=budget)
        if made:
            t.code_free(made)

    two = (P * 2)(code, loop)
    data, data_size = P(), S()
    t.step("serialize", "encode 2 patterns",
           lambda: t.serialize_encode(two, 2, ctypes.byref(data), ctypes.byref(data_size), general), result=rc)
    decoded = (P * 2)()
    t.step("serialize", "decode 2 patterns", lambda: t.serialize_decode(decoded, 2, data, general), result=rc)
    t.step("serialize", "free the first", lambda: t.code_free(decoded[0]))
    t.step("serialize", "free the second", lambda: t.code_free(decoded[1]))
    for budget in failing(range(4)):
        r = t.step("serialize", f"decode, memory for {budget} blocks",
                   lambda: t.serialize_decode(decoded, 2, data, general), fail=budget, result=rc)
        if r > 0:
            t.code_free(decoded[0])
            t.code_free(decoded[1])
    t.step("serialize", "decode without a context", lambda: t.serialize_decode(decoded, 2, data, None),
           result=rc)
    t.step("serialize", "free the first", lambda: t.code_free(decoded[0]))
    t.step("serialize", "free the second", lambda: t.code_free(decoded[1]))
    t.step("serialize", "free the data", lambda: t.serialize_free(data))

    # Three patterns show the order in which the tables and the patterns go
    # back after a failure, and a bad magic number in the second pattern
    # shows that its block is asked for before the check.
    third = compiled("xyz+", "xyz+", kind="serialize")
    three = (P * 3)(code, loop, third)
    t.step("serialize", "encode 3 patterns",
           lambda: t.serialize_encode(three, 3, ctypes.byref(data), ctypes.byref(data_size), general), result=rc)
    decoded = (P * 3)()
    for budget in failing(range(5)):
        r = t.step("serialize", f"decode 3, memory for {budget} blocks",
                   lambda: t.serialize_decode(decoded, 3, data, general), fail=budget, result=rc)
        if r > 0:
            for one in decoded:
                t.code_free(one)
    damaged = ctypes.create_string_buffer(ctypes.string_at(data, data_size.value), data_size.value)
    first_size = struct.unpack_from("<Q", damaged, 16 + 1088 + 72)[0]
    struct.pack_into("<I", damaged, 16 + 1088 + first_size + 88, 0)
    for budget in [None, *failing([2])]:
        name = "decode 3, bad magic in the second" + (f", memory for {budget} blocks" if budget else "")
        t.step("serialize", name, lambda: t.serialize_decode(decoded, 3, damaged, general), fail=budget,
               result=rc)
    t.step("serialize", "free the data of 3", lambda: t.serialize_free(data))
    t.code_free(third)

    glob, glob_length = t.units("*.txt")
    converted, converted_length = P(), S()
    t.step("convert", "glob", lambda: t.pattern_convert(
        glob, glob_length, 0x10, ctypes.byref(converted), ctypes.byref(converted_length), vcontext), result=rc)
    t.step("convert", "free", lambda: t.converted_pattern_free(converted))
    converted = P()
    t.step("convert", "glob without a context", lambda: t.pattern_convert(
        glob, glob_length, 0x10, ctypes.byref(converted), ctypes.byref(converted_length), None), result=rc)
    t.converted_pattern_free(converted)
    t.step("convert", "length only", lambda: t.pattern_convert(
        glob, glob_length, 0x10, None, ctypes.byref(converted_length), vcontext), result=rc)

    tables = t.step("tables", "make", lambda: t.maketables(general))
    t.step("tables", "free", lambda: t.maketables_free(general, tables))

    t.step("matchdata", "free", lambda: t.match_data_free(md))
    t.step("matchdata", "free after a match of 6001 units", lambda: t.match_data_free(md2))
    for block in small + datas[1:] + [md_code]:
        t.match_data_free(block)
    t.step("matchdata", "free null", lambda: t.match_data_free(None))
    t.step("compile", "free", lambda: t.code_free(code))
    t.step("compile", "free null", lambda: t.code_free(None))
    for block in keep + [star, loop, big, nested, recursive]:
        t.code_free(block)
    t.compile_context_free(guarded)
    t.compile_context_free(table_context)
    t.maketables_free(general, caller_tables)
    t.step("context", "free compile context", lambda: t.compile_context_free(ccontext))
    t.step("context", "free match context", lambda: t.match_context_free(mcontext))
    t.step("context", "free convert context", lambda: t.convert_context_free(vcontext))
    t.step("context", "free general context", lambda: t.general_context_free(general))


def code_patterns():
    """The options and the pattern of each line of the code corpus."""
    patterns = []
    for line in CODE_CORPUS.read_text().splitlines():
        fields = line.split(" ")
        text = b"" if fields[1] == "-" else bytes.fromhex(fields[1])
        patterns.append((int(fields[0], 16), text))
    return patterns


def run_corpus(t, step):
    """Compiles and frees the patterns of the code corpus."""
    general = t.general_context_create(t.malloc_c, t.free_c, None)
    context = t.compile_context_create(general)
    error, offset = I(0), S(0)
    for index, (options, pattern) in enumerate(code_patterns()):
        if index % step:
            continue
        if t.width != 8 and options & UTF:
            try:
                pattern = pattern.decode("utf-8")
            except UnicodeDecodeError:
                continue
        text, length = t.units(pattern)
        t.events.clear()
        code = t.compile(text, length, options, ctypes.byref(error), ctypes.byref(offset), context)
        result = "ok" if code else f"E{error.value}@{offset.value}"
        t.events.append("/")
        t.code_free(code)
        t.lines.append(f"{t.width}\t{'pattern'}\t{index}\t{' '.join(t.events)}\t{result}")
    t.compile_context_free(context)
    t.general_context_free(general)


def trace(lib, width, failures):
    t = Tracer(lib, width)
    run_cases(t, failures)
    run_corpus(t, 1 if width == 8 else 10)
    return t.lines


def compare(lines, corpus, kinds=None):
    """Prints the cases of each kind that differ from the corpus."""
    expected = {}
    for line in corpus:
        width, kind, name, events, result = line.split("\t")
        expected.setdefault((width, kind, name), []).append((events, result))
    seen = {}
    counts = {}
    shown = {}
    for line in lines:
        width, kind, name, events, result = line.split("\t")
        if kinds and kind not in kinds:
            continue
        key = (width, kind, name)
        index = seen.get(key, 0)
        seen[key] = index + 1
        wanted = expected.get(key, [])
        same = index < len(wanted) and wanted[index] == (events, result)
        total, bad = counts.get(kind, (0, 0))
        counts[kind] = (total + 1, bad + (not same))
        if not same and shown.get(kind, 0) < 3:
            shown[kind] = shown.get(kind, 0) + 1
            print(f"  {width} {kind} {name}")
            print(f"    original {' '.join(wanted[index]) if index < len(wanted) else 'none'}")
            print(f"    port     {events} {result}")
    for kind, (total, bad) in sorted(counts.items()):
        print(f"{kind:<12} {total - bad:6} of {total:6} equal")
    return all(bad == 0 for _, bad in counts.values())


def main(args):
    failures = "--failures" in args
    args = [arg for arg in args if arg != "--failures"]
    kinds = None
    if "--kinds" in args:
        at = args.index("--kinds")
        kinds = set(args[at + 1].split(","))
        del args[at:at + 2]
    if args and args[0] == "--check":
        lib = ctypes.CDLL(str(pathlib.Path(args[1]).resolve()))
        corpus_file = pathlib.Path(args[2]) if len(args) > 2 else ROOT / "tests" / "original_memory.txt"
        lines = []
        for width in (8, 16, 32):
            lines += trace(lib, width, failures)
        corpus = [line for line in corpus_file.read_text().splitlines() if not line.startswith("#")]
        if not failures:
            corpus = [line for line in corpus if "memory for" not in line]
        sys.exit(0 if compare(lines, corpus, kinds) else 1)

    oracle = pathlib.Path(args[0]) if args else ROOT / "oracle-dll"
    output = pathlib.Path(args[1]) if len(args) > 1 else ROOT / "tests" / "original_memory.txt"
    lines = [
        "# The requests of PCRE2 10.50 to the memory functions of the caller, written by",
        "# maint/original_memory.py: width, kind, case, events and result.",
    ]
    for width in (8, 16, 32):
        lib = ctypes.CDLL(str((oracle / f"libpcre2-{width}-0.dll").resolve()))
        original_code.check_version(lib, width)
        lines += trace(lib, width, True)
    output.write_text("\n".join(lines) + "\n", newline="\n")
    print(f"{len(lines) - 2} cases written to {output}")


if __name__ == "__main__":
    main(sys.argv[1:])
