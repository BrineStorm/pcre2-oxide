//! How late a search ends after its timeout. Each pattern here spends its
//! time in another part of the matcher, and each one took seconds or more
//! at some time before the matcher looked at the clock in that part.

use std::time::{Duration, Instant};

use pcre2_oxide::raw::{
    compile, dfa_match, match_pattern, substitute, Code, MatchContext, MatchData, PCRE2_CASELESS,
    PCRE2_ERROR_TIMEOUT, PCRE2_FIRSTLINE, PCRE2_NO_AUTO_POSSESS, PCRE2_NO_START_OPTIMIZE,
    PCRE2_SUBSTITUTE_GLOBAL, PCRE2_UTF,
};

/// The time that a search gets.
const TIME: Duration = Duration::from_millis(50);

/// The time after which its end is too late. A machine under load is slow,
/// and the searches would go on for far longer than this.
const LATE: Duration = Duration::from_secs(3);

/// A fast machine ends some of the searches before their timeout. Such a
/// search shows nothing about the timeout, and it is no failure either.
const SOON: Duration = Duration::from_millis(200);

/// Runs a search with a timeout, which has to stop it.
fn stops(name: &str, search: impl FnOnce(&MatchContext) -> i32) {
    let mut context = MatchContext::new();
    context.set_match_limit(u32::MAX);
    context.set_depth_limit(u32::MAX);
    let began = Instant::now();
    context.set_interrupt(Some(std::sync::Arc::new(move || {
        match began.elapsed() > TIME {
            true => PCRE2_ERROR_TIMEOUT,
            false => 0,
        }
    })));
    let rc = search(&context);
    let time = began.elapsed();
    assert!(
        rc == PCRE2_ERROR_TIMEOUT || time < SOON,
        "{name} gave {rc} after {time:?}"
    );
    assert!(time < LATE, "{name} took {time:?}");
}

fn code(pattern: &str, options: u32) -> Code {
    compile(pattern.as_bytes(), options, None).expect("a valid pattern")
}

/// A run of `unit` without the character that the patterns require.
fn run_of(unit: &str, count: usize) -> Vec<u8> {
    [unit.repeat(count).as_bytes(), b"-b"].concat()
}

#[test]
fn heavy_searches_stop_in_time() {
    let plain = run_of("a", 400_000);
    let long = run_of("a", 4_000_000);
    let wide = run_of("\u{436}", 200_000);
    let scripts = r"\p{Han}\p{Greek}\p{Thai}\p{Hebrew}\p{Georgian}";
    let class = format!("[{}\u{436}]", scripts.repeat(100));
    let cases: &[(&str, String, u32, &[u8])] = &[
        ("many ways", "(?:a|a)+b".into(), 0, &plain),
        ("nested repeats", "(?:a+)+b".into(), 0, &plain),
        ("atomic group", "(?>(?:a|aa)+c)".into(), 0, &plain),
        ("lookahead", "(?=(?:a|aa)+c)a".into(), 0, &plain),
        ("lookbehind", "(?<=a{1000}|a{900})(?<!a)".into(), 0, &plain),
        ("possessive repeat", "a++(?<!a)".into(), 0, &plain),
        ("short repeats", "a{250}".repeat(1_500) + "b", 0, &plain),
        (
            "caseless repeats",
            "a{250}".repeat(1_500) + "b",
            PCRE2_CASELESS,
            &plain,
        ),
        (
            "back references",
            format!("(a{{250}}){}b", r"\1{63}".repeat(60)),
            0,
            &plain,
        ),
        (
            "caseless back references",
            format!("(\u{436}{{120}}){}b", r"\1{63}".repeat(60)),
            PCRE2_CASELESS | PCRE2_UTF,
            &wide,
        ),
        ("heavy class", format!("{class}*+b"), PCRE2_UTF, &wide),
        (
            "heavy class in repeats",
            format!("{class}{{100}}").repeat(10) + "b",
            PCRE2_UTF,
            &wide,
        ),
        (
            "many branches",
            format!("(?:{}a)*+b", "x|".repeat(10_000)),
            0,
            &plain,
        ),
        (
            "branches in a lookahead",
            format!("(?:(?!{}z)a)*+b", "x|".repeat(10_000)),
            0,
            &plain,
        ),
        (
            "branches in a condition",
            format!("(?:(?(?=a{})a))*+b", "|x".repeat(10_000)),
            0,
            &plain,
        ),
        (
            "groups of one name",
            format!(
                "(?J)(?:{})?{}b",
                "(?<n>x)|".repeat(500),
                "(?(<n>)x|a)".repeat(500)
            ),
            0,
            &plain,
        ),
        ("long first line", "[ab]c".into(), PCRE2_FIRSTLINE, &long),
        ("calls", "(a(?1)?a|a)+b".into(), 0, &plain),
        ("calls in calls", "(a)((?1)(?2)?|z)+c".into(), 0, &plain),
        ("the way back", r"^(?:a|b)*\w*+c".into(), 0, &plain),
        (
            "the way back to a reference",
            r"^(a{2000})a*\1c".into(),
            PCRE2_NO_AUTO_POSSESS,
            &plain,
        ),
    ];
    for (name, pattern, options, subject) in cases {
        let code = code(pattern, options | PCRE2_NO_START_OPTIMIZE);
        let mut data = MatchData::from_pattern(&code);
        stops(name, |context| {
            match_pattern(&code, subject, 0, 0, &mut data, Some(context))
        });
    }
}

#[test]
fn heavy_grapheme_searches_stop_in_time() {
    let flags = "\u{1f1e6}".repeat(60_000);
    let marks = run_of(&("e".to_string() + &"\u{301}".repeat(120)), 2_000);
    for (pattern, subject) in [
        (r"^\X++$".to_string(), flags.as_bytes()),
        (r"\X{63}".repeat(90) + "b", &marks),
    ] {
        let code = code(&pattern, PCRE2_UTF | PCRE2_NO_START_OPTIMIZE);
        let mut data = MatchData::from_pattern(&code);
        stops(&pattern[..6], |context| {
            match_pattern(&code, subject, 0, 0, &mut data, Some(context))
        });
    }
}

#[test]
fn heavy_dfa_searches_stop_in_time() {
    let plain = run_of("a", 400_000);
    let long = run_of("a", 4_000_000);
    let wide = run_of("\u{436}", 200_000);
    let scripts = r"\p{Han}\p{Greek}\p{Thai}\p{Hebrew}\p{Georgian}";
    let cases: &[(String, u32, &[u8])] = &[
        ("(?:a|b)+c".into(), 0, &plain),
        ("(?=(?:a|b)+c)a".into(), 0, &plain),
        ("(?>a+)+c".into(), 0, &plain),
        ("[ab]c".into(), PCRE2_FIRSTLINE, &long),
        (
            format!("[{}\u{436}]*c", scripts.repeat(100)),
            PCRE2_UTF,
            &wide,
        ),
    ];
    for (pattern, options, subject) in cases {
        let code = code(pattern, options | PCRE2_NO_START_OPTIMIZE);
        let mut data = MatchData::from_pattern(&code);
        let mut workspace = vec![0; 10_000];
        let name = format!("DFA /{:.20}/", pattern);
        stops(&name, |context| {
            dfa_match(
                &code,
                subject,
                0,
                0,
                &mut data,
                Some(context),
                &mut workspace,
            )
        });
    }
}

#[test]
fn heavy_replacements_stop_in_time() {
    let subject = b"a".repeat(100_000);
    for (pattern, replacement) in [
        ("a", "x".repeat(100_000)),
        ("a(?=(a{1000})*)", "$0".into()),
        ("(?:a|a)*?b|a", "-".into()),
    ] {
        let code = code(pattern, 0);
        let mut buffer = vec![0; 1_000];
        let mut length = 0;
        let options = PCRE2_SUBSTITUTE_GLOBAL
            | pcre2_oxide::raw::PCRE2_SUBSTITUTE_EXTENDED
            | pcre2_oxide::raw::PCRE2_SUBSTITUTE_OVERFLOW_LENGTH;
        stops(pattern, |context| {
            substitute(
                &code,
                &subject,
                0,
                options,
                None,
                Some(context),
                replacement.as_bytes(),
                &mut buffer,
                &mut length,
            )
        });
    }
}

// WebAssembly has no threads.
#[cfg(not(target_family = "wasm"))]
#[test]
fn another_thread_stops_a_search() {
    use pcre2_oxide::{RegexBuilder, Stop};

    // With the limit of its own the search could end before the signal.
    let regex = RegexBuilder::new()
        .match_limit(u32::MAX)
        .build("(?:a|a)+b")
        .expect("a valid pattern");
    let subject = run_of("a", 60);
    let stop = Stop::new();
    let signal = stop.clone();
    std::thread::scope(|scope| {
        let search = scope.spawn(|| regex.until(&stop).find(&subject).map(|_| ()));
        std::thread::sleep(TIME);
        assert!(!search.is_finished(), "nothing stopped the search yet");
        let began = Instant::now();
        signal.cancel();
        let error = search.join().expect("no panic").unwrap_err();
        assert!(error.is_cancelled());
        assert!(began.elapsed() < LATE, "{:?}", began.elapsed());
    });
    // The pattern is ready for the next search.
    assert!(regex.is_match(b"aab").expect("no error"));
}
