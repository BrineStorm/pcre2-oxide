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
# `pwd -W`. The callouts of the tests run /bin/echo, which the copy finds
# where Git for Windows has it, and the last tests read /dev/null, which is
# NUL for Windows.
if [ -x "$root/target/$profile/pcre2grep.exe" ]; then
  suffix=.exe
  root=$(cd "$root" && pwd -W)
  echo=$(cygpath -m /usr/bin/echo)
  export MSYS_NO_PATHCONV=1 MSYS2_ARG_CONV_EXCL='*'
  sed -e 's/^builddir=`pwd`$/builddir=`pwd -W`/' \
      -e "s#/bin/echo#$echo#g" \
      -e 's#^\(checkspecial .*\)/dev/null#\1NUL#' \
      "$script" >"$root/target/greptest/RunGrepTest"
  script="$root/target/greptest/RunGrepTest"
fi
bin="$root/target/$profile"

cd "$root/target/greptest" || exit 2
pcre2grep="$bin/pcre2grep$suffix" pcre2test="$bin/pcre2test$suffix" \
  srcdir="$root/upstream" sh "$script"
