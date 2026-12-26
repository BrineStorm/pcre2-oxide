//! Damages serialized patterns and runs every reader of compiled code on
//! what the decoder accepts. `pcre2fuzz --damage` runs it.
//!
//! The port checks the code of a deserialized pattern, and this fuzzer looks for code that passes the check and still makes
//! a reader panic or hang. The patterns and subjects come from
//! `tests/original_match.txt`. Each pattern is compiled in the chosen width,
//! serialized, and damaged a number of times at random places of the header
//! of its block, its table of names and its code, or by an opcode that
//! takes the place of another of the same length. A case that panics or
//! takes longer than the time limit is reported with the place of the panic
//! and the changes that lead to it.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, Once};
use std::time::Duration;

use pcre2_oxide::raw::internal::*;
use pcre2_oxide::raw::*;
use pcre2_oxide_jit::{JitError, JitExt};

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

// The note of the case that the thread runs, where the panic hook writes
// the place and the message of a panic. Each case has its own, so a thread
// of a hung case that panics later, or a case of another run at the same
// time, writes only to its own note.
// The initializer is const already, the lint misreads the macro.
thread_local! {
    #[allow(clippy::missing_const_for_thread_local)]
    static NOTE: RefCell<Option<Arc<Mutex<String>>>> = const { RefCell::new(None) };
}

/// Sets the panic hook once for the process. Panics of threads without a
/// note go to the hook before.
fn install_panic_notes() {
    static INSTALL: Once = Once::new();
    INSTALL.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let Some(note) = NOTE.with(|note| note.borrow().clone()) else {
                return previous(info);
            };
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
            let mut note = note.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            // A panic that `jit()` caught is the one to report.
            if note.is_empty() {
                *note = format!("{place} {message}");
            }
        }));
    });
}

/// Opcodes that a swap prefers. Each moves the position in the subject or
/// leaves a group in its own way, which damaged code can misuse.
const FAVOURED: [u8; 12] = [
    OP_REVERSE,
    OP_VREVERSE,
    OP_ACCEPT,
    OP_ASSERT_ACCEPT,
    OP_CLOSE,
    OP_RECURSE,
    OP_SET_SOM,
    OP_REF,
    OP_CREF,
    OP_COMMIT,
    OP_KETRMAX,
    OP_ASSERTBACK,
];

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
    // A callout that fails every other one.
    let mut with_callout = context.clone();
    with_callout.set_callout(Some(Arc::new(|block: &CalloutBlock<U>| {
        (block.current_position & 1) as i32
    })));
    for what in 0..=30 {
        let _ = pattern_info(code, what);
    }
    let _ = callout_enumerate(code, |_| 0);
    let _ = serialize_encode(&[code]);

    let re: RealCode<'_, U> = code.real_code();
    let mut out = Vec::new();
    let listing = Listing {
        code: re.code,
        name_table: re.name_table,
        name_entry_size: usize::from(re.name_entry_size),
        char_lists: re.char_lists,
        utf: re.overall_options & PCRE2_UTF != 0,
    };
    print_code(&mut out, &listing, true);
    show_info(&mut out, re, PatternModifiers::default());

    let name = widen::<U>(b"n", false);
    let replacement = widen::<U>(b"<$1${n}\\U$0>", false);
    for subject in subjects {
        let mut data = MatchData::from_pattern(code);
        // The second search can use what the pattern knows from the first.
        let _ = match_pattern(code, subject, 0, 0, &mut data, Some(&context));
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
        let start = subject.len().min(1);
        for options in [
            PCRE2_PARTIAL_SOFT | PCRE2_NOTEMPTY_ATSTART,
            PCRE2_ENDANCHORED,
            PCRE2_ANCHORED | PCRE2_NOTEMPTY,
        ] {
            let _ = match_pattern(code, subject, start, options, &mut small, Some(&context));
        }
        let _ = match_pattern(code, subject, 0, 0, &mut small, Some(&with_callout));
        let mut workspace = [0i32; 300];
        let mut data = MatchData::new(4);
        let rc = dfa_match(
            code,
            subject,
            0,
            PCRE2_PARTIAL_HARD,
            &mut data,
            Some(&with_callout),
            &mut workspace,
        );
        if rc == PCRE2_ERROR_PARTIAL {
            let _ = dfa_match(
                code,
                subject,
                0,
                PCRE2_PARTIAL_HARD | PCRE2_DFA_RESTART,
                &mut data,
                Some(&context),
                &mut workspace,
            );
        }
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

/// The items of the code of a pattern, each as the offset of its opcode in
/// the serialized block and the opcode. The code follows the header and the
/// table of names, and the opcode is the low byte of its code unit.
fn items<U: CodeUnit>(data: &[u8], re: RealCode<'_, U>) -> Vec<(usize, u8)> {
    let unit = (U::WIDTH / 8) as usize;
    let names = usize::from(re.name_count) * usize::from(re.name_entry_size);
    let start = HEADER_FIELDS.end + names * unit;
    let utf = re.overall_options & PCRE2_UTF != 0;
    let mut items = Vec::new();
    let mut pos = 0;
    while pos < re.code.len() {
        let op = reader::op(re.code, pos);
        let offset = start + pos * unit;
        // A layout that differs from the expected one gives no items.
        if data.get(BLOCK + offset) != Some(&op) {
            return Vec::new();
        }
        items.push((offset, op));
        if op == OP_END {
            break;
        }
        pos = reader::next_item(re.code, pos, utf);
    }
    items
}

/// An opcode of the same length as `op` in the table of lengths, often
/// one of the favoured ones.
fn swap_for<U: CodeUnit>(op: u8, rng: &mut Rng) -> Option<u8> {
    let length = U::OP_LENGTHS[usize::from(op)];
    let same = |&other: &u8| other != op && U::OP_LENGTHS[usize::from(other)] == length;
    let favoured: Vec<u8> = FAVOURED.iter().copied().filter(same).collect();
    if !favoured.is_empty() && rng.below(2) == 0 {
        return Some(favoured[rng.below(favoured.len())]);
    }
    let all: Vec<u8> = (0..OP_TABLE_LENGTH as u8).filter(same).collect();
    (!all.is_empty()).then(|| all[rng.below(all.len())])
}

/// Damages one serialized pattern. One case in three swaps the opcode of an
/// item of `items` for another of the same length. The others change 1 to
/// 3 bytes. The notes name the offsets in the block and the new bytes.
fn damage<U: CodeUnit>(data: &[u8], items: &[(usize, u8)], rng: &mut Rng) -> (Vec<u8>, String) {
    let mut bad = data.to_vec();
    let mut notes = String::new();
    if !items.is_empty() && rng.below(3) == 0 {
        let (offset, op) = items[rng.below(items.len())];
        if let Some(value) = swap_for::<U>(op, rng) {
            bad[BLOCK + offset] = value;
            notes.push_str(&format!(" {offset}={value:02x}"));
            return (bad, notes);
        }
    }
    let block = data.len().saturating_sub(BLOCK);
    for _ in 0..1 + rng.below(3) {
        // A place in the checked fields is drawn again, so that every
        // case has its change.
        let Some(offset) = (0..16)
            .map(|_| {
                if rng.below(4) == 0 || block <= HEADER_FIELDS.end {
                    HEADER_FIELDS.start + rng.below(HEADER_FIELDS.len())
                } else {
                    HEADER_FIELDS.end + rng.below(block - HEADER_FIELDS.end)
                }
            })
            .find(|offset| BLOCK + offset < bad.len() && !CHECKED_FIELDS.contains(offset))
        else {
            continue;
        };
        let at = BLOCK + offset;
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
    match settings.width {
        16 => run_width::<u16>(settings, corpus, None),
        32 => run_width::<u32>(settings, corpus, None),
        _ => run_width::<u8>(settings, corpus, Some(add_native)),
    }
}

/// Gives a pattern native code when the generator covers it. A panic of
/// the generator comes back as an error, which is a panic here again.
fn add_native(code: &Code<u8>) {
    if let Err(JitError::Codegen(why)) = code.jit() {
        panic!("{why}");
    }
}

/// How a case ended.
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Passed,
    /// The place and the message of the panic.
    Panic(String),
    Hang,
}

/// Runs a case in a thread of its own, so that a hang is found and the run
/// goes on past it.
fn run_case(case: impl FnOnce() + Send + 'static, time_limit: Duration) -> Outcome {
    install_panic_notes();
    let note = Arc::new(Mutex::new(String::new()));
    let own = Arc::clone(&note);
    let (sender, receiver) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name(String::from("damage case"))
        .spawn(move || {
            NOTE.with(|note| *note.borrow_mut() = Some(own));
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(case));
            let _ = sender.send(result.is_ok());
        });
    if spawned.is_err() {
        return Outcome::Panic(String::from("no thread for the case"));
    }
    match receiver.recv_timeout(time_limit) {
        Ok(true) => Outcome::Passed,
        Ok(false) | Err(mpsc::RecvTimeoutError::Disconnected) => {
            Outcome::Panic(note.lock().map(|l| l.clone()).unwrap_or_default())
        }
        Err(mpsc::RecvTimeoutError::Timeout) => Outcome::Hang,
    }
}

/// A run stops after this many hangs, whose threads go on spinning.
const MAX_HANGS: usize = 4;

fn run_width<U: CodeUnit + Send + Sync + 'static>(
    settings: &Settings,
    corpus: &str,
    native: Option<fn(&Code<U>)>,
) -> Report {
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
        let items = items(&data, code.real_code());
        let mut subjects: Vec<Vec<U>> = pattern
            .subjects
            .iter()
            .map(|s| widen::<U>(s, utf))
            .collect();
        subjects.push(widen::<U>(b"aB1 \n\xc4\x80x", utf));
        // The search for a fixed text of the pattern needs a longer one.
        subjects.push(widen::<U>(&b"aB1 \n\xc4\x80x-".repeat(11), utf));
        let subjects = Arc::new(subjects);
        for round in 0..settings.mutations {
            if index == settings.first && round < settings.first_round {
                continue;
            }
            let (bad, notes) = damage::<U>(&data, &items, &mut Rng::new(index, round));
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
            let subjects = Arc::clone(&subjects);
            // Making native code takes most of the time of a case.
            let native = native.filter(|_| round.is_multiple_of(4));
            let readers = move || {
                exercise(&code, &subjects);
                if let Some(add_native) = native {
                    add_native(&code);
                    exercise(&code, &subjects);
                }
            };
            match run_case(readers, settings.time_limit) {
                Outcome::Passed => {}
                Outcome::Panic(place) => {
                    report.panics += 1;
                    report.sites.entry(place).or_insert((0, case)).0 += 1;
                }
                Outcome::Hang => {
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
            let (bad, notes) = damage::<u8>(&data, &[], &mut Rng::new(7, round));
            assert!(!notes.is_empty());
            assert_eq!(bad.len(), data.len());
            for offset in CHECKED_FIELDS {
                assert_eq!(bad[BLOCK + offset], 0);
            }
            assert!(bad[..BLOCK + HEADER_FIELDS.start].iter().all(|&b| b == 0));
        }
    }

    #[test]
    fn swaps_find_every_item_and_keep_the_length() {
        let code = compile::<u16>(&widen(b"(a)(?<=b)\\1", false), 0, None).expect("code");
        let data = serialize_encode(&[&code]).expect("data");
        let items = items(&data, code.real_code());
        let ops: Vec<u8> = items.iter().map(|&(_, op)| op).collect();
        assert_eq!(ops.first(), Some(&OP_BRA));
        assert_eq!(ops.last(), Some(&OP_END));
        assert!(ops.contains(&OP_REVERSE) && ops.contains(&OP_REF));
        for round in 0..50 {
            let mut rng = Rng::new(1, round);
            let new = swap_for::<u16>(OP_REF, &mut rng).expect("an opcode");
            assert_eq!(
                u16::OP_LENGTHS[usize::from(new)],
                u16::OP_LENGTHS[usize::from(OP_REF)]
            );
        }
    }

    #[test]
    fn a_panic_of_a_case_is_reported_with_its_place() {
        let outcome = run_case(|| panic!("probe of the report"), Duration::from_secs(60));
        match outcome {
            Outcome::Panic(place) => {
                assert!(place.contains("damage.rs") && place.contains("probe of the report"))
            }
            other => panic!("{other:?}"),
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
            assert!(report.refused > 0 && report.refused < report.cases);
            assert_eq!(report.panics + report.hangs.len(), 0);
        }
    }
}
