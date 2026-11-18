//! A port of the PCRE2 regular expression library to pure Rust.
//!
//! The port follows the 8-bit library of PCRE2 and keeps its module layout, so
//! that fixes from new releases of the original are easy to transfer.

#![forbid(unsafe_code)]

mod auto_possess;
#[doc(hidden)]
pub mod code_check;
mod code_unit;
mod compile;
pub mod config;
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
#[doc(hidden)]
pub mod internal;
#[cfg_attr(not(test), allow(dead_code))]
mod levels;
mod r#match;
pub mod match_data;
mod match_next;
pub mod memory;
mod name_table;
mod newline;
mod opcodes;
mod pattern_info;
pub mod posix;
pub mod reader;
mod script_run;
mod serialize;
mod study;
mod substitute;
mod substring;
mod tables;
mod ucd;
mod utf;
mod xclass;

pub use code_unit::CodeUnit;
pub use compile::{compile, compile_in, compile_parts, Code, CompileError, Compiled};
pub use consts::*;
pub use context::{
    CompileContext, CompileParts, ConvertContext, GuardFn, MatchContext, MatchSettings, StackGuard,
};
pub use convert::{pattern_convert, pattern_convert_into, ConvertError};
pub use dfa_match::{dfa_match, dfa_match_in};
pub use error::{error_message, get_error_message};
pub use match_data::MatchData;
pub use match_next::next_match;
pub use pattern_info::{callout_enumerate, pattern_info, CalloutEnumerateBlock, PatternInfo};
pub use r#match::callout::{Callout, CalloutBlock, CalloutFn, OffsetVector};
pub use r#match::{match_in, match_pattern};
pub use serialize::{
    serialize_decode, serialize_decode_in, serialize_encode, serialize_get_number_of_codes,
};
pub use substitute::{
    substitute, substitute_live, CaseCalloutFn, CaseText, LiveContext, SubstituteCallout,
    SubstituteCalloutBlock, SubstituteCalloutFn, SubstituteCaseCallout,
};
pub use substring::{
    substring_copy_byname, substring_copy_bynumber, substring_get_byname, substring_get_bynumber,
    substring_length_byname, substring_length_bynumber, substring_list_get, substring_list_ref,
    substring_nametable_scan, substring_number_from_name, substring_ref_byname,
    substring_ref_bynumber,
};
pub use tables::{maketables, Tables};

/// Major version of the PCRE2 release that the port follows.
pub const PCRE2_MAJOR: u32 = 10;

/// Minor version of the PCRE2 release that the port follows.
pub const PCRE2_MINOR: u32 = 49;

/// The date of the PCRE2 release that the port follows.
pub const PCRE2_DATE: &str = "2026-09-28";
