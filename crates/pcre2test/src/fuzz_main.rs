//! Runs the library on cases from the standard input for a comparison with
//! the original, which `maint/fuzz.py` makes.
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

#![forbid(unsafe_code)]

use std::io::{BufRead, Write};

use pcre2_rs::{
    compile, dfa_match, match_pattern, pattern_convert, Code, ConvertContext, MatchContext,
    MatchData, PCRE2_ERROR_PARTIAL, PCRE2_UNSET,
};

/// The limits of both matches, which keep a case short.
const LIMIT: u32 = 100_000;
/// The size of the workspace of a DFA match, in ints.
const DFA_WORKSPACE: usize = 1000;

fn bytes(hex: &str) -> Option<Vec<u8>> {
    if hex == "-" {
        return Some(Vec::new());
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok())
        .collect()
}

/// The return code and the offsets that it covers.
fn result(rc: i32, data: &MatchData) -> String {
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
fn run_conversion(fields: &[&str]) -> String {
    let [options, pattern, separator, escape] = fields[..] else {
        return "E bad line".to_string();
    };
    let (Ok(options), Some(pattern), Ok(separator), Ok(escape)) = (
        u32::from_str_radix(options, 16),
        bytes(pattern),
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
            let hex: String = converted.iter().map(|c| format!("{c:02x}")).collect();
            format!("V 0 {}", if hex.is_empty() { "-" } else { &hex })
        }
        Err(error) => format!("V {} {}", error.code, error.offset),
    }
}

fn run_case(line: &str) -> String {
    let fields: Vec<&str> = line.split(' ').collect();
    if fields.first() == Some(&"V") {
        return run_conversion(&fields[1..]);
    }
    let [copts, pattern, mopts, subject] = fields[..] else {
        return "E bad line".to_string();
    };
    let (Ok(copts), Some(pattern), Ok(mopts), Some(subject)) = (
        u32::from_str_radix(copts, 16),
        bytes(pattern),
        u32::from_str_radix(mopts, 16),
        bytes(subject),
    ) else {
        return "E bad field".to_string();
    };
    let code: Code = match compile(&pattern, copts, None) {
        Ok(code) => code,
        Err(error) => return format!("C {} {}", error.code, error.offset),
    };
    let mut context = MatchContext::new();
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

fn main() {
    // A panic is reported on its line. The default message would go to
    // the standard error stream for each one.
    std::panic::set_hook(Box::new(|_| {}));
    let stdin = std::io::stdin();
    let mut out = std::io::BufWriter::new(std::io::stdout());
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let answer =
            std::panic::catch_unwind(|| run_case(line.trim_end())).unwrap_or_else(|payload| {
                let message = payload
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
                    .unwrap_or_default();
                format!("P {}", message.replace('\n', " "))
            });
        let _ = writeln!(out, "{answer}");
    }
    let _ = out.flush();
}
