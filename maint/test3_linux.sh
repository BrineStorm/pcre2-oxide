#!/bin/sh
# Runs testinput3 and wintestinput3, the tests of a French locale, through the
# test program of the original and the driver on Linux, in all three widths,
# and compares the outputs. Under WSL from the root of the project:
#   localedef -i fr_FR -f ISO-8859-1 fr_FR          (as root, once)
#   CARGO_TARGET_DIR=target/wsl cargo build --release -p pcre2test
#   cmake -S upstream -B target/wsl/orig -DPCRE2_BUILD_PCRE2_16=ON \
#     -DPCRE2_BUILD_PCRE2_32=ON -DPCRE2_SUPPORT_JIT=OFF -DCMAKE_BUILD_TYPE=Release
#   cmake --build target/wsl/orig --target pcre2test
#   sh maint/test3_linux.sh
cd "$(dirname "$0")/.." || exit 1
td=upstream/testdata
out=target/wsl/t3
mkdir -p $out
status=0
for f in testinput3 wintestinput3; do
  for b in 8 16 32; do
    opt=""; [ $b != 8 ] && opt="-$b"
    target/wsl/orig/pcre2test -q $opt $td/$f $out/o-$f-$b
    target/wsl/release/pcre2test -q $opt $td/$f $out/p-$f-$b
    if cmp -s $out/o-$f-$b $out/p-$f-$b; then
      echo "$f, $b bits: same as the original"
    else
      echo "$f, $b bits: DIFFERS"
      diff $out/o-$f-$b $out/p-$f-$b | head -10
      status=1
    fi
  done
done
exit $status
