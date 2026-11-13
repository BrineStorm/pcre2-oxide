//! Damages serialized patterns and runs every reader of compiled code on
//! what the decoder accepts. `pcre2fuzz --damage` runs it.
//!
//! The original trusts the code of a deserialized pattern. The port checks
//! it, and this fuzzer looks for code that passes the check and still makes
//! a reader panic or hang. The patterns and subjects come from
//! `tests/original_match.txt`. Each pattern is compiled in the chosen width,
//! serialized, and damaged a number of times at random places of the header
//! of its block, its table of names and its code. A case that panics or
//! takes longer than the time limit is reported with the place of the panic
//! and the changes that lead to it.

use std::collections::BTreeMap;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pcre2_rs::internal::RealCode;
use pcre2_rs::*;

use crate::info::{show_info, PatternModifiers};
use crate::printint::{print_code, Listing};

/// The size of the header of serialized data and of the character tables
/// that follow it. The block of the first pattern starts after them.
const BLOCK: usize = 16 + 1088;
/// The fields of the header of a block that the decoder checks first, its
/// size, the offset of its code and the magic number. Damage there only
/// tests that check.
const CHECKED_FIELDS: std::ops::Range<usize> = 72..92;
/// The fields of the header after the pointers and before the names.
const HEADER_FIELDS: std::ops::Range<usize> = 88..152;

/// The place of the last panic, which the panic hook writes.
static LOCATION: Mutex<String> = Mutex::new(String::new());

/// What to run, from the arguments after `--damage`.
pub struct Settings {
    pub corpus: String,
    pub width: u32,
    pub mutations: usize,
    /// Every `step`-th pattern of the corpus is damaged.
    pub step: usize,
    /// The first pattern and its first round, to go on after a case.
    pub first: usize,
    pub first_round: usize,
    /// A case that takes longer is a hang.
    pub time_limit: Duration,
}

impl Settings {
    /// `<corpus> [width] [mutations] [step] [first] [first round] [seconds]`.
    pub fn parse(args: &[String]) -> Option<Settings> {
        let number = |at: usize, default: usize| -> Option<usize> {
            args.get(at).map_or(Some(default), |text| text.parse().ok())
        };
        let width = u32::try_from(number(1, 8)?).ok()?;
        if ![8, 16, 32].contains(&width) {
            return None;
        }
        Some(Settings {
            corpus: args.first()?.clone(),
            width,
            mutations: number(2, 20)?,
            step: number(3, 1)?.max(1),
            first: number(4, 0)?,
            first_round: number(5, 0)?,
            time_limit: Duration::from_secs(u64::try_from(number(6, 20)?).ok()?),
        })
    }
}

/// A small generator of random numbers that the case number fixes, so that
/// a case can be run again.
struct Rng(u64);

impl Rng {
    fn new(index: usize, round: usize) -> Rng {
        let seed = (index as u64)
            .wrapping_mul(1000)
            .wrapping_add(round as u64)
            .wrapping_mul(0x2545_f491_4f6c_dd1d);
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15 ^ seed);
        rng.next();
        rng.next();
        rng
    }

    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len() / 2)
        .filter_map(|i| u8::from_str_radix(text.get(2 * i..2 * i + 2)?, 16).ok())
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The units of a string of the corpus in the width of `U`. With UTF the
/// characters are encoded again, otherwise each byte becomes a unit.
fn widen<U: CodeUnit>(bytes: &[u8], utf: bool) -> Vec<U> {
    if U::WIDTH == 8 || !utf {
        return bytes.iter().map(|&b| U::from_u32(u32::from(b))).collect();
    }
    let text = String::from_utf8_lossy(bytes);
    if U::WIDTH == 16 {
        text.encode_utf16()
            .map(|unit| U::from_u32(u32::from(unit)))
            .collect()
    } else {
        text.chars().map(|c| U::from_u32(u32::from(c))).collect()
    }
}

/// A pattern of the corpus with up to two of its subjects.
struct Pattern {
    options: u32,
    text: Vec<u8>,
    subjects: Vec<Vec<u8>>,
}

fn read_corpus(text: &str) -> Vec<Pattern> {
    let mut patterns: Vec<Pattern> = Vec::new();
    for line in text.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        match fields[0] {
            "P" => {
                if let Some(options) = fields.get(1).and_then(|o| u32::from_str_radix(o, 16).ok()) {
                    patterns.push(Pattern {
                        options,
                        text: unhex(fields.get(2).copied().unwrap_or("")),
                        subjects: Vec::new(),
                    });
                }
            }
            "S" => {
                let subject = unhex(fields.get(3).copied().unwrap_or(""));
                if let Some(pattern) = patterns.last_mut() {
                    if pattern.subjects.len() < 2 && !pattern.subjects.contains(&subject) {
                        pattern.subjects.push(subject);
                    }
                }
            }
            _ => {}
        }
    }
    patterns
}

/// Runs everything that reads the code of a pattern.
fn exercise<U: CodeUnit>(code: &Code<U>, subjects: &[Vec<U>]) {
    let mut context = MatchContext::<U>::default();
    context.set_match_limit(3000);
    context.set_depth_limit(300);
    context.set_heap_limit(2000);
    for what in 0..=30 {
        let _ = pattern_info(code, what);
    }
    let _ = callout_enumerate(code, |_| 0);
    let _ = serialize_encode(&[code]);

    let re: &RealCode<U> = code.real_code();
    let mut out = Vec::new();
    let listing = Listing {
        code: &re.code,
        name_table: &re.name_table,
        name_entry_size: usize::from(re.name_entry_size),
        char_lists: &re.char_lists,
        utf: re.overall_options & PCRE2_UTF != 0,
    };
    print_code(&mut out, &listing, true);
    show_info(&mut out, re, PatternModifiers::default());

    let name = widen::<U>(b"n", false);
    let replacement = widen::<U>(b"<$1${n}\\U$0>", false);
    for subject in subjects {
        let mut data = MatchData::from_pattern(code);
        let rc = match_pattern(code, subject, 0, 0, &mut data, Some(&context));
        if rc >= 0 {
            for n in 0..4 {
                let _ = substring_get_bynumber(&data, code, subject, n);
            }
            let _ = substring_list_get(&data, subject);
            let _ = substring_get_byname(&data, code, subject, &name);
        }
        let _ = substring_number_from_name(code, &name);
        let _ = substring_nametable_scan(code, &name);
        let mut small = MatchData::new(1);
        let _ = match_pattern(
            code,
            subject,
            subject.len().min(1),
            PCRE2_PARTIAL_SOFT | PCRE2_NOTEMPTY_ATSTART,
            &mut small,
            Some(&context),
        );
        let mut workspace = [0i32; 300];
        let mut data = MatchData::new(4);
        let _ = dfa_match(
            code,
            subject,
            0,
            PCRE2_PARTIAL_HARD,
            &mut data,
            Some(&context),
            &mut workspace,
        );
        let mut buffer = vec![U::from_u32(0); 256];
        let mut length = 0;
        let _ = substitute(
            code,
            subject,
            0,
            PCRE2_SUBSTITUTE_GLOBAL | PCRE2_SUBSTITUTE_EXTENDED | PCRE2_SUBSTITUTE_UNKNOWN_UNSET,
            None,
            Some(&context),
            &replacement,
            &mut buffer,
            &mut length,
        );
    }
}

/// Damages one serialized pattern, at 1 to 3 places. The notes name the
/// offsets in the block and the new bytes.
fn damage(data: &[u8], rng: &mut Rng) -> (Vec<u8>, String) {
    let mut bad = data.to_vec();
    let mut notes = String::new();
    let block = data.len().saturating_sub(BLOCK);
    for _ in 0..1 + rng.below(3) {
        let offset = if rng.below(4) == 0 || block <= HEADER_FIELDS.end {
            HEADER_FIELDS.start + rng.below(HEADER_FIELDS.len())
        } else {
            HEADER_FIELDS.end + rng.below(block - HEADER_FIELDS.end)
        };
        let at = BLOCK + offset;
        if at >= bad.len() || CHECKED_FIELDS.contains(&offset) {
            continue;
        }
        let value = match rng.below(4) {
            0 => rng.below(256) as u8,
            1 => rng.below(0xb0) as u8,
            2 => bad[at] ^ (1 << rng.below(8)),
            _ => bad[at].wrapping_add(1 + rng.below(3) as u8),
        };
        bad[at] = value;
        notes.push_str(&format!(" {offset}={value:02x}"));
    }
    (bad, notes)
}

/// The counts of a run and the places where readers failed, each with its
/// count and its first case.
#[derive(Default)]
pub struct Report {
    pub cases: usize,
    pub refused: usize,
    pub panics: usize,
    pub hangs: Vec<String>,
    pub sites: BTreeMap<String, (usize, String)>,
}

/// Damages the patterns of the corpus in the width of the settings.
pub fn run(settings: &Settings, corpus: &str) -> Report {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(|info| {
        let place = info
            .location()
            .map_or(String::from("?"), |l| format!("{}:{}", l.file(), l.line()));
        let payload = info.payload();
        let message = payload
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_default();
        let message: String = message.chars().take(60).collect();
        if let Ok(mut location) = LOCATION.lock() {
            *location = format!("{place} {message}");
        }
    }));
    let report = match settings.width {
        16 => run_width::<u16>(settings, corpus),
        32 => run_width::<u32>(settings, corpus),
        _ => run_width::<u8>(settings, corpus),
    };
    std::panic::set_hook(previous);
    report
}

/// A run stops after this many hangs, whose threads go on spinning.
const MAX_HANGS: usize = 4;

fn run_width<U: CodeUnit + Send + Sync + 'static>(settings: &Settings, corpus: &str) -> Report {
    let mut report = Report::default();
    for (index, pattern) in read_corpus(corpus).iter().enumerate() {
        if index % settings.step != 0 || index < settings.first {
            continue;
        }
        let utf = pattern.options & PCRE2_UTF != 0;
        let Ok(code) = compile(&widen::<U>(&pattern.text, utf), pattern.options, None) else {
            continue;
        };
        let Ok(data) = serialize_encode(&[&code]) else {
            continue;
        };
        let mut subjects: Vec<Vec<U>> = pattern
            .subjects
            .iter()
            .map(|s| widen::<U>(s, utf))
            .collect();
        subjects.push(widen::<U>(b"aB1 \n\xc4\x80x", utf));
        let subjects = Arc::new(subjects);
        for round in 0..settings.mutations {
            if index == settings.first && round < settings.first_round {
                continue;
            }
            let (bad, notes) = damage(&data, &mut Rng::new(index, round));
            let case = format!(
                "#{index} round {round} options {:x} pattern {} changes{notes}",
                pattern.options,
                hex(&pattern.text)
            );
            report.cases += 1;
            let Ok(mut codes) = serialize_decode::<U>(&bad, 1) else {
                report.refused += 1;
                continue;
            };
            let Some(code) = codes.pop() else {
                report.refused += 1;
                continue;
            };
            // The readers run in a thread of their own, so that a hang is
            // found and the run goes on past it.
            let (sender, receiver) = mpsc::channel();
            let subjects = Arc::clone(&subjects);
            std::thread::spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    exercise(&code, &subjects)
                }));
                let _ = sender.send(result.is_ok());
            });
            match receiver.recv_timeout(settings.time_limit) {
                Ok(true) => {}
                Ok(false) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                    report.panics += 1;
                    let place = LOCATION.lock().map(|l| l.clone()).unwrap_or_default();
                    report.sites.entry(place).or_insert((0, case)).0 += 1;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    report.hangs.push(case);
                    if report.hangs.len() >= MAX_HANGS {
                        return report;
                    }
                }
            }
        }
    }
    report
}

impl Report {
    /// The counts on the first line, then each hang and each place of a
    /// panic with its first case.
    pub fn text(&self) -> String {
        let mut text = format!(
            "cases {} refused {} panics {} hangs {} sites {}\n",
            self.cases,
            self.refused,
            self.panics,
            self.hangs.len(),
            self.sites.len()
        );
        for case in &self.hangs {
            text.push_str(&format!("  hang {case}\n"));
        }
        for (place, (count, case)) in &self.sites {
            text.push_str(&format!("{count:6} {place}\n       {case}\n"));
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widening_encodes_characters_again_with_utf() {
        assert_eq!(widen::<u16>(b"a\xc4\x80", true), [0x61, 0x100]);
        assert_eq!(widen::<u16>(b"a\xc4\x80", false), [0x61, 0xc4, 0x80]);
        assert_eq!(widen::<u32>("\u{10000}".as_bytes(), true), [0x10000]);
        assert_eq!(widen::<u16>("\u{10000}".as_bytes(), true), [0xd800, 0xdc00]);
    }

    #[test]
    fn damage_leaves_the_checked_fields_and_stays_in_the_block() {
        let data = vec![0u8; BLOCK + 400];
        for round in 0..200 {
            let (bad, _) = damage(&data, &mut Rng::new(7, round));
            assert_eq!(bad.len(), data.len());
            for offset in CHECKED_FIELDS {
                assert_eq!(bad[BLOCK + offset], 0);
            }
            assert!(bad[..BLOCK + HEADER_FIELDS.start].iter().all(|&b| b == 0));
        }
    }

    #[test]
    fn a_small_run_finds_no_panic_in_any_width() {
        // (a+)(?<n>b)\1|c* and, with UTF, (\x{100}|b)(\p{L}+).
        let corpus = "P 0 28612b29283f3c6e3e62295c317c632a\nS 0 0 616162616163\n\
                      P 80000 28c4807c6229285c707b4c7d2b29\nS 0 0 c48062\n";
        for width in [8, 16, 32] {
            let settings = Settings {
                corpus: String::new(),
                width,
                mutations: 100,
                step: 1,
                first: 0,
                first_round: 0,
                time_limit: Duration::from_secs(60),
            };
            let report = run(&settings, corpus);
            // The panic hook of the run keeps the message of a failed
            // assertion, so the report goes to the output first.
            println!("width {width}: {}", report.text());
            assert_eq!(report.cases, 200);
            assert!(report.refused < report.cases);
            assert_eq!(report.panics + report.hangs.len(), 0);
        }
    }
}
