#!/usr/bin/env python3
"""Writes tests/original_driver.txt, the answers of the test program of the
original to command lines of the driver.

Usage: original_driver.py <pcre2test of the original>

The program must be PCRE2 of the version in upstream/. It runs in
upstream/testdata, so that the file names of the cases are those of the
test files. A case is a list of arguments and a standard input, and the
answer is the exit code, the standard output and the standard error
stream. The test `cli` of the driver gives the same cases to the driver
and compares.

A build of the original with libedit says so in its usage text, where the
port says that it is not linked with readline(). That line is replaced by
the one of a build without it. Cases whose answers depend on JIT are left
out. The argument @OUT stands for an output file, whose content counts as
standard output. The tests mask the times of -t and the like.
"""

import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "tests" / "original_driver.txt"
TESTDATA = ROOT / "upstream" / "testdata"

READLINE = b"If input is a terminal, readline() is used to read from it."
NO_READLINE = b"This version of pcre2test is not linked with readline()."

SIMPLE = b"/a(b)c/\n    abc\n    xyz\n\n/(?<n>x)+/I\n    xxx\n"
MEMORY = (
    b"/(a)(?<n>b)/\n    ab\\=memory,get=1,getall,get=n\n    ab\\=memory,copy=1\n\n"
    b"/(a)b/replace=x\n    ab\\=memory\n\n/abcd/\n    abcd\\=memory\n    abcd\\=find_limits\n\n"
    b"/abc/\n    abc\\=null_subject,callout_none\n    abc\\=callout_none\n\n"
    b"/abc/null_context\n    abc\\=null_context,memory,replace=<$0>,substitute_matched\n"
    b"    abc\\=memory,replace=<$0>,substitute_matched\n\n"
    b"/" + b"(?=" * 45 + b"a" + b")" * 45 + b"a/\n"
    b"    a\\=dfa,memory,null_context\n    a\\=dfa,null_context,callout_none\n"
)
COMMANDS = b"#pattern info\n#if !ebcdic\n/a/\n    a\n#endif\n#subject dfa\n/b|bb/\n    bb\n"
LOAD = b"#load nosuchfile\n/a/\n    a\n"
NULL_LIMITS = (
    b"/abc/\n    abc\\=find_limits,null_subject\n    \\=find_limits,null_subject\n"
    b"    abc\\=find_limits_noheap,null_subject\n\n"
    b"/a+b/\n    aab\\=find_limits,null_subject,dfa\n\n"
    b"/abc/\n    \\=null_subject,zero_terminate\n    \\=null_subject,zero_terminate,find_limits\n"
    b"    \\x00abc\\=null_subject,zero_terminate\n    \\=null_subject,zero_terminate,dfa\n"
)
# A data line that ends early leaves the showing of memory on for the next pattern.
STALE_MEMORY = b"/a/\n    a\\=memory,replace=[x]b\n\n/b/\n    b\n"
# The same for a conversion, a locale, a copy on the stack and the end of the run.
STALE_MEMORY_END = (
    b"/a/\n    a\\=memory,replace=[x]b\n\n/b/convert=glob\n\n/c/locale=C\n\n"
    b"/d/pushcopy\n\n#popcopy\n\n/e/push\n/f/pushcopy\n"
)
# A repeat that needs more memory than there is.
BIG_REPEAT = b"/a/\n    \\[" + b"a" * 4096 + b"]{2147483646}\n"

CASES = [
    ([], SIMPLE),
    (["-q"], SIMPLE),
    (["-16"], SIMPLE),
    (["-32", "-q"], SIMPLE),
    (["-help"], b""),
    (["--help"], b""),
    (["-v"], b""),
    (["--version"], b""),
    (["-vanything"], b""),
    (["-16", "-v"], b""),
    (["-x"], b""),
    (["--"], b""),
    (["-error"], b""),
    (["-error", "1,2,101"], b""),
    (["-16", "-error", "-1,0,99"], b""),
    (["-error", "1,x"], b""),
    (["-error", "99999999999"], b""),
    (["-pattern"], b""),
    (["-subject"], b""),
    (["-pattern", "INVALID"], SIMPLE),
    (["-subject", "INVALID"], SIMPLE),
    (["-pattern", "debug", "-q"], SIMPLE),
    (["-subject", "notempty,aftertext", "-q"], SIMPLE),
    (["-pattern", "info", "-subject", "dfa", "-q"], SIMPLE),
    (["-S", "1"], SIMPLE),
    (["-S", "x"], SIMPLE),
    (["-S"], SIMPLE),
    (["-b", "-q"], SIMPLE),
    (["-d", "-q"], SIMPLE),
    (["-i", "-q"], SIMPLE),
    (["-dfa", "-q"], SIMPLE),
    (["-ac", "-q"], SIMPLE),
    (["-AC", "-q"], SIMPLE),
    (["-E", "-q"], COMMANDS),
    (["-q"], COMMANDS),
    (["-E", "-q"], LOAD),
    (["-q"], LOAD),
    (["-q"], NULL_LIMITS),
    (["-q"], BIG_REPEAT),
    (["-q"], STALE_MEMORY),
    (["-q", "-16"], STALE_MEMORY),
    (["-q"], STALE_MEMORY_END),
    (["-q", "-32"], STALE_MEMORY_END),
    (["-q", "-"], SIMPLE),
    (["-q", "reallydoesnotexist"], b""),
    (["-q", "-", "reallydoesnotexist/outfile"], SIMPLE),
    (["-q", "testinput1", "reallydoesnotexist/outfile"], b""),
    (["--color=bad"], b""),
    (["--colour=xyz"], b""),
    (["-C", "linksize"], b""),
    (["-16", "-C", "linksize"], b""),
    (["-32", "-C", "linksize"], b""),
    (["-C", "unicode"], b""),
    (["-C", "newline"], b""),
    (["-C", "bsr"], b""),
    (["-C", "backslash-C"], b""),
    (["-C", "pcre2-16"], b""),
    (["-C", "nonsense"], b""),
    (["-q", "-8", "-16", "-8"], SIMPLE),
    (["-LM"], b""),
    (["-LP"], b""),
    (["-LS"], b""),
    (["-16", "-LS"], b""),
    (["-unittest"], b""),
    (["-16", "-unittest"], b""),
    (["-32", "-unittest"], b""),
    # Numbers in modifiers, which the C library reads into a long.
    (["-q"], b"/a/\n    a\\=ovector=4294967295\n    a\\=ovector=4294967294\n"
             b"    a\\=offset=4294967295\n    a\\=offset=-2\n"
             b"    a\\=callout_data=2147483647\n    a\\=callout_data=-2147483647\n"
             b"    a\\=callout_data=99999999999\n    a\\=copy=-2147483648\n"
             b"    \\[a]{2147483647}\\=ovector=1,offset=3\n    \\[a]{-3}\n"),
    (["-q"], b"/a/parens_nest_limit=-5\n    a\n\n/a\\[b]{4294967295}/expand\n\n"
             b"/a\\[b]{-4294967290}/expand,info\n"),
    (["-q", "-error", "2147483647,-2147483648"], b""),
    # Colour, in the output and in the standard error stream.
    (["--colour=always", "-q"], SIMPLE + b"/a(/\n\n/b/\n    x\\=bad\n    \\[a]{0}\n"),
    (["--color", "-q", "-error", "1,x"], b""),
    (["--color=never", "-q"], b"/a(/\n"),
    (["--color", "-pattern", "bad"], b""),
    (["--colour=always", "-q", "-x"], b""),
    (["--colour=always", "-C", "linksize"], b""),
    (["--colour=always", "-q", "-TM", "2"], b"/a/\n    a\\d\n"),
    (["--colour=always", "-q"], b"#forbid_utf\n/\\p{L}/\n    a\n\\= Expect no match\n    b\n\n/b/\n    b\n"),
    # A UTF-16 subject that starts with a low surrogate.
    (["-q", "-16"], b"/X/utf\n    \\x{dfff}\n"),
    # Timing, with the measured times left out.
    (["-t", "0"], b""),
    (["-tm", "4294967296"], b""),
    (["-TM", "-5"], b""),
    (["-q", "-t", "2"], SIMPLE),
    (["-q", "-TM", "3"], SIMPLE + b"/a/\n    a\\=replace=x\n"),
    (["-q", "-tm", "2"], b"/abc/\n    ab\\=ps,dfa\n    c\\=dfa,dfa_restart\n"),
    (["-q", "-t", "4294967294"], b"/abc/\n    abc\\=replace=X\n"),
    (["-q", "-t", ""], SIMPLE),
    (["-S", ""], b""),
    # Input in text mode, and an output file.
    (["-q"], b"/a/\r\n    a\r\n    \x1a    a\n"),
    (["-q", "-", "@OUT"], SIMPLE),
    (["-q", "testinput1", "@OUT"], b""),
    # The requests of memory, shown and failed in turn.
    (["-q"], MEMORY),
    (["-q", "-16"], MEMORY),
    (["-q", "-32", "-malloc"], MEMORY),
    (["-q", "-malloc"], MEMORY),
    (["-q", "testinputheap"], b""),
    # The helpers of RunGrepTest.bat, in the Windows build alone.
    (["-printf", r"a\\b\n%s\r\n\0\200\x", "arg"], b""),
    (["-printf", r"\400"], b""),
    (["-printf"], b""),
    (["-tr", "a", r"\101"], b"banana\r\n"),
    (["-tr", "ab", "c"], b"x"),
    (["-tr", "a"], b"x"),
    (["-fixcrlf"], b"a\r\r\nb\r\nc\r\r\rd\r\r"),
    (["-fixcrlf", "x"], b""),
]


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    program = str(pathlib.Path(sys.argv[1]).resolve())
    lines = [
        "# Answers of the test program of the original to command lines.",
        "# Written by maint/original_driver.py. Fields in hex: the arguments, each",
        "# ended by a zero, the standard input, the exit code, the standard output",
        "# and the standard error stream. An empty field is a hyphen.",
    ]
    for args, stdin in CASES:
        out_file = ROOT / "target" / "original_driver_out.txt"
        run_args = [str(out_file) if arg == "@OUT" else arg for arg in args]
        done = subprocess.run([program, *run_args], input=stdin, capture_output=True,
                              cwd=TESTDATA, check=False)
        stdout = done.stdout.replace(READLINE, NO_READLINE)
        # What goes to an output file counts as output.
        if "@OUT" in args:
            stdout += out_file.read_bytes()
            out_file.unlink()
        fields = [
            b"".join(arg.encode() + b"\0" for arg in args),
            stdin,
            str(done.returncode).encode(),
            stdout,
            done.stderr,
        ]
        hexed = [field.hex() or "-" if i != 2 else field.decode() for i, field in enumerate(fields)]
        lines.append(f"# {' '.join(args)}")
        lines.append(" ".join(hexed))
    OUTPUT.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    print(f"{len(CASES)} cases written to {OUTPUT}")


if __name__ == "__main__":
    main()
