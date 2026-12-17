#!/bin/sh
# Builds the port as the four shared libraries of the original for Linux,
# libpcre2-8.so.0, libpcre2-16.so.0, libpcre2-32.so.0 and libpcre2-posix.so.3,
# with their names and the versions of their symbols. A program that was
# built with the original runs with them instead, for example with
# LD_LIBRARY_PATH set to their folder.
#
# Usage: maint/shared_libraries.sh [FOLDER]
# The libraries go to target/shared without a folder.

set -e
root=$(cd "$(dirname "$0")/.." && pwd)
out=${1:-$root/target/shared}
mkdir -p "$out"
out=$(cd "$out" && pwd)
cd "$root"

CARGO_PROFILE_RELEASE_LTO=true CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 \
  cargo rustc --release -p pcre2-oxide-sys --crate-type staticlib
archive=${CARGO_TARGET_DIR:-$root/target}/release/libpcre2_oxide_sys.a

# link NAME SONAME REVISION
link() {
  roots=$(sed -n 's/^ *\(pcre2_[a-z0-9_]*\);$/-Wl,-u,\1/p' "$out/$1.sym")
  # shellcheck disable=SC2086
  ${CC:-cc} -shared -o "$out/$2.$3" $roots "$archive" \
    -Wl,--version-script="$out/$1.sym" -Wl,-soname,"$2" \
    -Wl,--gc-sections -Wl,-s -Wl,-z,relro,-z,now -Wl,--as-needed \
    -lgcc_s -lpthread -lm -ldl -lc
  ln -sf "$2.$3" "$out/$2"
  ln -sf "$2" "$out/$1.so"
}

# The numbers are those of the original in configure.ac.
for width in 8 16 32; do
  sed "s/@WIDTH@/$width/" maint/symbols/libpcre2.sym > "$out/libpcre2-$width.sym"
  link "libpcre2-$width" "libpcre2-$width.so.0" 17.0
done
cp maint/symbols/libpcre2-posix.sym "$out/libpcre2-posix.sym"
link libpcre2-posix libpcre2-posix.so.3 0.10
