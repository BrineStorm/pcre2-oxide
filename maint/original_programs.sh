#!/bin/sh
# Runs the C programs of the original with the port as their library, on
# Linux. The programs are pcre2test, pcre2grep and pcre2posix_test, and the
# tests are the RunTest and RunGrepTest scripts of the original. The check
# compares the symbols of the libraries with the lists of the original too,
# and the results of the C interface through maint/abi_check.py.
#
# Usage: maint/original_programs.sh [FOLDER]
# The builds go to target/original without a folder. Building needs cmake
# and a C compiler, and the original in upstream.

set -e
root=$(cd "$(dirname "$0")/.." && pwd)
upstream=$root/upstream
out=${1:-$root/target/original}
mkdir -p "$out/run"
out=$(cd "$out" && pwd)

# pcre2test writes into the match context behind the interface. The context
# of the port has the fields of a build with JIT, which is how the original
# is usually packaged, so the program gets a header with these fields.
mkdir -p "$out/src"
cp "$upstream"/src/*.c "$upstream"/src/*.h "$out/src"
awk '/^typedef struct pcre2_real_match_context/ { context = 1 }
     /^} pcre2_real_match_context/ { context = 0 }
     context && /^#(ifdef SUPPORT_JIT|endif)/ { next }
     { print }' \
  "$upstream/src/pcre2_intmodedep.h" > "$out/src/pcre2_intmodedep.h"

cmake -S "$upstream" -B "$out/build" -DCMAKE_BUILD_TYPE=Release \
  -DBUILD_SHARED_LIBS=ON -DBUILD_STATIC_LIBS=OFF -DPCRE2_SUPPORT_JIT=OFF \
  -DPCRE2_BUILD_PCRE2_16=ON -DPCRE2_BUILD_PCRE2_32=ON > "$out/cmake.log"
cmake --build "$out/build" --parallel "${JOBS:-4}" > "$out/build.log"
sh "$root/maint/shared_libraries.sh" "$out/port"
${CC:-cc} -O2 -D_GNU_SOURCE -DHAVE_CONFIG_H -I"$out/build" -I"$out/build/interface" \
  -I"$out/build/src" "$out/src/pcre2test.c" -o "$out/pcre2test" \
  -L"$out/port" -lpcre2-posix -lpcre2-8 -lpcre2-16 -lpcre2-32

failed=
check() {
  echo "== $1"
  shift
  "$@" || failed=yes
}

symbols() {
  nm -D --defined-only --with-symbol-versions "$out/port/$1" |
    sed -n 's/^[0-9a-f]* T /T /p' | sort > "$out/symbols"
  grep '^T' "$upstream/maint/manifest-$2" | sort | diff - "$out/symbols"
}
for width in 8 16 32; do
  check "Symbols of libpcre2-$width" symbols "libpcre2-$width.so.0" "libpcre2-$width.so"
done
check "Symbols of libpcre2-posix" symbols libpcre2-posix.so.3 libpcre2-posix.so

check "C interface" python3 "$root/maint/abi_check.py" "$out/port" "$out/build"

LD_LIBRARY_PATH=$out/port
srcdir=$upstream
pcre2test=$out/pcre2test
pcre2grep=$out/build/pcre2grep
export LD_LIBRARY_PATH srcdir pcre2test pcre2grep
for program in "$pcre2test" "$pcre2grep" "$out/build/pcre2posix_test"; do
  ldd "$program" | grep libpcre2 > "$out/ldd" || { echo "$program has no libpcre2"; exit 1; }
  if grep -v "$out/port/" "$out/ldd"; then
    echo "$program does not run with the port"
    exit 1
  fi
done
cd "$out/run"
check "pcre2posix_test of the original" "$out/build/pcre2posix_test"
check "RunTest of the original" sh "$upstream/RunTest"
check "RunGrepTest of the original" sh "$upstream/RunGrepTest"
[ -z "$failed" ] || { echo "Failed, see above"; exit 1; }
