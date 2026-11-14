//! The requests of `compile_in()` to the memory functions of the caller,
//! compared with the ones of the original in `tests/original_memory.txt`
//! and with its source, pcre2_compile.c.

use super::errors::*;
use super::parse::parse_regex;
use super::parse_memory::{NameList, ParseMemory, Parsed, NAMED_GROUP_LIST_SIZE};
use super::test_support::{block, LF};
use super::{cgroup, compile_in, Code, CompileError};
use crate::code_unit::CodeUnit;
use crate::consts::*;
use crate::context::CompileContext;
use crate::memory::tests::Recorder;
use crate::memory::Heap;

/// A pattern of 8-bit text in a width.
fn units<U: CodeUnit>(pattern: &str) -> Vec<U> {
    pattern.bytes().map(|c| U::from_u32(c.into())).collect()
}

/// Compiles with the memory functions of a test that let `budget` requests
/// through. Gives the requests of the call and its result as the corpus
/// has them. A compiled pattern is given back after that.
fn traced<U: CodeUnit>(
    pattern: &[U],
    options: u32,
    context: Option<&CompileContext>,
    budget: Option<usize>,
) -> (String, String) {
    let memory = Recorder {
        budget,
        ..Recorder::default()
    };
    let compiled: Result<Code<U, Recorder>, CompileError> =
        compile_in(pattern, options, context, &memory);
    let events = memory.take();
    let result = match &compiled {
        Ok(_) => String::from("ok"),
        Err(error) => format!("E{}@{}", error.code, error.offset),
    };
    (events, result)
}

fn names(count: usize) -> String {
    (0..count).map(|i| format!("(?<n{i}>a)")).collect()
}

/// The pattern and the options of a case of the corpus, as
/// `maint/original_memory.py` makes them. A case with a class, with a
/// list of groups after a call or with a scan of a substring has blocks of
/// the code generator in the original, which the port keeps in memory of
/// Rust so far. Such a case and a case of the C interface give nothing.
fn case_pattern(name: &str) -> Option<(String, u32)> {
    let groups = |count: usize, tail: &str| "(a)".repeat(count) + tail;
    let nested = |count: usize| "(".repeat(count) + "a" + &")".repeat(count);
    let name = name.split(", memory for").next()?;
    let (pattern, options) = match name {
        "(a)(b)c|d+" => (name.to_string(), 0),
        "20 names" => (names(20), 0),
        "21 names" => (names(21), 0),
        "41 names" => (names(41), 0),
        "81 names" => (names(81), 0),
        "1023 literals" => ("a".repeat(1023), 0),
        "1024 literals" => ("a".repeat(1024), 0),
        "1100 literals" => ("a".repeat(1100), 0),
        "255 literals with auto callouts" => ("a".repeat(255), PCRE2_AUTO_CALLOUT),
        "(*UTF) and 1023 literals" => ("(*UTF)".to_string() + &"a".repeat(1023), 0),
        "lookbehind after 127 groups" => (groups(127, "(?<=b)"), 0),
        "lookbehind after 128 groups" => (groups(128, "(?<=b)"), 0),
        "lookbehind after 200 groups" => (groups(200, "(?<=b)"), 0),
        "40 nested groups" => (nested(40), 0),
        "250 nested groups" => (nested(250), 0),
        "error, unmatched" => ("(a".to_string(), 0),
        "error after 21 names" => (names(21) + "(", 0),
        "error after a utf class" => ("[a-c\\x{100}-\\x{200}x](".to_string(), PCRE2_UTF),
        "error after 2 utf classes" => (
            "[\\x{100}-\\x{200}x][\\x{300}y]{2,1}".to_string(),
            PCRE2_UTF,
        ),
        "error after 1100 literals" => ("a".repeat(1100) + "(", 0),
        "error after a call with arguments" => ("(a)(b)(?1(2,1))(?<=a+)".to_string(), 0),
        "error in a lookbehind after 128 groups" => (groups(128, "(?<=b+)"), 0),
        _ => return None,
    };
    Some((pattern, options))
}

/// The count of requests that a case lets through, from its name.
fn case_budget(name: &str) -> Option<usize> {
    let (_, budget) = name.split_once(", memory for ")?;
    budget.split(' ').next()?.parse().ok()
}

/// Runs the cases of one width and gives their count.
fn corpus_cases<U: CodeUnit>(corpus: &str) -> usize {
    let mut count = 0;
    for line in corpus.lines().filter(|line| !line.starts_with('#')) {
        let fields: Vec<&str> = line.split('\t').collect();
        let [width, "compile", name, events, result] = fields[..] else {
            continue;
        };
        if width.parse() != Ok(U::WIDTH) {
            continue;
        }
        let Some((pattern, options)) = case_pattern(name) else {
            continue;
        };
        let found = traced::<U>(&units(&pattern), options, None, case_budget(name));
        let events = if events == "-" { "" } else { events };
        let expected = (events.to_string(), result.to_string());
        assert_eq!(found, expected, "{} bits, {name}", U::WIDTH);
        count += 1;
    }
    count
}

#[test]
fn first_pass_asks_for_the_memory_of_the_original() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/original_memory.txt"
    );
    let corpus = std::fs::read_to_string(path).expect("the corpus of memory requests");
    // 21 cases, and ten more with requests that fail.
    assert_eq!(corpus_cases::<u8>(&corpus), 31);
    assert_eq!(corpus_cases::<u16>(&corpus), 31);
    assert_eq!(corpus_cases::<u32>(&corpus), 31);
}

/// The requests of a successful call in 8 bits.
fn requests(pattern: &str, options: u32, context: Option<&CompileContext>) -> String {
    let (events, result) = traced::<u8>(pattern.as_bytes(), options, context, None);
    assert_eq!(result, "ok", "{pattern}");
    events
}

// pcre2_compile.c, max_parsed_pattern() and the lines after its call. The
// requests are the ones of the original, read from its libraries. The last
// request of each call is the block of the pattern.
#[test]
fn room_of_the_parsed_pattern_counts_callouts_and_the_ends_of_a_line() {
    let literals = |count: usize| "a".repeat(count);
    // Five elements for a character and five more.
    let callouts = PCRE2_AUTO_CALLOUT;
    assert_eq!(requests(&literals(203), callouts, None), "+1789");
    assert_eq!(
        requests(&literals(204), callouts, None),
        "+4100 +1797 -4100"
    );

    // Four elements more for the matching of whole lines and words.
    for extra in [PCRE2_EXTRA_MATCH_LINE, PCRE2_EXTRA_MATCH_WORD] {
        let mut context = CompileContext::new();
        context.set_compile_extra_options(extra);
        let context = Some(&context);
        assert_eq!(requests(&literals(1019), 0, context), "+2205");
        assert_eq!(requests(&literals(1020), 0, context), "+4100 +2207 -4100");
    }

    // The items at the start of a pattern take no room.
    let start = "(*UCP)(*LIMIT_MATCH=10)";
    assert_eq!(
        requests(&(start.to_string() + &literals(1023)), 0, None),
        "+2205"
    );
    assert_eq!(
        requests(&(start.to_string() + &literals(1024)), 0, None),
        "+4100 +2207 -4100"
    );
}

#[test]
fn room_of_the_parsed_pattern_counts_large_characters_twice_in_32_bits() {
    let large = |count: usize| -> (String, String) {
        let mut pattern = vec![0x8000_0000; count];
        pattern.push(u32::from(b'|'));
        traced::<u32>(&pattern, 0, None, None)
    };
    let ok = |events: &str| (events.to_string(), "ok".to_string());
    // 511 characters of two elements, one more element and the end.
    assert_eq!(large(511), ok("+4268"));
    assert_eq!(large(512), ok("+4104 +4276 -4104"));
}

// pcre2_compile.c, EXIT and HAD_ERROR. The requests are the ones of the
// original, read from its library.
#[test]
fn blocks_of_the_first_pass_go_back_in_the_order_of_the_original() {
    // A parsed pattern, a list of names and the lengths of the groups
    // that all need a block.
    let pattern = names(21) + &"(a)".repeat(110) + "(?<=b)" + &"c".repeat(600);
    assert_eq!(
        requests(&pattern, 0, None),
        "+4464 +640 +1056 +2806 -4464 -640 -1056"
    );

    // Each request that fails gives the error of the original, and the
    // blocks so far go back. Without the block for the lengths of the
    // groups the original gives its null pointer to the free function.
    let failed = |budget, events: &str, result: &str| {
        let found = traced::<u8>(pattern.as_bytes(), 0, None, Some(budget));
        assert_eq!(found, (events.to_string(), result.to_string()));
    };
    failed(0, "+4464!", "E121@0");
    failed(1, "+4464 +640! -4464", "E121@177");
    failed(2, "+4464 +640 +1056! -4464 -640 -null", "E121@0");
    failed(3, "+4464 +640 +1056 +2806! -4464 -640 -1056", "E121@0");

    // An error of the code generator comes with the blocks as well.
    let pattern = "a".repeat(1100) + "(?1)";
    let found = traced::<u8>(pattern.as_bytes(), 0, None, None);
    assert_eq!(found, ("+4420 -4420".to_string(), "E115@1103".to_string()));
}

// The original has its nest stack in the workspace on its stack,
// pcre2_compile.c, "top_nest". The requests are the ones of the original,
// read from its libraries.
#[test]
fn nest_stack_of_the_first_pass_takes_no_memory_of_the_caller() {
    fn check<U: CodeUnit>(most: usize, events: &str) {
        let mut context = CompileContext::new();
        context.set_parens_nest_limit(1000);
        let nested = |count: usize| {
            let pattern = "(?:".repeat(count) + "a" + &")".repeat(count);
            traced::<U>(&units(&pattern), 0, Some(&context), None)
        };
        // As many groups as the workspace of the original has room for.
        assert_eq!(nested(most), (events.to_string(), "ok".to_string()));
        // One group more.
        let parsed = 4 * (4 * most + 6);
        let failed = (
            format!("+{parsed} -{parsed}"),
            format!("E184@{}", 3 * most + 2),
        );
        assert_eq!(nested(most + 1), failed);
    }
    check::<u8>(375, "+6008 +2411 -6008");
    check::<u16>(375, "+6008 +3166 -6008");
    check::<u32>(750, "+12008 +12180 -12008");
}

/// Runs the first pass with room for `room` elements of which the pattern
/// was reckoned to need `size`.
fn parsed_in(
    pattern: &[u8],
    options: u32,
    room: usize,
    size: usize,
) -> Result<Vec<u32>, (i32, usize)> {
    let mut parsed = vec![0; room];
    let mut first = [cgroup::NamedGroup::default(); NAMED_GROUP_LIST_SIZE];
    let mut more = None;
    let mut cb = block(pattern, LF);
    let memory = ParseMemory {
        parsed: Parsed::new(&mut parsed, size),
        names: NameList::new(&mut first, &mut more, &Heap),
    };
    match parse_regex(0, options, 0, &mut cb, memory) {
        Ok(()) => Ok(cb.parsed_pattern.to_vec()),
        Err(code) => Err((code, cb.erroroffset)),
    }
}

// The original has this error for a parsed pattern that reaches the end
// of its room, which its reckoning of the room keeps from happening.
#[test]
fn parsed_pattern_without_room_is_an_internal_error() {
    assert_eq!(parsed_in(b"abc", 0, 4, 4).map(|parsed| parsed.len()), Ok(4));
    // The check comes at the start of an item and before the end.
    assert_eq!(parsed_in(b"abc", 0, 4, 2), Err((ERR63, 2)));
    assert_eq!(parsed_in(b"abc", 0, 4, 3), Err((ERR63, 3)));
    assert_eq!(parsed_in(b"abc", PCRE2_LITERAL, 4, 2), Err((ERR63, 2)));
    assert_eq!(parsed_in(b"abc", PCRE2_LITERAL, 4, 3), Err((ERR63, 3)));
    // An item of several elements may pass the end, as in the original,
    // while the array has room.
    assert_eq!(parsed_in(b"a{2,3}", 0, 8, 2), Err((ERR63, 6)));
    assert_eq!(parsed_in(b"(?=a)", 0, 8, 1), Err((ERR63, 3)));
    // Elements without room are dropped, and the pass ends with the error.
    assert_eq!(parsed_in(b"a{2,3}b", 0, 2, 2), Err((ERR63, 6)));
    assert_eq!(parsed_in(b"abcd", 0, 2, 9), Err((ERR63, 4)));
    assert_eq!(parsed_in(b"(*ACCEPT)??x", 0, 1, 9), Err((ERR63, 12)));
    assert_eq!(
        parsed_in(b"[a-z\\d]x", PCRE2_AUTO_CALLOUT, 3, 60),
        Err((ERR63, 8))
    );
    assert_eq!(parsed_in(b"", 0, 0, 0), Err((ERR63, 0)));
}
