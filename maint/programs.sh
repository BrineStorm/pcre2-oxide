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

# unpack URL SHA256 FOLDER: the archive at URL, checked, as $out/$program.
unpack() {
  [ ! -d "$out/$program" ] || return 0
  curl -sSfL "$1" -o "$out/$program.archive"
  echo "$2  $out/$program.archive" | sha256sum -c --quiet
  tar -xf "$out/$program.archive" -C "$out"
  mv "$out/$3" "$out/$program"
  rm "$out/$program.archive"
}

# fetch URL TAG
fetch() {
  [ -d "$out/$program" ] || git clone -q --depth 1 --branch "$2" "$1" "$out/$program"
  cd "$out/$program"
}

# Each program has a function that builds it, one that names a file that the
# libraries of PCRE2 are linked to, and one that runs the tests and prints a
# line for each test with its result.

build_grep() {
  unpack https://ftp.gnu.org/gnu/grep/grep-3.12.tar.xz \
    2649b27c0e90e632eadcd757be06c6e9a4f48d941de51e7c0f83ff76408a07b9 grep-3.12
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
  ZTST_verbose=1 make -C Test check TESTNUM=V07 2>> "$log" | tee -a "$log" |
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
  unpack https://github.com/Genivia/ugrep/archive/refs/tags/v7.8.5.tar.gz \
    f080ab6cd9d96a5357570cb60a99e09ebe5eef11cf322c35373dbe815378a1f2 ugrep-7.8.5
  cd "$out/ugrep"
  ./configure --with-pcre2="$original" > configure.log
  make -j"$jobs" > make.log 2>&1
}
linked_ugrep() { echo "$out/ugrep/src/ugrep"; }
# The script of the tests stops at the first difference and prints it.
test_ugrep() { make test 2>> "$log" | tee -a "$log" | grep -E 'libpcre2|Error|PASSED|FAILED' || true; }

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
  ./varnishtest -i -k -j"$jobs" $(grep -lE '~|regsub|regex' tests/*.vtc) 2>> "$log" | tee -a "$log" |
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
    --type default,bug,devel 2>> "$log" | tee -a "$log" |
    sed -n 's/^# *top *TEST \([^ ]*\) \(passed\|FAILED\|skipped\).*/\1 \2/p' | sort
}

# The release has the crates of Rust that a clone would download, and
# suricata-verify runs rules with the keyword pcre on recorded traffic.
build_suricata() {
  unpack https://www.openinfosecfoundation.org/download/suricata-8.0.9.tar.gz \
    fcf4f12278cce0670633b91c9dd87b73d1939cdc86a08572e0f7632d56dcf518 suricata-8.0.9
  cd "$out/suricata"
  [ -d suricata-verify ] ||
    git clone -q --depth 1 --branch suricata-8.0.9 https://github.com/OISF/suricata-verify
  ./configure --with-libpcre2-includes="$original/include" \
    --with-libpcre2-libraries="$original/lib" LDFLAGS="-Wl,-rpath-link,$original/lib" > configure.log
  make -j"$jobs" > make.log 2>&1
}
linked_suricata() { echo "$out/suricata/src/suricata"; }
# Its threads print at once, and two results sometimes share a line. A failed
# check prints a line of its own.
test_suricata() {
  python3 suricata-verify/run.py -j"$jobs" 2>> "$log" | tee -a "$log" |
    grep -o '===> [^:]*: \(OK\|FAILED\|SKIPPED\|Sub test #[0-9]*: FAIL\)' |
    sed 's/^===> \([^:]*\): \(Sub test .*\|FAILED\)$/\1 FAILED/; s/^===> \([^:]*\): /\1 /' |
    sort -u
}

# PCRE2_SYS_STATIC=0 makes the crate pcre2-sys link the library that
# pkg-config finds in place of the copy of PCRE2 that it has inside.
build_ripgrep() {
  fetch https://github.com/BurntSushi/ripgrep 16.0.0
  PCRE2_SYS_STATIC=0 cargo test -q --locked --workspace --features pcre2 --no-run > make.log 2>&1
}
linked_ripgrep() { echo "$out/ripgrep/target/debug/rg"; }
test_ripgrep() {
  PCRE2_SYS_STATIC=0 cargo test --locked --no-fail-fast --workspace --features pcre2 2>> "$log" |
    tee -a "$log" |
    sed -n 's/^test \(.*\) \.\.\. \(ok\|FAILED\|ignored\)$/\1 \2/p' | sort
}

# The regular expressions of fish go through the library of 32 bits.
build_fish() {
  fetch https://github.com/fish-shell/fish-shell 4.9.3
  PCRE2_SYS_STATIC=0 cargo test -q --locked --workspace --no-run > make.log 2>&1
  PCRE2_SYS_STATIC=0 cargo build -q --locked --workspace >> make.log 2>&1
}
linked_fish() { echo "$out/fish/target/debug/fish"; }
test_fish() {
  PCRE2_SYS_STATIC=0 cargo test --locked --no-fail-fast --workspace 2>> "$log" |
    tee -a "$log" | sed -n 's/^test \(.*\) \.\.\. \(ok\|FAILED\|ignored\)$/\1 \2/p' | sort
  # The checks through tmux wait for the terminal by time, and fail now and
  # then with either library.
  python3 tests/test_driver.py target/debug $(ls tests/checks/*.fish tests/pexpects/*.py |
    grep -v /tmux-) 2>> "$log" | sed 's/\x1b\[[0-9;]*m//g' | tee -a "$log" |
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
  if grep -q '^ *Compiling ' "$log"; then
    echo "The tests of $program were built again while they ran"
    exit 1
  fi
done
# The tests that pass with the original, and the least number of them, near
# the number at the last update of the programs.
case $program in
  grep) passed=' PASS$' least=100 ;;
  git) passed='^[^ ]* ok ' least=600 ;;
  php) passed='^PASSED' least=9500 ;;
  glib) passed='^ok ' least=880 ;;
  nginx) passed='^[^ ]* ok ' least=2150 ;;
  qt) passed='^PASS ' least=240 ;;
  zsh) passed='^Test successful' least=12 ;;
  lighttpd) passed=' OK$|^ok ' least=230 ;;
  ugrep) passed='^ALL TESTS PASSED' least=2 ;;
  varnish) passed=' passed$' least=95 ;;
  haproxy) passed=' passed$' least=250 ;;
  suricata) passed=' OK$' least=2700 ;;
  ripgrep) passed=' ok$' least=1350 ;;
  fish) passed=' (ok|PASSED)$' least=470 ;;
esac
count=$(grep -cE "$passed" "$out/$program-original.txt" || true)
if [ "$count" -lt "$least" ]; then
  echo "$count tests pass with the original, fewer than $least"
  exit 1
fi
if diff "$out/$program-original.txt" "$out/$program-port.txt"; then
  echo "The tests of $program give the same results with the port"
else
  exit 1
fi
