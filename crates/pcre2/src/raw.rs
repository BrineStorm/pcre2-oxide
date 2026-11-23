//! The interface of the C library in safe Rust.
//!
//! Each function here is a function of `pcre2.h` without the `pcre2_` prefix,
//! and `pcre2_match` is [`match_pattern`]. The constants keep their names from
//! `pcre2.h`. The documentation of PCRE2 describes the behaviour.
//!
//! The 16-bit and 32-bit libraries, contexts of their own, callouts, the DFA
//! matcher, serialization and pattern conversion are only here.
//!
//! The items hidden from this documentation serve the C interface and the test
//! driver of the port and are outside semantic versioning.

pub use crate::code_unit::CodeUnit;
pub use crate::compile::{compile, compile_in, Code, CompileError, Compiled};
pub use crate::consts::*;
pub use crate::context::{CompileContext, ConvertContext, GuardFn, MatchContext, StackGuard};
pub use crate::convert::{pattern_convert, ConvertError};
pub use crate::dfa_match::dfa_match;
pub use crate::error::{error_message, get_error_message};
pub use crate::match_data::MatchData;
pub use crate::match_next::next_match;
pub use crate::pattern_info::{
    callout_enumerate, pattern_info, CalloutEnumerateBlock, PatternInfo,
};
pub use crate::r#match::callout::{Callout, CalloutBlock, CalloutFn, OffsetVector};
pub use crate::r#match::match_pattern;
pub use crate::serialize::{serialize_decode, serialize_encode, serialize_get_number_of_codes};
pub use crate::substitute::{
    substitute, CaseCalloutFn, CaseText, SubstituteCallout, SubstituteCalloutBlock,
    SubstituteCalloutFn, SubstituteCaseCallout,
};
pub use crate::substring::{
    substring_copy_byname, substring_copy_bynumber, substring_get_byname, substring_get_bynumber,
    substring_length_byname, substring_length_bynumber, substring_list_bytes, substring_list_get,
    substring_list_ref, substring_nametable_scan, substring_number_from_name, substring_ref_byname,
    substring_ref_bynumber,
};
pub use crate::tables::{maketables, Tables};

#[doc(hidden)]
pub use crate::compile::compile_parts;
#[doc(hidden)]
pub use crate::context::{CompileParts, MatchSettings};
#[doc(hidden)]
pub use crate::convert::pattern_convert_into;
#[doc(hidden)]
pub use crate::dfa_match::dfa_match_in;
#[doc(hidden)]
pub use crate::r#match::match_in;
#[doc(hidden)]
pub use crate::serialize::serialize_decode_in;
#[doc(hidden)]
pub use crate::substitute::{substitute_live, LiveContext};

/// Major version of the PCRE2 release that the port follows.
pub const PCRE2_MAJOR: u32 = 10;

/// Minor version of the PCRE2 release that the port follows.
pub const PCRE2_MINOR: u32 = 49;

/// The date of the PCRE2 release that the port follows.
pub const PCRE2_DATE: &str = "2026-09-28";

/// The build-time settings of the library, which `pcre2_config()` reports.
pub mod config {
    pub use crate::config::*;
}

/// The memory functions of a caller, `pcre2_memctl` of the original.
pub mod memory {
    pub use crate::memory::*;
}

/// The block that a match fills in.
pub mod match_data {
    pub use crate::match_data::*;
}

/// The POSIX interface, `pcre2posix.h` of the original.
pub mod posix {
    pub use crate::posix::*;
}

#[doc(hidden)]
pub mod reader {
    pub use crate::reader::*;
}

#[doc(hidden)]
pub mod internal {
    pub use crate::internal::*;
}

#[doc(hidden)]
pub mod code_check {
    pub use crate::code_check::*;
}
