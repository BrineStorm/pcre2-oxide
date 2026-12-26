//! Regular expressions that search subjects of bytes, the `bytes` module of
//! the `pcre2` crate. The searches are the ones of `pcre2_oxide::Regex`, and
//! this module keeps what the `pcre2` crate does in its own way, such as its
//! panics, the order of its iterators and its lookup of names.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use pcre2_oxide::raw::{
    PCRE2_ERROR_JIT_BADOPTION, PCRE2_MATCH_INVALID_UTF, PCRE2_NO_UTF_CHECK, PCRE2_UCP, PCRE2_UTF,
};
use pcre2_oxide::GlobalSearch;

use crate::error::Error;

/// One match in a subject, with the offsets of its start and end in bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Match<'s> {
    subject: &'s [u8],
    start: usize,
    end: usize,
}

impl<'s> Match<'s> {
    /// The offset of the first byte of the match.
    #[inline]
    pub fn start(&self) -> usize {
        self.start
    }

    /// The offset after the last byte of the match.
    #[inline]
    pub fn end(&self) -> usize {
        self.end
    }

    /// The bytes of the match.
    #[inline]
    pub fn as_bytes(&self) -> &'s [u8] {
        self.subject.get(self.start..self.end).unwrap_or_default()
    }

    /// The offsets as a pair, for the tests of the `pcre2` crate.
    #[cfg(test)]
    fn as_pair(&self) -> (usize, usize) {
        (self.start, self.end)
    }

    fn new(subject: &'s [u8], start: usize, end: usize) -> Match<'s> {
        Match {
            subject,
            start,
            end,
        }
    }

    fn of(subject: &'s [u8], m: pcre2_oxide::Match<'_>) -> Match<'s> {
        Match::new(subject, m.start(), m.end())
    }
}

/// How `RegexBuilder::build` treats a request for JIT.
#[derive(Clone, Debug)]
enum JitChoice {
    Never,
    Always,
    Attempt,
}

#[derive(Clone, Debug)]
struct Config {
    caseless: bool,
    dotall: bool,
    extended: bool,
    multi_line: bool,
    crlf: bool,
    ucp: bool,
    utf: bool,
    jit: JitChoice,
    max_jit_stack_size: Option<usize>,
}

/// Compiles a pattern with options. All of them are off at first.
#[derive(Clone, Debug)]
pub struct RegexBuilder {
    config: Config,
}

// The interface is the one of the `pcre2` crate, which has `new` alone.
#[allow(clippy::new_without_default)]
impl RegexBuilder {
    /// A builder with all options off.
    pub fn new() -> RegexBuilder {
        RegexBuilder {
            config: Config {
                caseless: false,
                dotall: false,
                extended: false,
                multi_line: false,
                crlf: false,
                ucp: false,
                utf: false,
                jit: JitChoice::Never,
                max_jit_stack_size: None,
            },
        }
    }

    /// Compiles `pattern` with the options of the builder. A pattern that
    /// PCRE2 rejects gives an error of kind `Compile` with the number and
    /// offset of the original. A request for JIT by `jit(true)` gives an
    /// error of kind `JIT`, as PCRE2 built without JIT does.
    pub fn build(&self, pattern: &str) -> Result<Regex, Error> {
        let c = &self.config;
        let mut builder = pcre2_oxide::RegexBuilder::new();
        // The options by bits come first, since they replace the others.
        if c.ucp {
            builder.options(PCRE2_UCP | PCRE2_UTF | PCRE2_MATCH_INVALID_UTF);
        }
        builder
            .caseless(c.caseless)
            .dotall(c.dotall)
            .extended(c.extended)
            .multi_line(c.multi_line)
            .crlf(c.crlf);
        if c.utf {
            builder.utf(true);
        }
        let inner = builder.build(pattern).map_err(Error::core)?;
        // pcre2_jit_compile.c, pcre2_jit_compile(), the answer of a build
        // without JIT.
        if let JitChoice::Always = c.jit {
            return Err(Error::jit(PCRE2_ERROR_JIT_BADOPTION));
        }
        // A later group with the same name replaces an earlier one, as in
        // the `pcre2` crate.
        let capture_names: Vec<Option<String>> = inner
            .capture_names()
            .map(|name| name.map(String::from))
            .collect();
        let capture_names_idx = (capture_names.iter().enumerate())
            .filter_map(|(i, name)| Some((name.clone()?, i)))
            .collect();
        Ok(Regex {
            inner,
            capture_names: capture_names.into(),
            capture_names_idx: Arc::new(capture_names_idx),
        })
    }

    /// Letters match without regard to case, `PCRE2_CASELESS`. With `ucp`
    /// this applies to all of Unicode.
    pub fn caseless(&mut self, yes: bool) -> &mut RegexBuilder {
        self.config.caseless = yes;
        self
    }

    /// `.` matches a newline too, `PCRE2_DOTALL`.
    pub fn dotall(&mut self, yes: bool) -> &mut RegexBuilder {
        self.config.dotall = yes;
        self
    }

    /// White space and `#` comments in the pattern are ignored,
    /// `PCRE2_EXTENDED`.
    pub fn extended(&mut self, yes: bool) -> &mut RegexBuilder {
        self.config.extended = yes;
        self
    }

    /// `^` and `$` match at the start and end of each line,
    /// `PCRE2_MULTILINE`.
    pub fn multi_line(&mut self, yes: bool) -> &mut RegexBuilder {
        self.config.multi_line = yes;
        self
    }

    /// A line ends at `\r`, `\n` or `\r\n`, `PCRE2_NEWLINE_ANYCRLF`.
    pub fn crlf(&mut self, yes: bool) -> &mut RegexBuilder {
        self.config.crlf = yes;
        self
    }

    /// Classes such as `\w` and `\d` follow the Unicode properties,
    /// `PCRE2_UCP`. This turns on UTF-8 too, and a subject may have invalid
    /// UTF-8, which no match includes, `PCRE2_MATCH_INVALID_UTF`.
    pub fn ucp(&mut self, yes: bool) -> &mut RegexBuilder {
        self.config.ucp = yes;
        self
    }

    /// The pattern and the subject are UTF-8, `PCRE2_UTF`. Without `ucp`
    /// a subject with invalid UTF-8 gives an error of kind `Match`.
    pub fn utf(&mut self, yes: bool) -> &mut RegexBuilder {
        self.config.utf = yes;
        self
    }

    /// Has no effect. The `pcre2` crate kept it after `ucp` began to accept
    /// invalid UTF-8.
    #[deprecated(since = "0.2.4", note = "now a no-op due to new PCRE2 features")]
    pub fn disable_utf_check(&mut self) -> &mut RegexBuilder {
        self
    }

    /// Requires JIT. This crate has none, so `build` fails when this is on.
    /// Turns off `jit_if_available`.
    pub fn jit(&mut self, yes: bool) -> &mut RegexBuilder {
        self.config.jit = if yes {
            JitChoice::Always
        } else {
            JitChoice::Never
        };
        self
    }

    /// Uses JIT when there is one. This crate has none, so patterns match
    /// without it. Turns off `jit`.
    pub fn jit_if_available(&mut self, yes: bool) -> &mut RegexBuilder {
        self.config.jit = if yes {
            JitChoice::Attempt
        } else {
            JitChoice::Never
        };
        self
    }

    /// The largest stack of JIT in bytes. Has no effect without JIT.
    pub fn max_jit_stack_size(&mut self, bytes: Option<usize>) -> &mut RegexBuilder {
        self.config.max_jit_stack_size = bytes;
        self
    }
}

/// The `pcre2` crate refuses a start past the end with this panic, where
/// `pcre2_oxide` gives the error `PCRE2_ERROR_BADOFFSET`.
fn check_start(subject: &[u8], start: usize) {
    assert!(
        start <= subject.len(),
        "start ({}) must be <= subject.len() ({})",
        start,
        subject.len()
    );
}

/// A compiled pattern. A `Regex` can search from many threads at once.
pub struct Regex {
    inner: pcre2_oxide::Regex,
    capture_names: Arc<[Option<String>]>,
    // The tests of the `pcre2` crate read this map by its name.
    capture_names_idx: Arc<HashMap<String, usize>>,
}

impl Clone for Regex {
    fn clone(&self) -> Regex {
        Regex {
            inner: self.inner.clone(),
            capture_names: Arc::clone(&self.capture_names),
            capture_names_idx: Arc::clone(&self.capture_names_idx),
        }
    }
}

impl fmt::Debug for Regex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Regex({:?})", self.inner.as_str())
    }
}

impl Regex {
    /// Compiles `pattern` with all options off, as `RegexBuilder::new()`
    /// does.
    pub fn new(pattern: &str) -> Result<Regex, Error> {
        RegexBuilder::new().build(pattern)
    }

    /// True if the pattern matches somewhere in `subject`.
    pub fn is_match(&self, subject: &[u8]) -> Result<bool, Error> {
        self.is_match_at(subject, 0)
    }

    /// The first match in `subject`.
    pub fn find<'s>(&self, subject: &'s [u8]) -> Result<Option<Match<'s>>, Error> {
        self.find_at(subject, 0)
    }

    /// All matches in `subject` that do not overlap. An empty match right
    /// after the end of the previous match is skipped.
    pub fn find_iter<'r, 's>(&'r self, subject: &'s [u8]) -> Matches<'r, 's> {
        Matches {
            re: self,
            subject,
            progress: Progress::new(),
        }
    }

    /// The first match in `subject` with the captured groups.
    pub fn captures<'s>(&self, subject: &'s [u8]) -> Result<Option<Captures<'s>>, Error> {
        let mut locs = self.capture_locations();
        let found = self.captures_read(&mut locs, subject)?.is_some();
        Ok(found.then(|| self.captures_of(subject, locs)))
    }

    /// All matches in `subject` with the captured groups, in the order of
    /// `find_iter`.
    pub fn captures_iter<'r, 's>(&'r self, subject: &'s [u8]) -> CaptureMatches<'r, 's> {
        CaptureMatches {
            re: self,
            subject,
            progress: Progress::new(),
        }
    }

    /// True if the pattern matches in `subject` from offset `start`. The
    /// bytes before `start` count for lookbehind and `\b`.
    ///
    /// # Panics
    ///
    /// When `start` is past the end of `subject`.
    pub fn is_match_at(&self, subject: &[u8], start: usize) -> Result<bool, Error> {
        check_start(subject, start);
        self.inner.is_match_at(subject, start).map_err(Error::core)
    }

    /// The first match in `subject` from offset `start`. The bytes before
    /// `start` count for lookbehind and `\b`.
    ///
    /// # Panics
    ///
    /// When `start` is past the end of `subject`.
    pub fn find_at<'s>(&self, subject: &'s [u8], start: usize) -> Result<Option<Match<'s>>, Error> {
        check_start(subject, start);
        let found = self.inner.find_at(subject, start).map_err(Error::core)?;
        Ok(found.map(|m| Match::of(subject, m)))
    }

    /// Searches `subject` and puts the offsets of the groups in `locs`,
    /// which can be reused for many searches. Gives the whole match.
    pub fn captures_read<'s>(
        &self,
        locs: &mut CaptureLocations,
        subject: &'s [u8],
    ) -> Result<Option<Match<'s>>, Error> {
        self.captures_read_at(locs, subject, 0)
    }

    /// `captures_read` from offset `start`.
    ///
    /// # Panics
    ///
    /// When `start` is past the end of `subject`, and when `locs` belong to
    /// a pattern with fewer groups than the match sets.
    pub fn captures_read_at<'s>(
        &self,
        locs: &mut CaptureLocations,
        subject: &'s [u8],
        start: usize,
    ) -> Result<Option<Match<'s>>, Error> {
        check_start(subject, start);
        if locs.len() == self.captures_len() {
            let found = self
                .inner
                .captures_read_at(&mut locs.inner, subject, start)
                .map_err(Error::core)?;
            return Ok(found.map(|m| Match::of(subject, m)));
        }
        // The `pcre2` crate searches with the locations of another pattern
        // as they are and keeps their number of groups. A match that sets a
        // group past their end makes pcre2_match() return 0, which that
        // crate refuses with this panic.
        let mut fresh = self.inner.capture_locations();
        let found = self
            .inner
            .captures_read_at(&mut fresh, subject, start)
            .map_err(Error::core)?;
        if found.is_some() {
            let top = (0..fresh.len()).rev().find(|&i| fresh.get(i).is_some());
            assert!(
                top.is_none_or(|top| top < locs.len()),
                "ovector should never be too small"
            );
        }
        locs.inner = fresh;
        Ok(found.map(|m| Match::of(subject, m)))
    }

    /// The pattern as given to `new` or `build`.
    pub fn as_str(&self) -> &str {
        self.inner.as_str()
    }

    /// The name of each capture group, with `None` for a group without one.
    /// Slot 0 is the whole match, which has no name.
    pub fn capture_names(&self) -> &[Option<String>] {
        &self.capture_names
    }

    /// The number of capture groups with the whole match, so at least 1.
    pub fn captures_len(&self) -> usize {
        self.inner.captures_len()
    }

    /// An empty set of group offsets for `captures_read`.
    pub fn capture_locations(&self) -> CaptureLocations {
        let inner = self.inner.capture_locations();
        CaptureLocations {
            len: inner.len(),
            inner,
        }
    }

    fn captures_of<'s>(&self, subject: &'s [u8], locs: CaptureLocations) -> Captures<'s> {
        Captures {
            subject,
            locs,
            names: Arc::clone(&self.capture_names_idx),
        }
    }
}

/// The offsets of the capture groups of a search, which `captures_read`
/// fills.
#[derive(Clone)]
pub struct CaptureLocations {
    inner: pcre2_oxide::CaptureLocations,
    // The number of groups of the pattern that made the locations, which
    // stays when a search of another pattern fills them.
    len: usize,
}

impl fmt::Debug for CaptureLocations {
    /// The vector of offsets with a start and an end for each group, as the
    /// `pcre2` crate prints it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let offsets = (0..self.len()).flat_map(|i| match self.get(i) {
            Some((start, end)) => [Some(start), Some(end)],
            None => [None, None],
        });
        write!(f, "CaptureLocations(")?;
        f.debug_list().entries(offsets).finish()?;
        write!(f, ")")
    }
}

// The interface is the one of the `pcre2` crate, which has `len` alone.
#[allow(clippy::len_without_is_empty)]
impl CaptureLocations {
    /// The start and end of group `i`, if it took part in the match.
    #[inline]
    pub fn get(&self, i: usize) -> Option<(usize, usize)> {
        if i < self.len {
            self.inner.get(i)
        } else {
            None
        }
    }

    /// The number of groups with the whole match.
    #[inline]
    pub fn len(&self) -> usize {
        self.len
    }
}

/// The groups of one match. A group can be taken by number or by name, and
/// indexing with `[]` gives its bytes.
pub struct Captures<'s> {
    subject: &'s [u8],
    locs: CaptureLocations,
    names: Arc<HashMap<String, usize>>,
}

// The interface is the one of the `pcre2` crate, which has `len` alone.
#[allow(clippy::len_without_is_empty)]
impl<'s> Captures<'s> {
    /// Group `i`, if it took part in the match. Group 0 is the whole match.
    pub fn get(&self, i: usize) -> Option<Match<'s>> {
        self.locs
            .get(i)
            .map(|(s, e)| Match::new(self.subject, s, e))
    }

    /// The group with the name, if it took part in the match. A name that
    /// several groups share stands for the last of them, as in the `pcre2`
    /// crate.
    pub fn name(&self, name: &str) -> Option<Match<'s>> {
        self.get(*self.names.get(name)?)
    }

    /// The number of groups with the whole match.
    #[inline]
    pub fn len(&self) -> usize {
        self.locs.len()
    }
}

impl fmt::Debug for Captures<'_> {
    /// A map from the name or number of each group to its bytes, with the
    /// bytes outside printable ASCII escaped. A name that several groups
    /// share labels the last of them.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        struct Groups<'c, 's>(&'c Captures<'s>);
        impl fmt::Debug for Groups<'_, '_> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                let caps = self.0;
                let mut map = f.debug_map();
                for slot in 0..caps.len() {
                    let text = caps
                        .get(slot)
                        .map(|m| m.as_bytes().escape_ascii().to_string());
                    let name = caps.names.iter().find(|&(_, &i)| i == slot);
                    match name.map(|(name, _)| name) {
                        Some(name) => map.entry(&name, &text),
                        None => map.entry(&slot, &text),
                    };
                }
                map.finish()
            }
        }
        f.debug_tuple("Captures").field(&Groups(self)).finish()
    }
}

impl std::ops::Index<usize> for Captures<'_> {
    type Output = [u8];

    /// The bytes of group `i`.
    ///
    /// # Panics
    ///
    /// When group `i` does not exist or took no part in the match.
    fn index(&self, i: usize) -> &[u8] {
        self.get(i)
            .map(|m| m.as_bytes())
            .unwrap_or_else(|| panic!("no group at index '{i}'"))
    }
}

impl<'i> std::ops::Index<&'i str> for Captures<'_> {
    type Output = [u8];

    /// The bytes of the group with the name.
    ///
    /// # Panics
    ///
    /// When no group has the name or the group took no part in the match.
    fn index<'a>(&'a self, name: &'i str) -> &'a [u8] {
        self.name(name)
            .map(|m| m.as_bytes())
            .unwrap_or_else(|| panic!("no group named '{name}'"))
    }
}

/// Where the next search of an iterator starts. After an empty match it
/// starts one byte later, and an empty match at the end of the previous
/// match is skipped, as in the `pcre2` crate. An error ends the iteration.
/// The `pcre2` crate repeats the failed search and gives the error again
/// on every call, so that collecting the results never ends.
struct Progress {
    last_end: usize,
    last_match: Option<usize>,
    /// A search found a match, so a UTF subject is valid.
    checked: bool,
    /// The check of the subject that the last search made.
    scan: GlobalSearch,
}

impl Progress {
    fn new() -> Progress {
        Progress {
            last_end: 0,
            last_match: None,
            checked: false,
            scan: GlobalSearch::default(),
        }
    }

    /// Ends the iteration over `subject`.
    fn stop(&mut self, subject: &[u8]) {
        self.last_end = subject.len().saturating_add(1);
    }

    /// Moves past match `m`. False when `m` is an empty match to skip.
    fn advance(&mut self, m: &Match<'_>) -> bool {
        if m.start() == m.end() {
            self.last_end = m.end().saturating_add(1);
            if Some(m.end()) == self.last_match {
                return false;
            }
        } else {
            self.last_end = m.end();
        }
        self.last_match = Some(m.end());
        true
    }

    /// The next item of an iterator over `subject`. `search` finds the
    /// first match from an offset with options of `pcre2_match()`, and
    /// gives the match with its item.
    fn next<'s, T>(
        &mut self,
        subject: &'s [u8],
        mut search: impl FnMut(usize, u32, &mut GlobalSearch) -> Result<Option<(Match<'s>, T)>, Error>,
    ) -> Option<Result<T, Error>> {
        while self.last_end <= subject.len() {
            // The first search checks a UTF subject to its end, so the later
            // ones skip the check, as pcre2_substitute() does. An offset in
            // the middle of a character still gets the check and its error.
            let inside = subject
                .get(self.last_end)
                .is_some_and(|&byte| byte & 0xc0 == 0x80);
            let options = if self.checked && !inside {
                PCRE2_NO_UTF_CHECK
            } else {
                0
            };
            match search(self.last_end, options, &mut self.scan) {
                Err(err) => {
                    self.stop(subject);
                    return Some(Err(err));
                }
                Ok(None) => return None,
                Ok(Some((m, item))) => {
                    self.checked = true;
                    if self.advance(&m) {
                        return Some(Ok(item));
                    }
                }
            }
        }
        None
    }
}

/// The iterator of `Regex::find_iter`.
pub struct Matches<'r, 's> {
    re: &'r Regex,
    subject: &'s [u8],
    progress: Progress,
}

impl<'s> Iterator for Matches<'_, 's> {
    type Item = Result<Match<'s>, Error>;

    fn next(&mut self) -> Option<Result<Match<'s>, Error>> {
        let (re, subject) = (self.re, self.subject);
        self.progress.next(subject, |start, options, scan| {
            let found = re
                .inner
                .find_at_options(subject, start, options, scan)
                .map_err(Error::core)?;
            Ok(found.map(|m| {
                let m = Match::of(subject, m);
                (m, m)
            }))
        })
    }
}

/// The iterator of `Regex::captures_iter`.
pub struct CaptureMatches<'r, 's> {
    re: &'r Regex,
    subject: &'s [u8],
    progress: Progress,
}

impl<'s> Iterator for CaptureMatches<'_, 's> {
    type Item = Result<Captures<'s>, Error>;

    fn next(&mut self) -> Option<Result<Captures<'s>, Error>> {
        let (re, subject) = (self.re, self.subject);
        self.progress.next(subject, |start, options, scan| {
            let mut locs = re.capture_locations();
            let found = re
                .inner
                .captures_read_at_options(&mut locs.inner, subject, start, options, scan)
                .map_err(Error::core)?;
            Ok(found.map(|m| (Match::of(subject, m), re.captures_of(subject, locs))))
        })
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod upstream_tests;
