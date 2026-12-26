//! Native code for the patterns of `pcre2-oxide`, made with Cranelift.
//!
//! `jit()` turns a compiled pattern into machine code, as
//! `pcre2_jit_compile()` does in the original. The matches of the pattern
//! then run each try in that code, and return what the interpreter
//! returns. A pattern that the code generator does not cover stays on the
//! interpreter. So does a partial match, a match with a budget of work,
//! a function that stops it or a memory of failures, and a match with an
//! offset limit.
//!
//! `jit_when_hot()` makes the code later, once the searches of the pattern
//! have looked at 64 KiB of text, and more for a large pattern. A pattern
//! used for a few searches then saves the time of compiling it.
//! Substitutions do not count.
//!
//! After a match in native code, `MatchData::leftchar()` and
//! `MatchData::rightchar()` can report a shorter text than the interpreter
//! looked at. They always cover the match. The original has no such text
//! after a match in its JIT.
//!
//! ```
//! use pcre2_oxide::Regex;
//! use pcre2_oxide_jit::{JitError, JitExt};
//!
//! let re = Regex::new(r"(?>\w+) \w+").unwrap();
//! // Atomic groups are left to the interpreter.
//! assert!(matches!(re.jit(), Err(JitError::Unsupported)));
//! assert!(!re.is_jit());
//! assert!(re.is_match(b"hey hey").unwrap());
//! ```

#![deny(unsafe_code)]
#![deny(unsafe_op_in_unsafe_fn)]
#![warn(clippy::undocumented_unsafe_blocks)]

use std::fmt;

use pcre2_oxide::raw::config::LINK_SIZE;
use pcre2_oxide::raw::internal::{
    NativeCode, Program, RealCode, HOT_TEXT, OP_BRA, OP_CHAR, OP_CHARI, OP_END, OP_KET, PCRE2_NOJIT,
};
use pcre2_oxide::raw::memory::Memory;
use pcre2_oxide::raw::{Code, PCRE2_UTF};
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
    any(test, feature = "__fuzzing"),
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
    feature = "__fuzzing",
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

/// Tells the tests and the fuzzers who gave the answer of a search. Code
/// that always leaves its search to the interpreter agrees with it too.
#[cfg(any(test, feature = "__fuzzing"))]
#[allow(dead_code)]
// The initializer is const, and the lint fires on it all the same.
#[allow(clippy::missing_const_for_thread_local)]
mod tally {
    use std::cell::Cell;

    thread_local! {
        /// The calls of native code that gave an answer, and the ones that
        /// left the search to the interpreter.
        static CALLS: Cell<(u32, u32)> = const { Cell::new((0, 0)) };
    }

    pub(crate) fn note(answered: bool) {
        CALLS.with(|calls| {
            let (answers, left) = calls.get();
            calls.set((answers + u32::from(answered), left + u32::from(!answered)));
        });
    }

    /// Whether native code alone gave the answer since the last call of
    /// this. A search can also end before it comes to any code.
    pub(crate) fn take() -> bool {
        matches!(CALLS.take(), (1.., 0))
    }
}

/// The comparison of native code with the interpreter for the fuzzers.
/// It is outside semver.
#[cfg(feature = "__fuzzing")]
#[doc(hidden)]
pub mod fuzzing;

/// Why a pattern got no native code. The pattern still matches through
/// the interpreter.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum JitError {
    /// The target has no native code, or the code generator does not cover
    /// the pattern, such as a repeated back reference, a caseless one in
    /// UTF, one to a name of several groups, a recursion, a lazy,
    /// possessive or atomic group, a lookaround inside another,
    /// `^` and `$` in multiline mode, a pattern of more than about 80
    /// items, and the options `FIRSTLINE`, `NO_START_OPTIMIZE` and
    /// `MATCH_UNSET_BACKREF`. The same applies under a newline convention
    /// with CRLF, unless the pattern has a CR or an LF.
    Unsupported,
    /// The system gave no executable memory.
    Memory,
    /// Cranelift failed on the code. That is a bug in this crate.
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

/// The example of the README, which the tests run.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;

mod sealed {
    pub trait Sealed {}

    impl Sealed for pcre2_oxide::Regex {}
    impl Sealed for pcre2_oxide::raw::Code<u8> {}
}

/// Native code for a compiled pattern. Only `Regex` and `raw::Code<u8>`
/// have it.
pub trait JitExt: sealed::Sealed {
    /// Compiles the pattern into native code, once. The clones of a
    /// `Regex` share it. A pattern with `(*NO_JIT)` gets no code and no
    /// error, as in the original. The thread needs more than 64 KiB of
    /// stack.
    fn jit(&self) -> Result<(), JitError>;

    /// Gives the pattern native code once its searches have looked at
    /// 64 KiB of text, and more for a large pattern. A search looks at the
    /// text up to the end of its match, or at all of it when it fails.
    /// Below that the interpreter is faster than compiling. The search
    /// that makes the pattern hot also makes its code, for the searches
    /// after it. A pattern that is one string of characters never gets
    /// it, as the interpreter finds such a string about as fast. Returns
    /// `Unsupported` for any other pattern that `jit()` has no code for.
    /// The check takes about a tenth of the time of `jit()`. A thread that
    /// searches needs the stack that `jit()` needs.
    fn jit_when_hot(&self) -> Result<(), JitError>;

    /// Whether the matches of the pattern run in native code.
    fn is_jit(&self) -> bool;
}

/// `JitExt::jit()` for a pattern in any memory. It is outside semver.
#[doc(hidden)]
pub fn jit_code<M: Memory>(code: &Code<u8, M>) -> Result<(), JitError> {
    if code.has_native() || code.real_code().header.flags & PCRE2_NOJIT != 0 {
        return Ok(());
    }
    let program = Program::build(&code.real_code()).ok_or(JitError::Unsupported)?;
    // Another thread may have given the pattern its code first, which is
    // as good as this one.
    code.set_native(native(code.real_code(), &program)?);
    Ok(())
}

impl JitExt for Code<u8> {
    fn jit(&self) -> Result<(), JitError> {
        jit_code(self)
    }

    fn jit_when_hot(&self) -> Result<(), JitError> {
        let re = self.real_code();
        if self.has_native() || re.header.flags & PCRE2_NOJIT != 0 || literal(&re) {
            return Ok(());
        }
        let program = Program::build(&re).ok_or(JitError::Unsupported)?;
        check(re, &program)?;
        // The time to make the code grows with the program, faster than
        // the time of the interpreter on it.
        let limit = HOT_TEXT.saturating_mul((program.insts().len() / 8).max(1));
        self.set_hot(hot, limit);
        Ok(())
    }

    fn is_jit(&self) -> bool {
        self.has_native()
    }
}

/// The native code of a pattern that became hot. It is made in a search,
/// so a panic of the emitter leaves the pattern on the interpreter there.
fn hot(re: RealCode<'_, u8>) -> Option<NativeCode> {
    let make = || native(re, &Program::build(&re)?).ok();
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(make))
        .ok()
        .flatten()
}

/// Whether `code` is one branch of characters and nothing else. The
/// interpreter looks for the first one with `memchr()` and checks the rest,
/// which native code does not beat by enough to pay for itself.
fn literal(re: &RealCode<'_, u8>) -> bool {
    let utf = re.overall_options & PCRE2_UTF != 0;
    let mut rest = match re.code {
        [OP_BRA, rest @ ..] => rest.get(LINK_SIZE..).unwrap_or_default(),
        _ => return false,
    };
    while let [OP_CHAR | OP_CHARI, _, tail @ ..] = rest {
        rest = tail;
        // The other bytes of a character.
        while let ([0x80..=0xbf, tail @ ..], true) = (rest, utf) {
            rest = tail;
        }
    }
    rest.first() == Some(&OP_KET) && rest.get(1 + LINK_SIZE) == Some(&OP_END)
}

impl JitExt for Regex {
    fn jit(&self) -> Result<(), JitError> {
        self.code().jit()
    }

    fn jit_when_hot(&self) -> Result<(), JitError> {
        self.code().jit_when_hot()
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
fn native(re: RealCode<'_, u8>, program: &Program) -> Result<NativeCode, JitError> {
    codegen::compile(re, program)
}

/// Whether `native()` has code for `program`.
#[cfg(any(
    all(
        target_arch = "x86_64",
        any(windows, target_os = "linux", target_os = "macos")
    ),
    all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
))]
fn check(re: RealCode<'_, u8>, program: &Program) -> Result<(), JitError> {
    codegen::check(re, program)
}

#[cfg(not(any(
    all(
        target_arch = "x86_64",
        any(windows, target_os = "linux", target_os = "macos")
    ),
    all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
)))]
fn native(_re: RealCode<'_, u8>, _program: &Program) -> Result<NativeCode, JitError> {
    Err(JitError::Unsupported)
}

#[cfg(not(any(
    all(
        target_arch = "x86_64",
        any(windows, target_os = "linux", target_os = "macos")
    ),
    all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
)))]
fn check(_re: RealCode<'_, u8>, _program: &Program) -> Result<(), JitError> {
    Err(JitError::Unsupported)
}

/// Whether this target has native code. Elsewhere a pattern that is
/// promised native code stays on the interpreter.
#[cfg(test)]
const NATIVE: bool = cfg!(any(
    all(
        target_arch = "x86_64",
        any(windows, target_os = "linux", target_os = "macos")
    ),
    all(
        target_arch = "aarch64",
        any(target_os = "linux", target_os = "macos")
    )
));

/// Whether the text that native code says a match looked at lies inside
/// the text that the interpreter looked at.
#[cfg(any(test, feature = "__fuzzing"))]
fn within(native: (usize, usize), interpreter: (usize, usize)) -> bool {
    interpreter.0 <= native.0 && native.1 <= interpreter.1
}

#[cfg(test)]
mod tests {
    use super::*;
    use pcre2_oxide::raw::PCRE2_FIRSTLINE;
    use pcre2_oxide::RegexBuilder;

    #[test]
    fn a_pattern_without_a_program_stays_on_the_interpreter() {
        for pattern in [r"(a)\1+", r"(?=a(?!b))\w", r"\p{L}", r"a(*THEN)b"] {
            let re = Regex::new(pattern).unwrap();
            assert_eq!(re.jit(), Err(JitError::Unsupported), "{pattern}");
            assert!(!re.is_jit());
        }
        let utf = RegexBuilder::new().utf(true).build("abc").unwrap();
        assert_eq!(utf.jit().is_ok(), NATIVE);
        assert_eq!(utf.is_jit(), NATIVE);
        // A repeat of a character from 128 on stays on the interpreter.
        let utf = RegexBuilder::new().utf(true).build("é+").unwrap();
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

    const HOT: usize = 64 * 1024;

    /// Promises native code, which other targets refuse.
    fn promise(re: &Regex) {
        assert_eq!(re.jit_when_hot().is_ok(), NATIVE, "{}", re.as_str());
    }

    fn found(re: &Regex, subject: &[u8], start: usize) -> Option<std::ops::Range<usize>> {
        re.find_at(subject, start).unwrap().map(|m| m.range())
    }

    #[test]
    fn a_pattern_gets_native_code_once_its_searches_saw_enough_text() {
        let plain = Regex::new(r"\w+\d").unwrap();
        let re = Regex::new(r"\w+\d").unwrap();
        promise(&re);
        // The clones of a `Regex` share the count and the code.
        let clone = re.clone();
        let subject = [b"word ".repeat(200), b"x1".to_vec()].concat();
        // A search counts the text from its start offset.
        let start = 2;
        let len = subject.len() - start;
        for k in 0..HOT / len + 3 {
            assert_eq!(re.is_jit(), NATIVE && k * len >= HOT, "search {k}");
            assert_eq!(found(&re, &subject, start), found(&plain, &subject, start));
        }
        assert_eq!(clone.is_jit(), NATIVE);
        assert!(!plain.is_jit());
    }

    #[test]
    fn a_search_counts_the_text_up_to_the_end_of_its_match() {
        let re = Regex::new(r"\w+").unwrap();
        promise(&re);
        let subject = [b"ab ".to_vec(), vec![b' '; 2 * HOT]].concat();
        for k in 0..HOT / 2 + 2 {
            assert_eq!(re.is_jit(), NATIVE && k * 2 >= HOT, "search {k}");
            assert_eq!(found(&re, &subject, 0), Some(0..2));
        }
    }

    #[test]
    fn a_large_pattern_waits_for_more_text() {
        let words: Vec<String> = (0..8).map(|n| format!("w{n}x\\d+")).collect();
        let re = Regex::new(&words.join("|")).unwrap();
        let insts = Program::build(&re.code().real_code())
            .unwrap()
            .insts()
            .len();
        let limit = HOT * (insts / 8);
        assert!(limit > 2 * HOT, "{insts} instructions");
        promise(&re);
        let subject = vec![b'w'; 4096];
        for k in 0..limit / subject.len() + 2 {
            assert_eq!(
                re.is_jit(),
                NATIVE && k * subject.len() >= limit,
                "search {k}"
            );
            assert_eq!(found(&re, &subject, 0), None);
        }
    }

    #[test]
    fn short_searches_also_make_a_pattern_hot() {
        let re = Regex::new(r"(a)(b)").unwrap();
        promise(&re);
        for k in 0..HOT / 3 + 2 {
            assert_eq!(re.is_jit(), NATIVE && k * 3 >= HOT, "search {k}");
            assert_eq!(found(&re, b"xab", 0), Some(1..3));
        }
    }

    #[test]
    fn searches_in_threads_make_a_pattern_hot_once() {
        let re = Regex::new(r"zebra|giraffe").unwrap();
        promise(&re);
        let subject = [vec![b'x'; 999], b"giraffe".to_vec()].concat();
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    for _ in 0..HOT / subject.len() {
                        assert_eq!(found(&re, &subject, 0), Some(999..1006));
                    }
                });
            }
        });
        assert_eq!(re.is_jit(), NATIVE);
    }

    #[test]
    fn a_string_of_characters_never_gets_native_code() {
        let mut patterns: Vec<Regex> = ["zebra", r"labore\. The", "", "a"]
            .iter()
            .map(|pattern| Regex::new(pattern).unwrap())
            .collect();
        patterns.push(RegexBuilder::new().caseless(true).build("ZEBRA").unwrap());
        let subject = [vec![b'x'; 4096], b"zebra".to_vec()].concat();
        for re in &patterns {
            re.jit_when_hot().unwrap();
            for _ in 0..2 * HOT / subject.len() {
                re.find(&subject).unwrap();
            }
            assert!(!re.is_jit(), "{}", re.as_str());
        }
        // One more item makes a pattern worth native code.
        for pattern in ["zebr[ab]", "^zebra", "zebra$", "(zebra)"] {
            let re = Regex::new(pattern).unwrap();
            promise(&re);
            for _ in 0..2 * HOT / subject.len() {
                re.find(&subject).unwrap();
            }
            assert_eq!(re.is_jit(), NATIVE, "{pattern}");
        }
    }

    #[test]
    fn a_promise_of_native_code_fails_where_jit_fails() {
        let words: Vec<String> = (0..400).map(|n| format!("w{n}")).collect();
        for pattern in [
            r"(a)\1+",
            r"(?:ab|c)+?x\d",
            r"(?m)^a+b",
            r"(*CRLF)a+b",
            r"(*NO_START_OPT)a+b",
            &words.join("|"),
        ] {
            let re = Regex::new(pattern).unwrap();
            assert_eq!(re.jit(), Err(JitError::Unsupported), "{pattern}");
            assert_eq!(re.jit_when_hot(), Err(JitError::Unsupported), "{pattern}");
        }
        let re = RegexBuilder::new()
            .options(PCRE2_FIRSTLINE)
            .build("a+b")
            .unwrap();
        assert_eq!(re.jit_when_hot(), Err(JitError::Unsupported));
        let re = Regex::new("(*NO_JIT)a+b").unwrap();
        assert_eq!(re.jit_when_hot(), Ok(()));
        for _ in 0..HOT {
            assert!(re.is_match(b"aab").unwrap());
        }
        assert!(!re.is_jit());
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
