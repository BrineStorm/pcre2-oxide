//! The cases of `maint/fuzz.py` and `tests/regressions.txt`, which compare
//! the library with the original. `pcre2fuzz` runs them from the standard
//! input.
//!
//! A line of input has four fields in hex that a space separates: the
//! compile options, the pattern, the match options and the subject. A
//! hyphen stands for an empty string. A line of output is one of
//!
//!     C <error> <offset>                       the compilation failed
//!     M <rc> <offsets> ; D <rc> <offsets>      pcre2_match and the DFA match
//!     P <message>                              the library panicked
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
//! A line that starts with `X` goes through the POSIX interface. Its fields
//! are the flags of `regcomp()`, the pattern, the flags of `regexec()`, the
//! subject and the start and end of `REG_STARTEND`. The answer is
//! `X C <error> <offset>` for a failed `regcomp()`, otherwise `X <rc>`
//! followed by the ten pairs of offsets after a match.
//!
//! `NativeCases` also gives the patterns of 8 bits native code and compares
//! it with the interpreter. A difference is `J <what differs>`.

use std::any::Any;

use pcre2_oxide::raw::posix::{regcomp, regexec, RegMatch, REG_STARTEND};
use pcre2_oxide::raw::{
    compile, dfa_match, match_pattern, pattern_convert, Code, CodeUnit, ConvertContext,
    MatchContext, MatchData, PCRE2_ERROR_PARTIAL, PCRE2_UNSET,
};

use pcre2_oxide_jit::fuzzing::{compare, Subjects};

/// The number of entries of `pmatch` in a POSIX case.
const POSIX_PAIRS: usize = 10;

/// The limits of both matches, which keep a case short.
const LIMIT: u32 = 100_000;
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
            let digits = U::WIDTH as usize / 4;
            let hex: String = converted
                .iter()
                .map(|c| format!("{:0digits$x}", c.to_u32()))
                .collect();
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
        answer(line, Some(self))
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
        Some(&"W16") => run_match::<u16>(&fields[1..], None),
        Some(&"W32") => run_match::<u32>(&fields[1..], None),
        _ => run_match::<u8>(&fields, native),
    }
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
    let mut context = MatchContext::<U>::default();
    context.set_match_limit(LIMIT);
    context.set_depth_limit(LIMIT);

    let mut data = MatchData::from_pattern(&code);
    let rc = match_pattern(&code, &subject, 0, mopts, &mut data, Some(&context));
    let matched = result(rc, &data);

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
