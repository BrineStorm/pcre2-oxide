// Searches a text in parts and the whole text. The matches must be the same.
// The parts have several sizes, and they come also from a reader and with a
// limit of the buffer.

#![no_main]

mod common;

use std::io::{self, Read};

use libfuzzer_sys::fuzz_target;
use pcre2_oxide::raw::{
    compile, PCRE2_ERROR_HEAPLIMIT, PCRE2_ERROR_MATCHLIMIT, PCRE2_ERROR_RECURSELOOP,
    PCRE2_ERROR_UTF8_ERR1, PCRE2_ERROR_UTF8_ERR21, PCRE2_NO_START_OPTIMIZE,
};
use pcre2_oxide::{Regex, RegexBuilder, Stream};

type Groups = Vec<Option<(u64, u64)>>;

/// The matches of a search, and the error that ended it.
type Found = (Vec<Groups>, Option<i32>);

/// More matches than this say nothing new about a pattern.
const MOST: usize = 200;

fn whole(regex: &Regex, subject: &[u8]) -> Found {
    let mut found = Vec::new();
    for captures in regex.captures_iter(subject).take(MOST) {
        let captures = match captures {
            Ok(captures) => captures,
            Err(error) => return (found, Some(error.code())),
        };
        let groups = (0..captures.len()).map(|i| {
            let range = captures.get(i)?.range();
            Some((range.start as u64, range.end as u64))
        });
        found.push(groups.collect());
    }
    (found, None)
}

/// Adds the matches that the stream has now and gives the error.
fn take(stream: &mut Stream<'_>, groups: usize, found: &mut Vec<Groups>) -> Option<i32> {
    while found.len() < MOST {
        match stream.next_match() {
            Ok(Some(one)) => {
                let group = |i| one.group_range(i).map(|range| (range.start, range.end));
                found.push((0..groups).map(group).collect());
            }
            Ok(None) => break,
            Err(error) => return Some(error.code()),
        }
    }
    None
}

/// The parts of a text, whose sizes come from a seed.
fn parts(subject: &[u8], seed: u8) -> impl Iterator<Item = &[u8]> {
    let mut rest = subject;
    let mut state = u32::from(seed) | 1;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        let size = 1 + (state >> 16) as usize % 24;
        let (part, after) = rest.split_at(size.min(rest.len()));
        rest = after;
        Some(part)
    })
}

fn in_parts(regex: &Regex, subject: &[u8], seed: u8, limit: Option<usize>) -> Found {
    let mut stream = regex.stream();
    if let Some(limit) = limit {
        stream.buffer_limit(limit);
    }
    let mut found = Vec::new();
    for part in parts(subject, seed) {
        stream.push(part);
        if let Some(error) = take(&mut stream, regex.captures_len(), &mut found) {
            return (found, Some(error));
        }
    }
    stream.finish();
    let error = take(&mut stream, regex.captures_len(), &mut found);
    (found, error)
}

/// A reader that gives the parts one at a time.
struct Uneven<I>(I);

impl<'t, I: Iterator<Item = &'t [u8]>> Read for Uneven<I> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let Some(part) = self.0.next() else {
            return Ok(0);
        };
        let length = part.len().min(buffer.len());
        buffer[..length].copy_from_slice(&part[..length]);
        Ok(length)
    }
}

fn from_reader(regex: &Regex, subject: &[u8], seed: u8) -> Found {
    let mut reader = regex.find_reader(Uneven(parts(subject, seed)));
    let mut found = Vec::new();
    while found.len() < MOST {
        match reader.next_match() {
            Ok(Some(one)) => {
                let group = |i| one.group_range(i).map(|range| (range.start, range.end));
                found.push((0..regex.captures_len()).map(group).collect());
            }
            Ok(None) => break,
            Err(error) => {
                let inner = error
                    .get_ref()
                    .and_then(|e| e.downcast_ref::<pcre2_oxide::Error>());
                return (found, Some(inner.map_or(0, |e| e.code())));
            }
        }
    }
    (found, None)
}

/// Whether a search in parts has the matches of the search of the whole text.
fn alike(expected: &Found, found: &Found) -> bool {
    let limit = |code| matches!(code, PCRE2_ERROR_MATCHLIMIT | PCRE2_ERROR_RECURSELOOP);
    let utf = PCRE2_ERROR_UTF8_ERR21..=PCRE2_ERROR_UTF8_ERR1;
    let before = || expected.0.iter().zip(&found.0).all(|(a, b)| a == b);
    match (expected.1, found.1) {
        (None, None) => expected.0 == found.0,
        // The search of a part does not know that the whole text is too short
        // for a match, and may come to a limit.
        (_, Some(theirs)) if limit(theirs) => before(),
        // The whole text is checked before its search. The search of a part
        // ends where the invalid UTF is, if it comes to it.
        (Some(ours), None) => utf.contains(&ours) || found.0.len() == MOST,
        (None, Some(_)) => expected.0.len() == MOST && before(),
        (ours, theirs) => ours == theirs && before(),
    }
}

fuzz_target!(|data: &[u8]| {
    let Some(input) = common::split(data, 2) else {
        return;
    };
    let options = input.compile_options & !common::NO_CHECK;
    // The builder has no limit for the size of a compiled pattern.
    if compile(input.bytes(0), options, Some(&common::compile_context())).is_err() {
        return;
    }
    let mut builder = RegexBuilder::new();
    let builder = builder.options(options);
    let Ok(regex) = builder.match_limit(5_000).build_bytes(input.bytes(0)) else {
        return;
    };
    // The text of a long input is searched again with each part.
    let subject = &input.bytes(1)[..input.bytes(1).len().min(400)];
    let expected = whole(&regex, subject);
    let seed = input.width;
    let found = in_parts(&regex, subject, seed, None);
    let read = from_reader(&regex, subject, seed);
    // A limit of the buffer ends the search with its error, after the
    // matches before it.
    let limited = in_parts(&regex, subject, seed, Some(usize::from(seed % 64)));
    let within = alike(&expected, &limited)
        || limited.1 == Some(PCRE2_ERROR_HEAPLIMIT)
            && expected.0.iter().zip(&limited.0).all(|(a, b)| a == b);
    let same = alike(&expected, &found) && alike(&expected, &read) && within;
    // The least length of a match, which the optimizations of the start use, is
    // too high in the original for some patterns, see
    // https://github.com/PCRE2Project/pcre2/issues/1099. Only the search
    // of the whole text uses it.
    let mut lost = || {
        let plain = builder
            .options(options | PCRE2_NO_START_OPTIMIZE)
            .build_bytes(input.bytes(0));
        plain.is_ok_and(|plain| whole(&plain, subject) != expected)
    };
    assert!(
        same || lost(),
        "whole {expected:?}\nparts {found:?}\nread {read:?}\nlimited {limited:?}"
    );
});
