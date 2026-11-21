//! The crate `pcre2-oxide-compat` under the name and the version of the
//! `pcre2` crate 0.2.11, for a patch that builds the crates which depend on
//! `pcre2` over the pure Rust port of PCRE2.
//!
//! ```toml
//! [patch.crates-io]
//! pcre2 = { git = "..." }
//! ```
#![forbid(unsafe_code)]

pub use pcre2_oxide_compat::*;

#[cfg(test)]
mod tests;
