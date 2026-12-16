//! The budget of work of a match and the function that can stop it. They
//! are additions of the port.
//!
//! The match limit of the original counts the frames of each start
//! position anew, so that a subject with many start positions can take far
//! more time than the limit suggests. The work of a match is one count for
//! all of its start positions. A frame is one unit, as is each start
//! position.

use super::engine::Matcher;
use crate::code_unit::CodeUnit;
use crate::consts::{
    PCRE2_ERROR_CANCELLED, PCRE2_ERROR_MATCHLIMIT, PCRE2_ERROR_TIMEOUT, PCRE2_ERROR_WORKLIMIT,
};
use crate::context::MatchSettings;
use crate::match_data::{Frames, Results};
use std::sync::Arc;

/// A function that can stop a match. The match calls it again and again
/// while it runs, each time after some thousands of units of work. The
/// match goes on after a result of 0. `PCRE2_ERROR_TIMEOUT` ends it with
/// that error and any other result ends it with `PCRE2_ERROR_CANCELLED`.
pub type Interrupt = Arc<InterruptFn>;

/// The function behind an `Interrupt`.
pub type InterruptFn = dyn Fn() -> i32 + Send + Sync;

/// The work between two calls of the function that can stop a match. A
/// frame takes from 5 to 100 nanoseconds.
const STRIDE: u64 = 4096;

/// The work of a match that has a budget or a function to stop it.
pub(crate) struct Work<'a> {
    limit: u64,
    interrupt: Option<&'a InterruptFn>,
    /// The work that is done, without the frames of this start position
    /// after the first `settled` ones.
    spent: u64,
    settled: u32,
    /// The work at which the match looks at its budget and calls the
    /// function. It is never more than `limit`.
    next: u64,
}

impl<'a> Work<'a> {
    /// The work of a new match, or `None` for a match that has neither a
    /// budget nor a function.
    pub fn new<U: CodeUnit>(settings: &MatchSettings<'a, U>) -> Option<Self> {
        let (limit, interrupt) = (settings.work_limit, settings.interrupt);
        (limit != u64::MAX || interrupt.is_some()).then(|| Work {
            limit,
            interrupt,
            spent: 0,
            settled: 0,
            next: limit.min(STRIDE),
        })
    }

    /// Looks at the budget and calls the function, when the next `units` of
    /// work go over the point for that. Afterwards the match can do them.
    fn check(&mut self, units: u64) -> Result<(), i32> {
        let after = self.spent.saturating_add(units);
        if after <= self.next {
            return Ok(());
        }
        if after > self.limit {
            return Err(PCRE2_ERROR_WORKLIMIT);
        }
        match self.interrupt.map_or(0, |interrupt| interrupt()) {
            0 => {}
            PCRE2_ERROR_TIMEOUT => return Err(PCRE2_ERROR_TIMEOUT),
            _ => return Err(PCRE2_ERROR_CANCELLED),
        }
        self.next = self.limit.min(self.spent.saturating_add(STRIDE));
        Ok(())
    }

    /// The count of frames of this start position at which the match has
    /// to look at its work.
    fn stop(&self, match_limit: u32) -> u32 {
        let left = u32::try_from(self.next.saturating_sub(self.spent)).unwrap_or(u32::MAX);
        match_limit.min(self.settled.saturating_add(left))
    }
}

impl<U: CodeUnit, D: Frames + Results<U>> Matcher<'_, U, D> {
    /// Starts the count of frames of a start position. The frames of the
    /// one before go to the work of the match.
    #[inline(always)]
    pub(crate) fn start_count(&mut self) -> Result<(), i32> {
        if self.work.is_some() {
            self.start_work()?;
        }
        self.mb.match_call_count = 0;
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn start_work(&mut self) -> Result<(), i32> {
        let Some(work) = &mut self.work else {
            return Ok(());
        };
        work.spent += u64::from(self.mb.match_call_count - work.settled);
        work.settled = 0;
        // Each try has the first frame and the frame of a branch, which
        // `run()` counts without a look at the work.
        work.check(3)?;
        work.spent += 1;
        self.mb.count_stop = work.stop(self.mb.match_limit);
        Ok(())
    }

    /// Looks at the match limit and at the work, when `can_count()` tells
    /// that the count came to the point for that. Afterwards at least one
    /// more frame can be counted.
    #[cold]
    #[inline(never)]
    pub(super) fn count_stopped(&mut self) -> Result<(), i32> {
        let count = self.mb.match_call_count;
        if count >= self.mb.match_limit {
            return Err(PCRE2_ERROR_MATCHLIMIT);
        }
        if let Some(work) = &mut self.work {
            work.spent += u64::from(count - work.settled);
            work.settled = count;
            work.check(1)?;
            self.mb.count_stop = work.stop(self.mb.match_limit);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::consts::PCRE2_ERROR_NOMATCH;
    use crate::raw::{compile, match_pattern, MatchContext, MatchData};
    use std::sync::atomic::{AtomicU32, Ordering};

    /// The result of a match and its offsets.
    fn run(pattern: &[u8], subject: &[u8], context: &MatchContext) -> (i32, Vec<usize>) {
        let code = compile(pattern, 0, None).unwrap();
        let mut data = MatchData::from_pattern(&code);
        let rc = match_pattern(&code, subject, 0, 0, &mut data, Some(context));
        let offsets = if rc > 0 {
            data.ovector().to_vec()
        } else {
            Vec::new()
        };
        (rc, offsets)
    }

    /// A function that counts its calls and gives `rc` from the call
    /// `last` on.
    fn counting(last: u32, rc: i32) -> (Arc<AtomicU32>, Interrupt) {
        let calls = Arc::new(AtomicU32::new(0));
        let seen = Arc::clone(&calls);
        let interrupt = move || match seen.fetch_add(1, Ordering::Relaxed) + 1 {
            call if call >= last => rc,
            _ => 0,
        };
        (calls, Arc::new(interrupt))
    }

    /// Takes work that grows with the square of the subject, with few
    /// frames for each start position.
    const SQUARE: &[u8] = b"(?:a|b)+c";

    #[test]
    fn a_work_limit_counts_over_all_start_positions() {
        let work = |pattern: &[u8], subject: &[u8], limit| {
            let mut context = MatchContext::new();
            context.set_work_limit(limit);
            run(pattern, subject, &context).0
        };
        // `limits_count_frames_like_the_original()` has 5 frames for the
        // one start position.
        assert_eq!(work(b"(a)(b)(c)", b"abc", 0), PCRE2_ERROR_WORKLIMIT);
        assert_eq!(work(b"(a)(b)(c)", b"abc", 5), PCRE2_ERROR_WORKLIMIT);
        assert_eq!(work(b"(a)(b)(c)", b"abc", 6), 4);

        let subject = [&b"ab".repeat(400)[..], b"-c"].concat();
        let least = (1..)
            .map(|power| 1u64 << power)
            .find(|&limit| work(SQUARE, &subject, limit) == PCRE2_ERROR_NOMATCH)
            .unwrap();
        // The frames of one start position are far below the count.
        let mut context = MatchContext::new();
        context.set_match_limit(10_000);
        assert_eq!(run(SQUARE, &subject, &context).0, PCRE2_ERROR_NOMATCH);
        assert!(least > 300_000, "{least}");
        assert_eq!(work(SQUARE, &subject, least / 2), PCRE2_ERROR_WORKLIMIT);
    }

    #[test]
    fn each_budget_below_the_work_of_a_match_stops_it() {
        let subject = [&b"ab".repeat(12)[..], b"-abc"].concat();
        for pattern in [
            SQUARE,
            br"(?:a|b)*?-\w(b|c)c",
            br"\w+-(\w)+$",
            br"(?=(?:a|b)+-)\w+?-a(?!c)",
            b"ba-|bb|-b|-a",
        ] {
            let full = run(pattern, &subject, &MatchContext::new());
            let mut enough = false;
            for limit in 0..3_000 {
                let mut context = MatchContext::new();
                context.set_work_limit(limit);
                let result = run(pattern, &subject, &context);
                if enough || result.0 != PCRE2_ERROR_WORKLIMIT {
                    assert_eq!(result, full, "{limit}");
                    enough = true;
                }
            }
            assert!(enough, "{}", String::from_utf8_lossy(pattern));
        }
    }

    #[test]
    fn a_function_can_stop_a_match() {
        let subject = [&b"ab".repeat(400)[..], b"-c"].concat();
        let stopped = |last, rc| {
            let (calls, interrupt) = counting(last, rc);
            let mut context = MatchContext::new();
            context.set_interrupt(Some(interrupt));
            let result = run(SQUARE, &subject, &context).0;
            (result, calls.load(Ordering::Relaxed))
        };
        let (rc, calls) = stopped(u32::MAX, 0);
        assert_eq!(rc, PCRE2_ERROR_NOMATCH);
        assert!(calls > 50, "{calls}");
        assert_eq!(stopped(1, 1), (PCRE2_ERROR_CANCELLED, 1));
        assert_eq!(stopped(7, PCRE2_ERROR_TIMEOUT), (PCRE2_ERROR_TIMEOUT, 7));
        // No result passes for one of the matcher or for no match.
        for rc in [-1, -2, -47, -995, -999, i32::MIN, i32::MAX] {
            assert_eq!(stopped(3, rc), (PCRE2_ERROR_CANCELLED, 3));
        }
    }

    #[test]
    fn a_stop_inside_of_groups_and_assertions_ends_the_match() {
        // The required character comes after the part that can match.
        let subject = [&b"a".repeat(60)[..], b"-b"].concat();
        for pattern in [
            &br"(?:a?)*?(?:a|a)+b"[..],
            br"(?=(?:a|aa)+b)a",
            br"(?!(?:a|aa)+b)a-b",
            br"(?>(?:a|aa)+b)",
            br"((?:a|aa)+b|(?1)c)",
            br"(?:a|aa)+b(*SKIP)a|(?:a|aa)+c",
            br"(?(?=(?:a|aa)+b)a|b)",
        ] {
            let (calls, interrupt) = counting(5, PCRE2_ERROR_TIMEOUT);
            let mut context = MatchContext::new();
            context.set_interrupt(Some(interrupt));
            let rc = run(pattern, &subject, &context).0;
            let text = String::from_utf8_lossy(pattern);
            assert_eq!(rc, PCRE2_ERROR_TIMEOUT, "{text}");
            assert_eq!(calls.load(Ordering::Relaxed), 5, "{text}");
        }
    }

    #[test]
    fn the_other_limits_stay_exact_with_a_work_limit() {
        let subject = [&b"ab".repeat(40)[..], b"-abc"].concat();
        for limit in (1..400).chain([5_000, 10_000]) {
            let mut plain = MatchContext::new();
            plain.set_match_limit(limit);
            let mut metered = plain.clone();
            metered.set_work_limit(1 << 40);
            metered.set_interrupt(Some(counting(u32::MAX, 0).1));
            for pattern in [SQUARE, br"(?:a|b)*?-\w(b|c)c", br"\w+-(\w)+$"] {
                assert_eq!(
                    run(pattern, &subject, &metered),
                    run(pattern, &subject, &plain)
                );
            }
        }
    }
}
