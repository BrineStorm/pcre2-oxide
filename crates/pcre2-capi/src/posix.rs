//! The POSIX functions, which the original puts into a library of their
//! own. After pcre2posix.c and `regex_t` of pcre2posix.h.

use std::ffi::{c_char, c_int};
use std::ptr;

use pcre2_rs::posix::{
    regcomp, regerror, regexec, RegMatch, Regex, REG_INVARG, REG_NOSUB, REG_PEND, REG_STARTEND,
};
use pcre2_rs::PCRE2_ZERO_TERMINATED;

use crate::compile::units;
use crate::memctl::{self, Memctl};

/// `regex_t`. The pattern is a compiled pattern of the POSIX functions of
/// the library, which the caller only passes on.
#[repr(C)]
pub struct RegexT {
    pub re_pcre2_code: *mut Regex,
    pub re_match_data: *mut u8,
    pub re_endp: *const c_char,
    pub re_nsub: usize,
    pub re_erroffset: usize,
    pub re_cflags: c_int,
}

/// `pcre2_regcomp()`. With `REG_PEND` the pattern ends at `re_endp`,
/// otherwise at its zero.
///
/// # Safety
///
/// `preg` is valid and the pattern as described.
pub unsafe fn comp(preg: *mut RegexT, pattern: *const c_char, cflags: c_int) -> c_int {
    // SAFETY: the caller promises a valid block.
    let preg = unsafe { &mut *preg };
    preg.re_pcre2_code = ptr::null_mut();
    preg.re_match_data = ptr::null_mut();
    let length = if cflags & REG_PEND != 0 {
        preg.re_endp.addr().wrapping_sub(pattern.addr())
    } else {
        PCRE2_ZERO_TERMINATED
    };
    preg.re_cflags = cflags;
    // The compiler refuses a null pattern of some length, error 116, which
    // is an invalid argument for POSIX.
    if pattern.is_null() && length != 0 {
        preg.re_erroffset = 0;
        return REG_INVARG;
    }
    // SAFETY: the caller promises the pattern.
    let pattern = unsafe { units(pattern.cast::<u8>(), length) };
    match regcomp(pattern, cflags) {
        Ok(regex) => {
            preg.re_nsub = regex.re_nsub;
            // The offset has no meaning after a success.
            preg.re_erroffset = usize::MAX;
            preg.re_pcre2_code = memctl::new_object(&Memctl::DEFAULT, || regex);
            if preg.re_pcre2_code.is_null() {
                return pcre2_rs::posix::REG_ESPACE;
            }
            0
        }
        Err(error) => {
            preg.re_erroffset = error.erroffset;
            error.code
        }
    }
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
    // SAFETY: the caller promises a compiled pattern.
    let Some(regex) = (unsafe { (*preg).re_pcre2_code.as_ref() }) else {
        return REG_INVARG;
    };
    if string.is_null() || (eflags & REG_STARTEND != 0 && pmatch.is_null()) {
        return REG_INVARG;
    }
    // With `REG_NOSUB` the entries are not there to be read. The first entry
    // gives the part of the string for `REG_STARTEND`, also when no offsets
    // are asked for.
    let nmatch = if regex.re_cflags & REG_NOSUB != 0 {
        0
    } else {
        nmatch
    };
    let entries = if eflags & REG_STARTEND != 0 {
        nmatch.max(1)
    } else {
        nmatch
    };
    let pmatch = if pmatch.is_null() || entries == 0 {
        None
    } else {
        // SAFETY: the caller promises the entries.
        Some(unsafe { std::slice::from_raw_parts_mut(pmatch, entries) })
    };
    let length = match &pmatch {
        Some(pmatch) if eflags & REG_STARTEND != 0 => usize::try_from(pmatch[0].rm_eo).unwrap_or(0),
        _ => PCRE2_ZERO_TERMINATED,
    };
    // SAFETY: the caller promises the string.
    let string = unsafe { units(string.cast::<u8>(), length) };
    regexec(regex, string, nmatch, pmatch, eflags)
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
    // SAFETY: the caller promises a valid block.
    unsafe {
        memctl::free_object((*preg).re_pcre2_code);
        (*preg).re_pcre2_code = ptr::null_mut();
    }
}
