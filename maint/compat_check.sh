#!/bin/sh
# Runs the tests of ripgrep with PCRE2 over the port. The package `pcre2` of
# crates/pcre2-patch takes the place of the pcre2 crate through a
# [patch.crates-io] entry, so the tests of grep-pcre2 and the tests of rg
# with --pcre2 run without C.
#
# Usage: maint/compat_check.sh [ripgrep tag]. The workflow programs.yml runs
# it on Windows.
#
# The clone and its build stay in target/review/ripgrep of the project.
set -eu

tag=${1:-15.2.0}
root=$(cd "$(dirname "$0")/.." && pwd)
dir="$root/target/review/ripgrep"

if [ ! -d "$dir" ]; then
    git clone -q --depth 1 --branch "$tag" -c core.autocrlf=false \
        https://github.com/BurntSushi/ripgrep "$dir"
fi
cd "$dir"

if ! grep -q '^\[patch.crates-io\]' Cargo.toml; then
    printf '\n[patch.crates-io]\npcre2 = { path = "../../../crates/pcre2-patch" }\n' \
        >> Cargo.toml
fi

skip=""
case "$(rustc -vV | sed -n 's/^host: //p')" in
    *windows-gnu)
        # windows-sys 0.60 and later link through raw-dylib, which needs the
        # assembler of MinGW. Version 0.59 brings its import libraries.
        cargo update -q -p windows-sys --precise 0.59.0
        # Making a symbolic link needs a right that Windows gives only to
        # administrators and to the developer mode.
        skip="--skip symlink_nofollow --skip r1389_bad_symlinks_no_biscuit"
        ;;
esac

# The tests of rg make their directories in ripgrep-tests of the temporary
# folder, outside of any git repository, which some of them need. A run
# clears and reuses the directories of the run before.

# The rg tests run each case with the default engine and again with --pcre2.
# shellcheck disable=SC2086
# The status of the script is the one of cargo test, the log only shows it.
log=../compat-test.log
status=0
cargo test -q --features pcre2 -p grep-pcre2 -p ripgrep -- $skip >"$log" 2>&1 || status=$?
grep -E '^test result|FAILED|panicked|^error' "$log" || true
cargo tree -q -i pcre2 --features pcre2 | head -1
exit $status
