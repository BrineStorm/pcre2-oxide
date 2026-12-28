//! The cases of `maint/fuzz.py` and `tests/regressions.txt`, which compare
//! the library with the original. `pcre2fuzz` runs them from the standard
//! input.
//!
//! A line of input has four fields in hex that a space separates: the
//! compile options, the pattern, the match options and the subject. A
//! hyphen stands for an empty string. A line of output is one of
//!
//! ```text
//! C <error> <offset>                       the compilation failed
//! M <rc> <offsets> ; D <rc> <offsets>      pcre2_match and the DFA match
//! P <message>                              the library panicked
//! ```
//!
//! where the offsets are the pairs that the return code covers, with a
//! hyphen for an unset offset. Both matches run with a match limit and a
//! depth limit of 100000.
//!
//! A line that starts with `V` is a pattern conversion. Its fields are the
//! convert options, the pattern, the glob separator and the glob escape, all
//! in hex. The answer is `V <error> <offset>` or `V 0 <converted pattern>`.
//!
//! A line that starts with `W16` or `W32` is a case of the first kind in 16
//! or 32 bits, with four or eight hex digits for each code unit. In the same
//! way `V16` and `V32` are conversions in 16 or 32 bits.
//!
//! A line that starts with `E8`, `E16` or `E32` is a rich case of a width.
//! After the four fields come the start offset and 1 for a callout function
//! or 0 for none. The answer has after the offsets of each match its start
//! character and its mark, where the match sets them, the number of its
//! callouts and a hash of all that they got.
//!
//! A line that starts with `X` goes through the POSIX interface. Its fields
//! are the flags of `regcomp()`, the pattern, the flags of `regexec()`, the
//! subject and the start and end of `REG_STARTEND`. The answer is
//! `X C <error> <offset>` for a failed `regcomp()`, otherwise `X <rc>`
//! followed by the ten pairs of offsets after a match.
//!
//! A pattern can keep a text that every match has from one search to the
//! next. Each search runs again with a pattern that keeps it, and another
//! result is `K <first result> ; <result with the text>`.
//!
//! `NativeCases` also gives the patterns of 8 bits native code and compares
//! it with the interpreter. A difference is `J <what differs>`.
//!
//! A line that starts with `S` runs many searches with one pattern of 8 bits
//! in native code and in the interpreter. Its fields are the compile options
//! and the pattern, the match limit, the depth limit and a budget of work in
//! decimal, and for each search the subject, the start offset and the match
//! options with a colon between them. A search in a long subject that takes
//! the interpreter more than the budget, in the units of the work limit, is
//! left out. The answer is
//! `S <answers of native code> <searches> <searches left out>`, or `S -` for
//! a pattern without native code.

use std::any::Any;

use pcre2_oxide::raw::posix::{regcomp, regexec, RegMatch, REG_STARTEND};
use pcre2_oxide::raw::{
    compile, dfa_match, match_pattern, pattern_convert, CalloutBlock, Code, CodeUnit,
    CompileContext, ConvertContext, MatchContext, MatchData, PCRE2_ERROR_CALLOUT,
    PCRE2_ERROR_NOMATCH, PCRE2_ERROR_PARTIAL, PCRE2_ERROR_UTF32_ERR2, PCRE2_ERROR_UTF8_ERR1,
    PCRE2_ERROR_WORKLIMIT, PCRE2_UNSET,
};
use std::sync::{Arc, Mutex};

use pcre2_oxide_jit::fuzzing::{compare, compare_series, Search, Subjects};

/// The number of entries of `pmatch` in a POSIX case.
const POSIX_PAIRS: usize = 10;

/// The limits of both matches, which keep a case short.
const LIMIT: u32 = 100_000;

/// The limits of the rich cases, where deep recursion can make each step slow.
const RICH_LIMIT: u32 = 10_000;
/// The limit on the compiled size of a rich pattern, in bytes, which keeps
/// a case small.
const RICH_COMPILED: usize = 1 << 22;
/// The length of a subject that makes a pattern look for its text, and the
/// match limit of that search.
const MISS: usize = 64;
const MISS_LIMIT: u32 = 1_000;
/// The budget of work of a search in a series that a pattern repeats with
/// its text.
const KEPT_WORK: u64 = 20_000;
/// The limit of the heap of a series, in KiB.
const SERIES_HEAP: u32 = 65_536;
/// The size of the workspace of a DFA match, in ints.
const DFA_WORKSPACE: usize = 1000;

fn bytes(hex: &str) -> Option<Vec<u8>> {
    units(hex)
}

/// Code units of a width from hex, with two, four or eight digits for each.
fn units<U: CodeUnit>(hex: &str) -> Option<Vec<U>> {
    if hex == "-" {
        return Some(Vec::new());
    }
    let digits = U::WIDTH as usize / 4;
    (0..hex.len())
        .step_by(digits)
        .map(|i| {
            u32::from_str_radix(hex.get(i..i + digits)?, 16)
                .ok()
                .map(U::from_u32)
        })
        .collect()
}

/// The hex digits of code units, as `units` reads them.
fn hex<U: CodeUnit>(text: &[U]) -> String {
    let digits = U::WIDTH as usize / 4;
    text.iter()
        .map(|c| format!("{:0digits$x}", c.to_u32()))
        .collect()
}

/// The return code and the offsets that it covers.
fn result<U: CodeUnit>(rc: i32, data: &MatchData<U>) -> String {
    let pairs = match rc {
        PCRE2_ERROR_PARTIAL => 1,
        0 => data.ovector_count() as usize,
        _ => usize::try_from(rc).unwrap_or(0),
    };
    let mut text = rc.to_string();
    for &offset in &data.ovector()[..2 * pairs] {
        text.push(' ');
        if offset == PCRE2_UNSET {
            text.push('-');
        } else {
            text.push_str(&offset.to_string());
        }
    }
    text
}

/// Converts a pattern with the settings of a `V` line.
fn run_conversion<U: CodeUnit>(fields: &[&str]) -> String {
    let [options, pattern, separator, escape] = fields[..] else {
        return "E bad line".to_string();
    };
    let (Ok(options), Some(pattern), Ok(separator), Ok(escape)) = (
        u32::from_str_radix(options, 16),
        units::<U>(pattern),
        u32::from_str_radix(separator, 16),
        u32::from_str_radix(escape, 16),
    ) else {
        return "E bad field".to_string();
    };
    let mut context = ConvertContext::new();
    if context.set_glob_separator(separator) != 0 || context.set_glob_escape(escape) != 0 {
        return "E bad glob setting".to_string();
    }
    match pattern_convert(&pattern, options, Some(&context)) {
        Ok(converted) => {
            let hex = hex(&converted);
            format!("V 0 {}", if hex.is_empty() { "-" } else { &hex })
        }
        Err(error) => format!("V {} {}", error.code, error.offset),
    }
}

/// Compiles and matches with the POSIX interface for an `X` line.
fn run_posix(fields: &[&str]) -> String {
    let [cflags, pattern, eflags, subject, so, eo] = fields[..] else {
        return "E bad line".to_string();
    };
    let (Ok(cflags), Some(pattern), Ok(eflags), Some(subject), Ok(so), Ok(eo)) = (
        i32::from_str_radix(cflags, 16),
        bytes(pattern),
        i32::from_str_radix(eflags, 16),
        bytes(subject),
        so.parse::<i32>(),
        eo.parse::<i32>(),
    ) else {
        return "E bad field".to_string();
    };
    let regex = match regcomp(&pattern, cflags) {
        Ok(regex) => regex,
        Err(error) => return format!("X C {} {}", error.code, error.erroffset),
    };
    let mut pmatch = [RegMatch {
        rm_so: -2,
        rm_eo: -2,
    }; POSIX_PAIRS];
    if eflags & REG_STARTEND != 0 {
        pmatch[0] = RegMatch {
            rm_so: so,
            rm_eo: eo,
        };
    }
    let rc = regexec(&regex, &subject, POSIX_PAIRS, Some(&mut pmatch), eflags);
    let mut answer = format!("X {rc}");
    if rc == 0 {
        for entry in pmatch {
            answer.push_str(&format!(" {} {}", entry.rm_so, entry.rm_eo));
        }
    }
    answer
}

/// Runs cases with native code for the patterns that can have it.
#[derive(Default)]
pub struct NativeCases {
    subjects: Subjects,
    /// The patterns that had native code.
    pub patterns: usize,
}

impl NativeCases {
    /// The answer to one line of input. The native code gives the answer
    /// of `pcre2_match` after it agreed with the interpreter.
    pub fn run_case(&mut self, line: &str) -> String {
        match line.strip_prefix("S ") {
            Some(series) => self
                .run_series(series)
                .unwrap_or_else(|| "E bad series".to_string()),
            None => answer(line, Some(self)),
        }
    }

    /// The answer to a line of many searches. Nothing for a line that is
    /// not well formed.
    fn run_series(&mut self, line: &str) -> Option<String> {
        let mut fields = line.split(' ');
        let copts = u32::from_str_radix(fields.next()?, 16).ok()?;
        let pattern = bytes(fields.next()?)?;
        let limits = [fields.next()?.parse().ok()?, fields.next()?.parse().ok()?];
        let work = fields.next()?.parse().ok()?;
        let searches = fields
            .map(|field| {
                let mut parts = field.split(':');
                Some(Search {
                    subject: bytes(parts.next()?)?,
                    start: parts.next()?.parse().ok()?,
                    options: u32::from_str_radix(parts.next()?, 16).ok()?,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        let code: Code = match compile(&pattern, copts, None) {
            Ok(code) => code,
            Err(error) => return Some(format!("C {} {}", error.code, error.offset)),
        };
        if let Err(difference) = compare_kept(&code, &pattern, &searches, limits) {
            return Some(difference);
        }
        let plain = compile(&pattern, copts, None).ok()?;
        let subjects = &mut self.subjects;
        let found = compare_series(&code, &plain, &searches, limits, work, subjects);
        Some(match found {
            Ok(Some((answered, left_out))) => {
                self.patterns += 1;
                format!("S {answered} {} {left_out}", searches.len() - left_out)
            }
            Ok(None) => "S -".to_string(),
            Err(why) => format!("J {why}"),
        })
    }
}

/// The answer to one line of input.
pub fn run_case(line: &str) -> String {
    answer(line, None)
}

fn answer(line: &str, native: Option<&mut NativeCases>) -> String {
    let fields: Vec<&str> = line.split(' ').collect();
    match fields.first() {
        Some(&"V") => run_conversion::<u8>(&fields[1..]),
        Some(&"V16") => run_conversion::<u16>(&fields[1..]),
        Some(&"V32") => run_conversion::<u32>(&fields[1..]),
        Some(&"X") => run_posix(&fields[1..]),
        Some(&"E8") => run_rich::<u8>(&fields[1..]),
        Some(&"E16") => run_rich::<u16>(&fields[1..]),
        Some(&"E32") => run_rich::<u32>(&fields[1..]),
        Some(&"W16") => run_match::<u16>(&fields[1..], None),
        Some(&"W32") => run_match::<u32>(&fields[1..], None),
        _ => run_match::<u8>(&fields, native),
    }
}

/// The callouts of a match, as `fuzz.py` counts them.
#[derive(Default)]
struct Callouts {
    calls: u32,
    hash: u32,
}

/// How many callouts a match may take.
const CALLOUTS: u32 = 300;

impl Callouts {
    /// Adds the lower 32 bits of a value to the hash.
    fn add(&mut self, value: usize) {
        self.hash = self.hash.wrapping_mul(31).wrapping_add(value as u32);
    }

    /// Adds what a callout gets to the hash, which then chooses the result,
    /// `count_callout()` in `fuzz.py`.
    fn callout<U: CodeUnit>(&mut self, block: &CalloutBlock<U>) -> i32 {
        self.calls += 1;
        if self.calls > CALLOUTS {
            return PCRE2_ERROR_CALLOUT;
        }
        for value in [
            block.callout_number as usize,
            block.callout_flags as usize,
            block.capture_top as usize,
            block.capture_last as usize,
            block.start_match,
            block.current_position,
            block.pattern_position,
            block.next_item_length,
            block.callout_string_offset,
            block.callout_string.map_or(0, <[U]>::len),
        ] {
            self.add(value);
        }
        for i in 2..2 * block.capture_top as usize {
            self.add(block.offset_vector.get(i).unwrap_or(PCRE2_UNSET));
        }
        for unit in block.mark.unwrap_or_default() {
            self.add(unit.to_u32() as usize);
        }
        match self.hash {
            hash if hash % 11 == 0 => 1,
            hash if hash % 97 == 0 => PCRE2_ERROR_NOMATCH,
            _ => 0,
        }
    }
}

/// Compiles and matches in a width, for a line of six fields.
fn run_rich<U: CodeUnit>(fields: &[&str]) -> String {
    let [copts, pattern, mopts, subject, start, callouts] = fields[..] else {
        return "E bad line".to_string();
    };
    let (Ok(copts), Some(pattern), Ok(mopts), Some(subject), Ok(start)) = (
        u32::from_str_radix(copts, 16),
        units::<U>(pattern),
        u32::from_str_radix(mopts, 16),
        units::<U>(subject),
        start.parse(),
    ) else {
        return "E bad field".to_string();
    };
    let mut ccontext = CompileContext::new();
    ccontext.set_max_pattern_compiled_length(RICH_COMPILED);
    let code: Code<U> = match compile(&pattern, copts, Some(&ccontext)) {
        Ok(code) => code,
        Err(error) => return format!("C {} {}", error.code, error.offset),
    };
    let seen = Arc::new(Mutex::new(Callouts::default()));
    let mut context = limits::<U>(RICH_LIMIT);
    if callouts == "1" {
        let seen = Arc::clone(&seen);
        context.set_callout(Some(Arc::new(move |block: &CalloutBlock<U>| {
            seen.lock().expect("no callout panics").callout(block)
        })));
    }
    let answer = |code: &Code<U>, rc: i32, data: &MatchData<U>| {
        let mut text = result(rc, data);
        let bad_utf = (PCRE2_ERROR_UTF32_ERR2..=PCRE2_ERROR_UTF8_ERR1).contains(&rc);
        if rc >= 0 || rc == PCRE2_ERROR_PARTIAL || bad_utf {
            text.push_str(&format!(" s{}", data.startchar()));
        }
        if rc >= PCRE2_ERROR_PARTIAL {
            text.push_str(" m");
            text.push_str(&hex(data.mark(code).unwrap_or_default()));
        }
        let Callouts { calls, hash } =
            std::mem::take(&mut *seen.lock().expect("no callout panics"));
        text + &format!(" c{calls} {hash:x}")
    };

    let mut data = MatchData::from_pattern(&code);
    let rc = match_pattern(&code, &subject, start, mopts, &mut data, Some(&context));
    let matched = answer(&code, rc, &data);
    let repeated = again(&code, &pattern, &matched, |kept| {
        let rc = match_pattern(kept, &subject, start, mopts, &mut data, Some(&context));
        answer(kept, rc, &data)
    });
    if let Err(difference) = repeated {
        return difference;
    }

    let mut data = MatchData::from_pattern(&code);
    let mut workspace = vec![0; DFA_WORKSPACE];
    let rc = dfa_match(
        &code,
        &subject,
        start,
        mopts,
        &mut data,
        Some(&context),
        &mut workspace,
    );
    format!("M {matched} ; D {}", answer(&code, rc, &data))
}

/// The context of both matches with their limits.
fn limits<U: CodeUnit>(limit: u32) -> MatchContext<U> {
    let mut context = MatchContext::default();
    context.set_match_limit(limit);
    context.set_depth_limit(limit);
    context
}

/// A copy of a pattern that has looked for the text that every match has.
/// It does so after two searches without a match.
fn with_kept_text<U: CodeUnit>(code: &Code<U>, pattern: &[U]) -> Code<U> {
    let kept = code.clone();
    let other = (1..128).find(|&c| pattern.iter().all(|unit| unit.to_u32() != c));
    let subject = vec![U::from_u32(other.unwrap_or(1)); MISS];
    let context = limits::<U>(MISS_LIMIT);
    let mut data = MatchData::from_pattern(&kept);
    for _ in 0..2 {
        match_pattern(&kept, &subject, 0, 0, &mut data, Some(&context));
    }
    kept
}

/// Compares the result of a search with the ones of two more searches by a
/// pattern that keeps its text. The first of them follows a search without
/// a match, and the second one follows the first.
fn again<U: CodeUnit>(
    code: &Code<U>,
    pattern: &[U],
    first: &str,
    mut search: impl FnMut(&Code<U>) -> String,
) -> Result<(), String> {
    let kept = with_kept_text(code, pattern);
    for _ in 0..2 {
        let result = search(&kept);
        if result != first {
            return Err(format!("K {first} ; {result}"));
        }
    }
    Ok(())
}

/// Runs the searches of a series with one pattern that keeps its text, and
/// each of them with a pattern that no search has used. That one has a
/// budget of work, and a search that needs more is left out.
fn compare_kept(
    code: &Code,
    pattern: &[u8],
    searches: &[Search],
    [match_limit, depth_limit]: [u32; 2],
) -> Result<(), String> {
    let kept = with_kept_text(code, pattern);
    let mut context = MatchContext::default();
    context.set_match_limit(match_limit);
    context.set_depth_limit(depth_limit);
    context.set_heap_limit(SERIES_HEAP);
    let mut budget = context.clone();
    budget.set_work_limit(KEPT_WORK);
    let mut data = MatchData::from_pattern(code);
    let mut run = |code: &Code, search: &Search, context: &MatchContext| {
        let (start, options) = (search.start, search.options);
        let context = Some(context);
        let rc = match_pattern(code, &search.subject, start, options, &mut data, context);
        (rc, result(rc, &data))
    };
    for (number, search) in searches.iter().enumerate() {
        let (rc, first) = run(&code.clone(), search, &budget);
        if rc == PCRE2_ERROR_WORKLIMIT {
            continue;
        }
        let (_, later) = run(&kept, search, &context);
        if later != first {
            return Err(format!("K {first} ; {later} in search {number}"));
        }
    }
    Ok(())
}

/// Compiles and matches in a width, for a line of four fields.
fn run_match<U: CodeUnit>(fields: &[&str], native: Option<&mut NativeCases>) -> String {
    let [copts, pattern, mopts, subject] = fields[..] else {
        return "E bad line".to_string();
    };
    let (Ok(copts), Some(pattern), Ok(mopts), Some(subject)) = (
        u32::from_str_radix(copts, 16),
        units::<U>(pattern),
        u32::from_str_radix(mopts, 16),
        units::<U>(subject),
    ) else {
        return "E bad field".to_string();
    };
    let code: Code<U> = match compile(&pattern, copts, None) {
        Ok(code) => code,
        Err(error) => return format!("C {} {}", error.code, error.offset),
    };
    if let Some(native) = native {
        let units: [&dyn Any; 3] = [&code, &pattern, &subject];
        if let (Some(code), Some(pattern), Some(subject)) = (
            units[0].downcast_ref::<Code>(),
            units[1].downcast_ref::<Vec<u8>>(),
            units[2].downcast_ref::<Vec<u8>>(),
        ) {
            match compare(code, pattern, subject, mopts, &mut native.subjects) {
                Ok(has_code) => native.patterns += usize::from(has_code),
                Err(why) => return format!("J {why}"),
            }
        }
    }
    let context = limits::<U>(LIMIT);
    let mut data = MatchData::from_pattern(&code);
    let rc = match_pattern(&code, &subject, 0, mopts, &mut data, Some(&context));
    let matched = result(rc, &data);
    let repeated = again(&code, &pattern, &matched, |kept| {
        let rc = match_pattern(kept, &subject, 0, mopts, &mut data, Some(&context));
        result(rc, &data)
    });
    if let Err(difference) = repeated {
        return difference;
    }

    let mut data = MatchData::from_pattern(&code);
    let mut workspace = vec![0; DFA_WORKSPACE];
    let rc = dfa_match(
        &code,
        &subject,
        0,
        mopts,
        &mut data,
        Some(&context),
        &mut workspace,
    );
    format!("M {matched} ; D {}", result(rc, &data))
}
