//! The other points of `docs/IMPROVEMENTS.md` that the rest of the tests leaves
//! out.

use std::path::Path;
use std::time::{Duration, Instant};

use pcre2_oxide::raw::{
    compile, dfa_match, match_pattern, substitute, MatchContext, MatchData, PCRE2_CASELESS,
    PCRE2_ERROR_NOMATCH, PCRE2_ERROR_PARTIAL, PCRE2_MATCH_INVALID_UTF, PCRE2_NO_UTF_CHECK,
    PCRE2_PARTIAL_HARD, PCRE2_SUBSTITUTE_GLOBAL, PCRE2_UTF,
};
use pcre2_oxide::RegexBuilder;

use super::corpus::{entries, to_16, to_8, Widen};

/// With a time that grows with the square of the length, each of these
/// takes minutes.
#[test]
fn replacing_all_matches_takes_linear_time() {
    let subject = b"a".repeat(2_000_000);
    for (name, options) in [
        ("caseless", PCRE2_CASELESS),
        ("invalid UTF", PCRE2_MATCH_INVALID_UTF),
        ("both", PCRE2_CASELESS | PCRE2_MATCH_INVALID_UTF),
    ] {
        let code = compile(b"a", options, None).expect("a valid pattern");
        let mut buffer = vec![0; subject.len() + 1];
        let mut length = 0;
        let began = Instant::now();
        let rc = substitute(
            &code,
            &subject,
            0,
            PCRE2_SUBSTITUTE_GLOBAL,
            None,
            None,
            b"b",
            &mut buffer,
            &mut length,
        );
        let raw = began.elapsed();
        assert_eq!((rc, length), (2_000_000, subject.len()), "{name}");
        assert!(buffer[..length].iter().all(|&unit| unit == b'b'));

        let regex = RegexBuilder::new().options(options).build("a").unwrap();
        let began = Instant::now();
        let replaced = regex.replace_all(&subject, b"b").unwrap();
        let rust = began.elapsed();
        assert!(*replaced == buffer[..length], "{name}");
        println!("{name}: {raw:?} and {rust:?}");
        assert!(
            raw.max(rust) < Duration::from_secs(20),
            "{name}: {raw:?} {rust:?}"
        );
    }
}

/// Damages the UTF of a subject in one of a few ways.
fn damaged<U: Copy>(subject: &[U], way: usize, bad: &[U]) -> Vec<U> {
    let mut subject = subject.to_vec();
    let bad = bad[way % bad.len()];
    match way % 3 {
        0 => {
            subject.pop();
            subject.push(bad);
        }
        1 => {
            let middle = subject.len() / 2;
            subject.insert(middle, bad);
        }
        _ => subject.iter_mut().step_by(3).for_each(|unit| *unit = bad),
    }
    subject
}

/// A caller that promises valid UTF and breaks the promise gets some result
/// and offsets inside the subject.
fn check_broken_promises<U: pcre2_oxide::raw::CodeUnit>(widen: Widen<U>, bad: &[U]) {
    let mut context = MatchContext::default();
    context.set_match_limit(1_000);
    let mut matched = 0;
    for entry in entries("original_match.txt") {
        let options = entry.options | PCRE2_UTF;
        let Ok(code) = compile(&widen(&entry.pattern, true), options, None) else {
            continue;
        };
        let mut data = MatchData::from_pattern(&code);
        for (way, (options, offset, subject)) in entry.searches.iter().enumerate() {
            for way in way..way + 6 {
                let subject = damaged(&widen(subject, true), way, bad);
                let options = options | PCRE2_NO_UTF_CHECK;
                let offset = (*offset).min(subject.len());
                let some = Some(&context);
                let name = || {
                    let pattern = entry.pattern.escape_ascii();
                    format!("/{pattern}/ with {options:x} on {subject:?}")
                };
                let rc = match_pattern(&code, &subject, offset, options, &mut data, some);
                if rc > 0 {
                    matched += 1;
                    let inside = |&at: &usize| at == usize::MAX || at <= subject.len();
                    assert!(data.ovector().iter().all(inside), "{}", name());
                    assert!(data.startchar() <= subject.len(), "{}", name());
                }
                let space = &mut [0; 500];
                let rc = dfa_match(&code, &subject, offset, options, &mut data, some, space);
                if rc > 0 {
                    let pairs = &data.ovector()[..2 * rc as usize];
                    assert!(pairs.iter().all(|&at| at <= subject.len()), "{}", name());
                }
            }
        }
    }
    assert!(matched > 10_000, "{matched} matches");
}

#[test]
fn unchecked_invalid_utf_stays_inside_of_the_subject() {
    check_broken_promises(to_8, &[0x80, 0xc3, 0xe2, 0xf4, 0xfd, 0xff]);
    check_broken_promises(to_16, &[0xd800, 0xdc00, 0xdbff, 0xdfff]);
}

/// A partial match inside a scan of a substring in a fragment of valid UTF
/// leaves the end of the subject where it is for the later fragments.
#[test]
fn a_scanned_substring_keeps_the_end_of_a_broken_subject() {
    let pattern = br"(?:(a)(*scs:(1)ax)|c)\z";
    let code = compile(pattern, PCRE2_MATCH_INVALID_UTF, None).expect("a valid pattern");
    let mut data = MatchData::from_pattern(&code);
    for (subject, rc) in [
        (&b"a\xffcd"[..], PCRE2_ERROR_NOMATCH),
        (b"\xffcd", PCRE2_ERROR_NOMATCH),
        (b"a\xffc", PCRE2_ERROR_PARTIAL),
    ] {
        let found = match_pattern(&code, subject, 0, PCRE2_PARTIAL_HARD, &mut data, None);
        assert_eq!(found, rc, "{subject:?}");
    }
}

/// Only the crates of the C interface can have `unsafe` code, and no crate
/// comes from outside of the repository but those of the native code.
#[test]
fn the_crates_are_safe_and_need_no_others() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for file in [
        "pcre2/src/lib.rs",
        "pcre2-compat/src/lib.rs",
        "pcre2-patch/src/lib.rs",
        "pcre2grep/src/main.rs",
        "pcre2test/src/lib.rs",
    ] {
        let text = std::fs::read_to_string(root.join("crates").join(file)).expect("a crate");
        assert!(text.contains("\n#![forbid(unsafe_code)]"), "{file}");
    }
    let lock = std::fs::read_to_string(root.join("Cargo.lock")).expect("Cargo.lock");
    // Each package of the lock file: its name, whether it comes from
    // outside, and the names of its dependencies.
    let packages: Vec<(&str, bool, Vec<&str>)> = lock
        .split("[[package]]")
        .skip(1)
        .map(|block| {
            let field = |key: &str| {
                block
                    .lines()
                    .find_map(|line| line.strip_prefix(key))
                    .map(|v| v.trim_matches('"'))
            };
            let deps = block
                .split_once("dependencies = [")
                .map(|(_, rest)| rest.split(']').next().unwrap_or(""))
                .unwrap_or("")
                .lines()
                .filter_map(|line| {
                    line.trim()
                        .trim_matches(',')
                        .trim_matches('"')
                        .split(' ')
                        .next()
                })
                .filter(|name| !name.is_empty())
                .collect();
            (
                field("name = ").expect("a name"),
                field("source = ").is_some(),
                deps,
            )
        })
        .collect();
    let ours: Vec<&str> = packages.iter().filter(|p| !p.1).map(|p| p.0).collect();
    for (name, outside, deps) in &packages {
        if *outside || *name == "pcre2-oxide-jit" {
            continue;
        }
        for dep in deps {
            assert!(ours.contains(dep), "{name} needs {dep} from outside");
        }
    }
}
