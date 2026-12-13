#!/bin/sh
# Runs RunTest.py, the test script of the original for systems without a
# Unix shell, with a test program, by default the driver of the port in its
# release build. The script runs in target/runtest and writes its outputs
# there.
#
# Usage: maint/run_test_py.sh [<pcre2test>] [<argument of the script>...]

set -u
root=$(cd "$(dirname "$0")/.." && pwd)
suffix=
[ -x "$root/target/release/pcre2test.exe" ] && suffix=.exe
native() {
    path=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
    if command -v cygpath >/dev/null; then cygpath -m "$path"; else echo "$path"; fi
}
pcre2test=$(native "${1:-$root/target/release/pcre2test$suffix}")
[ $# -gt 0 ] && shift
srcdir=$(native "$root/upstream")
export srcdir pcre2test
work=$root/target/runtest
mkdir -p "$work"
cd "$work" || exit 1
python "$srcdir/RunTest.py" "$@"
