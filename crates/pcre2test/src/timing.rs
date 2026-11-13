//! The timing of `-t`, `-tm`, `-T` and `-TM`, after `clock()` of the C
//! library that the original uses.

use std::sync::OnceLock;
use std::time::Instant;

/// The repeats when the option gives no number, `LOOPREPEAT`.
pub(crate) const LOOPREPEAT: i32 = 500_000;

/// The ticks of `clock()` in a second, `CLOCKS_PER_SEC`: 1000 in the C
/// library of Windows and a million in the ones of POSIX systems.
const CLOCKS_PER_SEC: u64 = if cfg!(windows) { 1000 } else { 1_000_000 };

/// The ticks since the first call.
pub(crate) fn clock() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    let elapsed = START.get_or_init(Instant::now).elapsed();
    let ticks = elapsed.as_micros() * u128::from(CLOCKS_PER_SEC) / 1_000_000;
    u64::try_from(ticks).unwrap_or(u64::MAX)
}

/// The microseconds of one repeat, as the original computes them.
pub(crate) fn microseconds(ticks: u64, repeats: i32) -> f64 {
    ((1_000_000 / CLOCKS_PER_SEC) as f64 * ticks as f64) / f64::from(repeats)
}

/// What a run measures.
#[derive(Debug, Default)]
pub(crate) struct Timing {
    /// The counts are ints, as in the original, where `-t` with a count
    /// above `INT_MAX` makes them negative.
    pub timeit: i32,
    pub timeitm: i32,
    pub show_totals: bool,
    pub total_compile_time: u64,
    pub total_match_time: u64,
}

impl Timing {
    /// The lines of the totals at the end of a run, each of which the
    /// original prints in the colour of measures.
    pub(crate) fn totals(&self) -> Vec<String> {
        let mut lines = vec![String::from("--------------------------------------\n")];
        let mut pad = "";
        if self.timeit > 0 {
            let compile = microseconds(self.total_compile_time, self.timeit);
            lines.push(format!("Total compile time {compile:8.2} microseconds\n"));
            pad = "  ";
        }
        let matching = microseconds(self.total_match_time, self.timeitm);
        lines.push(format!(
            "Total match time {pad}{matching:8.2} microseconds\n"
        ));
        lines
    }
}
