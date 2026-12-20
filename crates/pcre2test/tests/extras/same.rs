//! Two ways to the same answer. A pattern finds the same with and without
//! its optimizations, and an iterator gives the matches of a loop.

use pcre2_oxide::raw::{
    compile, dfa_match, match_pattern, CodeUnit, MatchContext, MatchData, PCRE2_ERROR_NOMATCH,
    PCRE2_ERROR_PARTIAL, PCRE2_NOTEMPTY_ATSTART, PCRE2_NO_AUTO_POSSESS, PCRE2_NO_DOTSTAR_ANCHOR,
    PCRE2_NO_START_OPTIMIZE, PCRE2_PARTIAL_HARD, PCRE2_PARTIAL_SOFT, PCRE2_UTF,
};
use pcre2_oxide::RegexBuilder;

use super::corpus::{entries, to_16, to_32, to_8, Widen};

/// Whether `pattern` has the text `part`.
fn has(pattern: &[u8], part: &[u8]) -> bool {
    pattern.windows(part.len()).any(|text| text == part)
}

const SWITCHES: [u32; 3] = [
    PCRE2_NO_AUTO_POSSESS,
    PCRE2_NO_DOTSTAR_ANCHOR,
    PCRE2_NO_START_OPTIMIZE,
];

/// Compares the results and the offsets of the groups. The marks may differ,
/// as a search that the optimizations end early meets no verb.
fn check_optimizations<U: CodeUnit>(widen: Widen<U>) {
    let mut context = MatchContext::default();
    context.set_match_limit(20_000);
    context.set_work_limit(200_000);
    let mut checked = [[0; 2]; 3];
    for entry in entries("original_match.txt") {
        let utf = entry.options & PCRE2_UTF != 0;
        let pattern = widen(&entry.pattern, utf);
        // Many entries switch an optimization off.
        let all = entry.options & !SWITCHES.iter().sum::<u32>();
        let Ok(plain) = compile(&pattern, all, None) else {
            continue;
        };
        for (switch, checked) in SWITCHES.into_iter().zip(&mut checked) {
            // PCRE2_LITERAL allows only some of the options.
            let Ok(other) = compile(&pattern, all | switch, None) else {
                continue;
            };
            let start = switch == PCRE2_NO_START_OPTIMIZE;
            // Only the optimization at the start leaves the same code.
            let (a, b) = (plain.real_code(), other.real_code());
            let same_options = a.overall_options | switch == b.overall_options;
            if !start && same_options && (a.flags, a.code) == (b.flags, b.code) {
                continue;
            }
            // A start that the optimizations skip can run into the verb.
            // pcre2api(3) names this difference at PCRE2_NO_START_OPTIMIZE.
            if start && has(&entry.pattern, b"(*COMMIT") {
                continue;
            }
            for (options, offset, subject) in &entry.searches {
                let partial = options & (PCRE2_PARTIAL_SOFT | PCRE2_PARTIAL_HARD) != 0;
                let subject = widen(subject, utf);
                let half = subject.len() / 2;
                let runs = [
                    (false, *offset),
                    (true, *offset),
                    (false, half),
                    (true, half),
                ];
                for (dfa, offset) in runs {
                    // A skipped start can also give a partial match. And the
                    // shorter ends that the other matcher gives depend on
                    // the repeats that are possessive.
                    if partial && (start || dfa) {
                        continue;
                    }
                    let run = |code| {
                        let mut data = MatchData::from_pattern(code);
                        let context = Some(&context);
                        let data = &mut data;
                        let rc = if dfa {
                            let space = &mut [0; 1_000];
                            dfa_match(code, &subject, offset, *options, data, context, space)
                        } else {
                            match_pattern(code, &subject, offset, *options, data, context)
                        };
                        let pairs = match rc {
                            PCRE2_ERROR_PARTIAL => 1,
                            rc if dfa => usize::from(rc >= 0),
                            rc => usize::try_from(rc).unwrap_or(0),
                        };
                        let rc = if dfa { rc.min(0) } else { rc };
                        (rc, data.ovector()[..2 * pairs].to_vec())
                    };
                    let (with, without) = (run(&plain), run(&other));
                    // The limits count work, and the optimizations save work.
                    // An item that the other matcher lacks is an error only
                    // if the search comes to it.
                    let ended =
                        |rc| rc < 0 && ![PCRE2_ERROR_NOMATCH, PCRE2_ERROR_PARTIAL].contains(&rc);
                    if ended(with.0) || ended(without.0) {
                        continue;
                    }
                    assert_eq!(
                        with,
                        without,
                        "/{}/ with the options {all:x} and {switch:x} at {offset} of {subject:?}, dfa {dfa}",
                        entry.pattern.escape_ascii(),
                    );
                    checked[usize::from(dfa)] += 1;
                }
            }
        }
    }
    assert!(
        checked.as_flattened().iter().all(|&n| n > 150),
        "{checked:?} searches"
    );
}

#[test]
fn optimizations_change_no_match_of_8_bits() {
    check_optimizations(to_8);
}

#[test]
fn optimizations_change_no_match_of_16_bits() {
    check_optimizations(to_16);
}

#[test]
fn optimizations_change_no_match_of_32_bits() {
    check_optimizations(to_32);
}

type Spans = Vec<Option<(usize, usize)>>;

/// The iterators check a UTF subject once and keep what the last search
/// learned of it. Each search of the loop starts anew.
#[test]
fn iterators_give_the_matches_of_a_loop() {
    let (mut checked, mut several) = (0, 0);
    for entry in entries("original_match.txt") {
        // `\K` and `\C` can end a match before the start of its search. The
        // rules for the next search are then in the tests of `next_match`.
        if has(&entry.pattern, b"\\K") || has(&entry.pattern, b"\\C") {
            continue;
        }
        let Ok(pattern) = std::str::from_utf8(&entry.pattern) else {
            continue;
        };
        let mut builder = RegexBuilder::new();
        builder.options(entry.options).match_limit(2_000);
        let Ok(regex) = builder.build(pattern) else {
            continue;
        };
        for (options, offset, subject) in &entry.searches {
            if (*options, *offset) != (0, 0) {
                continue;
            }
            let mut want: Vec<Result<Spans, i32>> = Vec::new();
            let mut next = Some((0, 0));
            while let Some((start, options)) = next.take() {
                let mut locs = regex.capture_locations();
                let scan = &mut Default::default();
                match regex.captures_read_at_options(&mut locs, subject, start, options, scan) {
                    Ok(None) => {}
                    Ok(Some(found)) => {
                        want.push(Ok((0..locs.len()).map(|i| locs.get(i)).collect()));
                        next = match found.is_empty() {
                            true if found.end() == subject.len() => None,
                            true => Some((found.end(), PCRE2_NOTEMPTY_ATSTART)),
                            false => Some((found.end(), 0)),
                        };
                    }
                    Err(error) => want.push(Err(error.code())),
                }
            }
            let name = || format!("/{pattern}/ on {}", subject.escape_ascii());
            let captures: Vec<Result<Spans, i32>> = regex
                .captures_iter(subject)
                .map(|found| {
                    let groups = found.map_err(|error| error.code())?;
                    let span = |i| groups.get(i).map(|m| (m.start(), m.end()));
                    Ok((0..groups.len()).map(span).collect())
                })
                .collect();
            assert_eq!(captures, want, "{}", name());
            let matches: Vec<_> = regex
                .find_iter(subject)
                .map(|found| found.map(|m| Some((m.start(), m.end()))))
                .map(|found| found.map_err(|error| error.code()))
                .collect();
            let whole: Vec<_> = { want.iter() }
                .map(|found| found.as_ref().map(|spans| spans[0]).map_err(|code| *code))
                .collect();
            assert_eq!(matches, whole, "{}", name());
            checked += 1;
            several += usize::from(want.len() > 1);
        }
    }
    assert!(checked > 5_000, "{checked} subjects");
    assert!(several > 500, "{several} of {checked} with several matches");
}
