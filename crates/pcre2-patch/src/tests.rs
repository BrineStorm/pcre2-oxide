//! The public interface of the `pcre2` crate 0.2.11, item by item, as code
//! that uses this package sees it. A function or a trait that is missing or
//! has another signature fails the build of the tests.

// The signatures are written out in full, so that they read as in the
// documentation of the original.
#![allow(clippy::type_complexity)]

use std::ffi::c_int;
use std::fmt::{Debug, Display};
use std::ops::Index;
use std::panic::{RefUnwindSafe, UnwindSafe};

use crate::bytes::{
    CaptureLocations, CaptureMatches, Captures, Match, Matches, Regex, RegexBuilder,
};
use crate::{escape, is_jit_available, version, Error, ErrorKind};

fn shared<T: Clone + Debug + Send + Sync + UnwindSafe + RefUnwindSafe>() {}
fn match_traits<T: Clone + Copy + Debug + Eq + PartialEq>() {}
fn error_traits<T: Clone + Debug + Display + std::error::Error + Send + Sync + 'static>() {}
fn indexed<'s, T: Debug + Index<usize, Output = [u8]> + for<'i> Index<&'i str, Output = [u8]>>() {}
fn match_items<'r, 's, T: Iterator<Item = Result<Match<'s>, Error>>>() {}
fn capture_items<'r, 's, T: Iterator<Item = Result<Captures<'s>, Error>>>() {}

#[test]
fn functions_of_the_crate() {
    let _: fn() -> bool = is_jit_available;
    let _: fn() -> (u32, u32) = version;
    let _: fn(&str) -> String = escape;
    assert_eq!(escape("a.b"), r"a\.b");
}

#[test]
fn errors() {
    error_traits::<Error>();
    let _: fn(&Error) -> &ErrorKind = Error::kind;
    let _: fn(&Error) -> c_int = Error::code;
    let _: fn(&Error) -> Option<usize> = Error::offset;
    shared::<ErrorKind>();
    for kind in [
        ErrorKind::Compile,
        ErrorKind::JIT,
        ErrorKind::Match,
        ErrorKind::Info,
        ErrorKind::Option,
    ] {
        // The enum is non-exhaustive in the original as well.
        #[allow(unreachable_patterns)]
        match kind {
            ErrorKind::Compile
            | ErrorKind::JIT
            | ErrorKind::Match
            | ErrorKind::Info
            | ErrorKind::Option
            | _ => {}
        }
    }
}

#[test]
#[allow(deprecated)]
fn the_builder() {
    shared::<RegexBuilder>();
    let _: fn() -> RegexBuilder = RegexBuilder::new;
    let _: fn(&RegexBuilder, &str) -> Result<Regex, Error> = RegexBuilder::build;
    type Flag = for<'b> fn(&'b mut RegexBuilder, bool) -> &'b mut RegexBuilder;
    let flags: [Flag; 9] = [
        RegexBuilder::caseless,
        RegexBuilder::dotall,
        RegexBuilder::extended,
        RegexBuilder::multi_line,
        RegexBuilder::crlf,
        RegexBuilder::ucp,
        RegexBuilder::utf,
        RegexBuilder::jit,
        RegexBuilder::jit_if_available,
    ];
    assert_eq!(flags.len(), 9);
    let _: for<'b> fn(&'b mut RegexBuilder) -> &'b mut RegexBuilder =
        RegexBuilder::disable_utf_check;
    let _: for<'b> fn(&'b mut RegexBuilder, Option<usize>) -> &'b mut RegexBuilder =
        RegexBuilder::max_jit_stack_size;
}

#[test]
fn the_regex() {
    shared::<Regex>();
    let _: fn(&str) -> Result<Regex, Error> = Regex::new;
    let _: fn(&Regex, &[u8]) -> Result<bool, Error> = Regex::is_match;
    let _: fn(&Regex, &[u8], usize) -> Result<bool, Error> = Regex::is_match_at;
    let _: for<'s> fn(&Regex, &'s [u8]) -> Result<Option<Match<'s>>, Error> = Regex::find;
    let _: for<'s> fn(&Regex, &'s [u8], usize) -> Result<Option<Match<'s>>, Error> = Regex::find_at;
    let _: for<'r, 's> fn(&'r Regex, &'s [u8]) -> Matches<'r, 's> = Regex::find_iter;
    let _: for<'s> fn(&Regex, &'s [u8]) -> Result<Option<Captures<'s>>, Error> = Regex::captures;
    let _: for<'r, 's> fn(&'r Regex, &'s [u8]) -> CaptureMatches<'r, 's> = Regex::captures_iter;
    let _: for<'s> fn(&Regex, &mut CaptureLocations, &'s [u8]) -> Result<Option<Match<'s>>, Error> =
        Regex::captures_read;
    let _: for<'s> fn(
        &Regex,
        &mut CaptureLocations,
        &'s [u8],
        usize,
    ) -> Result<Option<Match<'s>>, Error> = Regex::captures_read_at;
    let _: fn(&Regex) -> &str = Regex::as_str;
    let _: fn(&Regex) -> &[Option<String>] = Regex::capture_names;
    let _: fn(&Regex) -> usize = Regex::captures_len;
    let _: fn(&Regex) -> CaptureLocations = Regex::capture_locations;
}

#[test]
fn matches_and_groups() {
    match_traits::<Match<'static>>();
    let _: fn(&Match<'static>) -> usize = Match::start;
    let _: fn(&Match<'static>) -> usize = Match::end;
    let _: fn(&Match<'static>) -> &'static [u8] = Match::as_bytes;

    fn locations<T: Clone + Debug + Send + Sync>() {}
    locations::<CaptureLocations>();
    let _: fn(&CaptureLocations, usize) -> Option<(usize, usize)> = CaptureLocations::get;
    let _: fn(&CaptureLocations) -> usize = CaptureLocations::len;

    indexed::<Captures<'static>>();
    let _: fn(&Captures<'static>, usize) -> Option<Match<'static>> = Captures::get;
    let _: fn(&Captures<'static>, &str) -> Option<Match<'static>> = Captures::name;
    let _: fn(&Captures<'static>) -> usize = Captures::len;

    match_items::<Matches<'static, 'static>>();
    capture_items::<CaptureMatches<'static, 'static>>();
}

#[test]
fn a_search_through_the_package() {
    let re = RegexBuilder::new()
        .ucp(true)
        .utf(true)
        .jit_if_available(true)
        .build(r"(?<word>\w+) (\d+)")
        .unwrap();
    let caps = re.captures("Σίσυφος 42".as_bytes()).unwrap().unwrap();
    assert_eq!(&caps["word"], "Σίσυφος".as_bytes());
    assert_eq!(&caps[2], b"42");
    assert_eq!(version(), (10, 49));
}
