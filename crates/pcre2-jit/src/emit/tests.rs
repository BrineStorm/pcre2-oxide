//! The native code against the interpreter on the same pattern.

use std::cell::RefCell;
use std::sync::Arc;

use pcre2_oxide::raw::{
    compile, maketables, match_pattern, substitute, Code, CompileContext, MatchContext, MatchData,
    Tables, PCRE2_ANCHORED, PCRE2_CASELESS, PCRE2_DOLLAR_ENDONLY, PCRE2_ENDANCHORED,
    PCRE2_ERROR_BADOPTION, PCRE2_ERROR_INTERNAL, PCRE2_ERROR_TIMEOUT, PCRE2_FIRSTLINE,
    PCRE2_NOTBOL, PCRE2_NOTEMPTY, PCRE2_NOTEMPTY_ATSTART, PCRE2_NOTEOL, PCRE2_NO_AUTO_POSSESS,
    PCRE2_NO_JIT, PCRE2_NO_START_OPTIMIZE, PCRE2_SUBSTITUTE_GLOBAL, PCRE2_USE_OFFSET_LIMIT,
    PCRE2_UTF,
};

use crate::guard::Guard;
use crate::JitExt;

/// Newline conventions, from `PCRE2_NEWLINE_CR` to `PCRE2_NEWLINE_NUL`.
const NEWLINES: std::ops::RangeInclusive<u32> = 1..=6;

/// The tables of the lower case and of the other case, `lcc_offset` and
/// `fcc_offset`.
const LCC: usize = 0;
const FCC: usize = 256;

fn code(pattern: &[u8], options: u32, newline: u32) -> Code {
    let code = try_code(pattern, options, newline);
    code.unwrap_or_else(|| panic!("{} has no native code", String::from_utf8_lossy(pattern)))
}

/// The pattern with native code, or `None` when its program has an opcode
/// that only the interpreter runs.
fn try_code(pattern: &[u8], options: u32, newline: u32) -> Option<Code> {
    try_code_in(CompileContext::new(), pattern, options, newline)
}

/// `try_code()` with the character tables of a context.
fn try_code_in(mut cc: CompileContext, pattern: &[u8], options: u32, newline: u32) -> Option<Code> {
    assert_eq!(cc.set_newline(newline), 0);
    let code = compile(pattern, options, Some(&cc)).unwrap();
    match code.jit() {
        Ok(()) => code.is_jit().then_some(code),
        Err(crate::JitError::Unsupported) => None,
        Err(e) => panic!("{}: {e}", String::from_utf8_lossy(pattern)),
    }
}

/// The pattern with native code, or `None` when it must have none. Fails
/// when a pattern has native code without need or misses it.
fn some_code(pattern: &str, options: u32, newline: u32) -> Option<Code> {
    let crlf = pattern.contains(['\r', '\n']) || pattern.contains(r"\r") || pattern.contains(r"\n");
    let interpreted = options & (PCRE2_FIRSTLINE | PCRE2_NO_START_OPTIMIZE) != 0
        || (3..=5).contains(&newline) && !crlf;
    let code = try_code(pattern.as_bytes(), options, newline);
    let what = format!("{pattern:?} nl {newline} opt {options:#x}");
    assert_eq!(code.is_none(), interpreted, "{what}");
    code
}

/// The return code and the ovector of a match, and the text that the
/// match looked at, as `allusedtext` of pcre2test shows it.
fn run(
    code: &Code,
    subject: &[u8],
    offset: usize,
    options: u32,
    mc: &MatchContext,
) -> (i32, String, (usize, usize)) {
    let mut data = MatchData::from_pattern(code);
    run_with(&mut data, code, subject, offset, options, mc)
}

/// `run()` with the block of the caller.
fn run_with(
    data: &mut MatchData,
    code: &Code,
    subject: &[u8],
    offset: usize,
    options: u32,
    mc: &MatchContext,
) -> (i32, String, (usize, usize)) {
    let rc = match_pattern(code, subject, offset, options, data, Some(mc));
    let ov = data.ovector();
    let used = (data.leftchar(), data.rightchar());
    let text = if rc > 0 {
        let covered = used.0 <= data.startchar() && ov[1] <= used.1;
        assert!(covered, "{used:?} of {ov:?} from {}", data.startchar());
        format!("{rc} {:?}", &ov[..2 * rc as usize])
    } else {
        format!("{rc}")
    };
    (rc, text, used)
}

/// Fails when `f` never calls native code, as a test of native code that
/// runs only the interpreter passes by itself.
fn ran<R>(what: &str, f: impl FnOnce() -> R) -> R {
    let calls = || crate::call::probe::ENTRIES.with(|n| n.get());
    let before = calls();
    let result = f();
    assert!(calls() > before, "{what} never ran native code");
    result
}

thread_local! {
    /// The pages without access around the subjects of a test.
    static GUARD: RefCell<Guard> = RefCell::new(Guard::new(1).unwrap());
}

/// Fails when the native code and the interpreter disagree on a subject.
fn same(code: &Code, subject: &[u8], offset: usize, options: u32, mc: &MatchContext, what: &str) {
    GUARD.with_borrow_mut(|guard| same_in(guard, code, subject, offset, options, mc, what));
}

/// `same()` with the pages of `guard`, which has room for the subject.
fn same_in(
    guard: &mut Guard,
    code: &Code,
    subject: &[u8],
    offset: usize,
    options: u32,
    mc: &MatchContext,
    what: &str,
) {
    let guarded = guard.fill(subject, false).unwrap();
    let (_, at_start, start_used) = run(code, guarded, offset, options, mc);
    let guarded = guard.fill(subject, true).unwrap();
    let [mut data, mut plain] = [(); 2].map(|()| MatchData::from_pattern(code));
    let (rc, native, used) = run_with(&mut data, code, guarded, offset, options, mc);
    let no_jit = options | PCRE2_NO_JIT;
    let (_, interp, interp_used) = run_with(&mut plain, code, subject, offset, no_jit, mc);
    let case = format!(
        "{what} on {:?} at {offset} with {options:#x}",
        String::from_utf8_lossy(subject)
    );
    // A bad option would make every comparison pass.
    assert!(
        rc != PCRE2_ERROR_BADOPTION && rc != PCRE2_ERROR_INTERNAL,
        "{rc} for {case}"
    );
    assert_eq!(native, interp, "{case}");
    assert_eq!(at_start, interp, "{case}");
    // A later match meets its heap limit with the buffer that is left. The
    // interpreter takes none when the text of the pattern is missing.
    let sizes = (data.heapframes_size(), plain.heapframes_size());
    assert!(
        sizes.1 == 0 || sizes.0 == sizes.1,
        "the buffers {sizes:?} of {case}"
    );
    if rc > 0 {
        assert_eq!(start_used, used, "{case}");
        assert!(
            crate::within(used, interp_used),
            "{case} used {used:?} of {interp_used:?}"
        );
    }
}

const SUBJECTS: &[&[u8]] = &[
    b"",
    b"abc",
    b"xabcx",
    b"ABC",
    b"a\nb",
    b"ab\n",
    b"ab\r\n",
    b"ab\r",
    b"\r\nab",
    b"foo bar",
    b"a1 b_2",
    b"cd",
    b"ax bx cx",
    b"a\x85b\x0b",
    b"ab\x00",
    b"\xff\xfeab",
    b"\t\x0c\x0e\x84\x86",
];

const PATTERNS: &[&str] = &[
    "abc",
    "^a.c$",
    r"\bfoo\b",
    "a|b|cd",
    "[a-c]x",
    r"\d\s\w",
    "(?i)ab",
    "[^x]",
    r"a\Bb",
    r"\Aab\z",
    r"\Gab",
    r"ab\Z",
    "ab$",
    "^",
    "$",
    "",
    "a|",
    ".",
    r"\D\S\W",
    "(?s).b",
    r"\Cb",
    "[^a]|^b",
    "(?i)[^b]c",
    r"\B",
    "a*",
    "a+b",
    "a*?b",
    "a{2,3}?c",
    "[ab]*c",
    "[^x]+?x",
    "(?i)a{2}b",
    "(?i)a+?B",
    ".*b",
    "(?s).*b",
    ".+?$",
    r"\d+?\s",
    r"\w*\b",
    r"\W{1,2}\w",
    "a++b",
    "x?y",
    r"\C*b",
    r"\C{2}?b",
    "a{0,2}",
    "[a-c]{1,}+",
    "[^b]{2,}?b|c*",
    "(?i)[^a]*a",
    "(a)",
    "(a|b)c",
    "(?:ab|a)c",
    "(a)|(b)",
    "(a*)b",
    "(a|ab)(c|bcd)",
    "(?:a|b)*c",
    "(a|b)+?c",
    "(ab)?c",
    "(?:ab)??c",
    "(a){0}b",
    "((a)|b)+",
    "(a?)*b",
    "(?:x|)*y",
    r"(\w+)\s(\w+)",
    "(?i)(ab)+",
    "^(a|b)*$",
    r"(a)(?:b|c)\b",
    "(?:)+",
    "(a|)+?b",
    "((a)|(b))*?c",
    "(?:(a)|b){2,3}",
    r"ab\r?$",
    r"^(?:\n|b)",
    r"a.b|\r\n",
    r".+\n?",
    r"[^x]+$|\r",
    r"(a|b)+\Z|\n",
];

#[test]
fn characters_repeats_and_anchors_match_as_in_the_interpreter() {
    let mc = MatchContext::new();
    for newline in NEWLINES {
        for options in [
            0,
            PCRE2_DOLLAR_ENDONLY,
            PCRE2_CASELESS,
            PCRE2_ENDANCHORED,
            PCRE2_NO_AUTO_POSSESS,
        ] {
            // Some patterns match none of the subjects, so the code of
            // each of them need not run.
            ran(&format!("nl {newline} opt {options:#x}"), || {
                for &pattern in PATTERNS {
                    let Some(code) = some_code(pattern, options, newline) else {
                        continue;
                    };
                    let what = format!("{pattern} nl {newline} opt {options:#x}");
                    for subject in SUBJECTS {
                        for offset in 0..=subject.len() {
                            for moptions in [
                                0,
                                PCRE2_NOTBOL,
                                PCRE2_NOTEOL,
                                PCRE2_NOTEMPTY,
                                PCRE2_NOTEMPTY_ATSTART,
                                PCRE2_ANCHORED,
                            ] {
                                same(&code, subject, offset, moptions, &mc, &what);
                            }
                        }
                    }
                }
            });
        }
    }
}

/// Patterns with `\R`.
const ANY_NEWLINES: &[&str] = &[
    r"\R",
    r"\R\R",
    r"\R$",
    r"^\R|b",
    r"\w\R\w",
    r"\w+\R",
    r"(\R)\1",
    r"(\R|\w)+",
    r"(?:a\R)*b",
    r"(?:\R)?\n",
    r"\r\R",
    r"\R\n",
    r"[^b]*\R\W",
    r"[^b]+?\R",
    r"(?=\R)\s",
    r"(?!\R)\s",
    r"(?!a\R)\w",
    r"\R\b\w",
    r"\R*",
    r"\R+",
    r"\R?b",
    r"\R{2,3}",
    r"\R{3}|\R{2}",
    r"\R{1,2}?b",
    r"\w\R*\w",
    r"\w\R+?\w",
    r"\w\R??\w",
    r"\R*+\w",
    r"\R++\s|b",
    r"\R+\n",
    r"\R*\R",
    r"\R+\r",
    r"\R{0,2}\s",
    r"\R{2,}\R",
    r"\R*?\R$",
    r"(\R+)\n",
    r"(?:\w\R*)+\n",
    r"(?:\w\R+?)+$",
    r"(?:\R*\w)*?\n\b",
    r"(?:\R{1,2}|\w)+\n",
    r"(?:\w|\R{1,2}?)+?b\s",
    r"(?>\R+)\n|a\R*",
    r"(?:\R*\w)*+\R",
    r"(?=(\R+))\s\1",
    r"(?!\R{2})\s",
];

#[test]
fn newline_sequences_match_as_in_the_interpreter() {
    use pcre2_oxide::raw::{PCRE2_MATCH_INVALID_UTF, PCRE2_NO_UTF_CHECK, PCRE2_UTF};
    let mc = MatchContext::new();
    let wide = [
        "\u{85}",
        "a\u{85}b",
        "a\u{2028}b\u{2029}",
        "\u{2028}\u{2028}a",
        "a\u{84}\u{2027}\u{202a}\u{20a8}\u{3028}b",
        "\r\u{85}\n\r\n\u{2029}\r",
        "é\r\né",
    ];
    let wide = wide.map(str::as_bytes);
    let broken: [&[u8]; 6] = [
        b"\xc2",
        b"a\xe2",
        b"\xe2\x80",
        b"\xe2\x80b",
        b"\x85\xa8",
        b"\r\xe2\x80\xa8\xc2",
    ];
    for bsr in ["", "(*BSR_ANYCRLF)", "(*BSR_UNICODE)"] {
        for options in [0, PCRE2_UTF, PCRE2_UTF | PCRE2_MATCH_INVALID_UTF] {
            for &pattern in ANY_NEWLINES {
                let what = format!("{bsr}{pattern} opt {options:#x}");
                let code = code(format!("{bsr}{pattern}").as_bytes(), options, 2);
                ran(&what, || {
                    for &subject in SUBJECTS
                        .iter()
                        .chain(LINE_SUBJECTS)
                        .chain(&wide)
                        .chain(&broken)
                    {
                        let whole = std::str::from_utf8(subject);
                        if options == PCRE2_UTF && whole.is_err() {
                            continue;
                        }
                        for offset in 0..=subject.len() {
                            let start = whole.map_or(offset == 0, |s| s.is_char_boundary(offset));
                            if options != 0 && !start {
                                continue;
                            }
                            for moptions in [0, PCRE2_NOTEMPTY, PCRE2_ANCHORED, PCRE2_ENDANCHORED] {
                                same(&code, subject, offset, moptions, &mc, &what);
                            }
                            if options == PCRE2_UTF {
                                same(&code, subject, offset, PCRE2_NO_UTF_CHECK, &mc, &what);
                            }
                        }
                    }
                });
            }
        }
    }
}

#[test]
fn newline_sequences_in_broken_text_match_as_in_the_interpreter() {
    use pcre2_oxide::raw::{PCRE2_NO_UTF_CHECK, PCRE2_UTF};
    let mc = MatchContext::new();
    let bytes = [
        0x05, 0x0a, 0x28, 0x40, 0x80, 0x82, 0x85, 0x8a, 0x8d, 0xa8, 0xa9, 0xc0, 0xc2, 0xc5, 0xdf,
        0xe0, 0xe2, 0xe9, 0xf0, 0xf1, 0xf8, 0xff, b'b',
    ];
    let count = bytes.len();
    for pattern in [r"a\Rb", r"a\R", r"(*BSR_ANYCRLF)a\R", r"a\R{2}", r"a\R*+b"] {
        let code = code(pattern.as_bytes(), PCRE2_UTF, 2);
        ran(pattern, || {
            // Every text of three of the units and their shorter starts.
            for number in 0..count.pow(3) {
                let rest = [
                    number / count / count,
                    number / count % count,
                    number % count,
                ];
                let subject = [b'a', bytes[rest[0]], bytes[rest[1]], bytes[rest[2]], b'b'];
                same(&code, &subject, 0, PCRE2_NO_UTF_CHECK, &mc, pattern);
                for (length, others) in [(2, &rest[1..]), (3, &rest[2..])] {
                    if others.iter().all(|&other| other == 0) {
                        same(
                            &code,
                            &subject[..length],
                            0,
                            PCRE2_NO_UTF_CHECK,
                            &mc,
                            pattern,
                        );
                    }
                }
            }
        });
    }
}

#[test]
fn caseless_references_in_broken_text_match_as_in_the_interpreter() {
    use pcre2_oxide::raw::{PCRE2_NO_UTF_CHECK, PCRE2_UTF};
    let mc = MatchContext::new();
    let bytes = [
        b'k', 0x80, 0x90, 0xb0, 0xc0, 0xc2, 0xc3, 0xd0, 0xdf, 0xe1, 0xe2, 0xf0, 0xff,
    ];
    let count = bytes.len();
    for pattern in [
        r"(?i)^([^,]+),\1",
        r"(?i)^([^,]+),\1+;",
        r"(?i)^([^,]),\1*+",
    ] {
        let code = code(pattern.as_bytes(), PCRE2_UTF, 2);
        ran(pattern, || {
            for number in 0..count.pow(4) {
                let unit = |power| bytes[number / count.pow(power) % count];
                let subject = [unit(0), unit(1), b',', unit(2), unit(3), b';'];
                // The end of the subject can cut the last character.
                for length in [5, 6] {
                    let subject = &subject[..length];
                    same(&code, subject, 0, PCRE2_NO_UTF_CHECK, &mc, pattern);
                }
            }
        });
    }
}

/// Patterns with `^` and `$` for multiline mode.
const LINES: &[&str] = &[
    "^",
    "$",
    "^$",
    "^a",
    "b$",
    "^a|b$",
    r"^\w+$",
    "^.*$",
    r"(?:^|\s)b",
    r"a$\s^b",
    r"(?s)a.^b",
    "(^a|b$)+",
    r"(?<=^a)b",
    r"(?!^)b",
    r"[\r\n]+^",
    r"\r?\n^b|$",
    r"\n$",
    r"\A^a|\r$|\z",
];

/// Subjects with newlines of each kind at the start, inside and at the end.
const LINE_SUBJECTS: &[&[u8]] = &[
    b"\n",
    b"\r\n",
    b"\n\n",
    b"\r\n\r\n",
    b"b\na",
    b"ab\nb\n",
    b"ab\r\nb\r\n",
    b"ab\rb\r",
    b"a\n\rb\n\r",
    b"a\x85b\x85",
    b"a\x0bb\x0ca\x0b",
    b"a\x00b\x00",
    b"a\r\n\r\n\n\r\nb",
    b"\n\r\r\n\r\rb\r\n\n",
    b"a\x85\x0b\r\n\x0c\nb",
];

#[test]
fn anchors_of_lines_match_as_in_the_interpreter() {
    use pcre2_oxide::raw::{PCRE2_ALT_CIRCUMFLEX, PCRE2_MULTILINE, PCRE2_UTF};
    let mc = MatchContext::new();
    for newline in NEWLINES {
        for options in [
            0,
            PCRE2_ALT_CIRCUMFLEX,
            PCRE2_DOLLAR_ENDONLY,
            PCRE2_ENDANCHORED,
            PCRE2_UTF,
        ] {
            // Some newlines of this convention take several bytes in UTF.
            if options == PCRE2_UTF && newline == 4 {
                continue;
            }
            let what = format!("nl {newline} opt {options:#x}");
            ran(&what, || {
                for &pattern in LINES {
                    let options = options | PCRE2_MULTILINE;
                    let Some(code) = some_code(pattern, options, newline) else {
                        continue;
                    };
                    let what = format!("{pattern} {what}");
                    for subject in SUBJECTS.iter().chain(LINE_SUBJECTS) {
                        if options & PCRE2_UTF != 0 && !subject.is_ascii() {
                            continue;
                        }
                        for offset in 0..=subject.len() {
                            for moptions in [0, PCRE2_NOTBOL, PCRE2_NOTEOL, PCRE2_NOTEMPTY] {
                                same(&code, subject, offset, moptions, &mc, &what);
                            }
                        }
                    }
                }
            });
        }
    }
}

#[test]
fn the_limits_stop_the_native_code_where_they_stop_the_interpreter() {
    // The core counts a try that fails at its first characters without
    // the native code, so the subjects let the tries reach later
    // branches.
    for pattern in [
        "ab",
        "ax|ab",
        "ax|ay|ab",
        "a|b|cd",
        "ab|ac$",
        "a*b",
        "a*?b",
        "[ab]*c",
        "a+?c|a*b",
        ".*c",
        "x*a{2,5}?b",
        "[^c]*?c",
        "(a|b)*c",
        "(?:a|ab)+c",
        "(a)(b)?c",
        "(a*)+c",
        "((a)|x)*b",
    ] {
        let code = code(pattern.as_bytes(), PCRE2_NO_AUTO_POSSESS, 2);
        ran(pattern, || {
            for subject in [&b"xxxxxxxxab"[..], b"aaaaaaaaab", b"abababac"] {
                for limit in 0..40 {
                    let mut mc = MatchContext::new();
                    mc.set_match_limit(limit);
                    same(&code, subject, 0, 0, &mc, pattern);
                    let mut mc = MatchContext::new();
                    mc.set_depth_limit(limit);
                    same(&code, subject, 0, 0, &mc, pattern);
                    // With both, the order of the two checks shows.
                    mc.set_match_limit(limit);
                    same(&code, subject, 0, 0, &mc, pattern);
                }
            }
        });
    }
}

/// Patterns whose tries fail at many starts in the native code, with each
/// kind of first code units, a minimum length and a required code unit.
const LATE: &[&str] = &[
    r"\w+\d",
    r"[a-c]+\d",
    r"(a|b)+\d",
    "a[a-c]*9",
    "(?i)a[a-c]*9",
    r"(?:a|bc)+\d|xyz",
    r"\b[a-c]+\b9",
    r"\w*?9",
    "(?s).+?9$",
    "(a)?(b)?[a-c]9",
    r"[a-c]{2}\d",
    r"\w*",
    r"[a-c]*$",
    r"\G[a-c]+9",
    "[^a]*9",
    r"\s*9",
    r"[a-c]+9|\d+z",
    "[ab]*c|z",
    r"[a-c]+\d|z+",
    r"[a-c]+\r?9",
    r"\w+\n\d",
    r"(?>ab|cd)[a-c]*9",
    r"(?:ab|c)*+9",
    r"(?:ab)??c+9",
    r"(?:a|bc)+?\d",
    r"\R\w+\d",
    r"[^b]c\R\w*9|\R9",
    r"(?m)^a\w*9",
    r"(?m)c$|z9",
];

const LATE_SUBJECTS: &[&[u8]] = &[
    b"abcabc abcabc9",
    b"abc\nabc9",
    b"abc\r\nabc\r\n9",
    b"\r\n\r\n9 abc9",
    b"zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzabca zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzAbc9",
    b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    b"9 abcab",
    b"abca9bca",
    b"\xff\xffabc\xff9",
];

/// Whether the code of `code` runs by the short call, without a stack.
fn stackless(code: &Code) -> bool {
    use pcre2_oxide::raw::internal::Program;
    let program = Program::build(&code.real_code()).unwrap();
    let convention = u32::from(code.real_code().header.newline_convention);
    let newline = super::Newline::of_convention(convention).unwrap();
    let tables = &code.real_code().tables[..];
    super::function(crate::codegen::isa().unwrap(), &program, newline, tables)
        .is_some_and(|code| code.needs.stackless)
}

#[test]
fn code_without_a_stack_matches_as_in_the_interpreter() {
    // The short call gives the code only the captures and the subject, and
    // the core finds the starts, the limits and the result around it.
    // Patterns that match the empty string show the options of an empty
    // match, and those with options of their own show that they reach the
    // code.
    const SHORT: &[(&str, u32)] = &[
        ("ab", 0),
        ("a|b|cd", 0),
        ("^ab", 0),
        ("ab$", 0),
        ("ab$", PCRE2_DOLLAR_ENDONLY),
        ("b", PCRE2_ENDANCHORED),
        (r"\bab\b", 0),
        ("a.c", 0),
        ("[ab]c", 0),
        ("a(b)c", 0),
        ("(a)|(b)", 0),
        ("(a)(b)(c)(d)(e)(f)(g)", 0),
        ("(a)(b)(c)(d)(e)(f)(g)(h)", 0),
        (r"\d+-\w", 0),
        ("x*ab", 0),
        (".*c", 0),
        ("a?", 0),
        ("x*", 0),
        ("(a)?$", 0),
    ];
    for &(pattern, compiled) in SHORT {
        let code = code(pattern.as_bytes(), compiled, 2);
        assert!(stackless(&code), "{pattern}");
        for subject in SUBJECTS.iter().chain([&&b"xab xcd ab-a1-b"[..]]) {
            for offset in 0..=subject.len().min(3) {
                for options in [
                    0,
                    PCRE2_NOTBOL,
                    PCRE2_NOTEOL,
                    PCRE2_NOTEMPTY,
                    PCRE2_NOTEMPTY_ATSTART,
                    PCRE2_ANCHORED,
                    PCRE2_ENDANCHORED,
                ] {
                    same(
                        &code,
                        subject,
                        offset,
                        options,
                        &MatchContext::new(),
                        pattern,
                    );
                }
            }
            for limit in 0..6 {
                let mut mc = MatchContext::new();
                mc.set_match_limit(limit);
                same(&code, subject, 0, 0, &mc, pattern);
                let mut mc = MatchContext::new();
                mc.set_depth_limit(limit);
                same(&code, subject, 0, 0, &mc, pattern);
            }
        }
        // The short call leaves the buffer of the frames alone, as the
        // interpreter does on a match that stays shallow, and a small
        // buffer sends the match the full way.
        for mut data in [MatchData::from_pattern(&code), MatchData::new(1)] {
            let mut interp = MatchData::new(data.ovector().len() as u32 / 2);
            for subject in [&b"xxab"[..], b"cd", b"zz"] {
                let a = match_pattern(&code, subject, 0, 0, &mut data, None);
                let b = match_pattern(&code, subject, 0, PCRE2_NO_JIT, &mut interp, None);
                assert_eq!(a, b, "{pattern}");
                assert_eq!(data.ovector(), interp.ovector(), "{pattern}");
                assert_eq!(
                    data.heapframes_size(),
                    interp.heapframes_size(),
                    "{pattern}"
                );
            }
        }
    }
    // Code that backtracks keeps the full call.
    for pattern in ["(?:a|ab)+c", "(a*)+c"] {
        let code = code(pattern.as_bytes(), PCRE2_NO_AUTO_POSSESS, 2);
        assert!(!stackless(&code), "{pattern}");
    }
}

/// Fails when a match of `code` in `data` and one of the interpreter in
/// `interp` leave other results or buffers. The slots that a match leaves
/// alone show in the values from before it.
fn same_data(
    code: &Code,
    subject: &[u8],
    offset: usize,
    options: u32,
    mc: &MatchContext,
    [data, interp]: &mut [MatchData; 2],
    what: &str,
) {
    const STALE: usize = 7777;
    let mut results =
        [(&mut *data, options), (interp, options | PCRE2_NO_JIT)].map(|(data, options)| {
            data.fill_ovector(STALE);
            let rc = match_pattern(code, subject, offset, options, data, Some(mc));
            (
                rc,
                data.ovector().to_vec(),
                data.startchar(),
                data.heapframes_size(),
            )
        });
    if results[0].0 <= 0 {
        // Only a match tells its start.
        results[0].2 = results[1].2;
    }
    let text = String::from_utf8_lossy(&subject[..subject.len().min(60)]);
    assert_eq!(
        results[0],
        results[1],
        "{what} on {text:?} of {} at {offset} with {options:#x}",
        subject.len()
    );
}

/// Patterns whose code has a stack, some with a code unit that every match
/// must have and some that match the empty string.
const DEEP: &[(&str, u32)] = &[
    ("(a|b)*?c", 0),
    ("(?:(a)|b|)+?y", 0),
    ("(?:(?:a|b)+?(x)??)*?c", 0),
    ("(a|b|ab)*c", 0),
    ("(?:x[a-z])+y", 0),
    ("(x[a-z]+)+y", 0),
    ("(?:a|b)*", PCRE2_NO_AUTO_POSSESS),
    ("(?:(a)|b)+c", 0),
    ("(?:[xz][a-z]+)+Y", PCRE2_CASELESS),
    ("(?:a|ab)+$", 0),
];

#[test]
fn code_with_a_stack_matches_as_in_the_interpreter() {
    let mut subjects = [
        &b""[..],
        b"a",
        b"abc",
        b"cab",
        b"..xaby..",
        b"xabx",
        b"..xab",
    ]
    .map(<[u8]>::to_vec)
    .to_vec();
    subjects.push(b"ab".repeat(12));
    subjects.push([b"ab".repeat(12), b"c".to_vec()].concat());
    // The code unit that a match must have at both sides of 16 bytes from
    // the end, where the wide search stops.
    for after in [14, 15, 16] {
        subjects.push([&[b'.'; 20][..], b"xqy", &vec![b'.'; after]].concat());
    }
    for &(pattern, compiled) in DEEP {
        let code = code(pattern.as_bytes(), compiled, 2);
        assert!(!stackless(&code), "{pattern}");
        for subject in &subjects {
            for options in [
                0,
                PCRE2_NOTBOL,
                PCRE2_NOTEOL,
                PCRE2_NOTEMPTY,
                PCRE2_NOTEMPTY_ATSTART,
                PCRE2_ANCHORED,
                PCRE2_ENDANCHORED,
            ] {
                for limit in [0, 1, 2, 3, 10, 10_000_000] {
                    let mut limits = [MatchContext::new(), MatchContext::new()];
                    limits[0].set_match_limit(limit);
                    limits[1].set_depth_limit(limit);
                    for mc in &limits {
                        same(&code, subject, 0, options, mc, pattern);
                        // A small ovector has no room for the captures.
                        for pairs in 1..=2 {
                            let mut data = [MatchData::new(pairs), MatchData::new(pairs)];
                            for offset in [0, subject.len() / 2, subject.len()] {
                                same_data(&code, subject, offset, options, mc, &mut data, pattern);
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn a_stack_that_runs_out_grows_the_buffer_as_in_the_interpreter() {
    // One match data for all the subjects, so that a later match meets the
    // buffer that an earlier one left.
    for &(pattern, compiled) in DEEP {
        let code = code(pattern.as_bytes(), compiled, 2);
        let mut data = [
            MatchData::from_pattern(&code),
            MatchData::from_pattern(&code),
        ];
        for count in [3, 40, 90, 200, 600, 300, 5] {
            for unit in [&b"ab"[..], b"xa"] {
                for end in [&b""[..], b"c", b"y"] {
                    let subject = [&b".."[..], &unit.repeat(count), end].concat();
                    let mut mc = MatchContext::new();
                    mc.set_match_limit(2_000);
                    same_data(&code, &subject, 0, 0, &mc, &mut data, pattern);
                    mc.set_heap_limit(30);
                    same_data(&code, &subject, 0, 0, &mc, &mut data, pattern);
                }
            }
        }
    }
}

#[test]
fn a_far_code_unit_is_not_looked_for_as_in_the_interpreter() {
    // `REQ_CU_MAX` times 1000. A subject of this length is not searched for
    // the code unit that a match must have, so the first try meets the
    // limit, and in a shorter one there is no try.
    const FAR: usize = 5_000_000;
    let mut mc = MatchContext::new();
    mc.set_match_limit(2);
    for pattern in ["x[a-z]+y", "(?:x[a-z])+y"] {
        let code = code(pattern.as_bytes(), 0, 2);
        let mut subject = b"xaxaxa".to_vec();
        let mut data = [
            MatchData::from_pattern(&code),
            MatchData::from_pattern(&code),
        ];
        for len in [FAR - 1, FAR, FAR + 1] {
            subject.resize(len, b'.');
            same_data(&code, &subject, 0, 0, &mc, &mut data, pattern);
            same_data(&code, &subject, 1, 0, &mc, &mut data, pattern);
        }
    }
}

#[test]
fn the_starts_after_a_failed_try_match_as_in_the_interpreter() {
    let mc = MatchContext::new();
    for pattern in LATE {
        for options in [
            0,
            PCRE2_NO_START_OPTIMIZE,
            PCRE2_FIRSTLINE,
            PCRE2_FIRSTLINE | PCRE2_NO_START_OPTIMIZE,
            PCRE2_CASELESS,
            PCRE2_ANCHORED,
        ] {
            for newline in NEWLINES {
                let Some(code) = some_code(pattern, options, newline) else {
                    continue;
                };
                for subject in LATE_SUBJECTS {
                    for offset in [0, 1, 4, subject.len() - 1, subject.len()] {
                        for moptions in [
                            0,
                            PCRE2_NOTEMPTY,
                            PCRE2_NOTEMPTY_ATSTART,
                            PCRE2_ANCHORED,
                            PCRE2_ENDANCHORED,
                        ] {
                            let what = format!("{pattern} nl {newline} opt {options:#x}");
                            same(&code, subject, offset, moptions, &mc, &what);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn the_offset_limit_stops_the_starts_as_in_the_interpreter() {
    // The interpreter runs a match with an offset limit.
    for pattern in LATE {
        let code = code(pattern.as_bytes(), PCRE2_USE_OFFSET_LIMIT, 2);
        for subject in LATE_SUBJECTS {
            for limit in 0..=subject.len() {
                let mut mc = MatchContext::new();
                mc.set_offset_limit(limit);
                same(&code, subject, 0, 0, &mc, pattern);
            }
        }
    }
}

#[test]
fn each_start_of_the_native_code_has_the_whole_limits() {
    // The last tries take the most steps, so a limit stops a late one.
    for subject in [&b"a b ab c abc abcabcabc"[..], b"a ab abcabc9 abcabcabcabc"] {
        for pattern in LATE {
            for options in [0, PCRE2_NO_AUTO_POSSESS] {
                let code = code(pattern.as_bytes(), options, 2);
                for limit in 0..40 {
                    let mut mc = MatchContext::new();
                    mc.set_match_limit(limit);
                    same(&code, subject, 0, 0, &mc, pattern);
                    let mut mc = MatchContext::new();
                    mc.set_depth_limit(limit);
                    same(&code, subject, 0, 0, &mc, pattern);
                }
            }
        }
    }
}

#[test]
fn long_subjects_grow_the_buffer_as_in_the_interpreter() {
    // Each step of these patterns leaves points and the old values of
    // captures, so the buffer grows on both and the heap limit stops it.
    let mut subject = b"ab".repeat(2000);
    subject.extend_from_slice(b"x");
    for pattern in [
        "(a)*x",
        "(?:(a)|b)*x",
        "((a)(b))*x",
        "(?:(a)(b)?)+x",
        "(a|b)*y",
        "(?:a.?b)*x",
        "(?:a.{0,3}b)*x",
        "(?>(a)|(b))+x",
        "(?>(?:(a)|b)+)x",
        "(?:(a)|(b))*+x",
        "(?:(?:(a)|b){3}+)*+x",
        "((a)(b))++y",
        "(?:(a)|b)*?x",
        "(?:(a|)(b)??)+?y",
    ] {
        let code = code(pattern.as_bytes(), 0, 2);
        for heap in [0, 1, 2, 5, 20, 100, 1000, u32::MAX] {
            let mut mc = MatchContext::new();
            mc.set_heap_limit(heap);
            same(&code, &subject, 0, 0, &mc, pattern);
        }
        for depth in [1, 10, 1000, 3000, 5000] {
            let mut mc = MatchContext::new();
            mc.set_depth_limit(depth);
            same(&code, &subject, 0, 0, &mc, pattern);
        }
    }
}

#[test]
fn one_match_data_keeps_its_buffer_and_its_answers_as_in_the_interpreter() {
    // The buffer of frames stays in the match data, and the heap limit is
    // checked only when it grows (`pcre2_match.c`, heap limit). So each
    // match of native code leaves the buffer as the interpreter leaves it,
    // and a later match with a low limit finds what the interpreter finds.
    const DEEP: &[&str] = &[
        r"(?:[a-c][a-c])+\d",
        r"(\w)+\d",
        r"^(\w)+x",
        r"(?:a|b|c)+7",
        r"(a|bc|b|c)+ ",
        r"^(?:a+b?|c)+1",
        r"((a|b)|(c))+x",
        r"(?:(a)|(b)|(c))+",
        r"^(?:\w\w?)+x",
        r"^(a|b|c)+1",
        r"^(?:(\w)(\w))*\w\d",
        r"(?:\w{2}){2,}\d",
    ];
    // Nested groups need a fixed depth of frames that can pass the depth
    // where the first buffer grows.
    let nested: Vec<String> = [10, 20, 26, 30, 36]
        .iter()
        .map(|&n| format!("{}a{}", "(".repeat(n), ")".repeat(n)))
        .collect();
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for pattern in DEEP
        .iter()
        .copied()
        .chain(nested.iter().map(String::as_str))
    {
        let code = code(pattern.as_bytes(), 0, 2);
        let mut native = MatchData::from_pattern(&code);
        let mut interp = MatchData::from_pattern(&code);
        for _ in 0..16 {
            // A new block of match data starts with a small buffer.
            if rng.next().is_multiple_of(4) {
                native = MatchData::new(1);
                interp = MatchData::new(1);
            }
            let length = rng.next() % 600;
            let mut subject: Vec<u8> = (0..length).map(|_| *rng.pick(b"abc")).collect();
            if rng.next().is_multiple_of(2) {
                subject.push(*rng.pick(b"17x "));
            }
            let mut mc = MatchContext::new();
            if rng.next().is_multiple_of(2) {
                mc.set_heap_limit((rng.next() % 100) as u32);
            }
            let a = match_pattern(&code, &subject, 0, 0, &mut native, Some(&mc));
            let b = match_pattern(&code, &subject, 0, PCRE2_NO_JIT, &mut interp, Some(&mc));
            let case = format!(
                "{pattern} on {} units with heap {}",
                subject.len(),
                mc.heap_limit()
            );
            assert_eq!(a, b, "{case}");
            if a > 0 {
                assert_eq!(native.ovector(), interp.ovector(), "{case}");
            }
            assert_eq!(native.heapframes_size(), interp.heapframes_size(), "{case}");
        }
    }
}

#[test]
fn the_budget_of_work_the_stop_and_the_failure_memory_count_as_in_the_interpreter() {
    let subjects = [&b"abcabc abcabc9"[..], &b"ab".repeat(300), b"(a|a)"];
    let mut patterns = LATE.to_vec();
    patterns.extend(["(?:a|a)+b", "(?:a|b)*c"]);
    for pattern in patterns {
        let Some(code) = try_code(pattern.as_bytes(), 0, 2) else {
            continue;
        };
        for subject in subjects.iter().copied() {
            for limit in [0, 1, 5, 40, 1000] {
                let mut mc = MatchContext::new();
                mc.set_work_limit(limit);
                same(&code, subject, 0, 0, &mc, pattern);
            }
            for rc in [0, PCRE2_ERROR_TIMEOUT] {
                let mut mc = MatchContext::new();
                mc.set_interrupt(Some(Arc::new(move || rc)));
                same(&code, subject, 0, 0, &mc, pattern);
            }
            let mut mc = MatchContext::new();
            mc.set_failure_memory(1024);
            same(&code, subject, 0, 0, &mc, pattern);
        }
    }
}

#[test]
fn a_long_run_at_the_start_is_skipped_as_in_the_interpreter() {
    // A try at each start of the run would take time that grows with the
    // square of its length.
    let run = b"a".repeat(100_000);
    let mut guard = Guard::new(run.len() + 2).unwrap();
    let mc = MatchContext::new();
    for pattern in [r"[a-z]+\d", r"\w+\d", "a+b", "(?:a|b)+9"] {
        let code = code(pattern.as_bytes(), 0, 2);
        for tail in [&b""[..], b" 1", b"b"] {
            let subject = [&run[..], tail].concat();
            same_in(&mut guard, &code, &subject, 0, 0, &mc, pattern);
        }
    }
}

#[test]
fn a_long_run_is_skipped_in_a_pattern_of_two_branches_1() {
    skip_a_long_run(0);
}

#[test]
fn a_long_run_is_skipped_in_a_pattern_of_two_branches_2() {
    skip_a_long_run(1);
}

#[test]
fn a_long_run_is_skipped_in_a_pattern_of_two_branches_3() {
    skip_a_long_run(2);
}

/// Every third pattern from `part` on, since the interpreter is slow here.
fn skip_a_long_run(part: usize) {
    use pcre2_oxide::raw::PCRE2_UTF;
    let subject = [b"a1", &b"a".repeat(100_000)[..], b"-:;"].concat();
    let mut guard = Guard::new(subject.len()).unwrap();
    let mc = MatchContext::new();
    let cases = [
        (r"\p{L}+:|\p{N}+;", PCRE2_UTF),
        (r"\d+!|[a-c]*!", 0),
        (r"\d+!|[a-c]*x?!", 0),
        // The second branch has no run at a start in the run of the first.
        (r"[a-c]*!|\d*=", 0),
        (r"[a-c]*x|\d*y", 0),
    ];
    for (pattern, options) in cases.into_iter().skip(part).step_by(3) {
        let code = code(pattern.as_bytes(), options, 2);
        same_in(&mut guard, &code, &subject, 0, 0, &mc, pattern);
    }
}

#[test]
fn a_branch_matches_in_the_run_of_another() {
    use pcre2_oxide::raw::PCRE2_UTF;
    let mc = MatchContext::new();
    // The branches share a character, and the second one matches in a run
    // of the first.
    for (pattern, options) in [
        (r"\w+:|[a-c]*!", 0),
        (r"[ab]+:|x?b!", 0),
        (r"\p{L}+:|\p{Ll}*!", PCRE2_UTF),
        (r"\D+=|\p{L}!", PCRE2_UTF),
        (r"\D+=|\p{Han}!", PCRE2_UTF),
        ("[^a]+=|[é-ü]!", PCRE2_UTF),
        ("[é-ü]+=|[^a]!", PCRE2_UTF),
        ("x*b|c*xy", 0),
        (r"[a\xe0]+=|\xe0!", 0),
    ] {
        let code = code(pattern.as_bytes(), options, 2);
        for subject in [
            "aabb!", "abxb!", "1ab!", "é!aé!", "éé!", "!", "ab:", "a漢!", "xxy",
        ] {
            same(&code, subject.as_bytes(), 0, 0, &mc, pattern);
        }
        if options == 0 {
            same(&code, b"a\xe0\xe0!", 0, 0, &mc, pattern);
        }
    }
}

#[test]
fn the_text_of_a_word_boundary_has_whole_characters() {
    use pcre2_oxide::raw::PCRE2_UTF;
    let mc = MatchContext::new();
    for (pattern, subject, wanted) in [(r"\bfoo", "éfoo", (0, 5)), (r"foo\b", "xfooé", (1, 6))] {
        let code = code(pattern.as_bytes(), PCRE2_UTF, 2);
        let (_, _, used) = ran(pattern, || run(&code, subject.as_bytes(), 0, 0, &mc));
        assert_eq!(used, wanted, "{pattern}");
    }
}

#[test]
fn a_test_of_the_place_before_a_leading_run_keeps_the_matches() {
    // The native code skips the run after a failed try, also when the run
    // has characters of both kinds around a word boundary.
    let mut guard = Guard::new(64).unwrap();
    let mc = MatchContext::new();
    let patterns = [
        r"\b\w+\d",
        r"\B\w+\d",
        r"\b[a ]+1",
        r"\B[a ]*b|\d",
        r"\b\B\w+x|y",
        r"\b\w+x|\Wy",
    ];
    for pattern in patterns {
        let code = code(pattern.as_bytes(), 0, 2);
        for head in [&b""[..], b" ", b"a ", b" a"] {
            for tail in [&b""[..], b" 1", b"b", b"1", b" a1", b"a b", b"x", b" y"] {
                let subject = [head, b"aa a aaa", tail].concat();
                same_in(&mut guard, &code, &subject, 0, 0, &mc, pattern);
            }
        }
    }
}

#[test]
fn the_search_by_two_units_finds_each_start() {
    // The wide search looks at the unit after each first one too, up to
    // the end of the subject.
    let mut guard = Guard::new(128).unwrap();
    let mc = MatchContext::new();
    let patterns = [
        "zebra|giraffe|elephant",
        "(?i)ab|cd",
        "ab+c|x[yz]",
        "ab|ba",
        r"(?>ab|cd)x|b\R",
        "(?:ab)*+cd|xz",
        "(?:ab)??cd",
        r"\Rb|ab",
        "(?m)^ab|cd$",
        "(?:ab|cd)+?x",
    ];
    for pattern in patterns {
        let code = code(pattern.as_bytes(), 0, 2);
        for found in [
            &b"zebra"[..],
            b"elephant",
            b"AB",
            b"cD",
            b"abbbc",
            b"xz",
            b"ba",
            b"ababcd",
            b"cdx",
            b"\nab",
            b"\r\nb\r\n",
        ] {
            for at in (0..=60).step_by(7).chain(60..=64) {
                let mut subject = b"eeaeceaxeazeb".repeat(5)[..at].to_vec();
                subject.extend_from_slice(found);
                same_in(&mut guard, &code, &subject, 0, 0, &mc, pattern);
                subject.push(b'e');
                same_in(&mut guard, &code, &subject, 0, 0, &mc, pattern);
            }
        }
    }
}

#[test]
fn a_repeat_gives_back_to_the_item_after_it_under_each_limit() {
    // The give-back passes the characters where the item after the repeat
    // fails, and counts each one as the interpreter counts its frame.
    let patterns = [
        r"\w+\d",
        "[a-c]*b",
        "(?s).*b",
        "x[^y]{2,}b",
        "a+(?i)B",
        r"(?s)\w+.",
        r"\w+\d|c",
    ];
    let subjects = [
        &b"abcabc1"[..],
        b"aaab",
        b"xabcbcb",
        b"xab1ab",
        b"aaaaAaaaab",
        b"cccccc",
        b"",
        b"1",
    ];
    for pattern in patterns {
        let code = code(pattern.as_bytes(), 0, 2);
        ran(pattern, || {
            for subject in subjects {
                for limit in 0..24 {
                    let mut mc = MatchContext::new();
                    mc.set_match_limit(limit);
                    same(&code, subject, 0, 0, &mc, pattern);
                }
                same(&code, subject, 0, 0, &MatchContext::new(), pattern);
            }
        });
    }
}

#[test]
fn substitutions_match_as_in_the_interpreter() {
    let mc = MatchContext::new();
    for pattern in LATE.iter().chain(PATTERNS) {
        let Some(code) = some_code(pattern, 0, 2) else {
            continue;
        };
        for subject in LATE_SUBJECTS.iter().chain(SUBJECTS) {
            let replace = |options| {
                let mut buffer = [0; 512];
                let mut length = buffer.len();
                let rc = substitute(
                    &code,
                    subject,
                    0,
                    options | PCRE2_SUBSTITUTE_GLOBAL,
                    None,
                    Some(&mc),
                    b"<$0>",
                    &mut buffer,
                    &mut length,
                );
                (rc, buffer[..length.min(buffer.len())].to_vec())
            };
            assert_eq!(replace(0), replace(PCRE2_NO_JIT), "{pattern}");
        }
    }
}

/// A small generator of patterns from the covered constructs, with a
/// fixed seed.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[(self.next() % items.len() as u64) as usize]
    }
}

#[test]
fn random_patterns_match_as_in_the_interpreter() {
    use pcre2_oxide::raw::{PCRE2_ALT_CIRCUMFLEX, PCRE2_MULTILINE};
    const ATOMS: &[&str] = &[
        "a", "b", "(?i)a", "[ab]", "[^a]", ".", r"\d", r"\w", r"\s", r"\W", r"\b", r"\B", "^", "$",
        r"\A", r"\z", r"\Z", r"\G", "\n", "\r", r"\R", r"\1", "(?1)", "(?R)",
    ];
    const LOOKS: &[&str] = &[
        "(?=a)",
        "(?!b)",
        "(?<=a)",
        r"(?<!\w)",
        r"(?=\w*1)",
        r"(?![ab]+-)",
        "(?<=[ab]{2})",
        "(?=(a)|b)",
        "(?!(b)a|1)",
        "(?<=(a)|b)",
        "(?<!ab|b)",
        "(?=(?:a|b)+1)",
    ];
    const TESTS: &[&str] = &[
        "?=a",
        "?!b",
        "?<=a",
        r"?<!\w",
        r"?=\w*1",
        "?![ab]+-",
        "?=(?:a|b)+1",
        "?=(a)",
        "1",
        "1",
    ];
    const QUANTIFIERS: &[&str] = &[
        "*", "+", "?", "*?", "+?", "??", "*+", "++", "{2}", "{1,3}", "{2,}?", "{0,2}+", "{0}",
    ];
    const UNITS: &[u8] = b"abAB1 _\n\r\x85-";
    /// A sequence of atoms, branches and groups, nested up to `depth`.
    fn sequence(rng: &mut Rng, depth: u32) -> String {
        let mut pattern = String::new();
        for k in 0..1 + rng.next() % 4 {
            if k > 0 && rng.next().is_multiple_of(5) {
                pattern.push('|');
            }
            if rng.next().is_multiple_of(12) {
                pattern.push_str(rng.pick::<&str>(LOOKS));
            }
            // Only the interpreter runs one inside a group.
            if depth == 2 && rng.next().is_multiple_of(20) {
                pattern.push_str(r"\K");
            }
            let atom = if depth > 0 && rng.next().is_multiple_of(12) {
                let test = *rng.pick(TESTS);
                // A branch of it has no `|` outside a group.
                let yes = sequence(rng, depth - 1);
                let no = sequence(rng, depth - 1);
                match rng.next() % 3 {
                    0 => format!("(?({test})(?:{yes}))"),
                    _ => format!("(?({test})(?:{yes})|(?:{no}))"),
                }
            } else if depth > 0 && rng.next().is_multiple_of(3) {
                let open = *rng.pick(&["(", "(?:", "(?>", "(?|"]);
                let mut group = format!("{open}{}", sequence(rng, depth - 1));
                if rng.next().is_multiple_of(3) {
                    group.push('|');
                    group.push_str(&sequence(rng, depth - 1));
                }
                group.push(')');
                group
            } else {
                rng.pick(ATOMS).to_string()
            };
            // A quantifier after an assertion is an error.
            let assertion = ["^", "$", r"\b", r"\B", r"\A", r"\z", r"\Z", r"\G"].contains(&&*atom);
            pattern.push_str(&atom);
            if !assertion && rng.next().is_multiple_of(2) {
                pattern.push_str(rng.pick::<&str>(QUANTIFIERS));
            }
        }
        pattern
    }

    // Other tables, where two units are the cases of each other, and where
    // three units have one lower case.
    let mut pair = maketables();
    pair[LCC + usize::from(b'1')] = b'_';
    pair[FCC + usize::from(b'1')] = b'_';
    pair[FCC + usize::from(b'_')] = b'1';
    let mut three = pair;
    three[LCC + usize::from(b'b')] = b'a';
    let others = [pair, three].map(Arc::new);

    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let mut jitted = 0;
    for _ in 0..3000 {
        let mut pattern = sequence(&mut rng, 2);
        // The reference, the condition and the call need a group.
        let refers = [r"\1", "(?(1)", "(?1)"]
            .iter()
            .any(|one| pattern.contains(one));
        let calls = pattern.contains("(?1)") || pattern.contains("(?R)");
        if refers && compile(pattern.as_bytes(), 0, None).is_err() {
            pattern = format!("([ab]+){pattern}");
        }
        // Only a pattern with a CR or an LF has native code with a newline
        // that may be a CRLF.
        let newline = if pattern.contains(['\r', '\n']) {
            1 + (rng.next() % 6) as u32
        } else {
            *rng.pick(&[1, 2, 6])
        };
        let options = *rng.pick(&[
            0,
            PCRE2_DOLLAR_ENDONLY,
            PCRE2_CASELESS,
            PCRE2_NO_AUTO_POSSESS,
            PCRE2_MULTILINE,
            PCRE2_MULTILINE | PCRE2_ALT_CIRCUMFLEX,
        ]);
        let mut cc = CompileContext::new();
        let tables = rng.next() % 8;
        if let Some(tables) = others.get(tables as usize) {
            cc.set_character_tables(Some(Tables::Shared(tables.clone())));
        }
        let Some(code) = try_code_in(cc, pattern.as_bytes(), options, newline) else {
            continue;
        };
        jitted += 1;
        for _ in 0..20 {
            let most = *rng.pick(&[10, 10, 10, 40]);
            let subject: Vec<u8> = (0..rng.next() % most).map(|_| *rng.pick(UNITS)).collect();
            let offset = (rng.next() % (subject.len() as u64 + 1)) as usize;
            let moptions = *rng.pick(&[0, PCRE2_NOTBOL, PCRE2_NOTEOL, PCRE2_NOTEMPTY]);
            let mut mc = MatchContext::new();
            // Nested repeats would take too long on the longer subjects, and
            // calls on all of them.
            if most > 10 || calls {
                mc.set_match_limit(5000);
            }
            let (which, low) = (rng.next() % 6, (rng.next() % 40) as u32);
            match which {
                0 => mc.set_match_limit(low),
                1 => mc.set_depth_limit(low),
                2 => mc.set_heap_limit(low),
                _ => 0,
            };
            let limit = ["match", "depth", "heap"].get(which as usize);
            let what = format!(
                "{pattern:?} nl {newline} opt {options:#x} tables {tables} limit {limit:?} {low}"
            );
            same(&code, &subject, offset, moptions, &mc, &what);
        }
    }
    assert!(jitted > 1900, "only {jitted} patterns have native code");
}

/// The bytes of a hex string of the corpus, where `-` is the empty
/// pattern.
fn unhex(text: &str) -> Vec<u8> {
    let digits = text.strip_prefix('-').unwrap_or(text).as_bytes();
    digits
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

#[test]
fn patterns_of_the_original_tests_compile_and_match_as_in_the_interpreter_1() {
    corpus(0);
}

#[test]
fn patterns_of_the_original_tests_compile_and_match_as_in_the_interpreter_2() {
    corpus(1);
}

#[test]
fn patterns_of_the_original_tests_compile_and_match_as_in_the_interpreter_3() {
    corpus(2);
}

/// Every third pattern of the original tests from `part` on.
fn corpus(part: usize) {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    // An unpacked package has no corpus. Inside the workspace a missing one
    // is an error.
    if !root.join("tests/PASSING.txt").is_file() {
        return;
    }
    let text = std::fs::read_to_string(root.join("tests/original_code.txt")).expect("the corpus");
    let mc = MatchContext::new();
    let mut jitted = 0;
    for line in text.lines().skip(part).step_by(3) {
        let mut fields = line.split(' ');
        let options = u32::from_str_radix(fields.next().unwrap(), 16).unwrap();
        let pattern = unhex(fields.next().unwrap());
        let Ok(code) = compile(&pattern, options, None) else {
            continue;
        };
        match code.jit() {
            Ok(()) if code.is_jit() => jitted += 1,
            Ok(()) | Err(crate::JitError::Unsupported) => continue,
            Err(e) => panic!("{:?}: {e}", String::from_utf8_lossy(&pattern)),
        }
        let what = String::from_utf8_lossy(&pattern);
        // The pattern itself is a subject that it often matches.
        for subject in [&pattern[..], b"", b"abc\nxyz", b"the quick brown fox\r\n"] {
            same(&code, subject, 0, 0, &mc, &what);
        }
    }
    // A change that leaves more patterns without native code shows here.
    assert!(jitted > 850, "only {jitted} patterns have native code");
}

#[test]
fn native_code_runs_with_any_newline_convention() {
    // A pattern whose start may move past the LF of a CRLF has no native
    // code, and a CR or an LF in the pattern keeps the start in its place.
    let subject = [b"word ".repeat(40), b"x1".to_vec()].concat();
    for newline in NEWLINES {
        for pattern in [r"\w+\d\r?", r"[a-z]+\d|\n", r"x1\n?", r"(\w)+1\r?"] {
            let code = code(pattern.as_bytes(), 0, newline);
            let mc = MatchContext::new();
            ran(pattern, || same(&code, &subject, 0, 0, &mc, pattern));
        }
    }
}

#[test]
fn a_subject_without_the_text_of_the_pattern_runs_no_code() {
    for pattern in [r"\d+ms", r"\w+-ms"] {
        let code = code(pattern.as_bytes(), 0, 2);
        let mc = MatchContext::new();
        let calls = || crate::call::probe::ENTRIES.with(|n| n.get());
        let search = |subject: &[u8]| {
            let before = calls();
            let rc = run(&code, subject, 0, 0, &mc).0;
            (rc, calls() - before)
        };
        // The pattern looks for its text after two failures.
        let without = b"m 12 s-m, a line with s and m but without the text";
        search(without);
        search(without);
        for _ in 0..3 {
            assert_eq!(search(without), (-1, 0), "{pattern}");
        }
        let with = b"a line with the number 12ms and with a-ms in it";
        assert_eq!(search(with).0, 1, "{pattern}");
        // After a match native code comes first.
        let (rc, calls) = search(without);
        assert_eq!(rc, -1, "{pattern}");
        assert!(calls > 0, "{pattern}");
    }
}

/// Patterns of UTF whose items take, leave or do not know the characters
/// from 128 on.
const UTF_PATTERNS: &[&str] = &[
    r"(?=(é)|(.))\w",
    r"(?!(\w)é|(€).)\D",
    r"(?<=(é)|(,))\w",
    r"(?<!(\w)|,)\w",
    r"(\w)\1",
    r"(\D+),\1",
    r"(?:(?=(.)|,)\D)+",
    r"[a€😀]+\b",
    r"\p{Han}+x|\d\w",
    "(?<=é)b",
    "(?<=.)b",
    r"(?<!\D)\D",
    r"(?<=[^a]{2})\w",
    r"\w+(?!.)",
    r"é\K\w+",
    r"\w\K\D|,\K",
    r"\p{L}\d{2}\b",
    ".",
    "(.*)(.)",
    r"(\S+)(\D{2})",
    r"(?:(.*)(.),)+",
    r"(.+?)(\S)$",
    ".*b",
    ".+?b",
    r".{2,5}\d",
    ".{6}",
    r"(?:.[^a])+\d",
    "(?:.*,)*x",
    r"[^,]*,\D+",
    r"[^,é]+é",
    r"\w+\W",
    r"(\S+) (\S+)$",
    r"\bab\b",
    r"\B.",
    "é",
    "aé|€b",
    "(é|€)+",
    r"\D*é",
    r"[^\d€]+\d",
    r"\s+$",
    r"\p{L}+",
    r"\p{Lu}\d*",
    r"\P{L}{2,}a",
    r"[\p{L}\d]+?=",
    r"\h*x",
    "(?i)k+s",
    "(?i)[^k]+k",
    r"\p{L}{2,4}\b",
    r"\p{L}{1,3}?\s",
    r"(?:\p{L}{1,3}|\d)+,",
    r"(?:\P{L}{0,2}?\p{L})+$",
    r"\p{L}*\p{Ll}",
    r".*\p{L}",
    r".{1,3}?\p{L}\B",
    r"(?:.{1,3},)+",
    r"\p{Lu}+x|\p{Greek}+\s",
    "[éa]+x|[éb]+,",
    r"(?<=\p{L})\P{L}",
    r"(?<!\p{L}{2})\p{L}",
    r"(\w)\1+",
    r"(?i)(\w)\1+",
    r"(?i)(\D+)\1*?b",
    r"(?i)([^ab])\1*[^b]",
    r"\R+",
    r"\R*\w",
];

#[test]
fn utf_matches_as_in_the_interpreter() {
    use pcre2_oxide::raw::{PCRE2_MATCH_INVALID_UTF, PCRE2_NO_UTF_CHECK, PCRE2_UCP, PCRE2_UTF};
    let subjects = [
        "",
        "ab",
        "é",
        "€",
        "ab é, 12 €b",
        "ééé€€€1",
        "a,é,€,x",
        "\u{1f600}b\u{1f600}12 \u{212a}s k",
        "word λόγος 7 ",
        "\u{a0} ab\u{e9} ",
        "0123456789abcdef é 0123456789abcdef=",
        "KKss kks",
        "Γειάσο, λέω ñé x",
        "éaéb, ééé,x ΑΒγδ 7",
        "a\u{85}\u{2028}\r\n\u{23a}\u{2c65}\u{23a}b",
    ];
    let mc = MatchContext::new();
    let mut native = 0;
    for &pattern in UTF_PATTERNS {
        for more in [0, PCRE2_UCP, PCRE2_MATCH_INVALID_UTF] {
            let code = code(pattern.as_bytes(), PCRE2_UTF | more, 2);
            let calls = || crate::call::probe::ENTRIES.with(|n| n.get());
            let before = calls();
            for subject in subjects {
                for (offset, _) in subject.char_indices().chain([(subject.len(), ' ')]) {
                    for options in [0, PCRE2_NO_UTF_CHECK, PCRE2_NOTEMPTY, PCRE2_ANCHORED] {
                        same(&code, subject.as_bytes(), offset, options, &mc, pattern);
                    }
                }
            }
            native += usize::from(calls() > before);
        }
    }
    assert_eq!(native, 3 * UTF_PATTERNS.len());
}

#[test]
fn characters_of_several_bytes_stay_in_native_code() {
    use pcre2_oxide::raw::{PCRE2_UCP, PCRE2_UTF};
    let subjects = [
        "Γειάσο, λέω ñé 12 été x",
        "ab€ 漢字かな 12 กข x",
        "𝒜𝒷𝒸 😀😀 𞤀𞤢 7 漢x",
        "\u{2028}é漢 \u{3000}1\u{10ffff}",
        "漢",
        "ΑαΑ K\u{212a}k \u{23a}\u{2c65} ",
        "",
    ];
    let bails = || crate::call::probe::BAILS.with(|n| n.get());
    let mc = MatchContext::new();
    let patterns = [
        r"\w+",
        r"\w{3,5}\s",
        r"\w+?\s\d",
        r"\b\w+\b",
        r"\B\w",
        r"[\p{L}\d]+x",
        r"(?:\p{Ll}{1,2}|\s)+\d",
        r".{2,5}\d",
        r"\S+\s",
        r"\p{Han}+x",
        r"[^\p{Han}\s]+\s\p{Han}",
        r"[a€😀]{2}",
        r"[^a€😀]+€",
        r"\h\d",
        r"\V+\v\w+",
        r"(?<=\p{L})\d",
        r"(\w)+ (\W)*",
        r"\w*(\p{Han})\w*",
        r"(?i)(\w)\1",
        r"(?i)(\w+)\1*\s",
    ];
    for pattern in patterns {
        let code = code(pattern.as_bytes(), PCRE2_UTF | PCRE2_UCP, 2);
        for subject in subjects {
            let before = bails();
            for (offset, _) in subject.char_indices() {
                same(&code, subject.as_bytes(), offset, 0, &mc, pattern);
            }
            same(&code, subject.as_bytes(), subject.len(), 0, &mc, pattern);
            assert_eq!(bails(), before, "{pattern} {subject}");
        }
    }
}

#[test]
fn an_empty_turn_of_a_group_is_the_last_one() {
    use crate::call::probe::{SHORT, STACK};
    // Another turn after it would go on until the stack ends.
    let mc = MatchContext::new();
    for pattern in ["(a|)*?c", "(?:a*?b*?)+?c", "(a?)+?$", "(|a)*c", "(|a)*+c"] {
        let code = code(pattern.as_bytes(), 0, 2);
        for subject in [&b"c"[..], b"bc", b"aabc", b"xaaaaaaxc"] {
            let before = SHORT.get();
            STACK.set(Some(200));
            ran(pattern, || same(&code, subject, 0, 0, &mc, pattern));
            STACK.set(None);
            assert_eq!(SHORT.get(), before, "{pattern} ran out of stack");
        }
    }
}

#[test]
fn a_long_character_of_two_branches_is_as_in_the_interpreter() {
    use pcre2_oxide::raw::{PCRE2_UCP, PCRE2_UTF};
    // The first units of the branches differ but for the long characters.
    let mc = MatchContext::new();
    for pattern in [
        r"\p{Lu}+1|\p{Ll}+2",
        r"\p{Han}+1|[a€漢]+2",
        r"(?:\p{Lu}*x|\p{Ll}*3)",
    ] {
        let code = code(pattern.as_bytes(), PCRE2_UTF | PCRE2_UCP, 2);
        for subject in ["ꙀꙀꙁꙁ2", "漢漢漢2 漢1", "ABꙀꙁab3", "€漢字1", "𐐀𐐀𐐨𐐨2x"]
        {
            for (offset, _) in subject.char_indices() {
                same(&code, subject.as_bytes(), offset, 0, &mc, pattern);
            }
        }
    }
}

#[test]
#[allow(unsafe_code)]
fn a_long_character_is_asked_for_by_its_bytes() {
    use crate::call::{has_long, LONG_BROKEN, LONG_NO};
    use pcre2_oxide::raw::{PCRE2_UCP, PCRE2_UTF};
    let code = compile(r"[\p{Han}😀]".as_bytes(), PCRE2_UTF | PCRE2_UCP, None).unwrap();
    let prog = pcre2_oxide::raw::internal::Program::build(&code.real_code()).unwrap();
    let ask = &**prog.asks().next().unwrap();
    // SAFETY: the test and the bytes are live.
    let has = |bytes: &[u8]| unsafe { has_long(ask, bytes.as_ptr(), bytes.len()) };
    assert_eq!(has("漢x".as_bytes()), 3);
    assert_eq!(has("😀".as_bytes()), 4);
    assert_eq!(has("€".as_bytes()), LONG_NO);
    assert_eq!(has("𝒜".as_bytes()), LONG_NO);
    let broken: [&[u8]; 9] = [
        b"",
        b"a",
        b"\xc3\xa9",
        b"\xe6\xbc",
        b"\xf0\x9f\x98",
        b"\xe6\xbcx",
        b"\xed\xa0\x80",
        b"\xf4\x90\x80\x80",
        b"\xff\xbf\xbf\xbf",
    ];
    for bytes in broken {
        assert_eq!(has(bytes), LONG_BROKEN, "{bytes:x?}");
    }
}

#[test]
fn broken_utf_without_a_check_stays_inside_the_subject() {
    use pcre2_oxide::raw::{PCRE2_NO_UTF_CHECK, PCRE2_UCP, PCRE2_UTF};
    // The result of such a match means nothing. The subject ends at a page
    // without access, or starts after one.
    let bytes = [
        0x80, 0xbf, 0xc3, 0xe2, 0xf0, 0xff, b'a', b'b', b',', b'1', b' ',
    ];
    let mut state = 7u32;
    let mut next = || {
        state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (state >> 16) as usize
    };
    let mc = MatchContext::new();
    for &pattern in UTF_PATTERNS {
        for more in [0, PCRE2_UCP] {
            let code = code(pattern.as_bytes(), PCRE2_UTF | more, 2);
            for round in 0..200 {
                let subject: Vec<u8> = (0..next() % 40)
                    .map(|_| bytes[next() % bytes.len()])
                    .collect();
                GUARD.with_borrow_mut(|guard| {
                    if guard.room() < subject.len() {
                        *guard = Guard::new(subject.len()).unwrap();
                    }
                    let placed = guard.fill(&subject, round % 2 == 0).unwrap();
                    let offset = next() % (placed.len() + 1);
                    let (rc, ..) = run(&code, placed, offset, PCRE2_NO_UTF_CHECK, &mc);
                    assert_ne!(rc, PCRE2_ERROR_INTERNAL, "{pattern} {subject:x?}");
                });
            }
        }
    }
}

#[test]
fn the_start_that_the_pattern_sets_is_as_in_the_interpreter() {
    let patterns = [
        r"a\Kb",
        r"a\K",
        r"\K",
        r"ab\Kx|a\Kb|\w\w",
        r"\w+\K\d",
        r"(a)\K(b)?\Kc|b",
        r"(?:ab)*\K.",
        r"\ba\K\b|\Kb",
    ];
    let mc = MatchContext::new();
    for pattern in patterns {
        let code = code(pattern.as_bytes(), 0, 2);
        ran(pattern, || {
            for subject in [&b""[..], b"ab", b"aab abc", b"xa ab12", b"ababab\n"] {
                for offset in 0..=subject.len() {
                    for options in [0, PCRE2_NOTEMPTY, PCRE2_NOTEMPTY_ATSTART, PCRE2_ANCHORED] {
                        same(&code, subject, offset, options, &mc, pattern);
                    }
                }
            }
        });
        let replace = |options| {
            let options = options | PCRE2_SUBSTITUTE_GLOBAL;
            let (mut out, mut length) = ([0; 200], 200);
            let subject = b"ab aab12 b";
            let to = b"<$0>";
            let rc = substitute(
                &code,
                subject,
                0,
                options,
                None,
                None,
                to,
                &mut out,
                &mut length,
            );
            (rc, out)
        };
        assert_eq!(replace(0), replace(PCRE2_NO_JIT), "{pattern}");
    }
    // The text before the new start counts as looked at.
    let code = code(br"abc\Kxyz", 0, 2);
    let (_, text, used) = ran("abc", || run(&code, b"-abcxyz-", 0, 0, &mc));
    assert_eq!((text.as_str(), used), ("1 [4, 7]", (1, 7)));
}

/// Assertions of simple items, alone and next to other parts.
const LOOKS: &[&str] = &[
    r"(?=a)\w",
    r"(?!a)\w",
    r"(?<=a)b",
    r"(?<!a)b",
    r"(?<=ab)c",
    r"(?<!\w)ab(?!\w)",
    r"(?<=[ab])\w+",
    r"(?<=a{2})b",
    r"(?<=^a)b",
    r"(?<=a)",
    r"(?=)a",
    r"\w+(?=\d)",
    r"\w+(?!\w)",
    r"(?=\w+\d)[a-c]+",
    r"(?!\w*\d)[a-c]+",
    r"(?=.*b\b)\w",
    r"(?:a(?=b)|b(?!c))+",
    r"(?:(?<=b)\w|(?<!b)a|b)+",
    r"a*(?=ab)",
    r"(a+)(?!a)(b?)",
    r"x|(?<=a)b|(?=c)",
    r"(?<=\d\d\d\d\d\d\d\d\d\d)a",
    r"(?<=a)\K(?=b)",
    r"(?<=b)$",
    r"(?=a|b)\w",
    r"(?!a|bc)\w",
    r"(?<=a|bc|\d\d)\w",
    r"(?<!a|bc|^)\w",
    r"(?=(a)|(b))\w+",
    r"\w*(?=(a)|(b))\w?c",
    r"\w*?(?=(a)|(b)|(\d))\w\d",
    r"(?=(\w+))a+b",
    r"(?=(a+)(b*))\w+c",
    r"(?!(a)(b))\w+",
    r"(?!(a)|(b)c)(\w)",
    r"(?<=(a|b)(\w))\w",
    r"(?<!(a)b|(b)a)\w",
    r"(?=(?:(a)|b)+(\d)?)\w+\b",
    r"(?!(?:ab?|b)+\d)\w+",
    r"(?:(?=(a)|(b))\w)+c",
    r"(?:(?=(a)|(b))\w)+(?!\w)",
    r"(?:(?=(\w+))\w)+\d",
    r"(?:(?!(a)b|(b)c)\w)+c?",
    r"(?:(?=(?:(a)|(b))+)\w)+\d",
    r"(?:(a)|(?=(b+))b|(?!(a)|(b))\w)+2",
    r"(?:(?<=(a)|(b))\w|\w)+c",
    r"(?:(?=\w*(\d)|a*b)[a-c])+b",
    r"(?|(?=(a))a|(?=(b))b)+c",
    r"((?=(a|b))\w)?((?!(c))\w)*2",
];

/// Conditional groups, by a capture and by an assertion.
const CONDITIONS: &[&str] = &[
    r"(?(?=a)ab|b)",
    r"(?(?!a)b|ab?)c",
    r"(?:(?(?<=a)b|a))+",
    r"(?(?<!a|b)[ab])c?",
    r"(a)?(?(1)b|c)",
    r"(?:(a)|b)*(?(1)c|b)",
    r"(?:(a)?(?(1)b|c))+",
    r"(?:(a)?(?(1)b|c))+$",
    r"(?(1)a|b)(b)?",
    r"(?(1)a|b)(b)\w",
    r"(?(1)a|(b))++c?",
    r"(?(?=(?:a|b)*c)a|b(?=a))(?:a|b)*",
    r"a(?(?=b)b|(?(?=c)c+|a))$",
    r"(a)?(?(1)b)??c",
    r"(?(?=a)a|c)[bd]",
    r"(?:(a)|\w)(?(1)b)",
    r"(?:(a)|\w)(?(1)b)*c",
    r"(?:(a)|(b))+(?(2)\w+|a*)c",
    r"(?:(a)|b)+?(?(1)b|a)??c",
    r"(?:(a)|b)(?(1)b|a)+c",
    r"(?:(a)|b)(?(1)b|a){2}",
    r"(?:(?(?=a)a|b))+?c",
    r"(?:(?(?=a)a+|b*)\w)+c",
    r"(?:(?(?=\w+\d)\w|\s))+",
    r"(?:(?(?!\w*?\d)(\w)|(\s)))*b",
    r"(?:(?(?=(?:a|b)+c)(a|b)|(c)))+",
    r"(?>(?(?=a)a+|b))b",
    r"(?=(a)?(?(1)b|c))\w+",
    r"(?!(a)?(?(1)b|c))\w+",
    r"(?<=(?:(a)|b)(?(1)b|a))\w",
    r"(?J)(?:(?<n>a)|b|(?<n>c))+(?(<n>)b|a)",
    r"(?:(a)|b)*+(?(1)\w)",
    r"(a(?(?=b)b(?(1)a|b)|a))+",
    r"\w+(?(?<=b)c|\d)",
    r"\w(?(?=\b)\s|b)",
    r"(?:(a)|(?(1)b|x))*y",
    r"\K(?(?=a)a|b)b",
    r"(?:a|b(*FAIL)|c)+",
    r"\w*(?!)|a+b",
    r"(?:(a)(*FAIL)|a)b(?(1)a|\w)",
];

/// Calls of groups, which leave the match to the interpreter.
const CALLS: &[&str] = &[
    r"(a(?1)?b)",
    r"(a(?1)*+b)c?",
    r"a(?R)?b",
    r"(?:a|b(?R))+c?",
    r"(?:a|(?R)b)+",
    r"(a|b(?1)c)",
    r"(a\w*?(?1)??b)+",
    r"\b(?:a|b)+(c(?:[^bc]+|(?1))*b)",
    r"(a){0}(?:b|(?1)c)",
    r"(a+)(?:b|(?1))+$",
    r"([ab])(?(?=c)(?1)|\w)",
    r"([ab])(?=(?1)c|b)\w",
    r"([ab]c)(?!\w(?1))\w",
    r"([ab])(?>c|(?1))+",
    r"(?|(a)|(b))(?1)?c",
    r"(?i)(a)(?:(?1)b|c)",
    r"(?!a(?R))\w",
    r"(\w)(?:b(?1)|c)*",
    r"(?:a|b)*(?:y|(a)(?1))",
    r"(a)(?:(?1(1))|b)",
    r"(a)(b)?(?:(?1(2,1))+|c)",
    r"(?(DEFINE)(?<d>\d))a(?:b|(?&d))",
    r"(?:a(?(DEFINE)(b))|b)+c?",
    r"(?(DEFINE)(a|b(?1)))\w+?b",
];

#[test]
fn newlines_stop_at_the_limits_of_the_interpreter() {
    use pcre2_oxide::raw::PCRE2_MULTILINE;
    for pattern in ANY_NEWLINES.iter().chain(LINES) {
        for newline in [1, 2] {
            let options = PCRE2_MULTILINE | PCRE2_NO_AUTO_POSSESS;
            let Some(code) = some_code(pattern, options, newline) else {
                continue;
            };
            for limit in 0..20 {
                let mut limits = [(); 3].map(|()| MatchContext::new());
                limits[0].set_match_limit(limit);
                limits[1].set_depth_limit(limit);
                limits[2].set_heap_limit(limit);
                for mc in &limits {
                    for subject in LINE_SUBJECTS {
                        same(&code, subject, 0, 0, mc, pattern);
                    }
                }
            }
        }
    }
}

/// Groups that take as few turns as they can.
const LAZY: &[&str] = &[
    r"(?:a|b)*?c",
    r"(?:a|b)+?c",
    r"(a|b)+?c",
    r"(a)??b",
    r"(a|ab)??(b|c)",
    r"(?:ab)??c",
    r"(a|)*?b",
    r"(a|)+?b",
    r"(?:a*)*?b",
    r"(a?)+?b",
    r"(?:a*?b*?)+?c",
    r"((a)|(b))*?c",
    r"((a)|(b))+?$",
    r"(?:(a)|b)*?(?:(b)|c)",
    r"(?:(?:a|b)*?c)+?2",
    r"(?:(a|b)+c)*?2",
    r"(?:(a|b)*?2)+b",
    r"(?:(a)??b)*?c",
    r"(?|(a)|(b))*?c",
    r"(?:a|b){2,}?c",
    r"(?:a|b){1,3}?c",
    r"(?>(?:a|b)*?c)2",
    r"(?>a|ab)*?c",
    r"(?:(?:a|b)+?c)*+2",
    r"(?=(?:a|b)*?c)a",
    r"(?!(?:a|b)+?c)a",
    r"(?!(a|b)??c)a",
    r"(?:(?=a)a|b)*?c",
    r"(?:\w+?|\s)*?2",
    r"(a+|b)*?\1c",
];

/// Atomic and possessive groups, alone, repeated and next to other parts.
const ATOMIC: &[&str] = &[
    r"(?>a+)b",
    r"(?>a+)ab",
    r"(?>a|ab)c",
    r"(?>ab|a)b",
    r"(?>)a",
    r"(?>a*)",
    r"(?>\w+)\d",
    r"(?>\w+?)\d",
    r"(?>(a)|(b))\w?c",
    r"(?>(a+)|(b))b(\d)?",
    r"\w*(?>(a)|(b))\w?c",
    r"\w*?(?>(a)|(b)|(\d))\w?\d",
    r"(?>(?:a|b)*)b",
    r"(?>(?:(a)|b)+(\d)?)\s",
    r"(?:(?>(?:(a)|(b))+)\w?)+\d",
    r"(?>a)*b",
    r"(?>a|ab)*c",
    r"(?>a*)*b",
    r"(?>a*)+\d",
    r"(?>a+)?b",
    r"(?>(a)|b)?\w",
    r"x(?>a){0}b|a",
    r"(?>(a)|(b))+c",
    r"(?>(a)|(b)|)+\d",
    r"(?>(?:(a)|(b))+\d?)*c?",
    r"(?:(?>(a)|(b))\w)+c",
    r"(?:(?>(a)|(b))+\w)+2",
    r"(?:(?>(a)|(b))?\w)+c",
    r"(?:(?>(a)|(b))*\w)+(?!\w)",
    r"(?>(?>(a)|b)+(c))|\w",
    r"(?>(?>(?>(a)(b)?)(b)?)(c)?)+\d",
    r"(?:(?>(?>(?>()())())())\w)+1",
    r"(?>(?=(\w+))a)+b",
    r"(?>(?!(a)c)\w)+c",
    r"(?=(?>(a)|(b))\w)\w+c",
    r"(?!(?>(a)|b)+c)\w",
    r"(?!(?>a+)b)\w",
    r"(?<=(?>a|(b)))\w",
    r"(?<!(?>(a)|b))\w",
    r"(?|(?>(a))a|(?>(b))b)+c",
    r"(a|b)?+\w",
    r"(?:(a)|b){1,3}+\w",
    r"\K(?>a)b",
    r"^(?>a+|b)*$",
    r"\b(?>\w+)\b",
    r"(?:ab|a)*+b",
    r"(?:ab|a)++b",
    r"(?:a|b|ab)*+c",
    r"(a|b)*+c",
    r"(a|b)++\w",
    r"(?:a|(b))++\d",
    r"(?:(a)|(b))*+c?",
    r"(a*)*+b",
    r"(a*)++b",
    r"(?:a*|(b))++\d",
    r"(a|b|)++c",
    r"((a)|(b)\w)*+\w",
    r"\w*?(?:(a)|(b))*+c",
    r"(?:(?:(a)|(b))++\w?)+\d",
    r"(?:(?:(a)|(b))*+\w)+c",
    r"(?:(?:(a)|b)*+(c)?)*+\d",
    r"(?:(?:(a)|(b))++\d?)++\s",
    r"(?:(?:(a)|(b))+\d?)*+\s",
    r"(?:(\w)(\w)?+\b\W)*+\w",
    r"(?>(?:(a)|b)*+(\d)?)\s",
    r"(?:(?>(a)|(b))\w?)*+c",
    r"(?:(?=(\w))\w)*+\s",
    r"(?:(?!(a)c)\w)++c?",
    r"(?=(?:(a)|b)*+c)\w",
    r"(?!(?:(a)|b)++c)\w",
    r"(?<=(?:a|(b)))(?:a|b)*+",
    r"(?|(a)|(b))*+\w",
    r"(a)?(?:(a)|b)*+\2",
    r"x(?:(?:a|b)*+){0}b|a",
    r"\K(?:ab)*+c",
    r"^(?:\w+\W)*+$",
];

const GROUPS: &[&[&str]] = &[LOOKS, ATOMIC, LAZY, CONDITIONS, CALLS];

#[test]
fn groups_without_a_way_back_match_as_in_the_interpreter() {
    use pcre2_oxide::raw::{PCRE2_UCP, PCRE2_UTF};
    let long = [
        &b"x".repeat(70)[..],
        b"ab ab12 0123456789a aab",
        &b"y".repeat(40),
    ]
    .concat();
    let subjects: [&[u8]; 9] = [
        b"",
        b"a",
        b"b",
        b"ab",
        b"abc aab2 b",
        b"aabbcc\n",
        "\u{e9}ab \u{20ac}b a\u{e9}".as_bytes(),
        "ab\u{e9}1 \u{1f600}ab".as_bytes(),
        &long,
    ];
    let mc = MatchContext::new();
    for pattern in GROUPS.iter().copied().flatten() {
        for options in [0, PCRE2_UTF, PCRE2_UTF | PCRE2_UCP] {
            let code = code(pattern.as_bytes(), options, 2);
            ran(pattern, || {
                for subject in subjects {
                    let inside = |at: usize| subject.get(at).is_some_and(|b| b & 0xc0 == 0x80);
                    for offset in (0..=subject.len()).filter(|&at| options == 0 || !inside(at)) {
                        same(&code, subject, offset, 0, &mc, pattern);
                    }
                }
            });
        }
    }
}

/// The interpreter tells the same end of the text that it looked at.
#[test]
fn the_text_of_a_condition_counts_as_looked_at() {
    let mc = MatchContext::new();
    for pattern in ["(?(?=abc)a|b)", "(?(?!abd)a|x)", "(?(?=abd)x|a)"] {
        let code = code(pattern.as_bytes(), 0, 2);
        ran(pattern, || {
            let (rc, _, used) = run(&code, b"abc", 0, 0, &mc);
            assert_eq!((rc, used), (1, (0, 3)), "{pattern}");
        });
        let (rc, _, used) = run(&code, b"abc", 0, PCRE2_NO_JIT, &mc);
        assert_eq!((rc, used), (1, (0, 3)), "{pattern}");
    }
    // Other conditions may tell less, and never more.
    for pattern in [
        r"(?(?=ab\d)x|a)",
        r"(?(?=ab+\d)x|a)",
        "(?(?=x|abd|ab)a|b)",
        "(?(?!x|abd)a|b)",
        "b(?(?<=ab)c|x)",
        "b(?(?<!x|cb)c|x)",
    ] {
        for options in [0, PCRE2_UTF] {
            let code = code(pattern.as_bytes(), options, 2);
            ran(pattern, || {
                for subject in [&b"abc"[..], b"abbbc", "ab\u{e9}".as_bytes(), b"ab", b"a"] {
                    same(&code, subject, 0, 0, &mc, pattern);
                }
            });
        }
    }
}

#[test]
fn groups_without_a_way_back_stop_at_the_limits_of_the_interpreter() {
    for pattern in GROUPS.iter().copied().flatten() {
        let code = code(pattern.as_bytes(), 0, 2);
        for limit in 0..30 {
            let mut mc = MatchContext::new();
            mc.set_match_limit(limit);
            for subject in [&b"xx ab"[..], b"aaab c", b"0123456789a", b"bbb"] {
                same(&code, subject, 0, 0, &mc, pattern);
            }
            let mut mc = MatchContext::new();
            mc.set_depth_limit(limit);
            same(&code, b"xaab aab1", 0, 0, &mc, pattern);
            let mut mc = MatchContext::new();
            mc.set_heap_limit(limit);
            let subject = b"xaab aab1".repeat(limit as usize);
            for subject in [&b"xaab aab1"[..], &subject] {
                same(&code, subject, 0, 0, &mc, pattern);
            }
        }
    }
}

#[test]
fn frames_of_failed_branches_and_skipped_starts_count() {
    use pcre2_oxide::raw::{PCRE2_ERROR_MATCHLIMIT, PCRE2_UTF};
    let long = ["-", &"a".repeat(40), "A-"].concat();
    let far = ["daaaaaaad", &"x".repeat(40)].concat();
    let cases = [
        (
            r"(?![A-Z-])(?![A-Z-])(?![A-Z-])(?![A-Z-])1|\p{Lu}",
            "-aA",
            6,
        ),
        (r"(?=.*?-)\p{Lu}", &long, 30),
        (
            r"(?<=(?:a|a)(?:a|a)(?:a|a)(?:a|a)(?:a|a)(?:a|a)c)d",
            &far,
            50,
        ),
    ];
    for (pattern, subject, fails) in cases {
        let code = code(pattern.as_bytes(), PCRE2_UTF, 2);
        for limit in 0..100 {
            let mut mc = MatchContext::new();
            mc.set_match_limit(limit);
            same(&code, subject.as_bytes(), 0, 0, &mc, pattern);
            if limit == fails {
                let (rc, ..) = run(&code, subject.as_bytes(), 0, 0, &mc);
                assert_eq!(rc, PCRE2_ERROR_MATCHLIMIT, "{pattern}");
            }
        }
    }
}

#[test]
fn the_buffer_grows_as_in_the_interpreter_near_the_heap_limit() {
    use pcre2_oxide::raw::{PCRE2_MULTILINE, PCRE2_UTF};
    let cases = [
        (r"a+a?\w", 0, 0, "___aaa".to_string()),
        (
            r"(?:[^\p{L}]|\D ?)+",
            PCRE2_UTF,
            PCRE2_NOTEMPTY,
            "\r\n".repeat(11),
        ),
        (
            r"a{0,1}(\D){1,2}\w{1,4}?",
            PCRE2_MULTILINE,
            0,
            "abc- Bb".into(),
        ),
    ];
    for (pattern, options, moptions, subject) in cases {
        let code = code(pattern.as_bytes(), options, 2);
        for repeats in 1..12 {
            let subject = subject.repeat(repeats);
            for heap in (0..24).chain([u32::MAX]) {
                let mut mc = MatchContext::new();
                mc.set_heap_limit(heap);
                same(&code, subject.as_bytes(), 0, moptions, &mc, pattern);
            }
        }
    }
}

/// An anchored match and one that is not empty at its start take each start
/// by a call of its own.
#[test]
fn a_call_for_each_start_grows_the_buffer_as_in_the_interpreter() {
    for pattern in [
        "(?:(a)|b)*x",
        "((a)(b))*x",
        "(a|b)*y",
        "(?:a.?b)*x",
        "(?:(a|)(b)??)+?y",
        "(a)?(?:b|a)*",
        "(?:(a)|b)*?(x)?",
        "()(?:a|b)*(y)?",
    ] {
        let code = code(pattern.as_bytes(), 0, 2);
        for count in [0, 1, 20, 40, 70, 100, 150, 400] {
            let subject = [&b"ab".repeat(count)[..], b"x"].concat();
            for options in [PCRE2_ANCHORED, PCRE2_NOTEMPTY_ATSTART] {
                for heap in (0..40).chain([60, 100, 200, u32::MAX]) {
                    let mut mc = MatchContext::new();
                    mc.set_match_limit(3000);
                    mc.set_heap_limit(heap);
                    same(&code, &subject, 0, options, &mc, pattern);
                }
            }
        }
        // The buffer grows at the same length of the subject.
        for count in 0..130 {
            let subject = [&b"ab".repeat(count)[..], b"x"].concat();
            let mc = MatchContext::new();
            same(&code, &subject, 0, PCRE2_ANCHORED, &mc, pattern);
        }
        // Most of these stay in native code.
        let bails = || crate::call::probe::BAILS.with(|n| n.get());
        let before = bails();
        let mc = MatchContext::new();
        same(&code, b"ababx", 0, PCRE2_ANCHORED, &mc, pattern);
        assert_eq!(bails(), before, "{pattern}");
    }
}

/// Each atomic group saves the captures in it, also those of the ones
/// inside.
#[test]
fn nested_atomic_groups_have_room_for_all_their_captures() {
    use crate::call::probe::STACK;
    // Many captures and levels in the instructions of one program.
    let captures = "()".repeat(18);
    let mc = MatchContext::new();
    for (open, close) in [("(?>", ")"), ("(?:", ")++")] {
        let nest = [&open.repeat(15), &*captures, &close.repeat(15)].concat();
        let pattern = format!("(?:{nest}[abc])+x");
        let code = code(pattern.as_bytes(), PCRE2_NO_AUTO_POSSESS, 2);
        for subject in ["x", "abcx", "abcabcabcabcabcx", "abcabcab"] {
            for more in 0..4 {
                STACK.set(Some(more));
                same(&code, subject.as_bytes(), 0, 0, &mc, &pattern);
                STACK.set(None);
            }
        }
    }
}

#[test]
fn native_code_stays_inside_a_stack_that_ends_near_its_need() {
    use crate::call::probe::{SHORT, STACK};
    let mc = MatchContext::new();
    let long = "abc".repeat(12) + "x";
    // Groups full of runs, options and captures, which leave the most words
    // in one iteration.
    let runs = format!("(?:{})+x", "a*b*c*".repeat(8));
    let options = format!("(?:{})+x", "(?:a|b)?c?".repeat(7));
    let captures = format!("(?:{})+x", "(a)*(b)*(c)*".repeat(4));
    for pattern in [
        &runs,
        &options,
        &captures,
        "(?:(?:|a)(?:|b)(?:|c)(?:|d))*(?:|e)(?:|f)(?:|g)(?:|h)x",
        "(?:(a*)(b)?(?:c|a))+x",
        "(?:a?b?c?a*?b*?(?:a|b|))*x",
        "((a)|(b)|(c))+(a)?(b*)x",
        "(?:(?=(a)|(b)|(c))[a-c])+x",
        "(?:(?!(a)x|(b)y)[a-c])+x",
        "(?:(a)|(?=(b+))b|c)+x",
        r"(?:(a)|b|c\1)+x",
        "(?:(?>(a)|(b)|(c)))+x",
        "(?:(?>(?>(?>(a)|b)(b)?)(c)?))+x",
        "(?:(?:(a)|(b))*+(?:(c)|(x)y)*+[abc]?)+x",
        "(?:(?:(?:(a)|b)++(c)?)*+|(?:(a)|(b)|c)++)+x",
        "(?:(a)|(b)|c)*?x",
        "(?:(a)??(b)??(c)??[abc]?)+?x",
        "(?:(?:(a)|b|)*?(c)?)+x",
        r"(?:(?=(?>(a)|(b)|c)\w?)\w)+x",
        r"(?:(?!(?:(a)|(b))*+x)\w)+x",
        r"(?:(?=(?:(a)|(b)|c)+?c?)\w)+x",
        r"(?:(?=(a)?(b)?(c)?)(?=(\w)(\w)?)\w)+x",
        r"(?:(\w)\1*\1*?)+x",
        r"(?:\R*\w)+x",
    ] {
        let code = code(pattern.as_bytes(), PCRE2_NO_AUTO_POSSESS, 2);
        let before = SHORT.get();
        for subject in ["x", "abcx", &long, "aaaabbbbccccaaaab"] {
            for more in 0..40 {
                STACK.set(Some(more));
                same(&code, subject.as_bytes(), 0, 0, &mc, pattern);
                STACK.set(None);
            }
        }
        assert!(SHORT.get() > before, "{pattern} never ran out of stack");
    }
}

/// The library sets `PCRE2_NO_UTF_CHECK` after the first match of a global
/// search, and a pattern for invalid UTF must still see the bad bytes.
#[test]
fn later_searches_of_invalid_utf_match_as_in_the_interpreter() {
    use pcre2_oxide::raw::{PCRE2_MATCH_INVALID_UTF, PCRE2_NO_UTF_CHECK, PCRE2_UTF};
    use pcre2_oxide::{Regex, RegexBuilder};
    let cases: [(&str, &[u8]); 4] = [
        ("[^,]+", b"one,two\xff,three"),
        ("[^,]+,", b"ab,c\xc3,d"),
        (r"key=\K\S+", b"key=1 key=a\xffb"),
        ("(?<=[^a])b", b"xb\xffb \xe2\x82b"),
    ];
    let mc = MatchContext::new();
    for (pattern, subject) in cases {
        let options = PCRE2_UTF | PCRE2_MATCH_INVALID_UTF;
        let code = code(pattern.as_bytes(), options, 2);
        for offset in 0..=subject.len() {
            same(&code, subject, offset, PCRE2_NO_UTF_CHECK, &mc, pattern);
        }
        let build = || {
            let mut builder = RegexBuilder::new();
            builder.utf(true).options(PCRE2_MATCH_INVALID_UTF);
            builder.build(pattern).unwrap()
        };
        let (native, plain) = (build(), build());
        native.jit().unwrap();
        let all = |re: &Regex| {
            let found = re.find_iter(subject);
            found.map(|m| m.unwrap().range()).collect::<Vec<_>>()
        };
        assert_eq!(all(&native), all(&plain), "{pattern}");
        let replace = |re: &Regex| re.replace_all(subject, b"<$0>").unwrap().into_owned();
        assert_eq!(replace(&native), replace(&plain), "{pattern}");
    }
}

/// The frames of a positive assertion stay below the ones after it, so the
/// buffer grows with both.
#[test]
fn an_assertion_and_what_follows_grow_the_buffer_as_in_the_interpreter() {
    for pattern in [
        r"(?:(?=\w)\w)+",
        r"(?:(?=\w?\w?\w?)\w)+",
        r"(?:(?!x)\w)+",
        r"(?:(?<=\w)\w|\w)+",
        r"(?=(?:a|b)+)(?:a|b)+",
        r"(?=(a|b)+)(?:a|b)+c?",
        r"(?=(?:a|b)+)(?=(?:a|b)+)(?=(?:a|b)+)a",
        r"(?:(?=(?:a|b)+)a|b)+",
        r"(?:(?=(a|b)+)(?:a|b)){2,}(?:c|\1)?",
        r"(?!(?:a|b)+x)(?:a|b)+",
    ] {
        let code = code(pattern.as_bytes(), 0, 2);
        ran(pattern, || {
            for half in (0..200).step_by(3) {
                let subject = b"ab".repeat(half);
                for heap in [0, 20, 40, u32::MAX] {
                    let mut mc = MatchContext::new();
                    mc.set_heap_limit(heap);
                    let mut native = MatchData::new(1);
                    let mut interp = MatchData::new(1);
                    let a = match_pattern(&code, &subject, 0, 0, &mut native, Some(&mc));
                    let b = match_pattern(&code, &subject, 0, PCRE2_NO_JIT, &mut interp, Some(&mc));
                    let case = format!("{pattern} on {half} pairs with heap {heap}");
                    assert_eq!(a, b, "{case}");
                    assert_eq!(native.heapframes_size(), interp.heapframes_size(), "{case}");
                }
            }
        });
    }
}

const REFERENCES: &[&str] = &[
    r"(\w)\1",
    r"(\w+)\1",
    r"(\w+)-\1",
    r"\b(\w+)\s+\1\b",
    r"(['b]).*?\1",
    r"<(\w+)>.*?</\1>",
    r"\1(a)",
    r"\1b|(a)b",
    r"(?:\1c|a)(b)d",
    r"(?!\1)(\w)c",
    r"(?:\1b|(a))+c",
    r"(?:\2x|(a)|(b\1))+",
    r"(a)?\1b",
    r"(a|b)?(?:\1c|\w)+2",
    r"(\w)(\w)\2\1",
    r"(?:(\w)\1)+",
    r"(a*)\1b",
    r"(?=(\w+))\1:",
    r"(?=(\w))\w\1",
    r"(?!(\w)\1)\w+",
    r"(\w)(?!\1)\w",
    r"(.{9,})\1",
    r"(?|(a)|(b))\1",
    r"(?:(\w)\1)*+\w",
    r"(?>(\w)\1)+c",
    r"(?:(a+)|b\1)+?c",
    r"(?:(?:(a)|b)*?\1)+c",
    r"(?:(\w)|\1b)*+-",
    r"(?>(a|ab)(?:\1|))+?c",
    r"(\w)\1*",
    r"(\w)\1+b",
    r"(\w)\1?b",
    r"(\w)\1{2}",
    r"(\w)\1{3,}",
    r"(a|b)\1{1,2}\w",
    r"(\w)\1*?b",
    r"(\w)\1+?-",
    r"(\w)\1??\w\b",
    r"(\w)\1{1,2}?b",
    r"(\w)\1*+\w",
    r"(\w)\1{0,2}+\w",
    r"(\w+)\1+",
    r"(\w+?)\1{2,}?\b",
    r"(a*)\1*b",
    r"(a*)\1+?b",
    r"(a*)\1{2}b",
    r"(a*)\1{1,2}?b",
    r"(a)?\1*b",
    r"(a)?\1+b",
    r"(a)?\1*?b",
    r"(a)?\1{0,2}?b",
    r"(a)?\1?+b",
    r"\1*(a)",
    r"(?:(\w)\1*)+-",
    r"(?:(\w)\1+)+b",
    r"(?:(\w)\1*?)+-",
    r"(?:(a*)\1{0,2}?b)+c",
    r"(?:(a)?\1*b)+c",
    r"(?:\1*(a|b))+c",
    r"(?:\1{0,2}?(a|b))+?c",
    r"(?:(\w)\1*)*?-",
    r"(?:(\w)\1?)*+-",
    r"(?>(\w)\1*)+c",
    r"(?>(\w+)\1*)\w",
    r"(?=(\w)\1*)\w+:",
    r"(?!(\w)\1+)\w+",
    r"(?!(\w)\1*?c)\w+",
    r"(\w)(?!\1{2})\w",
    r"(\w)(?=\1*b)\w+",
    r"(.{9})\1+",
    r"(?|(a)|(b))\1+c",
    r"(\w)(\w)(?:\2|\1)*\1+",
    r"(?:(a)|b|\1+)+c",
    r"\1*+(a)b",
    r"((a)\2*)+aab",
    r"(?J)(?:(?<n>a)|(?<n>b))\k<n>",
    r"(?J)(?:(?<n>a)|(?<n>b)|-)\k<n>+c?",
    r"(?J)(?:(?<n>a)|(?<n>b)|-)\k<n>*?\b",
    r"(?J)(?:(?<n>a)|(?<n>b))+\k<n>{1,2}",
    r"(?J)(?:(?<n>a)x|(?<n>ab)|(?<n>\w))\k<n>",
    r"(?J)(?<n>a)?(?<n>\w)\k<n>",
    r"(?J)(?<n>a*)(?<n>\w)\k<n>+\w",
    r"(?J)(?<n>a)?(?<n>b)?\k<n>*c",
    r"(?J)(?:\k<n>*(?<n>a)|(?<n>b))+c",
    r"(?J)(?:\k<n>|(?<n>a)|(?<n>b)-?)+c",
    r"(?J)(?<n>\w)(?=(?<n>\w)\k<n>?)\w+",
    r"(?J)(?>(?<n>a)|(?<n>b)|(?<n>c))\k<n>*+\w",
    r"([^ -~])\1",
    r"([^ -~])\1+",
    r"([^ -~])\1+[^a]",
    r"([^ -~])\1{1,2}?b",
    r"([^ -~]+)\1*[^ ]",
    r"(?:([^ -~])\1*)+b",
    r"(?=([^a])\1+)[^b]+",
];

#[test]
fn characters_without_case_have_their_lengths_or_no_answer() {
    use crate::call::{same_char, LONG_BROKEN, LONG_NO};
    let same = |p: &[u8], q: &[u8]| {
        let text = [p, q].concat();
        let ends = text.as_ptr_range();
        // SAFETY: the pointers are to parts of one text and to its end.
        #[allow(unsafe_code)]
        unsafe {
            same_char(ends.start, ends.start.add(p.len()), ends.end)
        }
    };
    for (p, q) in [
        ("\u{23a}", "\u{2c65}"),
        ("\u{212a}", "k"),
        ("\u{10400}", "\u{10428}"),
    ] {
        let lengths = (p.len() | q.len() << 8) as i64;
        assert_eq!(same(p.as_bytes(), q.as_bytes()), lengths, "{p} {q}");
    }
    assert_eq!(same("\u{e9}".as_bytes(), b"e"), LONG_NO);
    for (p, q) in [
        (&b"\xc3\xa9"[..], &b"\xc3"[..]),
        (b"\xc3\xa9", b""),
        (b"\xff", b"a"),
    ] {
        assert_eq!(same(p, q), LONG_BROKEN, "{p:?} {q:?}");
    }
}

#[test]
fn references_match_as_in_the_interpreter() {
    check_references(0);
}

#[test]
fn caseless_references_match_as_in_the_interpreter() {
    check_references(PCRE2_CASELESS);
}

#[test]
fn references_in_utf_match_as_in_the_interpreter() {
    check_references(PCRE2_UTF);
}

#[test]
fn caseless_references_in_utf_match_as_in_the_interpreter() {
    check_references(PCRE2_CASELESS | PCRE2_UTF);
}

/// Each text that such a repeat gives back takes the same time, also far from
/// the start of the run.
#[test]
fn a_long_run_of_caseless_references_goes_back_in_place() {
    let code = code(br"(?i)x(a)\1*[bc]", PCRE2_UTF, 2);
    let subject = [&b"x"[..], &b"a".repeat(1_000_000)].concat();
    let (rc, ..) = run(&code, &subject, 0, 0, &MatchContext::new());
    assert_eq!(rc, -1);
}

fn check_references(options: u32) {
    let long = [
        &b"abcdefghi".repeat(4)[..],
        b"xabcdefghij",
        &b"y".repeat(33),
    ]
    .concat();
    let subjects: [&[u8]; 16] = [
        b"",
        b"a",
        b"aa",
        // Cases of other lengths and sets of more than two cases.
        "aA\u{23a}\u{2c65}\u{2c65}\u{23a}b".as_bytes(),
        "kK\u{212a}k-s\u{17f}Sb \u{3c3}\u{3c2}\u{3a3}".as_bytes(),
        "\u{e9}\u{c9}\u{e9} \u{10428}\u{10400}\u{e9}a".as_bytes(),
        b"abbcbd bbc",
        b"aabbA abBA",
        b"ab-b abc-abC",
        b"the the then",
        b"'b' <ab>x</a></ab>",
        b"xbab aac bbac2",
        b"aaab ab:",
        b"abcdefghabcdefgh abcdefgh1abcdefgh2",
        "\u{e9}\u{e9} \u{20ac}-\u{20ac}\u{1f600}\u{1f600}".as_bytes(),
        &long,
    ];
    for pattern in REFERENCES {
        let code = code(pattern.as_bytes(), options, 2);
        ran(pattern, || {
            for subject in subjects {
                let inside = |at: usize| subject.get(at).is_some_and(|b| b & 0xc0 == 0x80);
                let starts = 0..=subject.len();
                for offset in starts.filter(|&at| options & PCRE2_UTF == 0 || !inside(at)) {
                    same(&code, subject, offset, 0, &MatchContext::new(), pattern);
                }
                for limit in 0..25 {
                    let mut limits = [(); 3].map(|()| MatchContext::new());
                    limits[0].set_match_limit(limit);
                    limits[1].set_depth_limit(limit);
                    limits[2].set_heap_limit(limit);
                    for mc in &limits {
                        same(&code, subject, 0, 0, mc, pattern);
                    }
                }
            }
        });
    }
}

#[test]
fn a_repeat_gives_back_bytes_outside_utf() {
    // Outside UTF these bytes are characters of their own.
    let mc = MatchContext::new();
    for (pattern, subject) in [
        (&b"(?i)(\x80)\\1*\x80x"[..], &b"\x80\x80\x80\x80x"[..]),
        (b"(?i)(a\x80)\\1*a\x80x", b"a\x80A\x80a\x80x"),
        (b"\\R*\\x85x", b"\n\x85\x85x"),
        (b"(?:\\R*\\x85x)+", b"\n\x85\x85x\x85\x85x"),
    ] {
        let code = code(pattern, 0, 2);
        let what = String::from_utf8_lossy(pattern);
        ran(&what, || same(&code, subject, 0, 0, &mc, &what));
        assert_eq!(run(&code, subject, 0, 0, &mc).0.signum(), 1, "{what}");
    }
}

#[test]
fn a_character_with_other_tables_follows_the_table_of_its_place() {
    // One character looks at the lower case and a repeat at the other case.
    let mut tables = maketables();
    tables[FCC + usize::from(b'1')] = b'_';
    tables[FCC + usize::from(b'_')] = b'1';
    let tables = Arc::new(tables);
    let mc = MatchContext::new();
    for pattern in ["1", "1+y", "1*y", "1{2}", "(?:1|c)y", "1+x|cy"] {
        let mut cc = CompileContext::new();
        cc.set_character_tables(Some(Tables::Shared(tables.clone())));
        let code = try_code_in(cc, pattern.as_bytes(), PCRE2_CASELESS, 2);
        let code = code.unwrap();
        for subject in ["_", "1", "x_", "__y", "_y", "1_y", "_1x", "cy_", "1__1"] {
            same(&code, subject.as_bytes(), 0, 0, &mc, pattern);
        }
    }
}

#[test]
fn a_class_of_one_bit_matches_as_in_the_interpreter() {
    // The class has each unit with a bit, or each unit without it.
    let mc = MatchContext::new();
    let units: Vec<u8> = (0..=255).collect();
    for bit in 0..8 {
        for want in [0, 1] {
            let with = units.iter().filter(|&c| c >> bit & 1 == want);
            let class: String = with.map(|c| format!("\\x{c:02x}")).collect();
            let pattern = format!("[{class}]-");
            let code = code(pattern.as_bytes(), 0, 2);
            for &unit in &units {
                same(&code, &[unit, b'-'], 0, 0, &mc, &pattern);
            }
        }
    }
}

#[test]
fn a_lazy_repeat_in_a_group_goes_on_from_its_last_place() {
    let bails = || crate::call::probe::BAILS.with(|n| n.get());
    let mc = MatchContext::new();
    for pattern in [
        "(?:a.*?b)+c",
        "(?:x.{0,2}?b)+",
        "(?:x[é-ü]{0,2}?ü)+",
        "(?:x[é-ü]{1,3}?ü|y)+c",
        r"(?:x\R{0,2}?\n)+b",
    ] {
        let code = code(pattern.as_bytes(), PCRE2_UTF, 2);
        for subject in [
            "azzzbazzbc",
            "xzzb",
            "xzzzb",
            "xzzzzb",
            "xééü",
            "xéééü",
            "xééüxéüc",
            "xééééüc",
            "x\n\n\nb",
            "x\n\n\n\nb",
        ] {
            let before = bails();
            same(&code, subject.as_bytes(), 0, 0, &mc, pattern);
            assert_eq!(bails(), before, "{pattern} on {subject}");
        }
    }
}

#[test]
fn a_condition_leaves_nothing_on_the_stack() {
    let mc = MatchContext::new();
    for pattern in [
        "(?:(?(?=(?:a|ab)*c)a|b))+d",
        "(?:(?(?=(?:a|ab)*c)[ab]|x)(?:b|bc)?)+d",
        "((?(?=(?:a|ab)+c)[abc]|(x|d)))+y",
        "(?:(?(?=(?:a|b)+?c)[abc]|d)|ab)+c",
    ] {
        let code = code(pattern.as_bytes(), 0, 2);
        for subject in [
            "aabcd", "ababcd", "abcabcdd", "ababcxd", "aabcxdy", "abcabc",
        ] {
            same(&code, subject.as_bytes(), 0, 0, &mc, pattern);
        }
    }
}

#[test]
fn frames_of_the_deepest_loop_grow_the_buffer_as_in_the_interpreter() {
    // The other loop has more words to a frame, and the last pattern has
    // frames before its loop.
    let digits = r"(?:(\d)(\d)(\d)(\d)(\d)(\d))*";
    let five = |one: &str| one.repeat(5);
    for (pattern, unit) in [
        (format!("{digits}(?:a|(b)|d)+c"), "a"),
        (format!("(?:a|(b)|d)+c{digits}"), "a"),
        (
            format!("{}(?:{})+?c", "(?:x|e|)".repeat(8), five("(?:a|b)")),
            "ab",
        ),
    ] {
        let code = code(pattern.as_bytes(), 0, 2);
        for count in (1..60).chain((60..400).step_by(20)) {
            let subject = unit.repeat(count) + "c";
            let mc = MatchContext::new();
            same(&code, subject.as_bytes(), 0, PCRE2_ANCHORED, &mc, &pattern);
        }
    }
}
