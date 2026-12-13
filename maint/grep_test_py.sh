#!/bin/sh
# Runs RunGrepTest.py, the grep test script of the original for systems
# without a Unix shell, with a pcre2grep and a pcre2test, by default those
# of the port in their release builds. The script runs in
# target/greptest-py.
#
# Usage: maint/grep_test_py.sh [<pcre2grep> <pcre2test>]

set -u
root=$(cd "$(dirname "$0")/.." && pwd)
suffix=
[ -x "$root/target/release/pcre2grep.exe" ] && suffix=.exe
native() {
    path=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
    if command -v cygpath >/dev/null; then cygpath -m "$path"; else echo "$path"; fi
}
pcre2grep=$(native "${1:-$root/target/release/pcre2grep$suffix}")
pcre2test=$(native "${2:-$root/target/release/pcre2test$suffix}")
srcdir=$(native "$root/upstream")
export srcdir pcre2grep pcre2test
work=$root/target/greptest-py
mkdir -p "$work"
cd "$work" || exit 1
python "$srcdir/RunGrepTest.py"
