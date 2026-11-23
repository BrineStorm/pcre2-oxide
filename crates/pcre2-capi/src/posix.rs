//! The POSIX functions, which the original puts into a library of their
//! own. After pcre2posix.c and `regex_t` of pcre2posix.h. They call the
//! exported functions of the 8-bit library, as the original does.

use std::ffi::{c_char, c_int, c_void};
use std::ptr;

use pcre2_oxide::raw::posix::{
    regcomp_error, regerror, regexec_error, RegMatch, REG_DOTALL, REG_ESPACE, REG_ICASE,
    REG_INVARG, REG_NEWLINE, REG_NOSPEC, REG_NOSUB, REG_NOTBOL, REG_NOTEMPTY, REG_NOTEOL, REG_PEND,
    REG_STARTEND, REG_UCP, REG_UNGREEDY, REG_UTF,
};
use pcre2_oxide::raw::{
    PCRE2_CASELESS, PCRE2_DOTALL, PCRE2_INFO_CAPTURECOUNT, PCRE2_LITERAL, PCRE2_MULTILINE,
    PCRE2_NOTBOL, PCRE2_NOTEMPTY, PCRE2_NOTEOL, PCRE2_UCP, PCRE2_UNGREEDY, PCRE2_UNSET, PCRE2_UTF,
    PCRE2_ZERO_TERMINATED,
};

use crate::compile::CodeBlock;
use crate::exports::bits8;
use crate::match_data::MatchDataBlock;
use crate::strings::units;

/// `regex_t`. The pattern and the block for its matches are those of the
/// 8-bit library, which the caller only passes on.
#[repr(C)]
pub struct RegexT {
    pub re_pcre2_code: *mut CodeBlock<u8>,
    pub re_match_data: *mut MatchDataBlock<u8>,
    pub re_endp: *const c_char,
    pub re_nsub: usize,
    pub re_erroffset: usize,
    pub re_cflags: c_int,
}

/// The option of the library for each flag in a set of POSIX flags.
fn options(flags: c_int, table: &[(c_int, u32)]) -> u32 {
    table
        .iter()
        .filter(|(flag, _)| flags & flag != 0)
        .fold(0, |options, (_, option)| options | option)
}

/// `pcre2_regcomp()`. With `REG_PEND` the pattern ends at `re_endp`,
/// otherwise at its zero. The block for the matches is made with the
/// pattern, so that a match asks for no memory of its own.
///
/// # Safety
///
/// `preg` is valid and the pattern as described.
pub unsafe fn comp(preg: *mut RegexT, pattern: *const c_char, cflags: c_int) -> c_int {
    // SAFETY: the caller promises a valid block.
    let preg = unsafe { &mut *preg };
    preg.re_match_data = ptr::null_mut();
    preg.re_pcre2_code = ptr::null_mut();
    let length = if cflags & REG_PEND != 0 {
        preg.re_endp.addr().wrapping_sub(pattern.addr())
    } else {
        PCRE2_ZERO_TERMINATED
    };
    let options = options(
        cflags,
        &[
            (REG_ICASE, PCRE2_CASELESS),
            (REG_NEWLINE, PCRE2_MULTILINE),
            (REG_DOTALL, PCRE2_DOTALL),
            (REG_NOSPEC, PCRE2_LITERAL),
            (REG_UTF, PCRE2_UTF),
            (REG_UCP, PCRE2_UCP),
            (REG_UNGREEDY, PCRE2_UNGREEDY),
        ],
    );
    preg.re_cflags = cflags;
    let (mut errorcode, mut erroffset) = (0, 0);
    // SAFETY: the caller promises the pattern.
    preg.re_pcre2_code = unsafe {
        bits8::compile(
            pattern.cast::<u8>(),
            length,
            options,
            &mut errorcode,
            &mut erroffset,
            ptr::null(),
        )
    };
    preg.re_erroffset = erroffset;
    if preg.re_pcre2_code.is_null() {
        return regcomp_error(errorcode);
    }

    let mut re_nsub: u32 = 0;
    // SAFETY: the pattern was made above, and so is the block when it is
    // freed with no memory for the other one.
    unsafe {
        bits8::pattern_info(
            preg.re_pcre2_code,
            PCRE2_INFO_CAPTURECOUNT,
            (&raw mut re_nsub).cast::<c_void>(),
        );
        preg.re_nsub = re_nsub as usize;
        preg.re_match_data = bits8::match_data_create(re_nsub + 1, ptr::null());
        // The offset has no meaning after a success.
        preg.re_erroffset = usize::MAX;
        if preg.re_match_data.is_null() {
            bits8::code_free(preg.re_pcre2_code);
            preg.re_pcre2_code = ptr::null_mut();
            return REG_ESPACE;
        }
    }
    0
}

/// `pcre2_regexec()`. Without `REG_STARTEND` the string ends at its zero.
///
/// # Safety
///
/// `preg` has a pattern of `comp`, the string is as described, and `pmatch`
/// has `nmatch` entries.
pub unsafe fn exec(
    preg: *const RegexT,
    string: *const c_char,
    nmatch: usize,
    pmatch: *mut RegMatch,
    eflags: c_int,
) -> c_int {
    // SAFETY: the caller promises a valid block.
    let preg = unsafe { &*preg };
    let match_data = preg.re_match_data;
    // The original reads a block that has no pattern.
    if string.is_null() || match_data.is_null() {
        return REG_INVARG;
    }
    let options = options(
        eflags,
        &[
            (REG_NOTBOL, PCRE2_NOTBOL),
            (REG_NOTEOL, PCRE2_NOTEOL),
            (REG_NOTEMPTY, PCRE2_NOTEMPTY),
        ],
    );
    // With `REG_NOSUB`, and without a place for them, no offsets are
    // written.
    let nmatch = if preg.re_cflags & REG_NOSUB != 0 || pmatch.is_null() {
        0
    } else {
        nmatch
    };

    // The start moves the string rather than being a starting offset. The
    // original trusts the offsets, the port refuses ones that are no part
    // of a string.
    let (so, eo) = if eflags & REG_STARTEND != 0 {
        if pmatch.is_null() {
            return REG_INVARG;
        }
        // SAFETY: the caller promises the first entry.
        let first = unsafe { pmatch.read() };
        (first.rm_so, first.rm_eo)
    } else {
        // SAFETY: the caller promises the zero.
        let length = unsafe { units(string.cast::<u8>(), PCRE2_ZERO_TERMINATED) }.len();
        (0, length as c_int)
    };
    let (Ok(start), Ok(end)) = (usize::try_from(so), usize::try_from(eo)) else {
        return REG_INVARG;
    };
    if start > end {
        return REG_INVARG;
    }

    // SAFETY: the caller promises the string and the entries, and the
    // pattern and its block come from `comp`.
    unsafe {
        let rc = bits8::match_(
            preg.re_pcre2_code,
            string.cast::<u8>().add(start),
            end - start,
            0,
            options,
            match_data,
            ptr::null(),
        );
        if rc < 0 {
            return regexec_error(rc);
        }
        let ovector = bits8::get_ovector_pointer(match_data);
        let set = (rc as usize).min(nmatch);
        let offset = |value: usize| {
            if value == PCRE2_UNSET {
                -1
            } else {
                (value + start) as c_int
            }
        };
        // The match set no more pairs than the block has.
        for i in 0..nmatch {
            let entry = if i < set {
                RegMatch {
                    rm_so: offset(ovector.add(2 * i).read()),
                    rm_eo: offset(ovector.add(2 * i + 1).read()),
                }
            } else {
                RegMatch {
                    rm_so: -1,
                    rm_eo: -1,
                }
            };
            pmatch.add(i).write(entry);
        }
    }
    0
}

/// `pcre2_regerror()`. The offset of a failed compilation follows the
/// message. Returns the size of the whole message with its zero.
///
/// # Safety
///
/// `preg` is null or valid, and `errbuf` has `errbuf_size` bytes.
pub unsafe fn error(
    errcode: c_int,
    preg: *const RegexT,
    errbuf: *mut c_char,
    errbuf_size: usize,
) -> usize {
    // SAFETY: the caller promises a valid block.
    let erroffset = unsafe { preg.as_ref() }
        .map(|preg| preg.re_erroffset)
        .filter(|&offset| offset != usize::MAX);
    let errbuf: &mut [u8] = if errbuf.is_null() || errbuf_size == 0 {
        &mut []
    } else {
        // SAFETY: the caller promises the room.
        unsafe { std::slice::from_raw_parts_mut(errbuf.cast(), errbuf_size) }
    };
    regerror(errcode, erroffset, errbuf)
}

/// `pcre2_regfree()`.
///
/// # Safety
///
/// `preg` has a pattern of `comp` or none.
pub unsafe fn free(preg: *mut RegexT) {
    // SAFETY: the caller promises a valid block. The fields are cleared,
    // so that a second call frees nothing.
    unsafe {
        bits8::match_data_free((*preg).re_match_data);
        bits8::code_free((*preg).re_pcre2_code);
        (*preg).re_match_data = ptr::null_mut();
        (*preg).re_pcre2_code = ptr::null_mut();
    }
}
