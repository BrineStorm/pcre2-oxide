#!/bin/sh
# Runs the tests of a program that uses PCRE2, once with the libraries of
# the original and once with the port in their place, on Linux. The program
# is built with the original alone. The script fails if a test gives another
# result with the port.
#
# Usage: maint/programs.sh PROGRAM [FOLDER]
# PROGRAM is grep, git, php, glib, nginx, qt, zsh, lighttpd, ugrep, varnish,
# haproxy, suricata, ripgrep or fish. The builds go to
# target/programs without a folder. The workflow programs.yml installs the
# packages that each program needs.

set -e
root=$(cd "$(dirname "$0")/.." && pwd)
program=$1
out=${2:-$root/target/programs}
mkdir -p "$out"
out=$(cd "$out" && pwd)
jobs=${JOBS:-$(nproc)}
original=$out/original
port=$out/port

if [ ! -e "$original/lib/libpcre2-8.so" ]; then
  cmake -S "$root/upstream" -B "$out/build" -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_INSTALL_PREFIX="$original" -DCMAKE_INSTALL_LIBDIR=lib \
    -DBUILD_SHARED_LIBS=ON -DBUILD_STATIC_LIBS=OFF -DPCRE2_SUPPORT_JIT=OFF \
    -DPCRE2_BUILD_PCRE2_16=ON -DPCRE2_BUILD_PCRE2_32=ON -DPCRE2_BUILD_TESTS=OFF
  cmake --build "$out/build" --parallel "$jobs"
  cmake --install "$out/build"
fi
sh "$root/maint/shared_libraries.sh" "$port"

PKG_CONFIG_PATH=$original/lib/pkgconfig
PATH=$original/bin:$PATH
export PKG_CONFIG_PATH PATH

# fetch URL TAG
fetch() {
  [ -d "$out/$program" ] || git clone -q --depth 1 --branch "$2" "$1" "$out/$program"
  cd "$out/$program"
}

# Each program has a function that builds it, one that names a file that the
# libraries of PCRE2 are linked to, and one that runs the tests and prints a
# line for each test with its result.

build_grep() {
  if [ ! -d "$out/grep" ]; then
    curl -sSfL https://ftp.gnu.org/gnu/grep/grep-3.12.tar.xz | tar -xJ -C "$out"
    mv "$out/grep-3.12" "$out/grep"
  fi
  cd "$out/grep"
  ./configure --enable-perl-regexp > configure.log
  make -j"$jobs" > make.log
}
linked_grep() { echo "$out/grep/src/grep"; }
test_grep() {
  make check -j"$jobs" > "$log" 2>&1 || true
  grep -H '^:test-result' tests/*.trs
}

build_git() {
  fetch https://github.com/git/git v2.56.1
  make -j"$jobs" USE_LIBPCRE=1 LIBPCREDIR="$original" NO_GETTEXT=1 NO_TCLTK=1 \
    NO_CURL=1 NO_RUST=1 > make.log 2>&1
}
linked_git() { echo "$out/git/git"; }
test_git() {
  cd t
  for script in $(grep -l 'PCRE\|perl-regexp' t[0-9]*.sh); do
    sh "$script" 2>> "$log" | sed -n "s/^\(not \)*ok /$script &/p"
  done
}

build_php() {
  fetch https://github.com/php/php-src php-8.6.1
  ./buildconf --force > buildconf.log
  ./configure --disable-all --enable-filter --with-external-pcre > configure.log
  make -j"$jobs" > make.log 2>&1
}
linked_php() { echo "$out/php/sapi/cli/php"; }
test_php() {
  : > results.txt
  TEST_PHP_EXECUTABLE=$out/php/sapi/cli/php sapi/cli/php run-tests.php -q -j"$jobs" \
    -W results.txt ext/pcre ext/spl ext/standard/tests ext/filter Zend/tests > "$log" 2>&1 || true
  sort results.txt
}

build_glib() {
  fetch https://github.com/GNOME/glib 2.90.2
  meson setup build --wrap-mode=nodownload -Dtests=true -Dintrospection=disabled \
    -Dman-pages=disabled > configure.log || { tail -5 configure.log; exit 1; }
  ninja -C build glib/tests/regex glib/tests/shell > make.log
}
linked_glib() { echo "$out/glib/build/glib/libglib-2.0.so.0"; }
test_glib() {
  for name in regex shell; do
    "build/glib/tests/$name" --tap 2>> "$log" | grep '^\(not \)*ok ' || true
  done
}

build_nginx() {
  fetch https://github.com/nginx/nginx release-1.31.11
  auto/configure --with-cc-opt="-I$original/include" --with-ld-opt="-L$original/lib" \
    --with-http_sub_module --with-http_secure_link_module --with-http_auth_request_module \
    --with-http_realip_module --with-stream > configure.log
  make -j"$jobs" > make.log
  if [ ! -d tests ]; then
    git clone -q https://github.com/nginx/nginx-tests tests
    git -C tests checkout -q 2f18dd3e5ba8e0123fbcae4dbb05f3f90a490e29
  fi
}
linked_nginx() { echo "$out/nginx/objs/nginx"; }
test_nginx() {
  cd tests
  for script in $(grep -lE '(location|if|server_name|rewrite|~) .*[~^$]' -- *.t); do
    TEST_NGINX_BINARY=$out/nginx/objs/nginx perl "$script" 2>> "$log" |
      sed -n "s/^\(not \)*ok /$script &/p"
  done
}

# The test of QRegularExpression in Qt, which uses the 16-bit library,
# with the Qt of the system.
build_qt() {
  version=$(pkg-config --modversion Qt6Core)
  if [ ! -d "$out/qt" ]; then
    git clone -q --depth 1 --branch "v$version" --filter=blob:none --sparse \
      https://github.com/qt/qtbase "$out/qt"
    git -C "$out/qt" sparse-checkout set tests/auto/corelib/text/qregularexpression
  fi
  cd "$out/qt/tests/auto/corelib/text/qregularexpression"
  moc=$(pkg-config --variable=libexecdir Qt6Core)/moc
  "$moc" tst_qregularexpression.cpp -o tst_qregularexpression.moc
  # shellcheck disable=SC2046
  g++ -std=c++17 -O1 -fPIC -I. tst_qregularexpression.cpp -o regular \
    $(pkg-config --cflags --libs Qt6Test Qt6Concurrent Qt6Core)
}
linked_qt() { echo "$PWD/regular"; }
test_qt() { ./regular -v1 2>> "$log" | grep '^\(PASS\|FAIL\|XFAIL\|XPASS\|SKIP\|BFAIL\)' || true; }

build_zsh() {
  fetch https://github.com/zsh-users/zsh zsh-5.9.3
  ./Util/preconfig > preconfig.log
  ./configure --enable-pcre --disable-gdbm > configure.log
  make -j"$jobs" -C Src > make.log 2>&1
}
linked_zsh() { echo "$out/zsh/Src/Modules/pcre.so"; }
test_zsh() {
  ZTST_verbose=1 make -C Test check TESTNUM=V07 2>> "$log" |
    grep -E '^Running test:|failed|successful|skipped' || true
}

build_lighttpd() {
  fetch https://github.com/lighttpd/lighttpd1.4 lighttpd-1.4.85
  meson setup build --wrap-mode=nodownload -Dwith_pcre2=true > configure.log ||
    { tail -5 configure.log; exit 1; }
  ninja -C build > make.log
}
linked_lighttpd() { echo "$out/lighttpd/build/src/lighttpd"; }
test_lighttpd() {
  meson test -C build --print-errorlogs 2>&1 | tee -a "$log" |
    sed -n 's#^ *[0-9]*/[0-9]* \(.*[^ ]\) *\(OK\|FAIL\|SKIP\|ERROR\|TIMEOUT\|EXPECTEDFAIL\|UNEXPECTEDPASS\) .*#\1 \2#p' |
    sort
  # The scripts in Perl print a line for each of their checks. One of them
  # numbers its checks in another order each time.
  sed -n 's/^\(not \)*ok [0-9]* /\1ok /p' build/meson-logs/testlog.txt | sort
}

# A clone gives the files of autoconf other times than in the release, and
# make then wants to remake them.
build_ugrep() {
  if [ ! -d "$out/ugrep" ]; then
    curl -sSfL https://github.com/Genivia/ugrep/archive/refs/tags/v7.8.5.tar.gz | tar -xz -C "$out"
    mv "$out/ugrep-7.8.5" "$out/ugrep"
  fi
  cd "$out/ugrep"
  ./configure --with-pcre2="$original" > configure.log
  make -j"$jobs" > make.log 2>&1
}
linked_ugrep() { echo "$out/ugrep/src/ugrep"; }
# The script of the tests stops at the first difference and prints it.
test_ugrep() { make test 2>> "$log" | grep -E 'libpcre2|Error|PASSED|FAILED' || true; }

# The tests of varnishtest whose VCL or expectations use a regular
# expression.
build_varnish() {
  fetch https://github.com/varnishcache/varnish-cache varnish-8.0.0
  git submodule -q update --init --depth 1
  ./autogen.sh > autogen.log 2>&1
  ./configure --disable-dependency-tracking LDFLAGS="-Wl,-rpath-link,$original/lib" > configure.log
  make -j"$jobs" > make.log 2>&1
}
linked_varnish() { echo "$out/varnish/bin/varnishd/varnishd"; }
test_varnish() {
  cd bin/varnishtest
  ./varnishtest -i -k -j"$jobs" $(grep -lE '~|regsub|regex' tests/*.vtc) 2>> "$log" |
    sed -n 's/^# *top *TEST \([^ ]*\) \(passed\|FAILED\|skipped\).*/\1 \2/p' | sort
}

# VTest, which runs the tests of HAProxy, checks answers with PCRE2 too, so
# both programs use the library under test. VTest has no releases.
build_haproxy() {
  fetch https://github.com/haproxy/haproxy v3.5.0
  make -j"$jobs" TARGET=linux-glibc USE_PCRE2=1 > make.log 2>&1
  if [ ! -x vtest/vtest ]; then
    git clone -q https://github.com/haproxytech/VTest2 vtest
    git -C vtest checkout -q b392f137c857e25a7e4a103b353219a702c8e450
    (cd vtest && C_INCLUDE_PATH=$original/include LIBRARY_PATH=$original/lib \
      make -j"$jobs" FLAGS="-O2 -s -Wall") > vtest.log 2>&1
  fi
}
linked_haproxy() { echo "$out/haproxy/haproxy"; }
test_haproxy() {
  VTEST_PROGRAM=$out/haproxy/vtest/vtest scripts/run-regtests.sh --v \
    --type default,bug,devel 2>> "$log" |
    sed -n 's/^# *top *TEST \([^ ]*\) \(passed\|FAILED\|skipped\).*/\1 \2/p' | sort
}

# The release has the crates of Rust that a clone would download, and
# suricata-verify runs rules with the keyword pcre on recorded traffic.
build_suricata() {
  if [ ! -d "$out/suricata" ]; then
    curl -sSfL https://www.openinfosecfoundation.org/download/suricata-8.0.9.tar.gz | tar -xz -C "$out"
    mv "$out/suricata-8.0.9" "$out/suricata"
  fi
  cd "$out/suricata"
  [ -d suricata-verify ] ||
    git clone -q --depth 1 --branch suricata-8.0.9 https://github.com/OISF/suricata-verify
  ./configure LDFLAGS="-Wl,-rpath-link,$original/lib" > configure.log
  make -j"$jobs" > make.log 2>&1
}
linked_suricata() { echo "$out/suricata/src/suricata"; }
test_suricata() {
  python3 suricata-verify/run.py -j"$jobs" 2>> "$log" |
    sed -n 's/^===> \([^:]*\): \(OK\|FAILED\|SKIPPED\).*/\1 \2/p' | sort
}

# PCRE2_SYS_STATIC=0 makes the crate pcre2-sys link the library that
# pkg-config finds in place of the copy of PCRE2 that it has inside.
build_ripgrep() {
  fetch https://github.com/BurntSushi/ripgrep 16.0.0
  PCRE2_SYS_STATIC=0 cargo test -q --workspace --features pcre2 --no-run > make.log 2>&1
}
linked_ripgrep() { echo "$out/ripgrep/target/debug/rg"; }
test_ripgrep() {
  PCRE2_SYS_STATIC=0 cargo test --workspace --features pcre2 2>> "$log" |
    sed -n 's/^test \(.*\) \.\.\. \(ok\|FAILED\|ignored\)$/\1 \2/p' | sort
}

# The regular expressions of fish go through the library of 32 bits.
build_fish() {
  fetch https://github.com/fish-shell/fish-shell 4.9.3
  PCRE2_SYS_STATIC=0 cargo test -q --workspace --no-run > make.log 2>&1
  PCRE2_SYS_STATIC=0 cargo build -q --workspace >> make.log 2>&1
}
linked_fish() { echo "$out/fish/target/debug/fish"; }
test_fish() {
  PCRE2_SYS_STATIC=0 cargo test --workspace 2>> "$log" |
    sed -n 's/^test \(.*\) \.\.\. \(ok\|FAILED\|ignored\)$/\1 \2/p' | sort
  # The checks through tmux wait for the terminal by time, and some of them
  # fail now and then with either library.
  python3 tests/test_driver.py target/debug $(ls tests/checks/*.fish | grep -v /tmux-) 2>> "$log" |
    sed 's/\x1b\[[0-9;]*m//g' |
    sed -n 's/^\([^ ]*\) *\(PASSED\|FAILED\|SKIPPED\).*/\1 \2/p' | sort
}

"build_$program"
linked=$("linked_$program")
for which in original port; do
  libraries=$original/lib
  [ "$which" = original ] || libraries=$port
  log=$out/$program-$which.log
  : > "$log"
  if ! LD_LIBRARY_PATH=$libraries ldd "$linked" | grep "=> $libraries/libpcre2"; then
    echo "$program does not run with the libraries in $libraries"
    exit 1
  fi
  (
    LD_LIBRARY_PATH=$libraries
    export LD_LIBRARY_PATH
    "test_$program"
  ) > "$out/$program-$which.txt"
  echo "$which: $(wc -l < "$out/$program-$which.txt") results"
done
[ -s "$out/$program-original.txt" ] || { echo "No test ran"; exit 1; }
if diff "$out/$program-original.txt" "$out/$program-port.txt"; then
  echo "The tests of $program give the same results with the port"
else
  exit 1
fi
