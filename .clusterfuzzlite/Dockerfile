FROM gcr.io/oss-fuzz-base/base-builder-rust:v1
# The nightly of the image is older than the minimum Rust of the crate.
ENV RUSTUP_TOOLCHAIN=nightly-2026-11-20
RUN rustup toolchain install $RUSTUP_TOOLCHAIN --profile minimal --component rust-src
COPY . $SRC/pcre2-oxide
COPY .clusterfuzzlite/build.sh $SRC/
WORKDIR $SRC/pcre2-oxide
