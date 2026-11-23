//! Tests of the Rust interface. The expected offsets and error numbers are
//! the ones of the library of the original for the same pattern and subject.

use super::*;

fn find(regex: &Regex, subject: &[u8]) -> Option<(usize, usize)> {
    regex.find(subject).unwrap().map(|m| (m.start(), m.end()))
}

fn build(pattern: &str, set: impl FnOnce(&mut RegexBuilder) -> &mut RegexBuilder) -> Regex {
    set(&mut RegexBuilder::new()).build(pattern).unwrap()
}

#[test]
fn options_by_name() {
    assert_eq!(
        find(&build("ABC", |b| b.caseless(true)), b"xabcx"),
        Some((1, 4))
    );
    assert_eq!(find(&Regex::new("ABC").unwrap(), b"xabcx"), None);
    assert_eq!(
        find(&build("a.c", |b| b.dotall(true)), b"a\nc"),
        Some((0, 3))
    );
    assert_eq!(find(&Regex::new("a.c").unwrap(), b"a\nc"), None);
    assert_eq!(
        find(&build("a b # c", |b| b.extended(true)), b"ab"),
        Some((0, 2))
    );
    assert_eq!(
        find(&build("^b", |b| b.multi_line(true)), b"a\nb"),
        Some((2, 3))
    );
    assert_eq!(find(&Regex::new("^b").unwrap(), b"a\nb"), None);
    assert_eq!(find(&build("a$", |b| b.crlf(true)), b"a\r\n"), Some((0, 1)));
    assert_eq!(find(&Regex::new("a$").unwrap(), b"a\r\n"), None);
    let word = "\\w+";
    assert_eq!(
        find(&build(word, |b| b.utf(true)), "été".as_bytes()),
        Some((2, 3))
    );
    let ucp = build(word, |b| b.utf(true).ucp(true));
    assert_eq!(find(&ucp, "été".as_bytes()), Some((0, 5)));
    // An option turned off again is off.
    let off = build("ABC", |b| b.caseless(true).caseless(false));
    assert_eq!(find(&off, b"abc"), None);
}

#[test]
fn options_by_bits() {
    let anchored = build("b", |b| b.options(PCRE2_ANCHORED));
    assert_eq!(find(&anchored, b"ab"), None);
    assert_eq!(find(&anchored, b"ba"), Some((0, 1)));
    let word = build("cat", |b| b.extra_options(PCRE2_EXTRA_MATCH_WORD));
    assert_eq!(find(&word, b"concat cat"), Some((7, 10)));
    let error = RegexBuilder::new().options(1 << 28).build("a").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Compile);
    assert_eq!(error.code(), PCRE2_ERROR_BAD_OPTIONS);
}

#[test]
fn invalid_utf_subject() {
    let regex = build("a", |b| b.utf(true));
    let error = regex.find(b"ab\xff").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Match);
    assert_eq!(error.code(), PCRE2_ERROR_UTF8_ERR21);
    assert_eq!(error.offset(), Some(2));
    let error = regex.is_match(b"\xc3").unwrap_err();
    assert_eq!(error.code(), PCRE2_ERROR_UTF8_ERR1);
    assert_eq!(error.offset(), Some(0));
    // Without UTF a byte is a character.
    assert_eq!(find(&Regex::new("a").unwrap(), b"\xffa"), Some((1, 2)));
}

#[test]
fn limits() {
    let subject = [&[b'a'; 20][..], b"b"].concat();
    let error = |regex: Regex, subject: &[u8]| regex.find(subject).unwrap_err().code();
    let regex = build("(a+)+$", |b| b.match_limit(10));
    assert_eq!(error(regex, &subject), PCRE2_ERROR_MATCHLIMIT);
    let regex = build("(a+)+$", |b| b.depth_limit(5));
    assert_eq!(error(regex, &subject), PCRE2_ERROR_DEPTHLIMIT);
    let regex = build("(a|b)*c", |b| b.heap_limit(0));
    assert_eq!(error(regex, &b"ab".repeat(20000)), PCRE2_ERROR_HEAPLIMIT);
    let regex = build("(a|b)*c", |b| b.heap_limit(1));
    assert_eq!(find(&regex, &b"ab".repeat(20000)), None);
    // The default limits let the backtracking of this subject finish.
    assert_eq!(find(&Regex::new("(a+)+$").unwrap(), &subject[6..]), None);
}

#[test]
fn search_from_offset() {
    let regex = Regex::new("abc").unwrap();
    let m = regex.find_at(b"abcabc", 1).unwrap().unwrap();
    assert_eq!((m.start(), m.end(), m.range()), (3, 6, 3..6));
    assert_eq!(
        (m.len(), m.is_empty(), m.as_bytes()),
        (3, false, &b"abc"[..])
    );
    // A lookbehind and a word boundary see the bytes before the start.
    let behind = Regex::new("(?<=a)b").unwrap();
    assert_eq!(
        behind.find_at(b"ab", 1).unwrap().map(|m| m.range()),
        Some(1..2)
    );
    assert!(!Regex::new("\\bb").unwrap().is_match_at(b"ab", 1).unwrap());
    let empty = Regex::new("").unwrap().find_at(b"ab", 2).unwrap().unwrap();
    assert_eq!((empty.range(), empty.is_empty()), (2..2, true));
    let error = Regex::new("a").unwrap().find_at(b"ab", 3).unwrap_err();
    assert_eq!(
        (error.code(), error.offset()),
        (PCRE2_ERROR_BADOFFSET, None)
    );
    assert!(Regex::new("a").unwrap().is_match_at(b"ab", 3).is_err());
}

#[test]
fn search_from_threads() {
    let regex = Regex::new("(\\d+)-(\\d+)").unwrap();
    let copy = regex.clone();
    std::thread::scope(|scope| {
        for i in 0..8usize {
            let regex = if i % 2 == 0 { &regex } else { &copy };
            scope.spawn(move || {
                for j in 0..200usize {
                    let subject = format!("{}x{i}-{j}", "y".repeat(j));
                    let m = regex.find(subject.as_bytes()).unwrap().unwrap();
                    assert_eq!(m.start(), j + 1);
                    assert_eq!(m.as_bytes(), format!("{i}-{j}").as_bytes());
                }
            });
        }
    });
    assert!(regex.is_match(b"1-2").unwrap());
}

#[test]
fn pattern_and_helpers() {
    let regex = Regex::new("a(b)").unwrap();
    assert_eq!(regex.as_str(), "a(b)");
    assert_eq!(format!("{regex:?}"), "Regex(\"a(b)\")");
    assert_eq!(MatchData::from_pattern(regex.code()).ovector_count(), 2);
    let error = Regex::new("(abc").unwrap_err();
    assert_eq!((error.code(), error.offset()), (114, Some(4)));
    assert_eq!(escape("a.b*c#d-e"), "a\\.b\\*c\\#d\\-e");
    let literal = Regex::new(&escape("1+1=(2)")).unwrap();
    assert_eq!(find(&literal, b"x1+1=(2)"), Some((1, 8)));
    assert_eq!(version(), (10, 49));
}
