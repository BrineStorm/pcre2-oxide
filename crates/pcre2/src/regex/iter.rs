//! The matches of a global search, one after another.

use std::iter::FusedIterator;
use std::sync::Arc;

use super::pool::PoolGuard;
use super::{whole, Captures, Error, Match, Regex};
use crate::consts::PCRE2_NO_UTF_CHECK;
use crate::match_data::MatchData;
use crate::match_next::next_match;

/// The place of a global search in its subject.
struct Walk<'r, 's> {
    regex: &'r Regex,
    subject: &'s [u8],
    /// The start offset and the options of the next search. There is none
    /// after the last match and after an error.
    next: Option<(usize, u32)>,
}

impl<'r, 's> Walk<'r, 's> {
    fn new(regex: &'r Regex, subject: &'s [u8]) -> Walk<'r, 's> {
        Walk {
            regex,
            subject,
            next: Some((0, 0)),
        }
    }

    /// The next match, found in `data`. `pcre2_next_match()` says where the
    /// search after it starts, so the matches are the ones of
    /// pcre2_substitute.c, pcre2_substitute() with `PCRE2_SUBSTITUTE_GLOBAL`.
    fn step(&mut self, data: &mut MatchData) -> Option<Result<Match<'s>, Error>> {
        let (start, options) = self.next.take()?;
        match self.regex.search(data, self.subject, start, options) {
            Ok(true) => {
                // The first search starts at offset 0 and checks a UTF
                // subject to its end. The later ones skip the check, as in
                // pcre2_substitute(), "Only need to check once".
                self.next = next_match(data, &*self.regex.code, self.subject)
                    .map(|(start, options)| (start, options | PCRE2_NO_UTF_CHECK));
                Some(Ok(whole(data, self.subject)))
            }
            Ok(false) => None,
            Err(error) => Some(Err(error)),
        }
    }
}

/// The matches of a pattern in a subject, which
/// [`Regex::find_iter`] gives. After an error the iterator ends.
pub struct Matches<'r, 's> {
    walk: Walk<'r, 's>,
    data: PoolGuard<'r>,
}

impl<'r, 's> Matches<'r, 's> {
    pub(super) fn new(regex: &'r Regex, subject: &'s [u8]) -> Matches<'r, 's> {
        Matches {
            walk: Walk::new(regex, subject),
            data: regex.pool.get(),
        }
    }
}

impl<'s> Iterator for Matches<'_, 's> {
    type Item = Result<Match<'s>, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        self.walk.step(self.data.data())
    }
}

impl FusedIterator for Matches<'_, '_> {}

/// The matches of a pattern in a subject with their groups, which
/// [`Regex::captures_iter`] gives. After an error the iterator ends.
pub struct CaptureMatches<'r, 's> {
    walk: Walk<'r, 's>,
}

impl<'r, 's> CaptureMatches<'r, 's> {
    pub(super) fn new(regex: &'r Regex, subject: &'s [u8]) -> CaptureMatches<'r, 's> {
        CaptureMatches {
            walk: Walk::new(regex, subject),
        }
    }
}

impl<'s> Iterator for CaptureMatches<'_, 's> {
    type Item = Result<Captures<'s>, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        // After the end no offsets are allocated.
        self.walk.next?;
        let regex = self.walk.regex;
        // Each item keeps its offsets, so each search gets a new set.
        let mut locs = regex.capture_locations();
        let found = self.walk.step(&mut locs.data)?;
        Some(found.map(|whole| {
            locs.matched = true;
            Captures {
                subject: whole.subject,
                locs,
                names: Arc::clone(&regex.names),
            }
        }))
    }
}

impl FusedIterator for CaptureMatches<'_, '_> {}

// An iterator can go to another thread with its pattern and subject.
const _: () = {
    const fn sendable<T: Send>() {}
    sendable::<Matches<'_, '_>>();
    sendable::<CaptureMatches<'_, '_>>();
};
