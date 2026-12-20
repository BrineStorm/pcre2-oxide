//! Native code for the patterns of `pcre2-oxide`, made with Cranelift.
//!
//! `jit()` turns a compiled pattern into machine code, as
//! `pcre2_jit_compile()` does in the original. The matches of the pattern
//! then run each try in that code, and return what the interpreter
//! returns. A pattern that the code generator does not cover stays on the
//! interpreter. So does a partial match, and a match with a budget of
//! work, a function that stops it or a memory of failures.
//!
//! After a match in native code, `MatchData::leftchar()` and
//! `MatchData::rightchar()` can tell fewer characters than the interpreter
//! looked at. They always cover the match. The original has no such text
//! after a match in its JIT.
//!
//! ```
//! use pcre2_oxide::Regex;
//! use pcre2_oxide_jit::{JitError, JitExt};
//!
//! let re = Regex::new(r"(\w+) \1").unwrap();
//! // Back references are left to the interpreter.
//! assert!(matches!(re.jit(), Err(JitError::Unsupported)));
//! assert!(!re.is_jit());
//! assert!(re.is_match(b"hey hey").unwrap());
//! ```

#![deny(unsafe_code)]
#![deny(unsafe_op_in_unsafe_fn)]
#![warn(clippy::undocumented_unsafe_blocks)]

use std::fmt;

use pcre2_oxide::raw::internal::{Program, PCRE2_NOJIT};
use pcre2_oxide::raw::memory::Memory;
use pcre2_oxide::raw::Code;
use pcre2_oxide::Regex;

// The targets with native code. The list repeats the one in Cargo.toml.
#[cfg(any(
    all(
        target_arch = "x86_64",
        any(windows, target_os = "linux", target_os = "macos")
    ),
    all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
))]
#[allow(unsafe_code)]
mod call;
#[cfg(any(
    all(
        target_arch = "x86_64",
        any(windows, target_os = "linux", target_os = "macos")
    ),
    all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
))]
mod codegen;
#[cfg(any(
    all(
        target_arch = "x86_64",
        any(windows, target_os = "linux", target_os = "macos")
    ),
    all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
))]
mod emit;
#[cfg(any(
    all(
        target_arch = "x86_64",
        any(windows, target_os = "linux", target_os = "macos")
    ),
    all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
))]
#[allow(unsafe_code)]
mod exec;

#[cfg(all(
    any(test, feature = "fuzzing"),
    any(
        all(
            target_arch = "x86_64",
            any(windows, target_os = "linux", target_os = "macos")
        ),
        all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
    )
))]
#[allow(unsafe_code)]
mod guard;
/// Other targets have no pages to guard, and their subjects stay in place.
#[cfg(all(
    feature = "fuzzing",
    not(any(
        all(
            target_arch = "x86_64",
            any(windows, target_os = "linux", target_os = "macos")
        ),
        all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
    ))
))]
mod guard {
    pub(crate) struct Guard;

    impl Guard {
        pub(crate) fn new(_len: usize) -> Option<Guard> {
            None
        }

        pub(crate) fn room(&self) -> usize {
            0
        }

        pub(crate) fn fill(&mut self, _bytes: &[u8], _at_end: bool) -> Option<&[u8]> {
            None
        }
    }
}

/// The comparison of native code with the interpreter for the fuzzers.
/// It is outside semver.
#[cfg(feature = "fuzzing")]
#[doc(hidden)]
pub mod fuzzing;

/// Why a pattern got no native code. The pattern still matches through
/// the interpreter.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum JitError {
    /// The pattern has a part that the code generator does not cover, such
    /// as UTF or a back reference, or the target has no native code.
    Unsupported,
    /// The system gave no executable memory.
    Memory,
    /// Cranelift failed on the code. That is a bug of this crate.
    Codegen(String),
}

impl fmt::Display for JitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            JitError::Unsupported => f.write_str("the pattern has no native code"),
            JitError::Memory => f.write_str("no executable memory for native code"),
            JitError::Codegen(why) => write!(f, "native code failed to compile: {why}"),
        }
    }
}

impl std::error::Error for JitError {}

/// Native code for a compiled pattern.
pub trait JitExt {
    /// Compiles the pattern into native code, once. The clones of a
    /// `Regex` share it. A pattern with `(*NO_JIT)` gets no code and no
    /// error, as in the original.
    fn jit(&self) -> Result<(), JitError>;

    /// Whether the matches of the pattern run in native code.
    fn is_jit(&self) -> bool;
}

impl<M: Memory> JitExt for Code<u8, M> {
    fn jit(&self) -> Result<(), JitError> {
        if self.has_native() || self.real_code().header.flags & PCRE2_NOJIT != 0 {
            return Ok(());
        }
        let program = Program::build(&self.real_code()).ok_or(JitError::Unsupported)?;
        native(self, &program)
    }

    fn is_jit(&self) -> bool {
        self.has_native()
    }
}

impl JitExt for Regex {
    fn jit(&self) -> Result<(), JitError> {
        self.code().jit()
    }

    fn is_jit(&self) -> bool {
        self.code().is_jit()
    }
}

/// Gives `code` the native code of `program`.
#[cfg(any(
    all(
        target_arch = "x86_64",
        any(windows, target_os = "linux", target_os = "macos")
    ),
    all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
))]
fn native<M: Memory>(code: &Code<u8, M>, program: &Program) -> Result<(), JitError> {
    codegen::compile(code, program)
}

#[cfg(not(any(
    all(
        target_arch = "x86_64",
        any(windows, target_os = "linux", target_os = "macos")
    ),
    all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
)))]
fn native<M: Memory>(_code: &Code<u8, M>, _program: &Program) -> Result<(), JitError> {
    Err(JitError::Unsupported)
}

/// Whether the text that native code says a match looked at lies inside
/// the text that the interpreter looked at.
#[cfg(any(test, feature = "fuzzing"))]
fn within(native: (usize, usize), interpreter: (usize, usize)) -> bool {
    interpreter.0 <= native.0 && native.1 <= interpreter.1
}

#[cfg(test)]
mod tests {
    use super::*;
    use pcre2_oxide::RegexBuilder;

    #[test]
    fn a_pattern_without_a_program_stays_on_the_interpreter() {
        for pattern in [r"(a)\1", r"(?=a)b", r"\p{L}", r"a(*THEN)b"] {
            let re = Regex::new(pattern).unwrap();
            assert_eq!(re.jit(), Err(JitError::Unsupported), "{pattern}");
            assert!(!re.is_jit());
        }
        let utf = RegexBuilder::new().utf(true).build("abc").unwrap();
        assert_eq!(utf.jit(), Err(JitError::Unsupported));
    }

    #[test]
    fn a_pattern_with_too_many_items_stays_on_the_interpreter() {
        let pattern = vec!["a"; 2000].join("|");
        let re = Regex::new(&pattern).unwrap();
        assert_eq!(re.jit(), Err(JitError::Unsupported));
        assert!(re.is_match(b"xa").unwrap());
    }

    #[test]
    fn no_jit_in_the_pattern_gives_no_code_and_no_error() {
        let re = Regex::new("(*NO_JIT)abc").unwrap();
        assert_eq!(re.jit(), Ok(()));
        assert!(!re.is_jit());
        assert!(re.is_match(b"xabc").unwrap());
    }

    #[test]
    fn errors_read_as_text() {
        assert_eq!(
            JitError::Codegen("bad".into()).to_string(),
            "native code failed to compile: bad"
        );
        assert!(!JitError::Unsupported.to_string().is_empty());
        assert!(!JitError::Memory.to_string().is_empty());
    }
}
