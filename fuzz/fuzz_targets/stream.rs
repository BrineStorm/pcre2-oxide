// Searches a text in parts and the whole text. The matches must be the same.

#![no_main]

mod common;

use libfuzzer_sys::fuzz_target;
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
    // A limit or invalid UTF can end one of the searches earlier than the
    // other. The matches before that are the same.
    let same = match (expected.1, found.1) {
        (None, None) => expected.0 == found.0,
        _ => expected.0.iter().zip(&found.0).all(|(a, b)| a == b),
    };
    assert!(same, "whole {expected:?}\nparts {found:?}");
});
