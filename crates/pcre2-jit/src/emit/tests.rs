//! The native code against the interpreter on the same pattern.

use pcre2_oxide::raw::{
    compile, match_pattern, Code, CompileContext, MatchContext, MatchData, PCRE2_ANCHORED,
    PCRE2_CASELESS, PCRE2_DOLLAR_ENDONLY, PCRE2_ENDANCHORED, PCRE2_ERROR_BADOPTION,
    PCRE2_ERROR_INTERNAL, PCRE2_NOTBOL, PCRE2_NOTEMPTY, PCRE2_NOTEMPTY_ATSTART, PCRE2_NOTEOL,
    PCRE2_NO_AUTO_POSSESS, PCRE2_NO_JIT, PCRE2_NO_START_OPTIMIZE,
};

use crate::JitExt;

/// Newline conventions, from `PCRE2_NEWLINE_CR` to `PCRE2_NEWLINE_NUL`.
const NEWLINES: std::ops::RangeInclusive<u32> = 1..=6;

fn code(pattern: &[u8], options: u32, newline: u32) -> Code {
    let mut cc = CompileContext::new();
    assert_eq!(cc.set_newline(newline), 0);
    let code = compile(pattern, options, Some(&cc)).unwrap();
    assert_eq!(code.jit(), Ok(()), "{}", String::from_utf8_lossy(pattern));
    assert!(code.is_jit());
    code
}

/// The return code and the ovector of a match, with the text that the
/// match looked at, as `allusedtext` of pcre2test shows it.
fn run(code: &Code, subject: &[u8], offset: usize, options: u32, mc: &MatchContext) -> String {
    let mut data = MatchData::from_pattern(code);
    let rc = match_pattern(code, subject, offset, options, &mut data, Some(mc));
    let ov = data.ovector();
    let used = (data.leftchar(), data.rightchar());
    // A bad option would make every comparison pass.
    assert!(
        rc != PCRE2_ERROR_BADOPTION && rc != PCRE2_ERROR_INTERNAL,
        "{rc}"
    );
    if rc > 0 {
        format!("{rc} {:?} used {used:?}", &ov[..2 * rc as usize])
    } else {
        format!("{rc}")
    }
}

/// Fails when the native code and the interpreter disagree on a subject.
fn same(code: &Code, subject: &[u8], offset: usize, options: u32, mc: &MatchContext, what: &str) {
    let native = run(code, subject, offset, options, mc);
    let interp = run(code, subject, offset, options | PCRE2_NO_JIT, mc);
    assert_eq!(
        native,
        interp,
        "{what} on {:?} at {offset} with {options:#x}",
        String::from_utf8_lossy(subject)
    );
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
];

#[test]
fn characters_repeats_and_anchors_match_as_in_the_interpreter() {
    let mc = MatchContext::new();
    for newline in NEWLINES {
        for &pattern in PATTERNS {
            for options in [
                0,
                PCRE2_DOLLAR_ENDONLY,
                PCRE2_CASELESS,
                PCRE2_ENDANCHORED,
                PCRE2_NO_START_OPTIMIZE,
                PCRE2_NO_AUTO_POSSESS,
            ] {
                let code = code(pattern.as_bytes(), options, newline);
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
fn the_limits_stop_the_native_code_where_they_stop_the_interpreter() {
    // The core counts a try that fails at its first characters without
    // the native code, so the subjects let the tries reach later
    // branches.
    for subject in [&b"xxxxxxxxab"[..], b"aaaaaaaaab", b"abababac"] {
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
        ] {
            let options = PCRE2_NO_START_OPTIMIZE | PCRE2_NO_AUTO_POSSESS;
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
    const ATOMS: &[&str] = &[
        "a", "b", "(?i)a", "[ab]", "[^a]", ".", r"\d", r"\w", r"\s", r"\W", r"\b", r"\B", "^", "$",
        r"\A", r"\z", r"\Z", r"\G", "\n", "\r",
    ];
    const QUANTIFIERS: &[&str] = &[
        "*", "+", "?", "*?", "+?", "??", "*+", "++", "{2}", "{1,3}", "{2,}?", "{0,2}+",
    ];
    const UNITS: &[u8] = b"abAB1 _\n\r\x85-";
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let mc = MatchContext::new();
    for _ in 0..1000 {
        let mut pattern = String::new();
        for k in 0..1 + rng.next() % 6 {
            if k > 0 && rng.next().is_multiple_of(4) {
                pattern.push('|');
            }
            let atom = rng.pick(ATOMS);
            pattern.push_str(atom);
            // A quantifier after an assertion is an error.
            let assertion = ["^", "$", r"\b", r"\B", r"\A", r"\z", r"\Z", r"\G"].contains(atom);
            if !assertion && rng.next().is_multiple_of(2) {
                pattern.push_str(rng.pick(QUANTIFIERS));
            }
        }
        let newline = 1 + (rng.next() % 6) as u32;
        let options = *rng.pick(&[
            0,
            PCRE2_DOLLAR_ENDONLY,
            PCRE2_CASELESS,
            PCRE2_NO_AUTO_POSSESS,
        ]);
        let code = code(pattern.as_bytes(), options, newline);
        for _ in 0..20 {
            let subject: Vec<u8> = (0..rng.next() % 10).map(|_| *rng.pick(UNITS)).collect();
            let offset = (rng.next() % (subject.len() as u64 + 1)) as usize;
            let moptions = *rng.pick(&[0, PCRE2_NOTBOL, PCRE2_NOTEOL, PCRE2_NOTEMPTY]);
            let what = format!("{pattern:?} nl {newline} opt {options:#x}");
            same(&code, &subject, offset, moptions, &mc, &what);
        }
    }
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
fn patterns_of_the_original_tests_compile_and_match_as_in_the_interpreter() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let text = std::fs::read_to_string(root.join("tests/original_code.txt")).expect("the corpus");
    let mc = MatchContext::new();
    let mut jitted = 0;
    for line in text.lines() {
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
    // A change that leaves most patterns without native code shows here.
    assert!(jitted > 100, "only {jitted} patterns have native code");
}
