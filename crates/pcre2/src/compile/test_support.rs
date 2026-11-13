//! Helpers that the tests of the parser share.

use super::meta::{META_END, META_ESCAPE};
use super::parse::parse_regex;
use super::CompileBlock;
use crate::consts::PCRE2_UNSET;
use crate::internal::{CBITS_OFFSET, CTYPES_OFFSET, DEFAULT_TABLES, FCC_OFFSET};
use crate::newline::{Newline, NLTYPE_FIXED};

/// The newline convention LF.
pub(super) const LF: Newline = Newline {
    nltype: NLTYPE_FIXED,
    nllen: 1,
    nl: [b'\n', 0],
};

pub(super) const A: u32 = b'a' as u32;
pub(super) const B: u32 = b'b' as u32;
pub(super) const C: u32 = b'c' as u32;

/// A compile block for a pattern with the default settings.
pub(super) fn block(pattern: &[u8], newline: Newline) -> CompileBlock<'_> {
    // For 8-bit code units the pattern is its own view.
    CompileBlock {
        pattern,
        upattern: pattern,
        ctypes: &DEFAULT_TABLES[CTYPES_OFFSET..],
        fcc: &DEFAULT_TABLES[FCC_OFFSET..],
        cbits: &DEFAULT_TABLES[CBITS_OFFSET..],
        newline,
        bracount: 0,
        external_flags: 0,
        erroroffset: 0,
        small_ref_offset: [PCRE2_UNSET; 10],
        parens_nest_limit: 250,
        external_options: 0,
        has_lookbehind: false,
        max_lookbehind: 0,
        max_varlookbehind: 255,
        top_backref: 0,
        backref_map: 0,
        name_table: Vec::new(),
        req_varyopt: 0,
        assert_depth: 0,
        parens_depth: 0,
        stack_guard: None,
        had_accept: false,
        had_pruneorskip: false,
        had_recurse: false,
        named_groups: Vec::new(),
        name_entry_size: 0,
        dupnames: false,
        parsed_pattern: Vec::new(),
        recurse_args: Default::default(),
        class_ranges: std::collections::VecDeque::new(),
        char_lists_size: 0,
        char_lists: Vec::new(),
    }
}

/// Parses a pattern with options, which are also the options of the caller.
/// Returns the parsed pattern without the final `META_END`, or the error
/// with its offset.
pub(super) fn parse_with(
    pattern: &[u8],
    options: u32,
    xoptions: u32,
) -> Result<Vec<u32>, (i32, usize)> {
    let mut cb = block(pattern, LF);
    cb.external_options = options;
    match parse_regex(0, options, xoptions, &mut cb) {
        Ok(()) => {
            assert_eq!(cb.parsed_pattern.pop(), Some(META_END));
            Ok(cb.parsed_pattern)
        }
        Err(code) => Err((code, cb.erroroffset)),
    }
}

/// Parses a pattern without options.
pub(super) fn parse(pattern: &[u8]) -> Result<Vec<u32>, (i32, usize)> {
    parse_with(pattern, 0, 0)
}

/// The literal items for a text.
pub(super) fn chars(text: &[u8]) -> Vec<u32> {
    text.iter().map(|&c| u32::from(c)).collect()
}

/// The item for an escape.
pub(super) fn esc(escape: i32) -> u32 {
    META_ESCAPE + escape as u32
}

/// Runs a test in a thread with a stack of 64 KiB. That is too small for a
/// part of the compiler that calls itself for each nested group, so the
/// tests of deep patterns show that no part does.
pub(crate) fn with_small_stack<R: Send>(run: impl FnOnce() -> R + Send) -> R {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(64 << 10)
            .spawn_scoped(scope, run)
            .expect("a thread")
            .join()
            .expect("no panic")
    })
}
