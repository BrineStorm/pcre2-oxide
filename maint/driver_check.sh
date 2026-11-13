#!/bin/sh
# Runs every test file of the original through the test program of the
# original and through the driver of the port, in the three widths, and
# reports the files whose outputs or exit codes differ.
#
# Usage: maint/driver_check.sh <pcre2test of the original> [<driver of the port> [<option>...]]
#
# The options after the two programs go to both, such as --colour=always.
#
# The original must be the same version as upstream/, built without JIT
# or run on files that do not depend on it. The driver defaults to the
# release build. Outputs go to target/driver_check.

set -u
original=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
root=$(cd "$(dirname "$0")/.." && pwd)
port=${2:-$root/target/release/pcre2test}
port=$(cd "$(dirname "$port")" && pwd)/$(basename "$port")
shift $(($# < 2 ? $# : 2))
out=$root/target/driver_check
mkdir -p "$out"
cd "$root/upstream/testdata" || exit 1

failed=0
compare() {
    width=$1 name=$2
    shift 2
    "$original" -q "$@" "-$width" "$name" "$out/$name-$width.original" 2>"$out/$name-$width.original.err"
    original_rc=$?
    "$port" -q "$@" "-$width" "$name" "$out/$name-$width.port" 2>"$out/$name-$width.port.err"
    port_rc=$?
    if [ $original_rc -ne $port_rc ] ||
        ! cmp -s "$out/$name-$width.original" "$out/$name-$width.port" ||
        ! cmp -s "$out/$name-$width.original.err" "$out/$name-$width.port.err"; then
        echo "differs: -$width $name (exit $original_rc and $port_rc)"
        failed=1
    fi
}

for name in testinput1 testinput2 testinput3 wintestinput3 testinput4 testinput5 \
    testinput6 testinput7 testinput8 testinput9 testinput10 testinput14 testinput15 \
    testinput18 testinput19 testinput20 testinput21 testinput22 testinput24 testinput25 \
    testinput26 testinput27; do
    compare 8 "$name" "$@"
done
for width in 16 32; do
    for name in testinput1 testinput2 testinput3 wintestinput3 testinput4 testinput5 \
        testinput6 testinput7 testinput8 testinput11 testinput12 testinput13 testinput14 \
        testinput15 testinput20 testinput21 testinput22 testinput24 testinput25 testinput26 \
        testinput27; do
        compare "$width" "$name" "$@"
    done
done
[ $failed -eq 0 ] && echo "all outputs are the same"
exit $failed
