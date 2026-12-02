//! The interface for Rust over the library, a compiled pattern with its
//! searches. The original has no such module, it is the face of the port.

mod builder;
mod captures;
mod error;
mod iter;
mod pool;
mod replace;
#[cfg(test)]
mod tests;

use std::borrow::Cow;
use std::fmt;
use std::ops::Range;
use std::panic::{RefUnwindSafe, UnwindSafe};
use std::sync::Arc;

pub use builder::RegexBuilder;
pub use captures::{CaptureLocations, CaptureNames, Captures};
pub use error::{Error, ErrorKind};
pub use iter::{CaptureMatches, Matches};

use crate::compile::Code;
use crate::consts::*;
use crate::context::{MatchContext, MatchSettings};
use crate::match_data::MatchData;
use crate::r#match::{match_scan, UtfScan};
use pool::Pool;

/// One match in a subject, with the offsets of its start and end in bytes.
///
/// `\K` in a lookahead can make a match end before it starts, as in
/// `(?=ab\K)` with `PCRE2_EXTRA_ALLOW_LOOKAROUND_BSK`. Then
/// [`start`](Match::start) is greater than [`end`](Match::end), and the
/// match has no bytes.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Match<'s> {
    subject: &'s [u8],
    start: usize,
    end: usize,
}

impl<'s> Match<'s> {
    fn new(subject: &'s [u8], start: usize, end: usize) -> Match<'s> {
        Match {
            subject,
            start,
            end,
        }
    }

    /// The offset of the first byte of the match.
    pub fn start(&self) -> usize {
        self.start
    }

    /// The offset after the last byte of the match.
    pub fn end(&self) -> usize {
        self.end
    }

    /// The offsets of the match as a range, which is empty at the start of a
    /// match that ends before it starts. A slice of the subject by the range
    /// never panics.
    pub fn range(&self) -> Range<usize> {
        self.start..self.end.max(self.start)
    }

    /// The length of the match in bytes.
    pub fn len(&self) -> usize {
        self.end.saturating_sub(self.start)
    }

    /// Whether the match has no bytes.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The bytes of the match. A match that ends before it starts, which
    /// `\K` in a lookahead makes, has none.
    pub fn as_bytes(&self) -> &'s [u8] {
        self.subject.get(self.start..self.end).unwrap_or_default()
    }
}

impl fmt::Debug for Match<'_> {
    /// The offsets and the bytes of the match, with the bytes outside
    /// printable ASCII escaped. The rest of the subject is left out.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Match")
            .field("start", &self.start)
            .field("end", &self.end)
            .field("bytes", &self.as_bytes().escape_ascii().to_string())
            .finish()
    }
}

/// A compiled pattern that searches subjects of bytes.
///
/// Without options the pattern works as in PCRE2 by default. A character is
/// one byte, and `\w`, `\d` and the other classes know ASCII alone.
/// [`RegexBuilder::utf`] or `(*UTF)` at the start of the pattern makes it
/// read UTF-8.
///
/// A `Regex` can search from many threads at once. A clone shares the
/// compiled code.
pub struct Regex {
    pattern: Box<str>,
    code: Arc<Code>,
    names: Arc<[Option<String>]>,
    context: Option<Arc<MatchContext>>,
    // The shards of the pool take more than a kibibyte, and a regex stays
    // small to move with it on the heap.
    pool: Box<Pool>,
}

impl Regex {
    /// Compiles `pattern` with no options.
    ///
    /// ```
    /// use pcre2_oxide::{ErrorKind, Regex};
    ///
    /// assert!(Regex::new(r"\w+").is_ok());
    /// let error = Regex::new("a(b").unwrap_err();
    /// assert_eq!(error.kind(), ErrorKind::Compile);
    /// assert_eq!(error.offset(), Some(3));
    /// ```
    pub fn new(pattern: &str) -> Result<Regex, Error> {
        RegexBuilder::new().build(pattern)
    }

    fn from_parts(pattern: &str, code: Code, context: Option<Arc<MatchContext>>) -> Regex {
        let code = Arc::new(code);
        Regex {
            pattern: pattern.into(),
            pool: Box::new(Pool::new(Arc::clone(&code))),
            names: captures::capture_names(&code),
            code,
            context,
        }
    }

    /// The pattern as it was given.
    pub fn as_str(&self) -> &str {
        &self.pattern
    }

    /// The compiled code, for the functions of [`raw`](crate::raw).
    pub fn code(&self) -> &Code {
        &self.code
    }

    /// Whether the pattern matches somewhere in `subject`.
    pub fn is_match(&self, subject: &[u8]) -> Result<bool, Error> {
        self.is_match_at(subject, 0)
    }

    /// Whether the pattern matches in `subject` from the offset `start`.
    /// Lookbehinds and `\b` see the bytes before `start`.
    pub fn is_match_at(&self, subject: &[u8], start: usize) -> Result<bool, Error> {
        let mut guard = self.pool.get();
        self.search(guard.data(), subject, start, 0, &mut UtfScan::default())
    }

    /// The first match in `subject`.
    ///
    /// ```
    /// use pcre2_oxide::Regex;
    ///
    /// let number = Regex::new(r"\d+").unwrap();
    /// let found = number.find(b"room 101").unwrap().unwrap();
    /// assert_eq!(found.range(), 5..8);
    /// assert_eq!(number.find(b"none").unwrap(), None);
    /// ```
    pub fn find<'s>(&self, subject: &'s [u8]) -> Result<Option<Match<'s>>, Error> {
        self.find_at(subject, 0)
    }

    /// The first match in `subject` from the offset `start`. A start past
    /// the end of the subject gives the error `PCRE2_ERROR_BADOFFSET`.
    pub fn find_at<'s>(&self, subject: &'s [u8], start: usize) -> Result<Option<Match<'s>>, Error> {
        self.find_at_options(subject, start, 0, &mut UtfScan::default())
    }

    /// `find_at` with options of `pcre2_match()` and the check of the
    /// subject that the search before made. The iterators of
    /// `pcre2-oxide-compat` pass `PCRE2_NO_UTF_CHECK` after the first
    /// search. Not part of the API and outside semver.
    #[doc(hidden)]
    pub fn find_at_options<'s>(
        &self,
        subject: &'s [u8],
        start: usize,
        options: u32,
        scan: &mut UtfScan,
    ) -> Result<Option<Match<'s>>, Error> {
        let mut guard = self.pool.get();
        let data = guard.data();
        if !self.search(data, subject, start, options, scan)? {
            return Ok(None);
        }
        Ok(Some(whole(data, subject)))
    }

    /// The first match in `subject` with its groups.
    ///
    /// ```
    /// use pcre2_oxide::Regex;
    ///
    /// let pair = Regex::new(r"(\w+)=(?<value>\w*)").unwrap();
    /// let found = pair.captures(b"key=on").unwrap().unwrap();
    /// assert_eq!(found.get(1).unwrap().as_bytes(), b"key");
    /// assert_eq!(found.name("value").unwrap().as_bytes(), b"on");
    /// ```
    pub fn captures<'s>(&self, subject: &'s [u8]) -> Result<Option<Captures<'s>>, Error> {
        let mut locs = self.capture_locations();
        if self.captures_read(&mut locs, subject)?.is_none() {
            return Ok(None);
        }
        Ok(Some(Captures::new(subject, locs, &self.names)))
    }

    /// Searches `subject` and puts the offsets of the groups in `locs`.
    /// Gives the whole match.
    pub fn captures_read<'s>(
        &self,
        locs: &mut CaptureLocations,
        subject: &'s [u8],
    ) -> Result<Option<Match<'s>>, Error> {
        self.captures_read_at(locs, subject, 0)
    }

    /// `captures_read` from the offset `start`. Locations made by another
    /// pattern are replaced with ones of this pattern first.
    pub fn captures_read_at<'s>(
        &self,
        locs: &mut CaptureLocations,
        subject: &'s [u8],
        start: usize,
    ) -> Result<Option<Match<'s>>, Error> {
        self.captures_read_at_options(locs, subject, start, 0, &mut UtfScan::default())
    }

    /// `captures_read_at` with options of `pcre2_match()`, as
    /// `find_at_options`. Not part of the API and outside semver.
    #[doc(hidden)]
    pub fn captures_read_at_options<'s>(
        &self,
        locs: &mut CaptureLocations,
        subject: &'s [u8],
        start: usize,
        options: u32,
        scan: &mut UtfScan,
    ) -> Result<Option<Match<'s>>, Error> {
        if !Arc::ptr_eq(&locs.code, &self.code) {
            *locs = self.capture_locations();
        }
        let mut guard = self.pool.get();
        let data = guard.data();
        let matched = self.search(data, subject, start, options, scan);
        locs.set(data, matched == Ok(true));
        Ok(matched?.then(|| whole(data, subject)))
    }

    /// The name of each group, with `None` for a group without one. The
    /// first is the whole match, which has no name.
    ///
    /// ```
    /// use pcre2_oxide::Regex;
    ///
    /// let date = Regex::new(r"(?<year>\d{4})-(\d\d)").unwrap();
    /// let names: Vec<_> = date.capture_names().collect();
    /// assert_eq!(names, [None, Some("year"), None]);
    /// ```
    pub fn capture_names(&self) -> CaptureNames<'_> {
        CaptureNames::new(&self.names)
    }

    /// The number of groups with the whole match, so at least 1.
    pub fn captures_len(&self) -> usize {
        self.names.len()
    }

    /// An empty set of group offsets for `captures_read`.
    pub fn capture_locations(&self) -> CaptureLocations {
        CaptureLocations::new(&self.code)
    }

    /// All matches in `subject`, in the order of a global search of the
    /// original. Perl with `/g`, `pcre2test` with `/g` and a substitution
    /// with `PCRE2_SUBSTITUTE_GLOBAL` find the same matches.
    ///
    /// After an empty match the search tries the same place again for a
    /// match with some bytes and moves on after that. So `a*` on `baaab`
    /// gives the matches at 0..0, 1..4, 4..4 and 5..5. The `regex` crate
    /// leaves out the empty match at 4..4, which touches the match before
    /// it.
    ///
    /// An error is given once, and the iterator ends after it.
    ///
    /// ```
    /// use pcre2_oxide::Regex;
    ///
    /// let a = Regex::new("a*").unwrap();
    /// let found: Vec<_> = a.find_iter(b"baaab").map(|m| m.unwrap().range()).collect();
    /// assert_eq!(found, [0..0, 1..4, 4..4, 5..5]);
    /// ```
    pub fn find_iter<'r, 's>(&'r self, subject: &'s [u8]) -> Matches<'r, 's> {
        Matches::new(self, subject)
    }

    /// All matches in `subject` with their groups, in the order of
    /// [`find_iter`](Regex::find_iter).
    ///
    /// ```
    /// use pcre2_oxide::Regex;
    ///
    /// let pair = Regex::new(r"(\w+)=(\w+)").unwrap();
    /// let keys: Vec<Vec<u8>> = pair
    ///     .captures_iter(b"a=1 b=2")
    ///     .map(|found| found.unwrap().get(1).unwrap().as_bytes().to_vec())
    ///     .collect();
    /// assert_eq!(keys, [b"a", b"b"]);
    /// ```
    pub fn captures_iter<'r, 's>(&'r self, subject: &'s [u8]) -> CaptureMatches<'r, 's> {
        CaptureMatches::new(self, subject)
    }

    /// The subject with the first match replaced. Without a match it is the
    /// subject itself.
    ///
    /// The replacement has the syntax of `pcre2_substitute()`. `$1` or
    /// `${1}` is a group by number, `${name}` a group by name and `$$` a
    /// dollar. `$1a` is group 1 with an `a` after it, where the `regex`
    /// crate reads a group with the name `1a`.
    ///
    /// ```
    /// use pcre2_oxide::Regex;
    ///
    /// let word = Regex::new(r"(\w+)").unwrap();
    /// assert_eq!(&*word.replace(b"hi there", b"[$1]").unwrap(), b"[hi] there");
    /// assert_eq!(&*word.replace_all(b"hi there", b"<$1>").unwrap(), b"<hi> <there>");
    /// ```
    pub fn replace<'s>(
        &self,
        subject: &'s [u8],
        replacement: &[u8],
    ) -> Result<Cow<'s, [u8]>, Error> {
        replace::replace(self, subject, replacement, 0)
    }

    /// The subject with every match replaced. Without a match it is the
    /// subject itself.
    ///
    /// The matches are the ones of [`find_iter`](Regex::find_iter). A match
    /// that `\K` makes end before it starts gives the error
    /// `PCRE2_ERROR_BADSUBSPATTERN`, as in `pcre2_substitute()`.
    pub fn replace_all<'s>(
        &self,
        subject: &'s [u8],
        replacement: &[u8],
    ) -> Result<Cow<'s, [u8]>, Error> {
        replace::replace(self, subject, replacement, PCRE2_SUBSTITUTE_GLOBAL)
    }

    /// A substitution with any `PCRE2_SUBSTITUTE_` and match options of
    /// [`raw`](crate::raw). `PCRE2_SUBSTITUTE_EXTENDED` turns on the
    /// conditions such as `${1:+yes:no}` and the case escapes such as `\U`.
    ///
    /// An error in the replacement has the kind [`ErrorKind::Substitute`]
    /// and its offset in the replacement. Any other error has the kind
    /// [`ErrorKind::Match`]. The number of substitutions and a match of the
    /// caller need [`raw::substitute`](crate::raw::substitute), and
    /// `PCRE2_SUBSTITUTE_MATCHED` here gives the error `PCRE2_ERROR_NULL` of
    /// a missing match.
    ///
    /// ```
    /// use pcre2_oxide::raw::{PCRE2_SUBSTITUTE_EXTENDED, PCRE2_SUBSTITUTE_GLOBAL};
    /// use pcre2_oxide::Regex;
    ///
    /// let word = Regex::new(r"\w+").unwrap();
    /// let options = PCRE2_SUBSTITUTE_GLOBAL | PCRE2_SUBSTITUTE_EXTENDED;
    /// let upper = word.substitute(b"one two", br"\u$0", options).unwrap();
    /// assert_eq!(upper, b"One Two");
    /// ```
    pub fn substitute(
        &self,
        subject: &[u8],
        replacement: &[u8],
        options: u32,
    ) -> Result<Vec<u8>, Error> {
        replace::substitute(self, subject, replacement, options)
    }

    /// One search with `pcre2_match()`. True for a match, false for none.
    fn search(
        &self,
        data: &mut MatchData,
        subject: &[u8],
        start: usize,
        options: u32,
        scan: &mut UtfScan,
    ) -> Result<bool, Error> {
        let settings = self
            .context
            .as_deref()
            .map_or_else(MatchSettings::default, MatchContext::settings);
        let rc = match_scan(&*self.code, subject, start, options, &settings, data, scan);
        match rc {
            PCRE2_ERROR_NOMATCH => Ok(false),
            rc if rc >= 0 => Ok(true),
            rc => Err(match_error(rc, data)),
        }
    }
}

/// The error of a failed search. An invalid UTF-8 subject has the offset of
/// the bad character, which `pcre2_get_startchar()` gives.
fn match_error(rc: i32, data: &MatchData) -> Error {
    let offset = (PCRE2_ERROR_UTF8_ERR21..=PCRE2_ERROR_UTF8_ERR1)
        .contains(&rc)
        .then(|| data.startchar());
    Error::new(ErrorKind::Match, rc, offset)
}

/// The whole match of the last search.
fn whole<'s>(data: &MatchData, subject: &'s [u8]) -> Match<'s> {
    match data.ovector() {
        [start, end, ..] => Match::new(subject, *start, *end),
        _ => Match::new(subject, 0, 0),
    }
}

impl Clone for Regex {
    fn clone(&self) -> Regex {
        Regex {
            pattern: self.pattern.clone(),
            code: Arc::clone(&self.code),
            names: Arc::clone(&self.names),
            context: self.context.clone(),
            pool: Box::new(Pool::new(Arc::clone(&self.code))),
        }
    }
}

impl fmt::Debug for Regex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Regex").field(&self.pattern).finish()
    }
}

// A panic in a search leaves the pattern as it was. A panic in a callout of
// the builder unwinds through the search, the match data goes back to the
// pool and is set up again by the next search. The state of the callout
// itself is the business of the caller.
impl UnwindSafe for Regex {}
impl RefUnwindSafe for Regex {}

// A pattern and the blocks of its searches can go to other threads, as the
// compiled code and match data of the original can.
const _: () = {
    const fn shared<T: Send + Sync + UnwindSafe + RefUnwindSafe>() {}
    shared::<Regex>();
    shared::<MatchData<u8>>();
    shared::<MatchData<u16>>();
    shared::<MatchData<u32>>();
};

/// A pattern that matches `text` literally, with any options except
/// `PCRE2_LITERAL`, which reads the quote itself as text.
///
/// The text goes between `\Q` and `\E`, which PCRE2 reads as plain
/// characters, white space of extended mode included. A `\E` in the text
/// ends the quote, gets a backslash of its own and starts a new quote.
///
/// ```
/// use pcre2_oxide::{escape, Regex, RegexBuilder};
///
/// let price = Regex::new(&escape("$1.50")).unwrap();
/// assert!(price.is_match(b"costs $1.50").unwrap());
/// assert!(!price.is_match(b"costs $1x50").unwrap());
/// let spaced = RegexBuilder::new().extended(true).build(&escape("a b#")).unwrap();
/// assert!(spaced.is_match(b"a b#").unwrap());
/// ```
pub fn escape(text: &str) -> String {
    format!(r"\Q{}\E", text.replace(r"\E", r"\E\\E\Q"))
}

/// The major and minor version of PCRE2 that the port follows, such as
/// `(10, 49)`.
pub fn version() -> (u32, u32) {
    (crate::raw::PCRE2_MAJOR, crate::raw::PCRE2_MINOR)
}
