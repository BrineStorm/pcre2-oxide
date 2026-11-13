#!/usr/bin/env python3
"""Benchmarks of the main functions of a PCRE2 library with pyperf.

Usage, in a Python environment with pyperf:
    perf_bench.py <library> -o <result.json> [pyperf options]
    python -m pyperf compare_to <original.json> <port.json> --table

The library is pcre2.dll of the port or libpcre2-8-0.dll of the original.
Both are called the same way through ctypes, so the cost of a call from
Python is the same in both results. pyperf runs each benchmark in several
processes, calibrates the loops and reports the mean with its deviation.

The benchmarks are the matching cases of bench.py for pcre2_match() and
pcre2_dfa_match(), and cases of pcre2_compile() and pcre2_substitute().
The benchmark "call" is pcre2_match() without a pattern, which returns at
once. Its time is the cost of a call from Python, which can be taken off
the other times.
"""

import ctypes
import pathlib
import sys
import time

import pyperf

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from bench import CASES, TEXT, Library  # noqa: E402

GLOBAL = 0x00000100
COMPILE_CASES = [
    ("compile-literal", rb"zebra"),
    ("compile-alternation", rb"zebra|giraffe|elephant|lion|tiger"),
    ("compile-date-or-mail", rb"(?<y>\d{4})-(?<m>\d\d)-(?<d>\d\d)|[a-z]+@[a-z]+\.(com|org)"),
    ("compile-classes", rb"^[A-Za-z_][\w.-]*@(?:[a-z0-9-]+\.)+[a-z]{2,}$"),
]
SUBSTITUTE_CASES = [
    ("substitute-words", rb"\b(\w)(\w*)\b", rb"$2$1"),
    ("substitute-literal", rb"dog", rb"cat"),
]


def setup(library):
    lib = library.lib
    library.free = lib.pcre2_code_free_8
    library.free.argtypes = [ctypes.c_void_p]
    library.substitute = lib.pcre2_substitute_8
    library.substitute.argtypes = [
        ctypes.c_void_p, ctypes.c_char_p, ctypes.c_size_t, ctypes.c_size_t, ctypes.c_uint32,
        ctypes.c_void_p, ctypes.c_void_p, ctypes.c_char_p, ctypes.c_size_t,
        ctypes.c_char_p, ctypes.POINTER(ctypes.c_size_t)]


def compiled(library, pattern, options=0):
    error, offset = ctypes.c_int(), ctypes.c_size_t()
    code = library.compile(pattern, len(pattern), options, ctypes.byref(error),
                           ctypes.byref(offset), None)
    if not code:
        sys.exit(f"compile error {error.value} for {pattern!r}")
    return code


def time_match(loops, library, pattern, options, subject, dfa):
    code = compiled(library, pattern, options)
    data = library.data(code, None)
    workspace = (ctypes.c_int * 1000)()
    match, dfa_match, length = library.match, library.dfa, len(subject)
    start = time.perf_counter()
    if dfa:
        for _ in range(loops):
            dfa_match(code, subject, length, 0, 0, data, None, workspace, 1000)
    else:
        for _ in range(loops):
            match(code, subject, length, 0, 0, data, None)
    return time.perf_counter() - start


def time_call(loops, library):
    match, length = library.match, len(TEXT)
    start = time.perf_counter()
    for _ in range(loops):
        match(None, TEXT, length, 0, 0, None, None)
    return time.perf_counter() - start


def time_compile(loops, library, pattern):
    error, offset = ctypes.c_int(), ctypes.c_size_t()
    compile_, free, length = library.compile, library.free, len(pattern)
    start = time.perf_counter()
    for _ in range(loops):
        free(compile_(pattern, length, 0, ctypes.byref(error), ctypes.byref(offset), None))
    return time.perf_counter() - start


def time_substitute(loops, library, pattern, replacement):
    code = compiled(library, pattern)
    output = ctypes.create_string_buffer(4 * len(TEXT))
    size = ctypes.c_size_t()
    substitute, length = library.substitute, len(TEXT)
    start = time.perf_counter()
    for _ in range(loops):
        size.value = len(output)
        substitute(code, TEXT, length, 0, GLOBAL, None, None, replacement, len(replacement),
                   output, ctypes.byref(size))
    return time.perf_counter() - start


def main():
    # The worker processes of pyperf get the library too.
    runner = pyperf.Runner(add_cmdline_args=lambda cmd, args: cmd.append(args.library))
    runner.argparser.add_argument("library")
    args = runner.parse_args()
    library = Library(args.library)
    library.lib = ctypes.CDLL(args.library)
    setup(library)
    runner.bench_time_func("call", time_call, library)
    for name, pattern, options, subject, dfa in CASES:
        runner.bench_time_func(name, time_match, library, pattern, options, subject, dfa)
    for name, pattern in COMPILE_CASES:
        runner.bench_time_func(name, time_compile, library, pattern)
    for name, pattern, replacement in SUBSTITUTE_CASES:
        runner.bench_time_func(name, time_substitute, library, pattern, replacement)


if __name__ == "__main__":
    main()
