//! Regular expressions that search subjects of bytes, the `bytes` module of
//! the `pcre2` crate.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use pcre2_oxide::raw::{
    compile, match_pattern, pattern_info, Code, CompileContext, MatchData, PatternInfo,
    PCRE2_CASELESS, PCRE2_DOTALL, PCRE2_ERROR_BADOPTION, PCRE2_ERROR_JIT_BADOPTION,
    PCRE2_ERROR_NOMATCH, PCRE2_EXTENDED, PCRE2_INFO_CAPTURECOUNT, PCRE2_INFO_NAMECOUNT,
    PCRE2_INFO_NAMEENTRYSIZE, PCRE2_INFO_NAMETABLE, PCRE2_MATCH_INVALID_UTF, PCRE2_MULTILINE,
    PCRE2_NEWLINE_ANYCRLF, PCRE2_UCP, PCRE2_UNSET, PCRE2_UTF,
};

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
        let mut options = 0;
        for (on, option) in [
            (c.caseless, PCRE2_CASELESS),
            (c.dotall, PCRE2_DOTALL),
            (c.extended, PCRE2_EXTENDED),
            (c.multi_line, PCRE2_MULTILINE),
            (c.ucp, PCRE2_UCP | PCRE2_UTF | PCRE2_MATCH_INVALID_UTF),
            (c.utf, PCRE2_UTF),
        ] {
            if on {
                options |= option;
            }
        }
        let mut context = CompileContext::new();
        if c.crlf {
            context.set_newline(PCRE2_NEWLINE_ANYCRLF);
        }
        let code = compile(pattern.as_bytes(), options, Some(&context))
            .map_err(|e| Error::compile(e.code, e.offset))?;
        // pcre2_jit_compile.c, pcre2_jit_compile(), the answer of a build
        // without JIT.
        if let JitChoice::Always = c.jit {
            return Err(Error::jit(PCRE2_ERROR_JIT_BADOPTION));
        }
        let capture_names = capture_names(&code)?;
        let capture_names_idx = capture_names
            .iter()
            .enumerate()
            .filter_map(|(i, name)| Some((name.clone()?, i)))
            .collect();
        let code = Arc::new(code);
        Ok(Regex {
            pattern: pattern.to_string(),
            pool: Pool::new(Arc::clone(&code)),
            code,
            capture_names: Arc::new(capture_names),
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

    /// Requires JIT. The port has none, so `build` fails when this is on.
    /// Turns off `jit_if_available`.
    pub fn jit(&mut self, yes: bool) -> &mut RegexBuilder {
        self.config.jit = if yes {
            JitChoice::Always
        } else {
            JitChoice::Never
        };
        self
    }

    /// Uses JIT when there is one. The port has none, so patterns match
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

/// The names of the capture groups from the name table of the pattern,
/// with a slot for each group and one for the whole match, which has no
/// name.
fn capture_names(code: &Code) -> Result<Vec<Option<String>>, Error> {
    let number = |what| match pattern_info(code, what) {
        Ok(PatternInfo::Number(n)) => Ok(n as usize),
        Ok(_) => Err(Error::info(PCRE2_ERROR_BADOPTION)),
        Err(rc) => Err(Error::info(rc)),
    };
    let mut names = vec![None; number(PCRE2_INFO_CAPTURECOUNT)? + 1];
    let count = number(PCRE2_INFO_NAMECOUNT)?;
    let size = number(PCRE2_INFO_NAMEENTRYSIZE)?;
    let table = match pattern_info(code, PCRE2_INFO_NAMETABLE) {
        Ok(PatternInfo::NameTable(table)) => table,
        Ok(_) => return Err(Error::info(PCRE2_ERROR_BADOPTION)),
        Err(rc) => return Err(Error::info(rc)),
    };
    // An entry is the number of the group in two bytes, high byte first,
    // and then the name, ended by a zero byte.
    for entry in table.chunks_exact(size.max(1)).take(count) {
        let (number, name) = match entry {
            [high, low, name @ ..] => (usize::from(*high) << 8 | usize::from(*low), name),
            _ => continue,
        };
        let name = name.split(|&b| b == 0).next().unwrap_or_default();
        if let Some(slot) = names.get_mut(number) {
            *slot = Some(String::from_utf8_lossy(name).into_owned());
        }
    }
    Ok(names)
}

/// Blocks of match data for the searches of one `Regex`, kept between
/// searches so that the vector of offsets and the frames of the matcher
/// are allocated once for each thread that searches at the same time.
struct Pool {
    code: Arc<Code>,
    free: Mutex<Vec<MatchData>>,
}

impl Pool {
    fn new(code: Arc<Code>) -> Pool {
        Pool {
            code,
            free: Mutex::new(Vec::new()),
        }
    }

    fn get(&self) -> PoolGuard<'_> {
        let data = self
            .free
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop();
        PoolGuard {
            pool: self,
            data: Some(data.unwrap_or_else(|| MatchData::from_pattern(&*self.code))),
        }
    }
}

/// A block of match data that goes back to its pool when dropped.
struct PoolGuard<'p> {
    pool: &'p Pool,
    data: Option<MatchData>,
}

impl PoolGuard<'_> {
    fn data(&mut self) -> &mut MatchData {
        self.data
            .get_or_insert_with(|| MatchData::from_pattern(&*self.pool.code))
    }
}

impl Drop for PoolGuard<'_> {
    fn drop(&mut self) {
        if let Some(data) = self.data.take() {
            self.pool
                .free
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(data);
        }
    }
}

/// One search with `pcre2_match()` and no options. True for a match, false
/// for none.
fn search(code: &Code, data: &mut MatchData, subject: &[u8], start: usize) -> Result<bool, Error> {
    assert!(
        start <= subject.len(),
        "start ({}) must be <= subject.len() ({})",
        start,
        subject.len()
    );
    let rc = match_pattern(code, subject, start, 0, data, None);
    if rc == PCRE2_ERROR_NOMATCH {
        Ok(false)
    } else if rc > 0 {
        Ok(true)
    } else {
        // A count of 0 means a vector too small, which the pcre2 crate
        // refuses with this panic. Its public interface lets the locations
        // of another pattern with fewer groups come here.
        assert!(rc != 0, "ovector should never be too small");
        Err(Error::matching(rc))
    }
}

/// The whole match of the last search.
fn whole<'s>(data: &MatchData, subject: &'s [u8]) -> Match<'s> {
    match data.ovector() {
        [start, end, ..] => Match::new(subject, *start, *end),
        _ => Match::new(subject, 0, 0),
    }
}

/// A compiled pattern. A `Regex` can search from many threads at once.
pub struct Regex {
    pattern: String,
    code: Arc<Code>,
    capture_names: Arc<Vec<Option<String>>>,
    capture_names_idx: Arc<HashMap<String, usize>>,
    pool: Pool,
}

impl Clone for Regex {
    /// Shares the compiled pattern and starts an empty pool of match data.
    fn clone(&self) -> Regex {
        Regex {
            pattern: self.pattern.clone(),
            code: Arc::clone(&self.code),
            capture_names: Arc::clone(&self.capture_names),
            capture_names_idx: Arc::clone(&self.capture_names_idx),
            pool: Pool::new(Arc::clone(&self.code)),
        }
    }
}

impl fmt::Debug for Regex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Regex({:?})", self.pattern)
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
            data: self.pool.get(),
            subject,
            progress: Progress::new(),
        }
    }

    /// The first match in `subject` with the captured groups.
    pub fn captures<'s>(&self, subject: &'s [u8]) -> Result<Option<Captures<'s>>, Error> {
        let mut locs = self.capture_locations();
        let found = self.captures_read(&mut locs, subject)?.is_some();
        Ok(found.then(|| Captures {
            subject,
            locs,
            idx: Arc::clone(&self.capture_names_idx),
        }))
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
        search(&self.code, self.pool.get().data(), subject, start)
    }

    /// The first match in `subject` from offset `start`. The bytes before
    /// `start` count for lookbehind and `\b`.
    ///
    /// # Panics
    ///
    /// When `start` is past the end of `subject`.
    pub fn find_at<'s>(&self, subject: &'s [u8], start: usize) -> Result<Option<Match<'s>>, Error> {
        find_with(&self.code, self.pool.get().data(), subject, start)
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
    /// When `start` is past the end of `subject`.
    pub fn captures_read_at<'s>(
        &self,
        locs: &mut CaptureLocations,
        subject: &'s [u8],
        start: usize,
    ) -> Result<Option<Match<'s>>, Error> {
        find_with(&self.code, &mut locs.data, subject, start)
    }

    /// The pattern as given to `new` or `build`.
    pub fn as_str(&self) -> &str {
        &self.pattern
    }

    /// The name of each capture group, with `None` for a group without one.
    /// Slot 0 is the whole match, which has no name.
    pub fn capture_names(&self) -> &[Option<String>] {
        &self.capture_names
    }

    /// The number of capture groups with the whole match, so at least 1.
    pub fn captures_len(&self) -> usize {
        self.capture_names.len()
    }

    /// An empty set of group offsets for `captures_read`.
    pub fn capture_locations(&self) -> CaptureLocations {
        CaptureLocations {
            code: Arc::clone(&self.code),
            data: MatchData::from_pattern(&*self.code),
        }
    }
}

fn find_with<'s>(
    code: &Code,
    data: &mut MatchData,
    subject: &'s [u8],
    start: usize,
) -> Result<Option<Match<'s>>, Error> {
    Ok(search(code, data, subject, start)?.then(|| whole(data, subject)))
}

/// The offsets of the capture groups of a search, which `captures_read`
/// fills.
pub struct CaptureLocations {
    code: Arc<Code>,
    data: MatchData,
}

impl Clone for CaptureLocations {
    /// A new empty set of offsets for the same pattern.
    fn clone(&self) -> CaptureLocations {
        CaptureLocations {
            code: Arc::clone(&self.code),
            data: MatchData::from_pattern(&*self.code),
        }
    }
}

impl fmt::Debug for CaptureLocations {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let offsets = self
            .data
            .ovector()
            .iter()
            .map(|&o| (o != PCRE2_UNSET).then_some(o));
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
        let at = i.checked_mul(2)?;
        match self.data.ovector().get(at..at.checked_add(2)?)? {
            &[start, end] if start != PCRE2_UNSET && end != PCRE2_UNSET => Some((start, end)),
            _ => None,
        }
    }

    /// The number of groups with the whole match.
    #[inline]
    pub fn len(&self) -> usize {
        self.data.ovector().len() / 2
    }
}

/// The groups of one match. A group can be taken by number or by name, and
/// indexing with `[]` gives its bytes.
pub struct Captures<'s> {
    subject: &'s [u8],
    locs: CaptureLocations,
    idx: Arc<HashMap<String, usize>>,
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

    /// The group with the name, if it took part in the match.
    pub fn name(&self, name: &str) -> Option<Match<'s>> {
        self.idx.get(name).and_then(|&i| self.get(i))
    }

    /// The number of groups with the whole match.
    #[inline]
    pub fn len(&self) -> usize {
        self.locs.len()
    }
}

impl fmt::Debug for Captures<'_> {
    /// A map from the name or number of each group to its bytes, with the
    /// bytes outside printable ASCII escaped.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        struct Groups<'c, 's>(&'c Captures<'s>);
        impl fmt::Debug for Groups<'_, '_> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                let names: HashMap<usize, &String> =
                    self.0.idx.iter().map(|(name, &i)| (i, name)).collect();
                let mut map = f.debug_map();
                for slot in 0..self.0.len() {
                    let text = self
                        .0
                        .get(slot)
                        .map(|m| m.as_bytes().escape_ascii().to_string());
                    match names.get(&slot) {
                        Some(name) => map.entry(name, &text),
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
}

/// The iterator of `Regex::find_iter`.
pub struct Matches<'r, 's> {
    re: &'r Regex,
    data: PoolGuard<'r>,
    subject: &'s [u8],
    progress: Progress,
}

impl<'s> Iterator for Matches<'_, 's> {
    type Item = Result<Match<'s>, Error>;

    fn next(&mut self) -> Option<Result<Match<'s>, Error>> {
        loop {
            if self.progress.last_end > self.subject.len() {
                return None;
            }
            let m = match find_with(
                &self.re.code,
                self.data.data(),
                self.subject,
                self.progress.last_end,
            ) {
                Err(err) => {
                    self.progress.stop(self.subject);
                    return Some(Err(err));
                }
                Ok(None) => return None,
                Ok(Some(m)) => m,
            };
            if self.progress.advance(&m) {
                return Some(Ok(m));
            }
        }
    }
}

impl Progress {
    fn new() -> Progress {
        Progress {
            last_end: 0,
            last_match: None,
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
        loop {
            if self.progress.last_end > self.subject.len() {
                return None;
            }
            let mut locs = self.re.capture_locations();
            let m = match self
                .re
                .captures_read_at(&mut locs, self.subject, self.progress.last_end)
            {
                Err(err) => {
                    self.progress.stop(self.subject);
                    return Some(Err(err));
                }
                Ok(None) => return None,
                Ok(Some(m)) => m,
            };
            if self.progress.advance(&m) {
                let idx = Arc::clone(&self.re.capture_names_idx);
                return Some(Ok(Captures {
                    subject: self.subject,
                    locs,
                    idx,
                }));
            }
        }
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod upstream_tests;
