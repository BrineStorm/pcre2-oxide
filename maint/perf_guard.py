#!/usr/bin/env python3
"""Finds a slowdown of the C library of the port against an earlier revision.

Usage:
    perf_guard.py [base] [--core N] [--seconds S] [--runs R]
                  [--cases a,b,...] [--threshold T] [--layouts a,b,...]

The script builds pcre2.dll from the working tree and from the base
revision, HEAD by default, and times the same cases through both in one
process with the example `race` of pcre2-oxide-sys. Each build is made in
several code layouts, because the alignment of functions and loops alone
moves the time of a short case by several percent. A case counts as slower
when the median of its ratios over the layouts is above 1 + T, 0.05 by
default. The script then exits with 1.

The process runs on one logical core, 12 by default. On a processor with
performance and efficiency cores both kinds are worth a run, as the port
and the original differ more on the efficiency cores.

The builds go to target/perf. The tree of a base revision comes from
`git archive` and is built once.
"""

import argparse
import io
import os
import pathlib
import shutil
import statistics
import subprocess
import sys
import tarfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
PERF = ROOT / "target" / "perf"

# The cases that the review of speed named as the ones that show the cost
# of a call, of a frame and of a try at each position.
DEFAULT_CASES = "tiny-match,tiny-group,frames-lazy,frames-group,every-pos,literal"

LAYOUTS = {
    "plain": "",
    "f64": "-C llvm-args=-align-all-functions=6",
    "f64l32": "-C llvm-args=-align-all-functions=6 -C llvm-args=-align-loops=32",
}


def cargo(args, cwd, rustflags=None):
    env = dict(os.environ)
    if rustflags is not None:
        env["RUSTFLAGS"] = rustflags
    result = subprocess.run(["cargo", *args], cwd=cwd, env=env, capture_output=True, text=True)
    if result.returncode != 0:
        sys.exit(f"cargo {' '.join(args)} failed in {cwd}:\n{result.stderr[-3000:]}")


def base_tree(revision):
    """Extracts the files of a revision once and gives the folder and the
    short hash."""
    found = subprocess.run(
        ["git", "rev-parse", "--short=10", revision], cwd=ROOT, capture_output=True, text=True
    )
    if found.returncode != 0:
        sys.exit(f"unknown revision {revision}")
    short = found.stdout.strip()
    tree = PERF / f"tree-{short}"
    if not (tree / "Cargo.toml").exists():
        archive = subprocess.run(["git", "archive", short], cwd=ROOT, capture_output=True, check=True)
        with tarfile.open(fileobj=io.BytesIO(archive.stdout)) as tar:
            tar.extractall(tree, filter="data")
    return tree, short


def build(tree, label, layout):
    """Builds pcre2.dll of a tree in a layout and copies it under a name of
    its own, as two libraries with one name load as one."""
    target = PERF / "build" / f"{layout}-{label}"
    # Revisions before the crates were named for crates.io call the package pcre2-dll.
    dylib = "pcre2-oxide-sys-cdylib"
    if b'name = "pcre2-dll"' in (tree / "crates" / "pcre2-dll" / "Cargo.toml").read_bytes():
        dylib = "pcre2-dll"
    cargo(
        ["build", "--release", "-p", dylib, "--target-dir", str(target)],
        tree,
        LAYOUTS[layout],
    )
    dll = PERF / "dll" / f"{layout}-{label}.dll"
    dll.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(target / "release" / "pcre2.dll", dll)
    return dll


def race(tool, before, after, seconds, cases, core):
    """Gives the ratio after/before of each case in one run."""
    env = dict(os.environ, CORE=str(core))
    output = subprocess.run(
        [str(tool), str(before), str(after), str(seconds), cases],
        env=env,
        capture_output=True,
        text=True,
        check=True,
    ).stdout
    ratios = {}
    for line in output.splitlines():
        parts = line.split()
        if len(parts) == 6 and parts[2] == "us":
            ratios[parts[0]] = float(parts[3]) / float(parts[1])
    if not ratios:
        sys.exit(f"no case measured with --cases {cases}\n{output}")
    return ratios


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("base", nargs="?", default="HEAD")
    parser.add_argument("--core", type=int, default=12)
    parser.add_argument("--seconds", type=float, default=0.5)
    parser.add_argument("--runs", type=int, default=4)
    parser.add_argument("--cases", default=DEFAULT_CASES, help="'all' for every case")
    parser.add_argument("--threshold", type=float, default=0.05)
    parser.add_argument("--layouts", default=",".join(LAYOUTS))
    options = parser.parse_args()
    layouts = options.layouts.split(",")
    cases = "" if options.cases == "all" else options.cases

    tree, short = base_tree(options.base)
    print(f"base {options.base} ({short}) against the working tree, core {options.core}")
    cargo(["build", "--release", "--example", "race", "-p", "pcre2-oxide-sys"], ROOT)
    tool = ROOT / "target" / "release" / "examples" / "race.exe"

    table = {}
    for layout in layouts:
        before = build(tree, short, layout)
        after = build(ROOT, "work", layout)
        runs = {}
        for number in range(options.runs):
            # The order alternates, so that neither library is always first.
            if number % 2 == 0:
                ratios = race(tool, before, after, options.seconds, cases, options.core)
            else:
                ratios = race(tool, after, before, options.seconds, cases, options.core)
                ratios = {name: 1 / ratio for name, ratio in ratios.items()}
            for name, ratio in ratios.items():
                runs.setdefault(name, []).append(ratio)
        for name, values in runs.items():
            table.setdefault(name, {})[layout] = statistics.median(values)

    print(f"{'case':22}" + "".join(f"{layout:>9}" for layout in layouts) + "   median")
    slower = []
    product = 1.0
    for name, row in table.items():
        middle = statistics.median(row.values())
        product *= middle
        mark = "  slower" if middle > 1 + options.threshold else ""
        if mark:
            slower.append(name)
        cells = "".join(f"{row.get(layout, float('nan')):9.3f}" for layout in layouts)
        print(f"{name:22}{cells}   {middle:6.3f}{mark}")
    if table:
        print(f"geometric mean x{product ** (1 / len(table)):.3f} of {len(table)} cases")
    if slower:
        print(f"slower by more than {options.threshold:.0%}: {', '.join(slower)}")
        sys.exit(1)


if __name__ == "__main__":
    main()
