#!/bin/sh
# Runs the tests of a program that uses PCRE2, once with the libraries of
# the original and once with the port in their place, on Linux. The program
# is built with the original alone. The script fails if a test gives another
# result with the port.
#
# Usage: maint/programs.sh PROGRAM [FOLDER]
# PROGRAM is grep, git, php, glib, nginx, qt, zsh, lighttpd, ugrep, varnish,
# haproxy, suricata, apache, modsecurity, ripgrep or fish. The builds go to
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

# Apache httpd with the tests of its framework in Perl. The modules that
# need other libraries or services are left out.
build_apache() {
  unpack https://archive.apache.org/dist/httpd/httpd-2.4.69.tar.gz \
    c551b9861e26f146f57e1b1765e69c89a60b3db0ec252ccab0d36283487016bb httpd-2.4.69
  cd "$out/apache"
  ./configure --prefix="$out/apache/installed" --with-pcre="$original/bin/pcre2-config" \
    --enable-mods-shared=reallyall --enable-load-all-modules --with-mpm=event \
    --disable-ssl --disable-md --disable-http2 --disable-lua --disable-brotli \
    --disable-ldap --disable-authnz-ldap --disable-session-crypto --disable-privileges \
    LDFLAGS="-Wl,-rpath-link,$original/lib" > configure.log 2>&1 ||
    { tail -5 configure.log; exit 1; }
  make -j"$jobs" > make.log 2>&1 || { tail -20 make.log; exit 1; }
  make install > install.log
  if [ ! -d tests ]; then
    git clone -q https://github.com/apache/httpd-tests tests
    git -C tests checkout -q c25f7b557ed9be725e57df2703f8b63ebe4fcfa1
    git -C tests submodule -q update --init
  fi
  cd tests
  # The framework builds its own modules here.
  LD_LIBRARY_PATH=$original/lib
  export LD_LIBRARY_PATH
  perl Makefile.PL -apxs "$out/apache/installed/bin/apxs" > ../tests.log 2>&1
  t/TEST -config >> ../tests.log 2>&1 || { tail -20 ../tests.log; exit 1; }
  unset LD_LIBRARY_PATH
}
linked_apache() { echo "$out/apache/installed/bin/httpd"; }
# The names of some checks have times and ports in them, so a line has the
# script and the number.
test_apache() {
  t/TEST -verbose 2>> "$log" < /dev/null | tee -a "$log" |
    awk '/^t\/[^ ]*\.t \.+/ { script = $1; if (/skipped/) print script, "skipped" }
      /^ok [0-9]/ { print script, "ok", $2 }
      /^not ok [0-9]/ { print script, "not ok", $3 }' | sort
}

# libmodsecurity with its own tests, and with the rules of OWASP in nginx.
# The tests of the rules send requests, and each line has the rules that a
# request sets off.
build_modsecurity() {
  releases=https://github.com
  unpack $releases/owasp-modsecurity/ModSecurity/releases/download/v3.0.19/modsecurity-v3.0.19.tar.gz \
    4e8f62b55980e8fc922750878105be7720a8f3286faafa57a2bf8c3f5a68dc81 modsecurity-v3.0.19
  cd "$out/modsecurity"
  ./configure LDFLAGS="-L$original/lib -Wl,-rpath-link,$original/lib" > configure.log 2>&1 ||
    { tail -5 configure.log; exit 1; }
  make -j"$jobs" > make.log 2>&1 || { tail -20 make.log; exit 1; }
  mkdir -p waf/logs
  cd waf
  part() {
    [ ! -e "$3" ] || return 0
    curl -sSfL "$1" -o part.tar.gz
    echo "$2  part.tar.gz" | sha256sum -c --quiet
    mkdir "$3"
    tar -xf part.tar.gz -C "$3" "--strip-components=$4"
  }
  part $releases/coreruleset/coreruleset/archive/refs/tags/v4.32.0.tar.gz \
    6cb21128c6e8099f701711bea446ebd2ecb0a3e8e8685339ef08252fb76df3ad crs 1
  part $releases/coreruleset/go-ftw/releases/download/v2.7.0/ftw_2.7.0_linux_amd64.tar.gz \
    c2dfdbe87b3aa6d939a8718c7630deeee6b437b442acd82b4b5b2421fdaacbe8 ftw 0
  part $releases/coreruleset/albedo/releases/download/v0.3.0/albedo_0.3.0_linux_amd64.tar.gz \
    7b6408cd64935662a4d6ff8755d43ca06b57b39ff4f260e7c45c90acc33ba0b5 albedo 0
  part $releases/owasp-modsecurity/ModSecurity-nginx/releases/download/v1.0.6/ModSecurity-nginx-v1.0.6.tar.gz \
    0690db2e4243cade85848a3c9833d0e20e44707613681717f6ab3909f2d6aba3 connector 1
  [ -d nginx ] ||
    git clone -q --depth 1 --branch release-1.31.11 https://github.com/nginx/nginx nginx
  (
    cd nginx
    MODSECURITY_INC=$out/modsecurity/headers MODSECURITY_LIB=$out/modsecurity/src/.libs
    LD_LIBRARY_PATH=$original/lib:$MODSECURITY_LIB
    export MODSECURITY_INC MODSECURITY_LIB LD_LIBRARY_PATH
    auto/configure --prefix="$out/modsecurity/waf" --add-module=../connector \
      --with-cc-opt="-I$original/include" \
      --with-ld-opt="-L$original/lib -Wl,-rpath-link,$original/lib" > ../../nginx.log 2>&1 &&
      make -j"$jobs" >> ../../nginx.log 2>&1
  ) || { tail -20 ../nginx.log; exit 1; }
  # The settings of the containers with which the rules are tested.
  sed 's/^SecAuditEngine .*/SecAuditEngine Off/
    s/^\(SecPcreMatchLimit[A-Za-z]*\) .*/\1 100000/
    s/^\(SecResponseBodyMimeType .*\)/\1 application\/json/' \
    ../modsecurity.conf-recommended > modsecurity.conf
  cp ../unicode.mapping .
  cat > rules.conf << END
Include $out/modsecurity/waf/modsecurity.conf
SecRule REQUEST_HEADERS:X-CRS-Test "@rx ^.*$" "id:999999,phase:1,pass,log,\
  msg:'X-CRS-Test %{MATCHED_VAR}',ctl:ruleRemoveById=1-999999"
SecAction "id:900005,phase:1,nolog,pass,ctl:ruleRemoveById=910000,\
  setvar:tx.blocking_paranoia_level=4,setvar:tx.crs_validate_utf8_encoding=1,\
  setvar:tx.arg_name_length=100,setvar:tx.arg_length=400,setvar:tx.total_arg_length=6400,\
  setvar:tx.max_num_args=255,setvar:tx.max_file_size=64100,setvar:tx.combined_file_sizes=65535"
Include $out/modsecurity/waf/crs/crs-setup.conf.example
Include $out/modsecurity/waf/crs/tests/regression/plugins/*-before.conf
Include $out/modsecurity/waf/crs/rules/*.conf
END
  cat > nginx.conf << END
worker_processes 1;
pid logs/nginx.pid;
error_log logs/error.log info;
events {}
http {
  access_log off;
  modsecurity on;
  modsecurity_rules_file $out/modsecurity/waf/rules.conf;
  server {
    listen 127.0.0.1:8080;
    location / {
      client_max_body_size 0;
      proxy_set_header Host \$http_host;
      proxy_http_version 1.1;
      proxy_buffering off;
      proxy_pass http://127.0.0.1:8088;
    }
  }
}
END
  cat > ftw.yaml << END
logfile: $out/modsecurity/waf/logs/error.log
testoverride:
  input:
    dest_addr: 127.0.0.1
    port: 8080
END
  cd ..
}
linked_modsecurity() { echo "$out/modsecurity/src/.libs/libmodsecurity.so"; }
test_modsecurity() {
  make check -j"$jobs" >> "$log" 2>&1 || true
  find test -name '*.trs' -exec grep -h '^:test-result' {} + | sort
  cd waf
  LD_LIBRARY_PATH=$LD_LIBRARY_PATH:$out/modsecurity/src/.libs
  : > logs/error.log
  albedo/albedo --port 8088 >> "$log" 2>&1 &
  backend=$!
  nginx/objs/nginx -p "$PWD" -c nginx.conf 2>> "$log"
  ftw/ftw run --config ftw.yaml -d crs/tests/regression/tests \
    --overrides crs/tests/regression/nginx-overrides.yaml \
    --report-triggered-rules -o json -f "logs/results.json" >> "$log" 2>&1 || true
  nginx/objs/nginx -p "$PWD" -c nginx.conf -s stop 2>> "$log"
  kill "$backend"
  grep '^{' logs/results.json | jq -r '
    ."triggered-rules" as $rules |
    (.success[] | [., "ok"]), (.failed[] | [., "FAILED"]),
    (.skipped[] | [., "skipped"]), (.ignored[] | [., "ignored"]),
    (."forced-pass"[] | [., "forced"]), (."forced-fail"[] | [., "forced"]) |
    "rule \(.[0]) \(.[1]) \($rules[.[0]] | tostring)"' | sort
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
  apache) passed=' ok [0-9]*$' least=6200 ;;
  modsecurity) passed='^:test-result: PASS|^rule [^ ]* ok ' least=11600 ;;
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
