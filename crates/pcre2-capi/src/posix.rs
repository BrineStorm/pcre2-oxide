//! The POSIX functions, which the original puts into a library of their
//! own. After pcre2posix.c and `regex_t` of pcre2posix.h. They call the
//! exported functions of the 8-bit library, as the original does.

use std::ffi::{c_char, c_int, c_void};
use std::ptr;

use pcre2_oxide::raw::posix::{
    reg_match, regcomp_error, regerror, regexec_error, RegMatch, REG_CFLAGS, REG_DOTALL,
    REG_EFLAGS, REG_ESPACE, REG_ICASE, REG_INVARG, REG_NEWLINE, REG_NOSPEC, REG_NOSUB, REG_NOTBOL,
    REG_NOTEMPTY, REG_NOTEOL, REG_PEND, REG_STARTEND, REG_UCP, REG_UNGREEDY, REG_UTF, UNSET_MATCH,
};
use pcre2_oxide::raw::{
    PCRE2_CASELESS, PCRE2_DOTALL, PCRE2_INFO_CAPTURECOUNT, PCRE2_LITERAL, PCRE2_MULTILINE,
    PCRE2_NOTBOL, PCRE2_NOTEMPTY, PCRE2_NOTEOL, PCRE2_UCP, PCRE2_UNGREEDY, PCRE2_UTF,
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
/// pattern, so that a match asks for no memory of its own. A null argument
/// or an unknown flag gives `REG_INVARG`. The block is filled only after a
/// success, so that a failure leaves nothing to free.
///
/// # Safety
///
/// `preg` is null or valid, and the pattern is null or as described.
pub unsafe fn comp(preg: *mut RegexT, pattern: *const c_char, cflags: c_int) -> c_int {
    // SAFETY: the caller promises a null or valid block.
    let Some(preg) = (unsafe { preg.as_mut() }) else {
        return REG_INVARG;
    };
    preg.re_match_data = ptr::null_mut();
    preg.re_pcre2_code = ptr::null_mut();
    preg.re_nsub = 0;
    preg.re_erroffset = usize::MAX;
    preg.re_cflags = 0;
    if pattern.is_null() {
        return REG_INVARG;
    }
    let length = if cflags & REG_PEND != 0 {
        if preg.re_endp.is_null() || preg.re_endp.addr() < pattern.addr() {
            return REG_INVARG;
        }
        preg.re_endp.addr() - pattern.addr()
    } else {
        preg.re_endp = ptr::null();
        PCRE2_ZERO_TERMINATED
    };
    if cflags & !REG_CFLAGS != 0 {
        return REG_INVARG;
    }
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
    let (mut errorcode, mut erroffset) = (0, 0);
    // SAFETY: the caller promises the pattern.
    let code = unsafe {
        bits8::compile(
            pattern.cast::<u8>(),
            length,
            options,
            &mut errorcode,
            &mut erroffset,
            ptr::null(),
        )
    };
    if code.is_null() {
        preg.re_erroffset = erroffset;
        return regcomp_error(errorcode);
    }

    let mut re_nsub: u32 = 0;
    // SAFETY: the pattern was made above, and it is freed when no memory is
    // left for the block of its matches.
    let match_data = unsafe {
        bits8::pattern_info(
            code,
            PCRE2_INFO_CAPTURECOUNT,
            (&raw mut re_nsub).cast::<c_void>(),
        );
        let match_data = bits8::match_data_create(re_nsub + 1, ptr::null());
        if match_data.is_null() {
            bits8::code_free(code);
            return REG_ESPACE;
        }
        match_data
    };
    preg.re_pcre2_code = code;
    preg.re_match_data = match_data;
    preg.re_nsub = re_nsub as usize;
    preg.re_cflags = cflags;
    0
}

/// `pcre2_regexec()`. Without `REG_STARTEND` the string ends at its zero.
/// A null argument, a block without a pattern or an unknown flag gives
/// `REG_INVARG`. An offset past `INT_MAX` cannot be given, and its group
/// gets -1 in both offsets.
///
/// # Safety
///
/// `preg` is null or valid, the string is null or as described, and
/// `pmatch` has `nmatch` entries.
pub unsafe fn exec(
    preg: *const RegexT,
    string: *const c_char,
    nmatch: usize,
    pmatch: *mut RegMatch,
    eflags: c_int,
) -> c_int {
    // SAFETY: the caller promises a null or valid block.
    let Some(preg) = (unsafe { preg.as_ref() }) else {
        return REG_INVARG;
    };
    let match_data = preg.re_match_data;
    if preg.re_pcre2_code.is_null() || match_data.is_null() || string.is_null() {
        return REG_INVARG;
    }
    if eflags & !REG_EFLAGS != 0 {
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
    let (start, end) = if eflags & REG_STARTEND != 0 {
        if pmatch.is_null() {
            return REG_INVARG;
        }
        // SAFETY: the caller promises the first entry.
        let first = unsafe { pmatch.read() };
        let (Ok(start), Ok(end)) = (usize::try_from(first.rm_so), usize::try_from(first.rm_eo))
        else {
            return REG_INVARG;
        };
        (start, end)
    } else {
        // SAFETY: the caller promises the zero.
        let length = unsafe { units(string.cast::<u8>(), PCRE2_ZERO_TERMINATED) }.len();
        (0, length)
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
        // A result of 0 says that all the pairs of the block were set.
        let set = if rc == 0 {
            bits8::get_ovector_count(match_data) as usize
        } else {
            rc as usize
        };
        // The match set no more pairs than the block has.
        for i in 0..nmatch {
            let entry = if i < set {
                reg_match(
                    ovector.add(2 * i).read(),
                    ovector.add(2 * i + 1).read(),
                    start,
                )
            } else {
                UNSET_MATCH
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

/// `pcre2_regfree()`. A null block is left alone.
///
/// # Safety
///
/// `preg` is null or has a pattern of `comp` or none.
pub unsafe fn free(preg: *mut RegexT) {
    // SAFETY: the caller promises a null or valid block.
    let Some(preg) = (unsafe { preg.as_mut() }) else {
        return;
    };
    // SAFETY: the blocks come from `comp`. The fields are cleared, so that
    // a second call frees nothing.
    unsafe {
        bits8::match_data_free(preg.re_match_data);
        bits8::code_free(preg.re_pcre2_code);
    }
    preg.re_match_data = ptr::null_mut();
    preg.re_pcre2_code = ptr::null_mut();
}
