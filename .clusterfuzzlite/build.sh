#!/bin/bash -eu
# Builds the fuzz targets with debug assertions, so that an arithmetic
# overflow fails a run as a panic does.
cd "$SRC/pcre2-oxide"
cargo fuzz build -O --debug-assertions
python3 fuzz/seeds.py "$OUT"
for target in convert limits replace search serialize stream jit; do
  cp "fuzz/target/x86_64-unknown-linux-gnu/release/$target" "$OUT/"
  cp fuzz/regex.dict "$OUT/$target.dict"
done
