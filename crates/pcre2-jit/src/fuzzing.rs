//! The comparison of native code with the interpreter. `pcre2fuzz --jit`
//! and the libFuzzer target `jit` run it on their cases.

use pcre2_oxide::raw::{
    match_pattern, substitute, Code, MatchContext, MatchData, PCRE2_ERROR_WORKLIMIT, PCRE2_NO_JIT,
    PCRE2_SUBSTITUTE_GLOBAL, PCRE2_SUBSTITUTE_OVERFLOW_LENGTH,
};

use crate::guard::Guard;
use crate::{JitError, JitExt};

/// The matches of one case.
const ROUNDS: u64 = 6;
/// The limits of a match without low limits. The one of the heap, in KiB,
/// keeps a pattern with many groups from taking all the memory.
const LIMIT: u32 = 100_000;
const HEAP_LIMIT: u32 = 65_536;
/// The length from which on the subject of a series is long. A search in a
/// long one has a budget of work.
const LONG: usize = 400;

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
    let mut full = [(); 2].map(|()| MatchData::from_pattern(code));
    let pairs = 1 + random.low(3);
    let mut short = [(); 2].map(|()| MatchData::new(pairs));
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
        let [data, other] = match plain || !random.next().is_multiple_of(3) {
            true => &mut full,
            false => &mut short,
        };
        let (native, used) = outcome(code, placed, start, options, &context, data);
        let interpreter_options = options | PCRE2_NO_JIT;
        let (interpreter, all) = outcome(code, placed, start, interpreter_options, &context, other);
        let sizes = [data, other].map(|data| data.heapframes_size());
        if native != interpreter || !crate::within(used, all) || differ(sizes) {
            return Err(format!(
                "start {start}, match, depth and heap limits {limits:?}, native {native} \
                 used {used:?}, interpreter {interpreter} used {all:?}, buffers {sizes:?}"
            ));
        }
    }
    // A global substitution goes on from each match, also from an empty one.
    let mut context = MatchContext::default();
    context.set_match_limit(1_000);
    context.set_heap_limit(HEAP_LIMIT);
    let placed = subjects.place(subject, true);
    let [native, interpreter] =
        [0, PCRE2_NO_JIT].map(|more| replaced(code, placed, options | more, &context));
    if native != interpreter {
        return Err(format!(
            "substitution, native {native:?}, interpreter {interpreter:?}"
        ));
    }
    Ok(true)
}

/// The result of a global substitution, its length and its text.
fn replaced(
    code: &Code,
    subject: &[u8],
    options: u32,
    context: &MatchContext,
) -> (i32, usize, Vec<u8>) {
    let options = options | PCRE2_SUBSTITUTE_GLOBAL | PCRE2_SUBSTITUTE_OVERFLOW_LENGTH;
    let mut buffer = vec![0; 4 * subject.len() + 64];
    let mut length = buffer.len();
    let rc = substitute(
        code,
        subject,
        0,
        options,
        None,
        Some(context),
        b"<$0>",
        &mut buffer,
        &mut length,
    );
    buffer.truncate(if rc < 0 { 0 } else { length });
    (rc, length, buffer)
}

/// A search of a series, with the options of its match.
pub struct Search {
    pub subject: Vec<u8>,
    pub start: usize,
    pub options: u32,
}

/// Runs many searches with the native code of `code` and with `plain`, the
/// same pattern without native code.
///
/// The interpreter goes first, in a long subject under a limit of `work`
/// units. A search that needs more is left out, as many tries that each
/// pass over the subject many times would take minutes. One that stays has
/// the same result as without the limit. Under it the interpreter does not
/// look for the text of the pattern before its first try, so `plain` uses
/// that look and what it keeps for the next search in short subjects only.
/// `code` uses both in every subject.
///
/// One series in four also runs with a copy of `code` that gets its native
/// code in the middle, when its searches have looked at enough text. Some
/// searches have a block with fewer pairs than the pattern may set. After a
/// search in a short subject the buffers of the frames are of one size.
///
/// Returns the count of the searches that native code answered by itself
/// and the count of the ones left out, nothing for a pattern without native
/// code, or a text about the first difference.
pub fn compare_series(
    code: &Code,
    plain: &Code,
    searches: &[Search],
    limits: [u32; 2],
    work: u64,
    subjects: &mut Subjects,
) -> Result<Option<(usize, usize)>, String> {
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
    let mut budget = context.clone();
    budget.set_work_limit(work);
    // The buffers of the frames grow alike only without a budget, so the
    // long subjects have blocks of their own.
    let [mut full, mut far] = [(); 2].map(|()| [(); 3].map(|()| MatchData::from_pattern(code)));
    let mut short = [(); 3].map(|()| MatchData::new(1));
    let mut random = Random(seed(&[searches.first().map_or(b"", |s| &s.subject)]));
    let hot = random.next().is_multiple_of(4).then(|| code.clone());
    if let Some(Err(error)) = hot.as_ref().map(JitExt::jit_when_hot) {
        return Err(format!("no promise of native code: {error}"));
    }
    // The short subjects of one series in eight have a low heap limit.
    // The first buffer takes 20 KiB, and native code runs only above that.
    let mut near = context.clone();
    let heap = match random.next() % 8 {
        0 => 16 + random.low(48),
        _ => HEAP_LIMIT,
    };
    near.set_heap_limit(heap);
    let (mut answered, mut left_out) = (0, 0);
    for (number, search) in searches.iter().enumerate() {
        let (start, options) = (search.start, search.options);
        let placed = subjects.place(&search.subject, number % 2 == 0);
        let (few, long) = (random.next().is_multiple_of(8), placed.len() > LONG);
        let (data, limited, context) = match (long, few) {
            (true, _) => (&mut far, &budget, &context),
            (false, true) => (&mut short, &near, &near),
            (false, false) => (&mut full, &near, &near),
        };
        let (wanted, all) = outcome(plain, placed, start, options, limited, &mut data[1]);
        if wanted == PCRE2_ERROR_WORKLIMIT.to_string() {
            left_out += 1;
            continue;
        }
        crate::tally::take();
        let (native, used) = outcome(code, placed, start, options, context, &mut data[0]);
        answered += usize::from(crate::tally::take());
        let sizes = [0, 1].map(|k| data[k].heapframes_size());
        let grown = !long && differ(sizes);
        if native != wanted || !crate::within(used, all) || grown {
            return Err(format!(
                "search {number}, start {start}, options {options:#x}, limits {limits:?}, \
                 heap limit {heap}, native {native} used {used:?}, \
                 interpreter {wanted} used {all:?}, buffers {sizes:?}"
            ));
        }
        if let Some(hot) = &hot {
            let (late, used) = outcome(hot, placed, start, options, context, &mut data[2]);
            let sizes = [2, 1].map(|k| data[k].heapframes_size());
            let grown = !long && differ(sizes);
            if late != wanted || !crate::within(used, all) || grown {
                return Err(format!(
                    "search {number}, start {start}, options {options:#x}, limits {limits:?}, \
                     heap limit {heap}, hot {late} used {used:?}, \
                     interpreter {wanted} used {all:?}, buffers {sizes:?}"
                ));
            }
        }
    }
    Ok(Some((answered, left_out)))
}

/// The first size of the buffer of the frames without a heap limit.
const FIRST_BUFFER: usize = 20480;

/// Whether the native code left another size of the buffer of the frames
/// than the interpreter, which a later match meets its heap limit with.
/// Either can answer without a buffer, and the next match then takes the
/// first one.
fn differ(sizes: [usize; 2]) -> bool {
    let [less, more] = [sizes[0].min(sizes[1]), sizes[0].max(sizes[1])];
    less != more && (less != 0 || more > FIRST_BUFFER)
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
    // A block that is too short for the captures has all of its pairs.
    let pairs = match usize::try_from(rc) {
        Ok(0) => data.ovector_count() as usize,
        Ok(pairs) => pairs,
        Err(_) => return (rc.to_string(), (0, 0)),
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
        // The first subject seeds the series, and this one leaves it the
        // whole heap limit.
        let searches: Vec<Search> = [&b"12"[..], b"x12ms", b"", b"a 7ms", b"ms"]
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
            compare_series(&code, &plain, &searches, [limit, LIMIT], 0, &mut subjects)
        };
        let answered = run(r"\d+ms", r"\d+ms", LIMIT).unwrap();
        assert_eq!(answered.is_some(), crate::NATIVE);
        if crate::NATIVE {
            // No subject is long, so no search has a budget.
            assert!(matches!(answered, Some((8.., 0))), "{answered:?}");
            // At a low limit native code leaves its searches.
            assert_eq!(run(r"\d+ms", r"\d+ms", 1), Ok(Some((0, 0))));
            assert!(run(r"\d+ms", r"\dms", LIMIT).is_err());
        }
        assert_eq!(run("a(*ACCEPT)", "a(*ACCEPT)", LIMIT), Ok(None));
    }

    #[test]
    fn a_series_leaves_out_a_search_over_its_budget_of_work() {
        let mut subjects = Subjects::default();
        // The first search passes over its subject once. Each start of the
        // second one gives the digits back one by one.
        let cheap = [vec![b'x'; 2 * LONG], b"12a".to_vec()].concat();
        let costly = vec![b'1'; 2 * LONG];
        let series = [cheap, costly].map(|subject| Search {
            subject,
            start: 0,
            options: 0,
        });
        let [code, plain] =
            [0; 2].map(|_| compile(br"(\d+)\d*+[a-c]".as_slice(), 0, None).unwrap());
        let limits = [LIMIT, LIMIT];
        let mut run = |work| compare_series(&code, &plain, &series, limits, work, &mut subjects);
        if crate::NATIVE {
            assert!(matches!(run(1_000), Ok(Some((_, 1)))));
            assert!(matches!(run(u64::MAX), Ok(Some((_, 0)))));
        }
    }

    #[test]
    fn a_covered_pattern_agrees_and_another_one_is_left_out() {
        let mut subjects = Subjects::default();
        for (pattern, native) in [
            (r"(a|b)+c\b", crate::NATIVE),
            (r"(a|b)+?c\b", crate::NATIVE),
            ("a(*ACCEPT)", false),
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
