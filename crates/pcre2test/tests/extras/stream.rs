//! A search of a text in parts gives the matches of the whole text, for the
//! patterns and subjects of the test files of the original.

use std::collections::BTreeSet;
use std::io::{self, Read};

use pcre2_oxide::raw::{
    PCRE2_ANCHORED, PCRE2_ENDANCHORED, PCRE2_ERROR_HEAPLIMIT, PCRE2_ERROR_MATCHLIMIT,
    PCRE2_ERROR_RECURSELOOP, PCRE2_ERROR_UTF8_ERR1, PCRE2_ERROR_UTF8_ERR21, PCRE2_FIRSTLINE,
    PCRE2_MATCH_INVALID_UTF, PCRE2_UTF,
};
use pcre2_oxide::{Error, Regex, RegexBuilder, Stream};

use super::corpus::entries;

/// The start and end of each group of a match that is set.
type Groups = Vec<Option<(u64, u64)>>;

/// The matches of a search and the error that ended it, or zero.
type Found = (Vec<Groups>, i32);

fn whole(regex: &Regex, subject: &[u8]) -> Found {
    let mut found = Vec::new();
    for captures in regex.captures_iter(subject) {
        let captures = match captures {
            Ok(captures) => captures,
            Err(error) => return (found, error.code()),
        };
        let groups = (0..captures.len()).map(|i| {
            let group = captures.get(i)?;
            Some((group.start() as u64, group.range().end as u64))
        });
        found.push(groups.collect());
    }
    (found, 0)
}

/// Adds the matches that the stream has now and gives the error, or zero.
fn take(stream: &mut Stream<'_>, groups: usize, found: &mut Vec<Groups>) -> i32 {
    loop {
        match stream.next_match() {
            Ok(Some(one)) => found.push(
                (0..groups)
                    .map(|i| one.group_range(i).map(|range| (range.start, range.end)))
                    .collect(),
            ),
            Ok(None) => return 0,
            Err(error) => return error.code(),
        }
    }
}

fn in_parts<'t>(regex: &Regex, parts: impl Iterator<Item = &'t [u8]>) -> Found {
    let mut stream = regex.stream();
    let mut found = Vec::new();
    for part in parts {
        stream.push(part);
        match take(&mut stream, regex.captures_len(), &mut found) {
            0 => {}
            error => return (found, error),
        }
    }
    stream.finish();
    let error = take(&mut stream, regex.captures_len(), &mut found);
    (found, error)
}

fn alike(whole: &Found, parts: &Found) -> bool {
    let shorter = whole.0.len().min(parts.0.len());
    match (whole.1, parts.1) {
        (0, 0) => whole.0 == parts.0,
        // The whole text can be too short for a match. A search of a part
        // does not know this and may come to a limit.
        (0, PCRE2_ERROR_RECURSELOOP | PCRE2_ERROR_MATCHLIMIT) => whole.0.starts_with(&parts.0),
        // Invalid UTF ends the search of the part where it is, if that search
        // comes to it.
        (PCRE2_ERROR_UTF8_ERR21..=PCRE2_ERROR_UTF8_ERR1, 0) => true,
        (0, _) | (_, 0) => false,
        (ours, theirs) => {
            let limits = [PCRE2_ERROR_RECURSELOOP, PCRE2_ERROR_MATCHLIMIT];
            let same = ours == theirs || limits.contains(&theirs);
            same && whole.0[..shorter] == parts.0[..shorter]
        }
    }
}

#[test]
fn a_text_in_parts_has_the_matches_of_the_whole_text() {
    let mut searches = 0;
    let mut wrong = Vec::new();
    for entry in entries("original_match.txt") {
        let mut builder = RegexBuilder::new();
        builder.options(entry.options).match_limit(100_000);
        let Ok(regex) = builder.build_bytes(&entry.pattern) else {
            continue;
        };
        let subjects: BTreeSet<&[u8]> = entry.searches.iter().map(|s| &s.2[..]).collect();
        for subject in subjects {
            let expected = whole(&regex, subject);
            let mut failed = false;
            let mut check = |what: String, found: Found| {
                searches += 1;
                if !alike(&expected, &found) && !failed {
                    failed = true;
                    wrong.push(format!(
                        "/{}/ {:x} on {} {what}\n  whole {:?}\n  parts {:?}",
                        entry.pattern.escape_ascii(),
                        entry.options,
                        subject.escape_ascii(),
                        expected,
                        found
                    ));
                }
            };
            check("by one".into(), in_parts(&regex, subject.chunks(1)));
            check("by three".into(), in_parts(&regex, subject.chunks(3)));
            for at in 0..=subject.len().min(40) {
                let (first, second) = subject.split_at(at);
                check(
                    format!("split at {at}"),
                    in_parts(&regex, [first, second].into_iter()),
                );
            }
        }
    }
    assert!(searches > 10_000, "{searches} searches");
    assert!(
        wrong.is_empty(),
        "{} of {searches}\n{}",
        wrong.len(),
        wrong[..wrong.len().min(25)].join("\n")
    );
}

/// Every way to cut a subject in two and the cut after each byte.
fn every_cut(pattern: &str, options: u32, subject: &[u8]) -> usize {
    let mut builder = RegexBuilder::new();
    let regex = builder.options(options).build(pattern).expect(pattern);
    let expected = whole(&regex, subject);
    assert_eq!(expected.1, 0, "{pattern}");
    for at in 0..=subject.len() {
        let (first, second) = subject.split_at(at);
        let found = in_parts(&regex, [first, second].into_iter());
        assert_eq!(found, expected, "{pattern} cut at {at}");
    }
    for size in 1..4 {
        let found = in_parts(&regex, subject.chunks(size));
        assert_eq!(found, expected, "{pattern} in parts of {size}");
    }
    expected.0.len()
}

#[test]
fn the_end_of_a_part_is_not_the_end_of_the_text() {
    let flags = "🇩🇪🇫🇷🇮🇹🇯🇵🇩🇪".as_bytes();
    let mut wrong = Vec::new();
    let nested = r"(?<=(?<=(?<=a..)b..)c..)d";
    for (pattern, options, subject, matches) in [
        ("$", 0, &b"ab\ncd\n"[..], 2),
        ("(?m)$", 0, b"ab\ncd\n", 3),
        ("(?m)^", 0, b"ab\n\ncd\n", 3),
        ("(?m)^b", 0, b"a\nb\nab", 1),
        (r"b\z", 0, b"b ab", 1),
        (r"b\Z", 0, b"b\nab\n", 1),
        (r"\bab\b", 0, b"ab abc ab", 2),
        ("a+", 0, b"aaa baa", 2),
        ("a+?", 0, b"aab", 2),
        ("abc|b", 0, b"ababcab", 3),
        ("a(?!b)", 0, b"abaab", 1),
        (r"\Ga", 0, b"aaba", 2),
        (r"(?<=\Ga)b", 0, b"abab", 2),
        ("^a", 0, b"aa\na", 1),
        ("a(*COMMIT)b", 0, b"abacab", 1),
        ("a(*SKIP)b|.", 0, b"aab", 1),
        ("b", PCRE2_FIRSTLINE, b"abab\nb", 2),
        ("a+", PCRE2_ENDANCHORED, b"aabaa", 1),
        ("a*", PCRE2_ENDANCHORED, b"aabaa", 2),
        (nested, 0, b"a1b1c1d a1b2c3d", 0),
        ("(?<=(?<=a.)b.)c", 0, b"a1b1c abbbc xb1c", 2),
        (r"(*CRLF)(?m)^.*$", 0, b"ab\r\ncd\re\r\n\r\n", 3),
        (r"(*ANY)(?m)$", 0, b"ab\r\ncd\re\r\n", 4),
        (r"\R", 0, b"\r\n\r\r\n\n", 4),
        (r"\X", PCRE2_UTF, flags, 5),
        (r"(?<=\p{RI})\X", PCRE2_UTF, flags, 5),
        ("é|(?<=é).", PCRE2_UTF, "aébéé".as_bytes(), 4),
        (
            "^c|c$|b",
            PCRE2_MATCH_INVALID_UTF,
            b"a\xffc\xffb\xe2\x82",
            1,
        ),
        ("^a|b", PCRE2_MATCH_INVALID_UTF, b"xb\xffb\xff\xff\xffb", 3),
        ("^b", PCRE2_MATCH_INVALID_UTF, b"ab\xffb\xe2b", 0),
        ("x*", PCRE2_MATCH_INVALID_UTF, b"\xff\xffx\xff\xff", 3),
        ("^.|\\X", PCRE2_MATCH_INVALID_UTF, flags, 6),
        // A part that starts with a byte from inside a character.
        ("($)", PCRE2_MATCH_INVALID_UTF, b" \x80", 0),
        ("h*", PCRE2_MATCH_INVALID_UTF, b"\xcc\x81\x80", 3),
        ("$", PCRE2_MATCH_INVALID_UTF, b"ab\x80cd\x80\x80", 0),
        (
            "",
            PCRE2_MATCH_INVALID_UTF | PCRE2_ENDANCHORED,
            b"ab\xb8\xb8c\xe8d\xb8",
            4,
        ),
        ("x*", PCRE2_MATCH_INVALID_UTF, b"a\x80\x80xx\x80b\x80", 6),
        ("(?<=b)|c", PCRE2_MATCH_INVALID_UTF, b"ab\x80c\x80b\x80", 3),
        ("(?<!a)", PCRE2_MATCH_INVALID_UTF, b"b\xc3\xa9\x80\x80", 4),
        (
            r"\W??",
            PCRE2_MATCH_INVALID_UTF,
            b"a\xcc\x81ab\x80 \x80b",
            10,
        ),
        // The end of a part may be inside a line.
        (".*?(*THEN)", 0, b"a\na1\r\n\ra\r\n\nc bb", 6),
        (r"\N*?", PCRE2_MATCH_INVALID_UTF, b" \xff\r\xc3\xa9", 4),
        // A check of the whole text lets lookbehinds see all of it.
        (
            r"(*ANYCRLF)(?m)^\w+\R",
            PCRE2_UTF,
            b"one\ntwo\nthree\nfour\n",
            4,
        ),
        (r"ab|(?<=\bb)c", PCRE2_UTF, b"abc", 1),
        ("abc|(?<=(?<=(?<=a)b)c)d", PCRE2_UTF, b"abcd", 2),
        // An LF can come after a CR.
        (r"a\R?", 0, b"a\r\nb", 1),
        (r"a\R??b", 0, b"a\r\nb", 1),
        (r"\R{2}", 0, b"\n\r\nb", 1),
        (r"a\R{0,1}?(?<=\r)", 0, b"a\r\nb a\rb", 1),
        (r"\R+", 0, b"\r\r\nb", 1),
        (r"\R++", PCRE2_UTF, b"\r\r\nb\r", 2),
        (r"a\C{3}", PCRE2_UTF, b"abcd", 1),
        (r"(\w+) (*scs:(1)a+)b", 0, b"aaa b aab b", 2),
        (r"(ab)(*scs:(1)a(b+)$)", 0, b"abab", 2),
        (
            "b+",
            PCRE2_MATCH_INVALID_UTF | PCRE2_ANCHORED,
            b"bb\xffb",
            2,
        ),
        (r"a\Kb", 0, b"abb ab", 2),
    ] {
        let found = every_cut(pattern, options, subject);
        if found != matches {
            wrong.push((pattern, found, matches));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// The error that ends the search of a text with invalid UTF.
#[test]
fn an_error_in_parts_is_the_one_of_the_whole_text() {
    let regex = RegexBuilder::new().utf(true).build("(*CRLF)z").unwrap();
    for subject in [
        &b"ab\x80"[..],
        b"\x80",
        b"a\xc2\xc3",
        b"a\xe2\x82",
        b"\xe2a",
        b"\xf0\x9f\xc3\xa9",
        b"\xf0\x9f\r\n",
        b"a\xed\xa0\x80",
        b"a\xff",
    ] {
        let expected = regex.find(subject).unwrap_err();
        for size in 1..=subject.len() {
            let mut stream = regex.stream();
            let parts = subject.chunks(size).map(Some).chain([None]);
            let error = parts
                .map(|part| {
                    match part {
                        Some(part) => stream.push(part),
                        None => stream.finish(),
                    }
                    stream.next_match().map(|found| found.is_some())
                })
                .find_map(Result::err);
            let error = error.expect("an error");
            assert_eq!(
                (error.code(), error.offset()),
                (expected.code(), expected.offset()),
                "{} in parts of {size}",
                subject.escape_ascii()
            );
        }
    }
}

/// A row of flags or of bytes from inside characters waits for nothing, and
/// the end of a scanned substring is not the end of the text.
#[test]
fn text_that_no_match_needs_does_not_wait() {
    let flags = "🇩🇪".as_bytes().repeat(5_000);
    for (pattern, options, text, limit) in [
        ("x", PCRE2_UTF, &flags[..], 0),
        ("x", PCRE2_MATCH_INVALID_UTF, &[0x80; 40_000], 0),
        ("(?<=abc)x", 0, &[b'a'; 40_000], 0),
        (
            r"(\w+) (*scs:(1)a+)b",
            0,
            &b"aaa b aaa b ccc ".repeat(2_000),
            20,
        ),
    ] {
        let mut builder = RegexBuilder::new();
        let regex = builder.options(options).build(pattern).unwrap();
        let mut stream = regex.stream();
        stream.buffer_limit(limit);
        let mut matches = 0;
        for part in text.chunks(1_000) {
            stream.push(part);
            while stream.next_match().expect(pattern).is_some() {
                matches += 1;
            }
        }
        assert_eq!(matches, if limit == 0 { 0 } else { 4_000 }, "{pattern}");
        let state = format!("{stream:?}");
        let kept = state.split("buffer_len: ").nth(1).unwrap();
        let kept: usize = kept.split(',').next().unwrap().parse().unwrap();
        assert!(kept <= 2_000, "{pattern} {state}");
    }
}

#[test]
fn a_search_keeps_only_the_text_that_it_needs() {
    let line = b"one two three\n".repeat(400);
    for (pattern, options) in [
        ("three", 0),
        (r"(?m)^\w+ (?=two)", 0),
        (r"(?<=two )\w+", PCRE2_UTF),
        ("^one", PCRE2_MATCH_INVALID_UTF),
    ] {
        let mut builder = RegexBuilder::new();
        let regex = builder.options(options).build(pattern).unwrap();
        let mut stream = regex.stream();
        stream.buffer_limit(100);
        let mut matches = 0;
        for _ in 0..50 {
            stream.push(&line);
            while stream.next_match().expect(pattern).is_some() {
                matches += 1;
            }
            // Invalid text has no match and does not stay either.
            if options == PCRE2_MATCH_INVALID_UTF {
                stream.push(&[0xff; 5_000]);
                assert!(stream.next_match().expect(pattern).is_none());
            }
        }
        let expected = if pattern == "^one" { 1 } else { 20_000 };
        assert_eq!(matches, expected, "{pattern}");
        let state = format!("{stream:?}");
        let kept = state.split("buffer_len: ").nth(1).unwrap();
        let kept: usize = kept.split(',').next().unwrap().parse().unwrap();
        assert!(kept <= 2 * line.len() + 5_000, "{state}");
    }

    let regex = Regex::new("(?s)a.*b").unwrap();
    let mut stream = regex.stream();
    stream.buffer_limit(100);
    stream.push(&[b'-'; 1_000]);
    assert!(stream.next_match().unwrap().is_none());
    stream.push(b"a");
    stream.push(&[b'-'; 90]);
    assert!(stream.next_match().unwrap().is_none());
    stream.push(&[b'-'; 10]);
    let error = stream.next_match().unwrap_err();
    assert_eq!(error.code(), PCRE2_ERROR_HEAPLIMIT);
    // The search has ended with the error.
    assert!(stream.is_done());
    stream.push(b"ab");
    stream.finish();
    assert!(stream.next_match().unwrap().is_none());
}

#[test]
fn a_stream_ends_when_no_start_can_match() {
    let regex = Regex::new("^a+").unwrap();
    let mut stream = regex.stream();
    stream.push(b"b");
    assert!(stream.next_match().unwrap().is_none());
    assert!(stream.is_done());

    let mut stream = regex.stream();
    stream.push(b"aa");
    assert!(stream.next_match().unwrap().is_none());
    assert!(!stream.is_done());
    stream.push(b"ab");
    assert_eq!(stream.next_match().unwrap().unwrap().range(), 0..3);
}

#[test]
fn the_offset_of_an_error_counts_from_the_start_of_the_text() {
    let regex = RegexBuilder::new().utf(true).build("z").unwrap();
    let mut stream = regex.stream();
    for _ in 0..3 {
        stream.push(&[b'a'; 100]);
        assert!(stream.next_match().unwrap().is_none());
    }
    stream.push(b"aa\xff");
    assert_eq!(stream.next_match().unwrap_err().offset(), Some(302));

    // A character that the end of the text cuts off is an error at the end.
    let mut stream = regex.stream();
    stream.push(b"a\xe2\x82");
    assert!(stream.next_match().unwrap().is_none());
    stream.finish();
    assert_eq!(stream.next_match().unwrap_err().offset(), Some(1));
}

/// A reader that gives a few bytes at a time and fails now and then.
struct Slow<'t> {
    text: &'t [u8],
    calls: usize,
}

impl Read for Slow<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.calls += 1;
        match self.calls % 4 {
            1 => Err(io::ErrorKind::Interrupted.into()),
            3 => Err(io::ErrorKind::WouldBlock.into()),
            _ => {
                let length = buffer.len().min(3);
                self.text.read(&mut buffer[..length])
            }
        }
    }
}

#[test]
fn a_reader_is_searched_to_its_end() {
    let regex = Regex::new(r"(?<key>\w+)=(\d+)?").unwrap();
    let text = b"first=10, second=, third=333";
    let mut found = Vec::new();
    let mut pauses = 0;
    let mut reader = regex.find_reader(Slow { text, calls: 0 });
    loop {
        match reader.next_match() {
            Ok(Some(one)) => {
                assert_eq!(one.name("key"), one.group(1));
                assert_eq!(one.name("none"), None);
                assert_eq!(
                    &text[one.start() as usize..one.end() as usize],
                    one.as_bytes()
                );
                found.push((one.start(), one.group(2).map(<[u8]>::to_vec)));
            }
            Ok(None) => break,
            Err(error) => {
                assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
                pauses += 1;
            }
        }
    }
    assert_eq!(
        found,
        [
            (0, Some(b"10".to_vec())),
            (10, None),
            (19, Some(b"333".to_vec()))
        ]
    );
    assert!(pauses > 3);

    // The error of a search is inside the error of the reader.
    let mut builder = RegexBuilder::new();
    let regex = builder.match_limit(1).build("a+b").unwrap();
    let mut reader = regex.find_reader(&b"aaaa"[..]);
    let error = reader.next_match().unwrap_err();
    let inner = error.get_ref().and_then(|e| e.downcast_ref::<Error>());
    assert_eq!(inner.unwrap().code(), PCRE2_ERROR_MATCHLIMIT);
    assert!(reader.next_match().unwrap().is_none());
}

/// The bytes that a stream keeps, from its debug output.
fn kept(stream: &impl std::fmt::Debug) -> usize {
    let state = format!("{stream:?}");
    let kept = state.split("buffer_len: ").nth(1).unwrap();
    kept.split([',', ' ']).next().unwrap().parse().unwrap()
}

#[test]
fn lookbehinds_side_by_side_keep_the_text_of_the_longest() {
    let siblings = "|(?<=x{1000})b".repeat(40);
    let nested = "(?<=x{500}(?<=y{500}))b|(?<=z{300})c";
    for (pattern, most) in [(format!("a{siblings}"), 1_100), (nested.to_string(), 1_100)] {
        let regex = Regex::new(&pattern).unwrap();
        let mut stream = regex.stream();
        for _ in 0..100 {
            stream.push(&[b'-'; 1_000]);
            assert!(stream.next_match().unwrap().is_none());
        }
        assert!(kept(&stream) <= most + 1_000, "{pattern} {stream:?}");
    }
    // A group that a lookbehind calls can have lookbehinds of its own.
    let regex = Regex::new(r"(?<=(?1)x)a|((?<=y{50})z{2})").unwrap();
    let subject = [&b"-".repeat(60)[..], &b"y".repeat(50), b"zzxa"].concat();
    for size in [1, 7, 30] {
        let parts = subject.chunks(size);
        assert_eq!(in_parts(&regex, parts), whole(&regex, &subject), "{size}");
    }
}

#[test]
fn a_row_of_flags_keeps_its_pairs() {
    let regex = RegexBuilder::new().utf(true).build(r"\X").unwrap();
    let flag = "\u{1F1E6}".as_bytes();
    for flags in [1, 2, 7, 600] {
        let subject = [b"a", &flag.repeat(flags)[..], b"b"].concat();
        let wanted = whole(&regex, &subject);
        for size in [1, 3, 4, 9, 64] {
            let mut stream = regex.stream();
            let mut found = Vec::new();
            let mut most = 0;
            for part in subject.chunks(size) {
                stream.push(part);
                assert_eq!(take(&mut stream, 1, &mut found), 0);
                most = most.max(kept(&stream));
            }
            stream.finish();
            assert_eq!(take(&mut stream, 1, &mut found), 0);
            assert_eq!((found, 0), wanted, "{flags} {size}");
            assert!(most <= 8 * size + 64, "{flags} {size} {most}");
        }
    }
}

#[test]
fn a_part_after_the_end_has_no_effect() {
    let regex = Regex::new("ab").unwrap();
    let mut stream = regex.stream();
    stream.push(b"a");
    stream.finish();
    stream.push(b"b");
    assert!(stream.next_match().unwrap().is_none());
    assert!(stream.is_done());
}

/// A reader that gives at most 4 KiB at a time.
struct Pipe<'t> {
    text: &'t [u8],
    reads: usize,
}

impl std::fmt::Debug for Pipe<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Pipe {{ left: {}, reads: {} }}",
            self.text.len(),
            self.reads
        )
    }
}

impl Read for Pipe<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.reads += 1;
        let length = buffer.len().min(4_096);
        self.text.read(&mut buffer[..length])
    }
}

/// A search after each read of 4 KiB would take time that grows with the
/// square of the match.
#[test]
fn a_long_match_from_a_reader_takes_reads_of_its_size() {
    let regex = Regex::new("(?s)a.*?b").unwrap();
    let long = [b"--a", &b"-".repeat(3 << 20)[..], b"b"].concat();
    let text = [&long[..], &b"-".repeat(1 << 19), b"ab"].concat();
    let mut reader = regex.find_reader(Pipe {
        text: &text,
        reads: 0,
    });
    let first = reader.next_match().unwrap().unwrap().range();
    assert_eq!(first, 2..long.len() as u64);
    assert_eq!(
        reader.next_match().unwrap().unwrap().range().end,
        text.len() as u64
    );
    assert!(reader.next_match().unwrap().is_none());
}
