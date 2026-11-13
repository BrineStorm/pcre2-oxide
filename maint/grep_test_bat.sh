#!/bin/sh
# Runs RunGrepTest.bat, the grep test script of the original for Windows,
# with a pcre2grep and a pcre2test, by default those of the port in their
# release builds. The script runs in target/greptest-bat.
#
# Usage: maint/grep_test_bat.sh [<pcre2grep> <pcre2test>]

set -u
root=$(cd "$(dirname "$0")/.." && pwd)
windows() {
    cygpath -w "$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
}
grep=$(windows "${1:-$root/target/release/pcre2grep.exe}")
test=$(windows "${2:-$root/target/release/pcre2test.exe}")
work=$root/target/greptest-bat
mkdir -p "$work"
cd "$work" || exit 1
srcdir=$(cygpath -w "$root/upstream")
# cmd reads the variables of the environment.
export srcdir pcre2grep="$grep" pcre2test="$test"
MSYS_NO_PATHCONV=1 cmd /c "$(cygpath -w "$root/upstream/RunGrepTest.bat")"
