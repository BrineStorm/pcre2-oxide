#!/bin/sh
# Runs testinput3, the tests of a French locale, through the test program of
# the original and the driver on Linux, in all three widths, and compares the
# outputs. Under WSL from the root of the project:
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
f=testinput3
for b in 8 16 32; do
  opt=""; [ $b != 8 ] && opt="-$b"
  target/wsl/orig/pcre2test -q $opt $td/$f $out/o-$b
  target/wsl/release/pcre2test -q $opt $td/$f $out/p-$b
  if cmp -s $out/o-$b $out/p-$b; then
    echo "$b bits: same as the original"
  else
    echo "$b bits: DIFFERS"
    diff $out/o-$b $out/p-$b | head -10
    status=1
  fi
done
exit $status
