#!/bin/sh
# Runs the RunGrepTest script of the original with the pcre2grep and the
# pcre2test of the port, built by `cargo build`. The script prints the
# differences from the expected output and stops at the first file with
# any. Its temporary files go to target/greptest.
#
# Usage: maint/grep_test.sh [debug|release]

root=$(cd "$(dirname "$0")/.." && pwd)
profile=${1:-debug}
suffix=
script="$root/upstream/RunGrepTest"
mkdir -p "$root/target/greptest"

# Git for Windows turns arguments such as "/" into Windows paths for
# programs that are not its own. With that turned off, the paths of the
# script have to be Windows paths, which a copy of the script gets from
# `pwd -W`. The callouts of the tests run echo, which the copy takes from
# where Git for Windows has it instead of a search of PATH, whose folders
# are not Windows paths. The last tests read /dev/null, which is
# NUL for Windows. The script takes a path that does not start with / as
# relative to its folder, so a Windows path with a drive counts as absolute
# too. Lines of the output end with CRLF on Windows, after a CR that a
# test prints, so the comparison ignores white space at their ends, as the
# script of 10.49 did. The last UTF-8 test searches such output again, so
# its search splits lines at CRLF.
#
# On Windows a callout joins the arguments of a program into one command
# line, and the program splits it again at white space. The newline at the
# end of the argument of Test 4 of the callouts is lost there, as with the
# original built for Windows, so the expected output of that test loses the
# empty line after each line of echo. The command line is also in the ANSI
# code page, which echo reads as such, so the UTF-8 bytes of the argument
# of the UTF-8 test come back converted from that code page.
if [ -x "$root/target/$profile/pcre2grep.exe" ]; then
  suffix=.exe
  acp=$(reg query 'HKLM\SYSTEM\CurrentControlSet\Control\Nls\CodePage' //v ACP |
    awk '/ACP/ { print $3 }')
  broken=$(printf '0:\302\246' | iconv -f "CP$acp" -t UTF-8)
  root=$(cd "$root" && pwd -W)
  echo=$(cygpath -m /usr/bin/echo)
  export MSYS_NO_PATHCONV=1 MSYS2_ARG_CONV_EXCL='*'
  for name in grepoutputC grepoutputCU; do
    awk -v broken="$broken" '
      /^--- Test / { echoed = ($0 == "--- Test 4 ---" && FILENAME ~ /C$/) ||
                              ($0 == "--- Test 2 ---" && FILENAME ~ /CU$/) }
      echoed && last ~ /^0:/ && $0 == "" { last = $0; next }
      echoed && $0 == "0:\302\246" { $0 = broken }
      { last = $0; print }' \
      "$root/upstream/testdata/$name" >"$root/target/greptest/$name"
  done
  sed -e 's/^builddir=`pwd`$/builddir=`pwd -W`/' \
      -e 's#^  /\*) ;;$#  /*|?:/*) ;;#' \
      -e 's/cf="diff -u"$/cf="diff -ub"/' \
      -e "s/-u -q '^/-u -q -N ANYCRLF '^/" \
      -e "s#^  echo_prog=/bin/echo\$#  echo_prog='$echo'#" \
      -e 's/^  for dir in \$PATH; do$/  for dir in; do/' \
      -e 's#^\(checkspecial .*\)/dev/null#\1NUL#' \
      -e 's#"\$srcdir/testdata/\(grepoutputCU*\)" testtrygrep#"'"$root"'/target/greptest/\1" testtrygrep#' \
      "$script" >"$root/target/greptest/RunGrepTest"
  script="$root/target/greptest/RunGrepTest"
fi
bin="$root/target/$profile"

cd "$root/target/greptest" || exit 2
pcre2grep="$bin/pcre2grep$suffix" pcre2test="$bin/pcre2test$suffix" \
  srcdir="$root/upstream" sh "$script"
