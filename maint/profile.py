#!/usr/bin/env python3
"""A sampling profiler for Windows, for the speed work on the port.

Usage: profile.py [--samples N] [--top N] -- <program> [arguments]

The script starts the program, stops its first thread about once a
millisecond, reads the address of the next instruction and counts it
against the function that contains it. The functions come from the COFF
symbol tables of the program and of the libraries it loads, which builds
of the GNU toolchain keep, and their Rust names are shortened. Inlined
functions count for the function they are inlined into.

With --module <name> the lines are those of a library, such as pcre2.dll,
instead of the program. With --asm it also shows the hottest instructions. With --lines the samples of the program itself are also counted against
lines of the source, the innermost line of inlined code, by the line tables
that llvm-objdump of the llvm-tools component reads. The program needs line
tables, such as a build with CARGO_PROFILE_RELEASE_DEBUG=line-tables-only.

An example: profile.py --lines -- target/prof/release/examples/bench.exe date-or-mail 5
"""

import collections
import ctypes
import os
import re
import ctypes.wintypes as wt
import pathlib
import struct
import subprocess
import sys
import time

kernel = ctypes.WinDLL("kernel32", use_last_error=True)
psapi = ctypes.WinDLL("psapi", use_last_error=True)

THREAD_ALL_ACCESS = 0x1F03FF
PROCESS_QUERY = 0x0400 | 0x0010
TH32CS_SNAPTHREAD = 0x4
CONTEXT_CONTROL = 0x100001
CONTEXT_SIZE = 1232
CONTEXT_FLAGS_OFFSET = 0x30
RIP_OFFSET = 0xF8


class ThreadEntry(ctypes.Structure):
    _fields_ = [("dwSize", wt.DWORD), ("cntUsage", wt.DWORD), ("th32ThreadID", wt.DWORD),
                ("th32OwnerProcessID", wt.DWORD), ("tpBasePri", wt.LONG),
                ("tpDeltaPri", wt.LONG), ("dwFlags", wt.DWORD)]


kernel.CreateToolhelp32Snapshot.restype = wt.HANDLE
kernel.OpenThread.restype = wt.HANDLE
kernel.OpenProcess.restype = wt.HANDLE


def first_thread(pid):
    snapshot = kernel.CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0)
    entry = ThreadEntry()
    entry.dwSize = ctypes.sizeof(entry)
    found = None
    ok = kernel.Thread32First(wt.HANDLE(snapshot), ctypes.byref(entry))
    while ok:
        if entry.th32OwnerProcessID == pid:
            found = entry.th32ThreadID
            break
        ok = kernel.Thread32Next(wt.HANDLE(snapshot), ctypes.byref(entry))
    kernel.CloseHandle(wt.HANDLE(snapshot))
    return found


def modules(process):
    handles = (wt.HMODULE * 1024)()
    needed = wt.DWORD()
    psapi.EnumProcessModules(wt.HANDLE(process), handles, ctypes.sizeof(handles), ctypes.byref(needed))
    result = []
    for handle in handles[:needed.value // ctypes.sizeof(wt.HMODULE)]:
        name = ctypes.create_unicode_buffer(1024)
        psapi.GetModuleFileNameExW(wt.HANDLE(process), wt.HMODULE(handle), name, 1024)
        result.append((handle or 0, name.value))
    return result


def demangle(name):
    """A short form of a Rust name of the legacy mangling, `_ZN...E`."""
    if not name.startswith("_ZN"):
        return name
    parts, i = [], 3
    while i < len(name) and name[i].isdigit():
        j = i
        while name[j].isdigit():
            j += 1
        length = int(name[i:j])
        parts.append(name[j:j + length])
        i = j + length
    if parts and parts[-1].startswith("h") and len(parts[-1]) == 17:
        parts.pop()
    text = "::".join(parts)
    for code, char in (("$LT$", "<"), ("$GT$", ">"), ("$u20$", " "), ("$RF$", "&"),
                       ("$C$", ","), ("..", "::"), ("$u7b$", "{"), ("$u7d$", "}")):
        text = text.replace(code, char)
    return text


def symbols(path):
    """The functions of a PE file, as sorted (offset from the image base, name)."""
    data = pathlib.Path(path).read_bytes()
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    sections_count = struct.unpack_from("<H", data, pe + 6)[0]
    table, count = struct.unpack_from("<II", data, pe + 12)
    optional_size = struct.unpack_from("<H", data, pe + 20)[0]
    if table == 0:
        return []
    sections = []
    for k in range(sections_count):
        at = pe + 24 + optional_size + 40 * k
        sections.append(struct.unpack_from("<I", data, at + 12)[0])
    strings = table + 18 * count
    result = []
    k = 0
    while k < count:
        at = table + 18 * k
        raw, value, section, kind, _, aux = struct.unpack_from("<8sIhHBB", data, at)
        if section > 0 and kind & 0x20:
            if raw[:4] == b"\0\0\0\0":
                offset = struct.unpack_from("<I", raw, 4)[0]
                end = data.index(b"\0", strings + offset)
                name = data[strings + offset:end].decode("latin-1")
            else:
                name = raw.rstrip(b"\0").decode("latin-1")
            result.append((sections[section - 1] + value, name))
        k += 1 + aux
    result.sort()
    return result


def objdump():
    sysroot = subprocess.run(["rustc", "--print", "sysroot"], capture_output=True, text=True).stdout.strip()
    found = list(pathlib.Path(sysroot).glob("lib/rustlib/*/bin/llvm-objdump.exe"))
    if not found:
        sys.exit("llvm-objdump is missing, run: rustup component add llvm-tools")
    return found[0]


def line_table(path):
    """The source line of each instruction of a program, as a sorted list of
    (offset from the image base, line)."""
    data = pathlib.Path(path).read_bytes()
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    image_base = struct.unpack_from("<Q", data, pe + 24 + 24)[0]
    output = subprocess.run([str(objdump()), "-d", "-l", "--no-show-raw-insn", str(path)],
                            capture_output=True, text=True, errors="replace").stdout
    result, line = [], None
    for text in output.splitlines():
        if text.startswith("; ") and re.search(r":\d+$", text):
            line = text[2:]
            continue
        match = re.match(r"\s*([0-9a-f]+):\s*(.*)", text)
        if match and line:
            result.append((int(match.group(1), 16) - image_base, line, match.group(2).strip()))
    return result


def lookup(table, offset):
    lo, hi = 0, len(table)
    if not table or offset < table[0][0]:
        return None
    while hi - lo > 1:
        mid = (lo + hi) // 2
        if table[mid][0] <= offset:
            lo = mid
        else:
            hi = mid
    return table[lo]


def main():
    args = sys.argv[1:]
    samples, top = 5000, 25
    if "--samples" in args:
        samples = int(args[args.index("--samples") + 1])
    if "--top" in args:
        top = int(args[args.index("--top") + 1])
    command = args[args.index("--") + 1:]
    command[0] = str(pathlib.Path(command[0]).resolve())
    child = subprocess.Popen(command)
    time.sleep(0.3)
    thread = kernel.OpenThread(THREAD_ALL_ACCESS, False, first_thread(child.pid))
    process = kernel.OpenProcess(PROCESS_QUERY, False, child.pid)
    context = ctypes.create_string_buffer(CONTEXT_SIZE + 16)
    aligned = (ctypes.addressof(context) + 15) & ~15
    addresses = collections.Counter()
    loaded = []
    for number in range(samples):
        if child.poll() is not None:
            break
        # The modules are listed while the program runs, as a program that
        # ends has none.
        if number % 200 == 0:
            loaded = modules(process) or loaded
        if kernel.SuspendThread(wt.HANDLE(thread)) == 0xFFFFFFFF:
            break
        ctypes.memmove(aligned + CONTEXT_FLAGS_OFFSET, struct.pack("<I", CONTEXT_CONTROL), 4)
        if kernel.GetThreadContext(wt.HANDLE(thread), ctypes.c_void_p(aligned)):
            addresses[struct.unpack("<Q", ctypes.string_at(aligned + RIP_OFFSET, 8))[0]] += 1
        kernel.ResumeThread(wt.HANDLE(thread))
        time.sleep(0.001)
    loaded = modules(process) or loaded
    child.wait()

    tables = []
    for base, path in loaded:
        name = pathlib.Path(path).name.lower()
        if name.endswith(".exe") or "pcre2" in name:
            tables.append((base, path, symbols(path)))
    functions = collections.Counter()
    total = sum(addresses.values())
    for address, hits in addresses.items():
        label = "(other modules)"
        for base, path, table in tables:
            offset = address - base
            if 0 <= offset < 64 << 20 and table and offset >= table[0][0]:
                lo, hi = 0, len(table)
                while hi - lo > 1:
                    mid = (lo + hi) // 2
                    if table[mid][0] <= offset:
                        lo = mid
                    else:
                        hi = mid
                if offset - table[lo][0] < 1 << 20:
                    label = demangle(table[lo][1])
                    break
        functions[label] += hits
    print(f"{total} samples")
    for label, hits in functions.most_common(top):
        print(f"{100 * hits / total:6.1f}%  {label[:150]}")
    if "--lines" in args or "--asm" in args:
        wanted = args[args.index("--module") + 1].lower() if "--module" in args else ".exe"
        base, path, _ = next(table for table in tables if table[1].lower().endswith(wanted))
        lines = line_table(path)
        data = pathlib.Path(path).read_bytes()
        pe = struct.unpack_from("<I", data, 0x3C)[0]
        image_size = struct.unpack_from("<I", data, pe + 24 + 56)[0]
        counted = collections.Counter()
        instructions = collections.Counter()
        for address, hits in addresses.items():
            # Addresses of other modules have no line here.
            if not 0 <= address - base < image_size:
                continue
            entry = lookup(lines, address - base)
            if entry:
                line = os.path.relpath(entry[1]) if ":" in entry[1][2:] else entry[1]
                counted[line] += hits
                instructions[(entry[0], line, entry[2])] += hits
        print()
        print("lines:")
        for line, hits in counted.most_common(top * 2):
            print(f"{100 * hits / total:6.1f}%  {line}")
        if "--asm" in args:
            print()
            print("instructions:")
            for (offset, line, text), hits in instructions.most_common(top * 2):
                print(f"{100 * hits / total:6.1f}%  {offset:8x}  {text[:60]:60}  {line[-40:]}")


if __name__ == "__main__":
    main()
