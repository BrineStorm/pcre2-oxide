#!/bin/sh
# Builds the archive of a release for a target and checks it with a program
# in C. It has the libraries with the headers of the original, and pcre2grep.
#
# Usage: maint/release_archive.sh TARGET [FOLDER]
# The folder upstream has the original. The archive goes to target/archives
# without a folder. A target for Linux ends with -linux-gnu and also needs the
# musl target of its machine, as its pcre2grep is static.

set -e
root=$(cd "$(dirname "$0")/.." && pwd)
target=$1
out=${2:-$root/target/archives}
mkdir -p "$out"
out=$(cd "$out" && pwd)
cd "$root"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' crates/pcre2/Cargo.toml)
original=$(sed -n 's/^#define PCRE2_M[AI][JN]OR  *\([0-9]*\).*/\1/p' upstream/src/pcre2.h.generic | paste -s -d . -)
name=pcre2-oxide-$version-$target
kit=$out/$name
if [ -e "$kit" ]; then
  echo "$kit is already there" >&2
  exit 1
fi
mkdir -p "$kit/bin" "$kit/lib" "$kit/include"

export CARGO_PROFILE_RELEASE_STRIP=true
cp upstream/src/pcre2.h.generic "$kit/include/pcre2.h"
cp upstream/src/pcre2posix.h "$kit/include/"
cp LICENCE.md AUTHORS.md CHANGELOG.md "$kit/"
cp crates/pcre2-dll/LICENCE-UNICODE.md crates/pcre2grep/LICENCE-*.md "$kit/"

# build PACKAGE TARGET FILE FOLDER
build() {
  cargo build --release --target "$2" -p "$1"
  cp "target/$2/release/$3" "$kit/$4/"
}

libraries=-lpcre2
rpath=-Wl,-rpath,$kit/lib
case $target in
  *-linux-gnu)
    build pcre2grep "${target%gnu}musl" pcre2grep bin
    sh maint/shared_libraries.sh "$out/shared-$target"
    cp -P "$out/shared-$target"/*.so* "$kit/lib/"
    mkdir "$kit/lib/pkgconfig"
    for part in 8 16 32 posix; do
      sed -e 's|@prefix@|${pcfiledir}/../..|' -e 's|@exec_prefix@|${prefix}|' \
        -e 's|@libdir@|${prefix}/lib|' -e 's|@includedir@|${prefix}/include|' \
        -e "s|@PCRE2_PKGCONFIG_VERSION@|$original|" -e 's|@[A-Z_0-9a-z]*@||g' \
        "upstream/libpcre2-$part.pc.in" > "$kit/lib/pkgconfig/libpcre2-$part.pc"
    done
    libraries=$(PKG_CONFIG_PATH=$kit/lib/pkgconfig pkg-config --libs --cflags libpcre2-8)
    ;;
  *-windows-gnu)
    build pcre2grep "$target" pcre2grep.exe bin
    build pcre2-oxide-sys-cdylib "$target" pcre2.dll bin
    cp "target/$target/release/libpcre2.dll.a" "$kit/lib/"
    rpath=
    ;;
  *-apple-darwin)
    build pcre2grep "$target" pcre2grep bin
    build pcre2-oxide-sys-cdylib "$target" libpcre2.dylib lib
    install_name_tool -id @rpath/libpcre2.dylib "$kit/lib/libpcre2.dylib"
    codesign --force --sign - "$kit/lib/libpcre2.dylib"
    ;;
  *)
    echo "No archive for $target" >&2
    exit 1
    ;;
esac

# The example of the original finds two matches with the library of the
# archive, and pcre2grep finds a line.
demo=$out/demo-$target
# shellcheck disable=SC2086
${CC:-cc} -o "$demo" upstream/src/pcre2demo.c -I"$kit/include" -L"$kit/lib" $libraries $rpath
PATH=$kit/bin:$PATH "$demo" -g 'b(\d)' 'a b1 b2' > "$demo.txt"
grep -q 'Match succeeded again at offset 5' "$demo.txt"
test "$(printf 'one\ntwo 22\n' | "$kit/bin/pcre2grep" '\d{2}')" = 'two 22'

cd "$out"
case $target in
  *-windows-*)
    archive=$name.zip
    7z a -bd -tzip "$archive" "$name" > "$name.log"
    ;;
  *)
    archive=$name.tar.gz
    tar -czf "$archive" "$name"
    ;;
esac
if command -v sha256sum > sha256.log; then
  sha256sum "$archive" > "$archive.sha256"
else
  shasum -a 256 "$archive" > "$archive.sha256"
fi
cat "$archive.sha256"
