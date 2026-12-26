//! The error type of the `pcre2` crate. The texts of the messages are the
//! ones of `pcre2_get_error_message()` in the 8-bit library.

use std::ffi::c_int;
use std::fmt;

/// An error of compiling a pattern or of matching it. The kind says which
/// of them failed.
#[derive(Clone)]
pub struct Error {
    kind: ErrorKind,
    code: c_int,
    offset: Option<usize>,
}

/// The operation that failed.
// The name `JIT` is the one of the `pcre2` crate.
#[allow(clippy::upper_case_acronyms)]
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum ErrorKind {
    /// Compiling a pattern failed.
    Compile,
    /// Compiling a pattern with JIT failed. This crate has no JIT, so a
    /// request for it always gives this error.
    JIT,
    /// Matching failed with an error, such as a match limit or invalid UTF-8
    /// in the subject.
    Match,
    /// Getting a piece of information about a compiled pattern failed.
    Info,
    /// Setting an option failed.
    Option,
}

impl Error {
    /// The error of the core with the kind of the `pcre2` crate. That crate
    /// gives a match error no offset, even for a subject with invalid UTF-8.
    /// No `From` impl, which would put the core in the API of this crate.
    pub(crate) fn core(err: pcre2_oxide::Error) -> Error {
        let (kind, offset) = match err.kind() {
            pcre2_oxide::ErrorKind::Compile => (ErrorKind::Compile, err.offset()),
            _ => (ErrorKind::Match, None),
        };
        Error {
            kind,
            code: err.code(),
            offset,
        }
    }
}

impl Error {
    pub(crate) fn jit(code: c_int) -> Error {
        Error {
            kind: ErrorKind::JIT,
            code,
            offset: None,
        }
    }

    /// The operation that failed.
    pub fn kind(&self) -> &ErrorKind {
        &self.kind
    }

    /// The error number of PCRE2, one of the `PCRE2_ERROR_` values or the
    /// positive number of a compile error.
    pub fn code(&self) -> c_int {
        self.code
    }

    /// The offset in the pattern where compiling failed. Other errors have
    /// none.
    pub fn offset(&self) -> Option<usize> {
        self.offset
    }

    fn message(&self) -> &'static str {
        // Every error comes from a number that the library returned, which
        // has a message.
        pcre2_oxide::raw::error_message(self.code).unwrap_or("unknown error number")
    }
}

impl std::error::Error for Error {}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let msg = self.message();
        match (&self.kind, self.offset) {
            (ErrorKind::Compile, Some(offset)) => {
                write!(
                    f,
                    "PCRE2: error compiling pattern at offset {offset}: {msg}"
                )
            }
            (ErrorKind::Compile, None) => write!(f, "PCRE2: error compiling pattern: {msg}"),
            (ErrorKind::JIT, _) => write!(f, "PCRE2: error JIT compiling pattern: {msg}"),
            (ErrorKind::Match, _) => write!(f, "PCRE2: error matching: {msg}"),
            (ErrorKind::Info, _) => write!(f, "PCRE2: error getting info: {msg}"),
            (ErrorKind::Option, _) => write!(f, "PCRE2: error setting option: {msg}"),
        }
    }
}

impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Error")
            .field("kind", &self.kind)
            .field("code", &self.code)
            .field("offset", &self.offset)
            .field("message", &self.message())
            .finish()
    }
}
