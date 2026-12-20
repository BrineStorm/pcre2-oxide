//! A timeout, a stop signal and a work limit in `Regex`, on the patterns
//! and subjects of the test files of the original.

use std::time::Duration;

use pcre2_oxide::raw::{PCRE2_ERROR_CANCELLED, PCRE2_ERROR_TIMEOUT, PCRE2_ERROR_WORKLIMIT};
use pcre2_oxide::{RegexBuilder, Stop};

use super::corpus::entries;

type Span = (usize, usize);

/// What every kind of search gives, with the numbers of the errors.
#[derive(Debug, PartialEq)]
struct Everything {
    is_match: Result<bool, i32>,
    find: Result<Option<Span>, i32>,
    matches: Vec<Result<Span, i32>>,
    captures: Vec<Result<Vec<Option<Span>>, i32>>,
    replaced: [Result<Vec<u8>, i32>; 3],
}

/// Searches with a `Regex` or with what `Regex::until()` gives. The two
/// have the same methods and no common trait.
macro_rules! everything {
    ($searches:expr, $subject:expr) => {{
        let (searches, subject): (_, &[u8]) = ($searches, $subject);
        let replacement = b"<$0>";
        Everything {
            is_match: searches.is_match(subject).map_err(|e| e.code()),
            find: searches
                .find(subject)
                .map(|found| found.map(|m| (m.start(), m.end())))
                .map_err(|e| e.code()),
            matches: searches
                .find_iter(subject)
                .map(|found| found.map(|m| (m.start(), m.end())).map_err(|e| e.code()))
                .collect(),
            captures: searches
                .captures_iter(subject)
                .map(|found| {
                    let spans = |groups: pcre2_oxide::Captures<'_>| {
                        (0..groups.len())
                            .map(|i| groups.get(i).map(|m| (m.start(), m.end())))
                            .collect()
                    };
                    found.map(spans).map_err(|e| e.code())
                })
                .collect(),
            replaced: [
                searches.replace(subject, replacement).map(Into::into),
                searches.replace_all(subject, replacement).map(Into::into),
                searches.substitute(subject, replacement, 0),
            ]
            .map(|result| result.map_err(|e| e.code())),
        }
    }};
}

/// Whether `result` is `plain` or the error of the work limit.
fn fits<T: PartialEq>(result: &Result<T, i32>, plain: &Result<T, i32>) -> bool {
    result == plain || matches!(result, Err(PCRE2_ERROR_WORKLIMIT))
}

/// Whether an iterator gave the plain results, up to the error of the work
/// limit if there is one.
fn fit<T: PartialEq>(results: &[Result<T, i32>], plain: &[Result<T, i32>]) -> bool {
    match results.split_last() {
        Some((Err(PCRE2_ERROR_WORKLIMIT), before)) => plain.starts_with(before),
        _ => results == plain,
    }
}

#[test]
fn searches_that_can_be_stopped_give_the_plain_results() {
    let (mut checked, mut stopped) = (0, 0);
    for entry in entries("original_match.txt") {
        let Ok(pattern) = std::str::from_utf8(&entry.pattern) else {
            continue;
        };
        // The match limit ends the few heavy searches early.
        let build = |builder: &mut RegexBuilder| {
            let builder = builder.options(entry.options).match_limit(2_000);
            builder.build(pattern)
        };
        let Ok(plain) = build(&mut RegexBuilder::new()) else {
            continue;
        };
        let hour = Duration::from_secs(3_600);
        let metered = build(RegexBuilder::new().timeout(hour).work_limit(1 << 40)).unwrap();
        let tight = [4, 30, 200].map(|limit| build(RegexBuilder::new().work_limit(limit)).unwrap());
        let cancelled = Stop::new();
        cancelled.cancel();
        for (options, offset, subject) in &entry.searches {
            if (*options, *offset) != (0, 0) {
                continue;
            }
            let name = || format!("/{pattern}/ on {:?}", String::from_utf8_lossy(subject));
            let want = everything!(&plain, subject);
            let signal = Stop::after(hour);
            assert_eq!(everything!(&metered, subject), want, "{}", name());
            assert_eq!(
                everything!(plain.until(&signal), subject),
                want,
                "{}",
                name()
            );
            assert_eq!(
                everything!(metered.until(&signal), subject),
                want,
                "{}",
                name()
            );
            for regex in &tight {
                let got = everything!(regex, subject);
                let replaced = got.replaced.iter().zip(&want.replaced);
                assert!(
                    fits(&got.is_match, &want.is_match)
                        && fits(&got.find, &want.find)
                        && fit(&got.matches, &want.matches)
                        && fit(&got.captures, &want.captures)
                        && { replaced }.all(|(got, want)| fits(got, want)),
                    "{}\n  stopped {got:?}\n  plain   {want:?}",
                    name()
                );
                stopped += usize::from(got != want);
            }
            for (stop, code) in [
                (&cancelled, PCRE2_ERROR_CANCELLED),
                (&Stop::after(Duration::ZERO), PCRE2_ERROR_TIMEOUT),
            ] {
                let got = everything!(plain.until(stop), subject);
                assert_eq!(got.is_match, Err(code), "{}", name());
                assert_eq!(got.find, Err(code), "{}", name());
                assert_eq!(got.matches, [Err(code)], "{}", name());
                assert_eq!(got.captures, [Err(code)], "{}", name());
                assert!(got.replaced.iter().all(|r| *r == Err(code)), "{}", name());
            }
            checked += 1;
        }
    }
    assert!(checked > 5_000, "{checked} subjects");
    assert!(stopped > 1_000, "{stopped} of {checked} stopped");
}
