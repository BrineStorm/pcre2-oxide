//! A port of the PCRE2 regular expression library to pure Rust.
//!
//! The port follows the 8-bit, 16-bit and 32-bit libraries of PCRE2 and keeps
//! their module layout, so that fixes from new releases of the original are
//! easy to transfer. The interface of the C library is in [`raw`].

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod auto_possess;
mod code_check;
mod code_unit;
mod compile;
mod config;
// The constants of `pcre2.h`, whose meaning the documentation of PCRE2
// gives.
#[allow(missing_docs)]
mod consts;
mod context;
mod convert;
mod dfa_match;
mod error;
mod extuni;
mod find;
mod find_bracket;
// The passes of the compiler and the matchers move to these lists step by
// step, until then the lists serve their tests alone.
mod internal;
mod levels;
mod r#match;
mod match_data;
mod match_next;
mod memory;
mod name_table;
mod newline;
// The opcodes, described in the HACKING file of the original.
#[allow(missing_docs)]
mod opcodes;
mod pattern_info;
mod posix;
pub mod raw;
mod reader;
mod regex;
mod script_run;
mod serialize;
mod study;
mod substitute;
mod substring;
mod tables;
#[cfg(test)]
mod tests_workspace;
mod ucd;
mod utf;
mod xclass;

pub use regex::{
    escape, version, CaptureLocations, CaptureMatches, Captures, Error, ErrorKind, Match, Matches,
    Regex, RegexBuilder,
};

// The modules of the crate name the items of `raw` from the root, as they did
// before the C interface moved there.
#[allow(unused_imports)]
use raw::*;
