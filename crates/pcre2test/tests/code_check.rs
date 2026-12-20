//! The check of deserialized code against code that a compiler wrote.
//!
//! The check must pass every pattern of the original and of the port. The
//! code of the original comes from the files of `tests/` that have it, the
//! code of the port from the patterns of these files and of the test files
//! of the original, compiled in the three widths. Damaged patterns that
//! pass the check must run through every reader of code without a panic.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use pcre2_oxide::raw::code_check::check;
use pcre2_oxide::raw::internal::{Header, DEFAULT_TABLES};
use pcre2_oxide::raw::*;
use pcre2test::damage::{run, Settings};

use crate::matching::{bytes, code_of};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn corpus(file: &str) -> String {
    std::fs::read_to_string(root().join(file)).expect("a file of the original")
}

/// Fails with the count of the cases and the first of them.
fn assert_none(what: &str, cases: &[String]) {
    assert!(
        cases.is_empty(),
        "{} {what}, the first ones:\n{}",
        cases.len(),
        cases[..cases.len().min(5)].join("\n")
    );
}

/// The compiled pattern of a line of `tests/original_code.txt`, which has
/// a part of the header. The rest gets the values of a plain pattern.
fn code_of_code_line(result: &str) -> Option<Code> {
    let fields: Vec<&str> = result.split(' ').collect();
    if fields[0] != "C" {
        return None;
    }
    let flag = |i: usize| u32::from_str_radix(fields[i], 16).expect("a hex field");
    let count = |i: usize| fields[i].parse::<u16>().expect("a number");
    let names_and_lists = bytes(fields[8]);
    let names = usize::from(count(6)) * usize::from(count(7));
    let header = Header {
        overall_options: flag(2),
        flags: flag(1),
        limit_heap: u32::MAX,
        limit_match: u32::MAX,
        limit_depth: u32::MAX,
        bsr_convention: PCRE2_BSR_UNICODE as u16,
        newline_convention: PCRE2_NEWLINE_LF as u16,
        max_lookbehind: count(5),
        top_bracket: count(3),
        top_backref: count(4),
        name_entry_size: count(6),
        name_count: count(7),
        ..Header::default()
    };
    Some(Code::from_parts(
        header,
        Tables::Static(&DEFAULT_TABLES),
        &names_and_lists[..names],
        &names_and_lists[names..],
        &bytes(fields[9]),
    ))
}

#[test]
#[cfg_attr(target_endian = "big", ignore = "the record has little-endian code")]
fn code_of_the_original_passes() {
    let mut count = 0;
    let mut refused = Vec::new();
    for file in ["tests/original_code.txt", "tests/original_possess.txt"] {
        for line in corpus(file).lines() {
            let mut fields = line.splitn(3, ' ');
            let (_, pattern) = (fields.next(), fields.next().expect("a pattern"));
            let Some(re) = code_of_code_line(fields.next().expect("a result")) else {
                continue;
            };
            count += 1;
            if let Err(error) = check(re.real_code()) {
                refused.push(format!("{file} {pattern}: {error:?}"));
            }
        }
    }
    // The match corpus has the whole header of each pattern.
    for line in corpus("tests/original_match.txt").lines() {
        if line.starts_with("C ") {
            count += 1;
            if let Err(error) = check(code_of(line).real_code()) {
                refused.push(format!("{}: {error:?}", &line[..line.len().min(200)]));
            }
        }
    }
    println!("{count} patterns of the original are checked");
    assert!(count > 10_000);
    assert_none("patterns of the original are refused", &refused);
}

/// The option of a modifier of the test program that changes the code.
fn option_of(name: &str) -> u32 {
    match name {
        "allow_empty_class" => PCRE2_ALLOW_EMPTY_CLASS,
        "alt_bsux" => PCRE2_ALT_BSUX,
        "auto_callout" => PCRE2_AUTO_CALLOUT,
        "caseless" => PCRE2_CASELESS,
        "dollar_endonly" => PCRE2_DOLLAR_ENDONLY,
        "dotall" => PCRE2_DOTALL,
        "dupnames" => PCRE2_DUPNAMES,
        "extended" => PCRE2_EXTENDED,
        "firstline" => PCRE2_FIRSTLINE,
        "match_unset_backref" => PCRE2_MATCH_UNSET_BACKREF,
        "multiline" => PCRE2_MULTILINE,
        "no_auto_capture" => PCRE2_NO_AUTO_CAPTURE,
        "no_auto_possess" => PCRE2_NO_AUTO_POSSESS,
        "no_dotstar_anchor" => PCRE2_NO_DOTSTAR_ANCHOR,
        "no_start_optimize" => PCRE2_NO_START_OPTIMIZE,
        "no_utf_check" => PCRE2_NO_UTF_CHECK,
        "ucp" => PCRE2_UCP,
        "ungreedy" => PCRE2_UNGREEDY,
        "utf" => PCRE2_UTF,
        "alt_circumflex" => PCRE2_ALT_CIRCUMFLEX,
        "alt_verbnames" => PCRE2_ALT_VERBNAMES,
        "extended_more" => PCRE2_EXTENDED_MORE,
        "literal" => PCRE2_LITERAL,
        "match_invalid_utf" => PCRE2_MATCH_INVALID_UTF,
        "alt_extended_class" => PCRE2_ALT_EXTENDED_CLASS,
        "endanchored" => PCRE2_ENDANCHORED,
        "anchored" => PCRE2_ANCHORED,
        _ => 0,
    }
}

/// The options of the modifiers after a pattern. A modifier that is no
/// option is skipped, so the options are not always the ones of the test.
fn options_of(modifiers: &[u8]) -> u32 {
    let mut options = 0;
    for field in String::from_utf8_lossy(modifiers).split(',') {
        let field = field.trim();
        let named = option_of(field);
        if named != 0 {
            options |= named;
        } else if field.bytes().all(|letter| letter.is_ascii_alphabetic()) {
            for letter in field.bytes() {
                options |= match letter {
                    b'i' => PCRE2_CASELESS,
                    b'm' => PCRE2_MULTILINE,
                    b'n' => PCRE2_NO_AUTO_CAPTURE,
                    b's' => PCRE2_DOTALL,
                    b'x' => PCRE2_EXTENDED,
                    _ => 0,
                };
            }
        }
    }
    options
}

/// The patterns of a test file with the options of their modifiers. A
/// pattern runs from its delimiter to the next one that no backslash
/// precedes, over several lines if need be.
fn patterns_of(data: &[u8], patterns: &mut HashSet<(u32, Vec<u8>)>) {
    let lines: Vec<&[u8]> = data.split(|&byte| byte == b'\n').collect();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        index += 1;
        let Some(&first) = line.first() else {
            continue;
        };
        if first.is_ascii_alphanumeric() || first.is_ascii_whitespace() || b"#\\".contains(&first) {
            continue;
        }
        let mut text = line[1..].to_vec();
        let end = loop {
            let closing = (0..text.len()).find(|&at| {
                text[at] == first
                    && text[..at]
                        .iter()
                        .rev()
                        .take_while(|&&byte| byte == b'\\')
                        .count()
                        % 2
                        == 0
            });
            if closing.is_some() || index >= lines.len() {
                break closing;
            }
            text.push(b'\n');
            text.extend_from_slice(lines[index]);
            index += 1;
        };
        if let Some(end) = end {
            patterns.insert((options_of(&text[end + 1..]), text[..end].to_vec()));
        }
    }
}

/// The patterns of the files of `tests/` and of the test files of the
/// original.
fn all_patterns() -> Vec<(u32, Vec<u8>)> {
    let mut patterns = HashSet::new();
    for file in ["tests/original_code.txt", "tests/original_possess.txt"] {
        for line in corpus(file).lines() {
            let mut fields = line.split(' ');
            let options = u32::from_str_radix(fields.next().expect("options"), 16).expect("hex");
            patterns.insert((options, bytes(fields.next().expect("a pattern"))));
        }
    }
    for line in corpus("tests/original_match.txt").lines() {
        if let Some(rest) = line.strip_prefix("P ") {
            let (options, pattern) = rest.split_once(' ').unwrap_or((rest, "-"));
            let options = u32::from_str_radix(options, 16).expect("hex options");
            patterns.insert((options, bytes(pattern)));
        }
    }
    let testdata = root().join("upstream/testdata");
    for entry in std::fs::read_dir(testdata).expect("the test files of the original") {
        let path = entry.expect("a file").path();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        if name.starts_with("testinput") {
            patterns_of(&std::fs::read(&path).expect("a test file"), &mut patterns);
        }
    }
    let mut patterns: Vec<_> = patterns.into_iter().collect();
    patterns.sort();
    patterns
}

/// A pattern of bytes in a width. In UTF mode valid UTF-8 becomes the UTF
/// form of the width. Otherwise each byte is a code unit.
fn widen<U: CodeUnit>(pattern: &[u8], utf: bool) -> Vec<U> {
    let unit = |value: u32| U::from_u32(value);
    match std::str::from_utf8(pattern) {
        Ok(text) if utf && U::WIDTH == 16 => text.encode_utf16().map(u32::from).map(unit).collect(),
        Ok(text) if utf && U::WIDTH == 32 => text.chars().map(u32::from).map(unit).collect(),
        _ => pattern.iter().map(|&byte| unit(byte.into())).collect(),
    }
}

/// Compiles the patterns in a width, each with its options and with more
/// options that give other code. Every pattern that compiles must pass the
/// check and come back from serialized data as it was.
fn check_port<U: CodeUnit>(patterns: &[(u32, Vec<u8>)]) -> (usize, Vec<String>) {
    const PLAIN: u32 = PCRE2_NO_AUTO_POSSESS | PCRE2_NO_DOTSTAR_ANCHOR | PCRE2_NO_START_OPTIMIZE;
    const UNICODE: u32 = PCRE2_UTF | PCRE2_UCP | PCRE2_CASELESS | PCRE2_NO_UTF_CHECK;
    const NAMES: u32 =
        PCRE2_UCP | PCRE2_DUPNAMES | PCRE2_ALT_EXTENDED_CLASS | PCRE2_MATCH_UNSET_BACKREF;
    // A context with other conventions and with extra options. UTF-16 has
    // no surrogates of their own.
    let mut context = CompileContext::new();
    let surrogates = if U::WIDTH == 16 {
        0
    } else {
        PCRE2_EXTRA_ALLOW_SURROGATE_ESCAPES
    };
    context.set_newline(PCRE2_NEWLINE_ANYCRLF);
    context.set_bsr(PCRE2_BSR_ANYCRLF);
    context.set_compile_extra_options(
        surrogates
            | PCRE2_EXTRA_MATCH_WORD
            | PCRE2_EXTRA_ALLOW_LOOKAROUND_BSK
            | PCRE2_EXTRA_CASELESS_RESTRICT
            | PCRE2_EXTRA_BAD_ESCAPE_IS_LITERAL,
    );
    let mut count = 0;
    let mut refused = Vec::new();
    for (options, pattern) in patterns {
        let variants = [
            (*options, None),
            (options | PLAIN, None),
            (options | UNICODE | PCRE2_AUTO_CALLOUT, None),
            (options | NAMES, Some(&context)),
        ];
        for (options, context) in variants {
            let text = widen::<U>(pattern, options & PCRE2_UTF != 0);
            let Ok(code) = compile(&text, options, context) else {
                continue;
            };
            count += 1;
            let case = || format!("{options:08x} {:?}", String::from_utf8_lossy(pattern));
            if let Err(error) = check(code.real_code()) {
                refused.push(format!("{}: {error:?}", case()));
                continue;
            }
            let data = serialize_encode(&[&code]).expect("data");
            match serialize_decode::<U>(&data, 1) {
                Ok(codes) if codes[0].real_code().code == code.real_code().code => {}
                Ok(_) => refused.push(format!("{}: other code comes back", case())),
                Err(error) => refused.push(format!("{}: decoding gives {error}", case())),
            }
        }
    }
    (count, refused)
}

#[test]
fn code_of_the_port_passes_in_every_width() {
    let patterns = all_patterns();
    let (count8, mut refused) = check_port::<u8>(&patterns);
    let (count16, refused16) = check_port::<u16>(&patterns);
    let (count32, refused32) = check_port::<u32>(&patterns);
    println!(
        "{} patterns, compiled {count8}, {count16} and {count32} times in 8, 16 and 32 bits",
        patterns.len()
    );
    assert!(count8.min(count16).min(count32) > 20_000);
    refused.extend(refused16.into_iter().map(|case| format!("16 bits: {case}")));
    refused.extend(refused32.into_iter().map(|case| format!("32 bits: {case}")));
    assert_none("patterns of the port are refused", &refused);
}

#[test]
#[cfg_attr(
    target_family = "wasm",
    ignore = "runs each case in a thread of its own"
)]
fn damaged_patterns_that_pass_the_check_run_without_a_panic() {
    let corpus = corpus("tests/original_match.txt");
    let mut failures = Vec::new();
    for (width, step) in [(8, 3), (16, 6), (32, 6)] {
        let settings = Settings {
            corpus: String::new(),
            width,
            mutations: 12,
            step,
            first: 0,
            first_round: 0,
            time_limit: Duration::from_secs(120),
        };
        let report = run(&settings, &corpus);
        let text = report.text();
        println!("{width} bits: {}", text.lines().next().unwrap_or_default());
        // Both kinds occur. A changed character leaves a pattern, a changed
        // opcode mostly does not.
        assert!(report.refused > 0 && report.refused < report.cases);
        if report.panics + report.hangs.len() > 0 {
            failures.push(format!("{width} bits: {text}"));
        }
    }
    assert_none(
        "runs of damaged patterns end in a panic or a hang",
        &failures,
    );
}
