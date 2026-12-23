"""narrow_fuzz.py <original 8-bit library> <port library> [--minutes M] [--seed S] [--jobs N]:
runs the narrow fuzzers of this folder, each over one part of the matcher, and collects what
they find. The fuzzers of fixed families of patterns run once. The random ones run with new
seeds until the minutes are over.

A run that finds a difference, crashes or hangs is written to target/fuzz/narrow.txt with its
command and its output, and the script exits with 1."""
import argparse
import concurrent.futures
import os
import pathlib
import subprocess
import sys
import time

HERE = pathlib.Path(__file__).resolve().parent
FINDINGS = HERE.parent / "target" / "fuzz" / "narrow.txt"
FAMILIES = [["repeat_fuzz.py", "8"], ["repeat_fuzz.py", "16"], ["repeat_fuzz.py", "32"], ["used_fuzz.py"]]
FAMILIES += [["lookahead_fuzz.py", family] for family in ("places", "after", "limits", "accept", "room")]
RANDOM = ["match_fuzz.py", "group_fuzz.py", "substitute_fuzz.py", "needle_fuzz.py"]
CASES = "40000"
# A run of a random fuzzer takes seconds, and the largest family two minutes.
HANG = 900


def run(libraries, script, arguments):
    command = [script, *libraries, *arguments]
    print("start", script, *arguments, flush=True)
    try:
        done = subprocess.run([sys.executable, str(HERE / script), *command[1:]], stdout=subprocess.PIPE,
                              stderr=subprocess.STDOUT, timeout=HANG)
        code, output = done.returncode, done.stdout
    except subprocess.TimeoutExpired as hang:
        code, output = "hang", hang.stdout or b""
    return command, code, output.decode("utf-8", "backslashreplace")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("original")
    parser.add_argument("port")
    parser.add_argument("--minutes", type=float, default=0)
    parser.add_argument("--seed", type=int, default=int(time.time()))
    parser.add_argument("--jobs", type=int, default=os.cpu_count() or 1)
    options = parser.parse_args()
    libraries = [str(pathlib.Path(path).resolve()) for path in (options.original, options.port)]
    end = time.monotonic() + options.minutes * 60
    seed, found, pending = options.seed, 0, set()
    # The families stand at the end, as the list is taken from there.
    todo = [(script, [str(seed), CASES]) for script in RANDOM]
    todo += [(family[0], family[1:]) for family in reversed(FAMILIES)]
    FINDINGS.parent.mkdir(parents=True, exist_ok=True)
    FINDINGS.unlink(missing_ok=True)
    with concurrent.futures.ThreadPoolExecutor(options.jobs) as pool:
        while todo or pending:
            while todo and len(pending) < options.jobs:
                pending.add(pool.submit(run, libraries, *todo.pop()))
            done, pending = concurrent.futures.wait(pending, return_when=concurrent.futures.FIRST_COMPLETED)
            for future in done:
                command, code, output = future.result()
                last = output.strip().rsplit("\n", 1)[-1]
                print(" ".join([command[0], *command[3:]]), "exit", code, last, flush=True)
                if code != 0:
                    found += 1
                    with FINDINGS.open("a", encoding="utf-8", newline="\n") as file:
                        file.write(f"{' '.join(command)}\nexit {code}\n{output}\n\n")
            while len(todo) + len(pending) < options.jobs and time.monotonic() < end:
                seed += 1
                todo.append((RANDOM[seed % len(RANDOM)], [str(seed), CASES]))
    print(f"{found} runs with findings")
    sys.exit(1 if found else 0)


main()
