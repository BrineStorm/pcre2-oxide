#!/bin/sh
# Compares the memory of the test program of the original with the library
# of the original and with the port as its library, on Linux. Each test file
# of the original runs in each width under the DHAT tool of valgrind, which
# counts the peak and the total of the heap, and once more for the peak
# resident size. A file in a width that it was not written for gives errors
# with both libraries, so the count still compares the same work. The
# output is a table in Markdown with the ratio of the port to the original
# and the geometric mean of each ratio.
#
# Usage: maint/memory.sh [FOLDER]
# FOLDER is the one of maint/original_programs.sh, target/original by
# default, which must have run before. Needs valgrind and GNU time.

set -e
root=$(cd "$(dirname "$0")/.." && pwd)
out=${1:-$root/target/original}
out=$(cd "$out" && pwd)
testdata=$root/upstream/testdata
run=$out/memory
mkdir -p "$run"
cd "$run"

# measure NAME PROGRAM LIBRARIES WIDTH INPUT
# Sets peak, total and rss, and writes the output of the program to NAME.out.
measure() {
  LD_LIBRARY_PATH=$3 valgrind --tool=dhat --dhat-out-file=/dev/null \
    "$2" -q "-$4" "$5" "$1.out" > /dev/null 2> "$1.dhat" || true
  peak=$(sed -n 's/.*At t-gmax: *\([0-9,]*\) bytes.*/\1/p' "$1.dhat" | tr -d ,)
  total=$(sed -n 's/.*Total: *\([0-9,]*\) bytes.*/\1/p' "$1.dhat" | tr -d ,)
  LD_LIBRARY_PATH=$3 /usr/bin/time -f %M -o "$1.time" \
    "$2" -q "-$4" "$5" "$1.rss" > /dev/null 2>&1 || true
  rss=$(tail -n 1 "$1.time")
}

ratio() { awk -v a="$1" -v b="$2" 'BEGIN { if (a > 0) printf "%.2f", b / a; else print "-" }'; }

echo "| File | Width | Peak heap, C | Peak heap, port | Port/C | Heap total, C | Heap total, port | Port/C | Peak RSS KiB, C | Peak RSS KiB, port | Port/C |"
echo "|---|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|"
: > ratios
for input in "$testdata"/testinput*; do
  name=$(basename "$input")
  for width in 8 16 32; do
    measure c "$out/build/pcre2test" "$out/build" "$width" "$input"
    cp=$peak ct=$total cr=$rss
    measure port "$out/pcre2test" "$out/port" "$width" "$input"
    note=
    cmp -s c.out port.out || note=" (other output)"
    p=$(ratio "$cp" "$peak") t=$(ratio "$ct" "$total") r=$(ratio "$cr" "$rss")
    echo "| $name$note | $width | $cp | $peak | $p | $ct | $total | $t | $cr | $rss | $r |"
    [ -n "$note" ] || echo "$p $t $r" >> ratios
  done
done
awk '$1 != "-" && $2 != "-" && $3 != "-" { n++; p += log($1); t += log($2); r += log($3) }
  END { if (n) printf "| Geometric mean of %d runs | | | | %.2f | | | %.2f | | | %.2f |\n", n, exp(p / n), exp(t / n), exp(r / n) }' ratios
