//! The comparison of native code with the interpreter. `pcre2fuzz --jit`
//! and the libFuzzer target `jit` run it on their cases.

use pcre2_oxide::raw::{match_pattern, Code, MatchContext, MatchData, PCRE2_NO_JIT};

use crate::guard::Guard;
use crate::{JitError, JitExt};

/// The matches of one case.
const ROUNDS: u64 = 6;
/// The limits of a match without low limits. The one of the heap, in KiB,
/// keeps a pattern with many groups from taking all the memory.
const LIMIT: u32 = 100_000;
const HEAP_LIMIT: u32 = 65_536;

/// The pages without access around a subject, kept between the cases.
#[derive(Default)]
pub struct Subjects {
    guard: Option<Guard>,
}

impl Subjects {
    /// A copy of the subject next to a page without access. The subject
    /// itself when the system gives no pages.
    fn place<'a>(&'a mut self, subject: &'a [u8], at_end: bool) -> &'a [u8] {
        if self.guard.as_ref().is_none_or(|g| g.room() < subject.len()) {
            self.guard = Guard::new(subject.len());
        }
        self.guard
            .as_mut()
            .and_then(|guard| guard.fill(subject, at_end))
            .unwrap_or(subject)
    }
}

/// The splitmix64 generator, so that a case always gets the same rounds.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A number up to `most`, the low ones more often.
    fn low(&mut self, most: u32) -> u32 {
        let top = self.next() % (u64::from(most) + 1);
        (self.next() % (top + 1)) as u32
    }
}

/// The FNV-1a hash of the parts of a case.
fn seed(parts: &[&[u8]]) -> u64 {
    parts
        .iter()
        .flat_map(|part| part.iter().chain(&[0]))
        .fold(0xcbf2_9ce4_8422_2325, |hash, &byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        })
}

/// Gives the pattern native code and compares it with the interpreter on
/// the subject, from several starts and with low limits. Returns whether
/// the pattern has native code, or a text about the first difference.
pub fn compare(
    code: &Code,
    pattern: &[u8],
    subject: &[u8],
    options: u32,
    subjects: &mut Subjects,
) -> Result<bool, String> {
    match code.jit() {
        Ok(()) => {}
        Err(JitError::Unsupported) => return Ok(false),
        Err(error) => return Err(error.to_string()),
    }
    if !code.is_jit() {
        return Ok(false);
    }
    let mut random = Random(seed(&[pattern, subject]));
    // The blocks serve all the rounds, as a program reuses them, and the
    // short one has fewer pairs than the pattern may set.
    let mut full = MatchData::from_pattern(code);
    let mut short = MatchData::new(1 + random.low(3));
    for round in 0..ROUNDS {
        // The first two rounds are the plain match at both pages.
        let plain = round < 2;
        let (mut start, mut limits) = (0, [LIMIT, LIMIT, HEAP_LIMIT]);
        if !plain {
            start = random.low(subject.len() as u32) as usize;
            match random.next() % 5 {
                0 => limits[0] = random.low(40),
                1 => limits[1] = random.low(40),
                2 => limits[2] = random.low(64),
                // Both at once show the order of the two checks.
                3 => limits[..2].fill(random.low(8)),
                _ => {}
            }
        }
        let mut context = MatchContext::default();
        context.set_match_limit(limits[0]);
        context.set_depth_limit(limits[1]);
        context.set_heap_limit(limits[2]);
        let placed = subjects.place(subject, round % 2 == 0);
        let data = match plain || !random.next().is_multiple_of(3) {
            true => &mut full,
            false => &mut short,
        };
        let (native, used) = outcome(code, placed, start, options, &context, data);
        let interpreter_options = options | PCRE2_NO_JIT;
        let (interpreter, all) = outcome(code, placed, start, interpreter_options, &context, data);
        if native != interpreter || !crate::within(used, all) {
            return Err(format!(
                "start {start}, match, depth and heap limits {limits:?}, \
                 native {native} used {used:?}, interpreter {interpreter} used {all:?}"
            ));
        }
    }
    Ok(true)
}

/// A search of a series, with the options of its match.
pub struct Search {
    pub subject: Vec<u8>,
    pub start: usize,
    pub options: u32,
}

/// Runs many searches with the native code of `code` and with `plain`, the
/// same pattern without native code. What a pattern keeps between its
/// searches takes part in both. Returns the count of the searches that
/// native code answered by itself, nothing for a pattern without it, or a
/// text about the first difference.
pub fn compare_series(
    code: &Code,
    plain: &Code,
    searches: &[Search],
    limits: [u32; 2],
    subjects: &mut Subjects,
) -> Result<Option<usize>, String> {
    match code.jit() {
        Err(JitError::Unsupported) => return Ok(None),
        Err(error) => return Err(error.to_string()),
        Ok(()) if !code.is_jit() => return Ok(None),
        Ok(()) => {}
    }
    let mut context = MatchContext::default();
    context.set_match_limit(limits[0]);
    context.set_depth_limit(limits[1]);
    context.set_heap_limit(HEAP_LIMIT);
    let mut data = [MatchData::from_pattern(code), MatchData::from_pattern(code)];
    let mut answered = 0;
    for (number, search) in searches.iter().enumerate() {
        let placed = subjects.place(&search.subject, number % 2 == 0);
        let (start, options) = (search.start, search.options);
        crate::tally::take();
        let (native, used) = outcome(code, placed, start, options, &context, &mut data[0]);
        answered += usize::from(crate::tally::take());
        let (wanted, all) = outcome(plain, placed, start, options, &context, &mut data[1]);
        if native != wanted || !crate::within(used, all) {
            return Err(format!(
                "search {number}, start {start}, options {options:#x}, limits {limits:?}, \
                 native {native} used {used:?}, interpreter {wanted} used {all:?}"
            ));
        }
    }
    Ok(Some(answered))
}

/// What a match returns, as text, and the text that it looked at.
fn outcome(
    code: &Code,
    subject: &[u8],
    start: usize,
    options: u32,
    context: &MatchContext,
    data: &mut MatchData,
) -> (String, (usize, usize)) {
    let rc = match_pattern(code, subject, start, options, data, Some(context));
    let used = (data.leftchar(), data.rightchar());
    let Ok(pairs @ 1..) = usize::try_from(rc) else {
        return (rc.to_string(), (0, 0));
    };
    let ovector = data.ovector();
    let start = data.startchar();
    let mut text = format!(
        "{rc} {:?} from {start}",
        ovector.get(..2 * pairs).unwrap_or(ovector)
    );
    // The text that a match looked at covers the match and its try.
    if used.0 > start || used.1 < ovector[1] {
        text += " with less text";
    }
    (text, used)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pcre2_oxide::raw::compile;

    #[test]
    fn a_series_counts_the_answers_of_native_code() {
        let mut subjects = Subjects::default();
        let searches: Vec<Search> = [&b"x12ms"[..], b"12", b"", b"a 7ms", b"ms"]
            .iter()
            .cycle()
            .take(20)
            .map(|subject| Search {
                subject: subject.to_vec(),
                start: 0,
                options: 0,
            })
            .collect();
        let mut run = |pattern: &str, other: &str, limit| {
            let [code, plain] = [pattern, other].map(|p| compile(p.as_bytes(), 0, None).unwrap());
            compare_series(&code, &plain, &searches, [limit, LIMIT], &mut subjects)
        };
        let answered = run(r"\d+ms", r"\d+ms", LIMIT).unwrap();
        assert_eq!(answered.is_some(), crate::NATIVE);
        if crate::NATIVE {
            assert!(answered.unwrap() >= 8, "{answered:?}");
            // At a low limit native code leaves its searches.
            assert_eq!(run(r"\d+ms", r"\d+ms", 1), Ok(Some(0)));
            assert!(run(r"\d+ms", r"\dms", LIMIT).is_err());
        }
        assert_eq!(run(r"(a)\1", r"(a)\1", LIMIT), Ok(None));
    }

    #[test]
    fn a_covered_pattern_agrees_and_another_one_is_left_out() {
        let mut subjects = Subjects::default();
        for (pattern, native) in [
            (r"(a|b)+?c\b", crate::NATIVE),
            (r"(a)\1", false),
            ("(*NO_JIT)a", false),
        ] {
            let code = compile(pattern.as_bytes(), 0, None).unwrap();
            for subject in [&b""[..], b"aabac", b"xxabc ab"] {
                let found = compare(&code, pattern.as_bytes(), subject, 0, &mut subjects);
                assert_eq!(found, Ok(native), "{pattern}");
            }
        }
    }
}
