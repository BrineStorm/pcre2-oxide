#!/bin/sh
# Runs RunTest.bat, the test script of the original for Windows, with a
# test program, by default the driver of the port in its release build.
# The script runs in target/runtest and writes its outputs there.
#
# Usage: maint/run_test_bat.sh [<pcre2test>] [<test numbers>...]

set -u
root=$(cd "$(dirname "$0")/.." && pwd)
program=${1:-$root/target/release/pcre2test.exe}
program=$(cygpath -w "$(cd "$(dirname "$program")" && pwd)/$(basename "$program")")
[ $# -gt 0 ] && shift
work=$root/target/runtest
mkdir -p "$work"
cd "$work" || exit 1
srcdir=$(cygpath -w "$root/upstream")
# cmd reads the variables of the environment.
export srcdir pcre2test="$program"
MSYS_NO_PATHCONV=1 cmd /c "$(cygpath -w "$root/upstream/RunTest.bat")" "$@"
