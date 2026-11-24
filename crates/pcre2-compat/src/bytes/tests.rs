use pcre2_oxide::raw::{
    PCRE2_ERROR_BADUTFOFFSET, PCRE2_ERROR_JIT_BADOPTION, PCRE2_ERROR_MATCHLIMIT,
    PCRE2_ERROR_UTF8_ERR21,
};

use super::{Regex, RegexBuilder};
use crate::ErrorKind;

fn spans(re: &Regex, subject: &[u8]) -> Vec<(usize, usize)> {
    re.find_iter(subject)
        .map(|m| m.map(|m| (m.start(), m.end())).unwrap())
        .collect()
}

fn capture_spans(re: &Regex, subject: &[u8]) -> Vec<(usize, usize)> {
    re.captures_iter(subject)
        .map(|caps| {
            caps.map(|caps| caps.get(0).map(|m| (m.start(), m.end())).unwrap())
                .unwrap()
        })
        .collect()
}

fn span(re: &Regex, subject: &[u8]) -> Option<(usize, usize)> {
    re.find(subject).unwrap().map(|m| (m.start(), m.end()))
}

#[test]
fn options_change_what_matches() {
    let build = |f: fn(&mut RegexBuilder) -> &mut RegexBuilder, pattern| {
        f(&mut RegexBuilder::new()).build(pattern).unwrap()
    };
    assert!(build(|b| b.caseless(true), "a").is_match(b"A").unwrap());
    assert!(!Regex::new("a").unwrap().is_match(b"A").unwrap());
    assert!(build(|b| b.caseless(true).ucp(true), "β")
        .is_match("Β".as_bytes())
        .unwrap());
    assert!(build(|b| b.dotall(true), ".").is_match(b"\n").unwrap());
    assert!(!Regex::new(".").unwrap().is_match(b"\n").unwrap());
    assert!(build(|b| b.extended(true), "a b # c\n c")
        .is_match(b"abc")
        .unwrap());
    assert!(build(|b| b.multi_line(true), "^abc$")
        .is_match(b"x\nabc\ny")
        .unwrap());
    assert!(!Regex::new("^abc$").unwrap().is_match(b"x\nabc\ny").unwrap());
    assert_eq!(span(&build(|b| b.crlf(true), "a$"), b"a\r\n"), Some((0, 1)));
    assert_eq!(span(&Regex::new("a$").unwrap(), b"a\r\n"), None);
    assert!(build(|b| b.ucp(true), r"\w")
        .is_match("β".as_bytes())
        .unwrap());
    assert!(!build(|b| b.utf(true), r"\w")
        .is_match("β".as_bytes())
        .unwrap());
    assert_eq!(
        span(&build(|b| b.utf(true), "."), "β".as_bytes()),
        Some((0, 2))
    );
    assert_eq!(
        span(&Regex::new(".").unwrap(), "β".as_bytes()),
        Some((0, 1))
    );
}

#[test]
fn invalid_utf8_in_the_subject() {
    assert_eq!(span(&Regex::new(".").unwrap(), b"\xFF"), Some((0, 1)));
    let err = RegexBuilder::new()
        .utf(true)
        .build(".")
        .unwrap()
        .find(b"\xFF")
        .unwrap_err();
    assert!(matches!(err.kind(), ErrorKind::Match));
    assert_eq!(err.code(), PCRE2_ERROR_UTF8_ERR21);
    assert_eq!(err.offset(), None);
    assert_eq!(
        err.to_string(),
        "PCRE2: error matching: UTF-8 error: illegal byte (0xfe or 0xff)"
    );
    // With ucp the invalid bytes take part in no match.
    let re = RegexBuilder::new().ucp(true).build(".").unwrap();
    assert_eq!(span(&re, b"\xFFa\xFF"), Some((1, 2)));
}

#[test]
fn compile_errors_have_the_number_and_offset_of_the_original() {
    let err = Regex::new("a(b").unwrap_err();
    assert!(matches!(err.kind(), ErrorKind::Compile));
    assert_eq!((err.code(), err.offset()), (114, Some(3)));
    assert_eq!(
        err.to_string(),
        "PCRE2: error compiling pattern at offset 3: missing closing parenthesis"
    );
    assert!(format!("{err:?}").contains("message: \"missing closing parenthesis\""));
    // An invalid UTF-8 pattern needs bytes, so take one that names a group
    // twice.
    let err = Regex::new("(?<n>a)(?<n>b)").unwrap_err();
    assert_eq!((err.code(), err.offset()), (143, Some(12)));
}

#[test]
fn jit_is_refused_or_skipped() {
    assert!(!crate::is_jit_available());
    let err = RegexBuilder::new().jit(true).build(r"\w").unwrap_err();
    assert!(matches!(err.kind(), ErrorKind::JIT));
    assert_eq!(err.code(), PCRE2_ERROR_JIT_BADOPTION);
    assert_eq!(
        err.to_string(),
        "PCRE2: error JIT compiling pattern: bad JIT option"
    );
    // A bad pattern fails to compile before JIT is asked for.
    assert!(matches!(
        RegexBuilder::new().jit(true).build("(").unwrap_err().kind(),
        ErrorKind::Compile
    ));
    let re = RegexBuilder::new()
        .jit(true)
        .jit_if_available(true)
        .max_jit_stack_size(Some(1))
        .build(r"\w")
        .unwrap();
    assert!(re.is_match(b"a").unwrap());
    assert!(RegexBuilder::new()
        .jit_if_available(true)
        .jit(false)
        .build("a")
        .is_ok());
    assert!(!RegexBuilder::new()
        .jit_if_available(true)
        .build("x|y")
        .unwrap()
        .is_match(&Vec::new())
        .unwrap());
}

#[test]
fn capture_names_and_groups() {
    let re = Regex::new(r"(?P<foo>abc)|(def)|(?P<a>ghi)|(?P<springsteen>jkl)").unwrap();
    let names: Vec<Option<&str>> = re.capture_names().iter().map(Option::as_deref).collect();
    assert_eq!(
        names,
        [None, Some("foo"), None, Some("a"), Some("springsteen")]
    );
    assert_eq!(re.captures_len(), 5);
    let caps = re.captures(b"xxghi").unwrap().unwrap();
    assert_eq!(caps.len(), 5);
    assert_eq!(&caps[0], b"ghi");
    assert_eq!(&caps["a"], b"ghi");
    assert_eq!(caps.name("a").map(|m| m.start()), Some(2));
    assert_eq!(caps.name("foo"), None);
    assert_eq!(caps.name("none"), None);
    assert_eq!(caps.get(2), None);
    assert_eq!(caps.get(5), None);
    assert_eq!(caps.get(usize::MAX), None);
    assert_eq!(caps.get(usize::MAX / 2 + 1), None);
    // A name that is used twice, with (?J), finds the last group with it,
    // as in the `pcre2` crate.
    let re = Regex::new(r"(?J)(?<n>a)|(?<n>b)").unwrap();
    assert_eq!(re.capture_names()[1].as_deref(), Some("n"));
    assert_eq!(re.capture_names()[2].as_deref(), Some("n"));
    assert_eq!(re.captures(b"a").unwrap().unwrap().name("n"), None);
    assert_eq!(
        re.captures(b"b")
            .unwrap()
            .unwrap()
            .name("n")
            .map(|m| m.as_bytes()),
        Some(&b"b"[..])
    );
}

#[test]
#[should_panic(expected = "no group named 'foo'")]
fn indexing_by_a_missing_name_panics() {
    let re = Regex::new(r"(?<foo>a)|b").unwrap();
    let _ = &re.captures(b"b").unwrap().unwrap()["foo"];
}

#[test]
#[should_panic(expected = "no group at index '2'")]
fn indexing_by_a_missing_number_panics() {
    let _ = &Regex::new("(a)").unwrap().captures(b"a").unwrap().unwrap()[2];
}

#[test]
fn the_empty_pattern_has_one_group() {
    let caps = Regex::new("").unwrap().captures(b"abc").unwrap().unwrap();
    assert_eq!(caps.get(0).map(|m| (m.start(), m.end())), Some((0, 0)));
    assert_eq!(caps.get(1), None);
    assert_eq!(caps.get(usize::MAX - 1), None);
}

#[test]
fn iterators_skip_an_empty_match_after_a_match() {
    let re = Regex::new(r"(?m:^)").unwrap();
    for (subject, expected) in [
        (&b""[..], &[(0, 0)][..]),
        (b"\n", &[(0, 0)]),
        (b"\n\n", &[(0, 0), (1, 1)]),
        (b"\na\n", &[(0, 0), (1, 1)]),
        (b"\na\n\n", &[(0, 0), (1, 1), (3, 3)]),
    ] {
        assert_eq!(spans(&re, subject), expected);
        assert_eq!(capture_spans(&re, subject), expected);
    }
    let re = Regex::new("a*").unwrap();
    assert_eq!(spans(&re, b"baaab"), [(0, 0), (1, 4), (5, 5)]);
    assert_eq!(capture_spans(&re, b"baaab"), [(0, 0), (1, 4), (5, 5)]);
}

#[test]
fn an_iterator_gives_the_error_of_a_search() {
    let re = RegexBuilder::new().utf(true).build("").unwrap();
    let results: Vec<_> = re.find_iter("é".as_bytes()).collect();
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].as_ref().map(|m| m.start()).ok(), Some(0));
    // The next search starts inside the character, which UTF mode refuses.
    assert_eq!(
        results[1].as_ref().map_err(|e| e.code()).err(),
        Some(PCRE2_ERROR_BADUTFOFFSET)
    );
    let results: Vec<_> = re.captures_iter("é".as_bytes()).collect();
    assert_eq!(results.len(), 2);
    assert_eq!(
        results[1].as_ref().map_err(|e| e.code()).err(),
        Some(PCRE2_ERROR_BADUTFOFFSET)
    );
}

#[test]
fn searches_from_an_offset_see_the_text_before_it() {
    let re = Regex::new(r"\bb").unwrap();
    assert!(!re.is_match_at(b"ab", 1).unwrap());
    assert!(re.is_match_at(b" b", 1).unwrap());
    assert_eq!(re.find_at(b" b b", 2).unwrap().map(|m| m.start()), Some(3));
    assert_eq!(re.find_at(b" b", 2).unwrap(), None);
}

#[test]
#[should_panic(expected = "start (4) must be <= subject.len() (3)")]
fn a_start_past_the_end_panics() {
    let _ = Regex::new("a").unwrap().find_at(b"abc", 4);
}

#[test]
fn capture_locations_are_reused() {
    let re = Regex::new(r"(\d+)-(\d+)?").unwrap();
    let mut locs = re.capture_locations();
    assert_eq!(locs.len(), 3);
    let m = re.captures_read(&mut locs, b"x12-34").unwrap().unwrap();
    assert_eq!((m.start(), m.end(), m.as_bytes()), (1, 6, &b"12-34"[..]));
    assert_eq!((locs.get(1), locs.get(2)), (Some((1, 3)), Some((4, 6))));
    assert_eq!(
        format!("{locs:?}"),
        "CaptureLocations([Some(1), Some(6), Some(1), Some(3), Some(4), Some(6)])"
    );
    re.captures_read_at(&mut locs, b"5-x7-", 1)
        .unwrap()
        .unwrap();
    assert_eq!(
        (locs.get(0), locs.get(1), locs.get(2)),
        (Some((3, 5)), Some((3, 4)), None)
    );
    assert_eq!(re.captures_read(&mut locs, b"none").unwrap(), None);
    assert_eq!(locs.get(3), None);
    assert_eq!(locs.clone().len(), 3);
}

#[test]
fn debug_output() {
    let re = Regex::new(r"(?<word>\S+) (\d)?").unwrap();
    assert_eq!(format!("{re:?}"), r#"Regex("(?<word>\\S+) (\\d)?")"#);
    assert_eq!(re.as_str(), r"(?<word>\S+) (\d)?");
    let caps = re.captures(b"ab\xC3 x").unwrap().unwrap();
    assert_eq!(
        format!("{caps:?}"),
        r#"Captures({0: Some("ab\\xc3 "), "word": Some("ab\\xc3"), 2: None})"#
    );
}

#[test]
fn matches_in_utf8() {
    let hay = "0123456789😀👍🏼🎉abcdefghijklmnopqrstuvwxyzABC";
    let re = RegexBuilder::new()
        .extended(true)
        .utf(true)
        .build(r"(*UTF) [^\N{U+0000}-\N{U+007F}] + (?#: non-ASCII code points)")
        .unwrap();
    assert_eq!(
        re.find(hay.as_bytes()).unwrap().unwrap().as_bytes(),
        "😀👍🏼🎉".as_bytes()
    );
    let re = RegexBuilder::new().extended(true).build("[a-z] +").unwrap();
    let m = re.find(hay.as_bytes()).unwrap().unwrap();
    assert_eq!(
        (m.as_bytes(), m.end() - m.start()),
        (&b"abcdefghijklmnopqrstuvwxyz"[..], 26)
    );
}

#[test]
fn errors_of_the_match_limit() {
    let re = Regex::new(r"(*LIMIT_MATCH=1000)(\w+)+\d").unwrap();
    let err = re.is_match(&[b'a'; 40]).unwrap_err();
    assert_eq!(err.code(), PCRE2_ERROR_MATCHLIMIT);
    assert_eq!(
        err.to_string(),
        "PCRE2: error matching: match limit exceeded"
    );
}

#[test]
#[cfg_attr(target_family = "wasm", ignore = "no threads in wasm")]
fn a_regex_is_shared_by_threads_and_clones() {
    fn shareable<T: Send + Sync + std::panic::UnwindSafe + std::panic::RefUnwindSafe>() {}
    shareable::<Regex>();
    shareable::<super::CaptureLocations>();
    let re = Regex::new(r"(\d+)").unwrap();
    std::thread::scope(|s| {
        for t in 0..4 {
            let re = &re;
            s.spawn(move || {
                for i in 0..200 {
                    let text = format!("x{}y{}", t, i);
                    let found: Vec<_> = re
                        .find_iter(text.as_bytes())
                        .map(|m| m.unwrap().as_bytes().to_vec())
                        .collect();
                    assert_eq!(
                        found,
                        [t.to_string().into_bytes(), i.to_string().into_bytes()]
                    );
                }
            });
        }
    });
    let copy = re.clone();
    drop(re);
    assert_eq!(copy.captures(b"a42").unwrap().unwrap()[1], *b"42");
}

#[test]
#[should_panic(expected = "ovector should never be too small")]
fn locations_of_a_pattern_with_fewer_groups_panic_as_in_the_pcre2_crate() {
    let few = Regex::new("a").unwrap();
    let many = Regex::new("(a)(b)").unwrap();
    let mut locs = few.capture_locations();
    let _ = many.captures_read(&mut locs, b"ab");
}

#[test]
fn locations_of_another_pattern_keep_their_number_of_groups() {
    let one = Regex::new("(a)").unwrap();
    let two = Regex::new("(a)(b)?").unwrap();
    // The match sets no group past the end of the locations.
    let mut locs = one.capture_locations();
    two.captures_read(&mut locs, b"a").unwrap().unwrap();
    assert_eq!(
        (locs.len(), locs.get(1), locs.get(2)),
        (2, Some((0, 1)), None)
    );
    // Locations with more groups have the rest unset.
    let mut locs = two.capture_locations();
    two.captures_read(&mut locs, b"ab").unwrap().unwrap();
    Regex::new("x")
        .unwrap()
        .captures_read(&mut locs, b"x")
        .unwrap()
        .unwrap();
    assert_eq!(
        (locs.len(), locs.get(0), locs.get(1)),
        (3, Some((0, 1)), None)
    );
}
