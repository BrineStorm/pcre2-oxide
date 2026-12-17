// Searches a text in parts and the whole text. The matches must be the same.

#![no_main]

mod common;

use libfuzzer_sys::fuzz_target;
use pcre2_oxide::raw::{
    PCRE2_ERROR_MATCHLIMIT, PCRE2_ERROR_RECURSELOOP, PCRE2_ERROR_UTF8_ERR1, PCRE2_ERROR_UTF8_ERR21,
    PCRE2_NO_START_OPTIMIZE,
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

fn in_parts(regex: &Regex, subject: &[u8], size: usize) -> Found {
    let mut stream = regex.stream();
    let mut found = Vec::new();
    for part in subject.chunks(size) {
        stream.push(part);
        if let Some(error) = take(&mut stream, regex.captures_len(), &mut found) {
            return (found, Some(error));
        }
    }
    stream.finish();
    let error = take(&mut stream, regex.captures_len(), &mut found);
    (found, error)
}

fuzz_target!(|data: &[u8]| {
    let Some(input) = common::split(data, 2) else {
        return;
    };
    let mut builder = RegexBuilder::new();
    let builder = builder.options(input.compile_options & !common::NO_CHECK);
    let Ok(regex) = builder.match_limit(5_000).build_bytes(input.bytes(0)) else {
        return;
    };
    // The text of a long input is searched again with each part.
    let subject = &input.bytes(1)[..input.bytes(1).len().min(400)];
    let expected = whole(&regex, subject);
    let found = in_parts(&regex, subject, 1 + usize::from(input.width % 16));
    let limit = |code| matches!(code, PCRE2_ERROR_MATCHLIMIT | PCRE2_ERROR_RECURSELOOP);
    let utf = PCRE2_ERROR_UTF8_ERR21..=PCRE2_ERROR_UTF8_ERR1;
    let before = || expected.0.iter().zip(&found.0).all(|(a, b)| a == b);
    let same = match (expected.1, found.1) {
        (None, None) => expected.0 == found.0,
        // The search of a part does not know that the whole text is too short
        // for a match, and may come to a limit.
        (_, Some(theirs)) if limit(theirs) => before(),
        // The whole text is checked before its search. The search of a part
        // ends where the invalid UTF is, if it comes to it.
        (Some(ours), None) => utf.contains(&ours) || found.0.len() == MOST,
        (None, Some(_)) => expected.0.len() == MOST && before(),
        (ours, theirs) => ours == theirs && before(),
    };
    // The least length of a match, which the optimizations of the start use, is
    // too high in the original for some patterns. Only the search of the whole
    // text uses it.
    let mut lost = || {
        let options = input.compile_options & !common::NO_CHECK | PCRE2_NO_START_OPTIMIZE;
        let plain = builder.options(options).build_bytes(input.bytes(0));
        plain.is_ok_and(|plain| whole(&plain, subject) != expected)
    };
    assert!(same || lost(), "whole {expected:?}\nparts {found:?}");
});
