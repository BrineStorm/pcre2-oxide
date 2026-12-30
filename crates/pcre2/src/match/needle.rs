//! The text that every match of a pattern has, such as the `ms` of `\d+ms`.
//! The original knows the last code unit of such a text alone. A search for
//! all of it rules out a subject without it at once, and where it is found,
//! the items before it tell how far to the left of it a match can start.
//!
//! A pattern with a choice, such as `ERROR|FATAL`, has one text for each of
//! its branches. A subject without any of them has no match. This is known
//! before a search is set up, which costs more than the look at a short
//! subject.
//!
//! A pattern that begins with a lookbehind, such as `(?<=worker-)\d+`, can
//! have its text before the start of a match. Each start is then right after
//! the text.
//!
//! The starts that this passes are ones whose try finds no match. A try can
//! also end with an error of a limit, so the text is used only when the
//! count of the frames of a try cannot come to a limit. This leaves out a
//! pattern with a group that repeats without a count. A recursion, a script
//! run, a verb and a callout have effects of their own, and a pattern with
//! one of them is searched as in the original.

use super::engine::{Frames, Matcher};
use super::StartSubject;
use crate::code_unit::CodeUnit;
use crate::compile::RealCode;
use crate::find::find_text;
use crate::internal::*;
use crate::match_data::{Results, WORD_BYTES};
use crate::reader::{group_end, imm2, link, next_item, op, unit};
use crate::ucd::ucd_othercase;
use crate::xclass::class_matches;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

/// The most code units of the text that are kept, and the least that are
/// worth a search. The search for a single one is in `StartUnits`.
const MOST: usize = 16;
const LEAST: usize = 2;

/// The code units that a search passes before it looks for a text that the
/// pattern can keep, and for one that serves this search alone. The look
/// costs as much as some failed tries.
const UNITS_FIRST: usize = 32;
const UNITS_ALONE: usize = 1024;

/// The code units of the subject for each one of the pattern before a search
/// that keeps no text looks for it.
const UNITS_FOR_CODE: usize = 4;

/// A hunt that passes fewer starts than `FEW_PASSED`, and lasts for fewer
/// than `FEW_STARTS`, costs as much as the tries that it saves. The search
/// then tries some starts without the text, twice as many each time up to
/// `MOST_TRIES`, or up to a try of more than `LONG_TRY` frames or code units.
const FEW_PASSED: usize = 3;
const FEW_STARTS: usize = 16;
const MOST_TRIES: usize = 64;
const LONG_TRY: usize = 64;

/// The longest rest of a subject that an anchored search looks through. Its
/// tries do not depend on the length, and many of them can start in one
/// subject.
pub(super) const MOST_ANCHORED: usize = 512;

/// The most repeats without a count of a pattern that uses its needle.
const MAX_REPEATS: u32 = 8;

/// The most texts of a pattern with a choice, and the most groups inside
/// each other that are looked at for them.
const MOST_TEXTS: usize = 4;
const MOST_DEPTH: usize = 4;

/// The code units that are searched for one of several texts after another.
const PART: usize = 512;

/// The texts of a pattern. A match has one of them at least.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Needle {
    texts: Texts,
    cost: Cost,
}

/// A single text takes no memory, as a search can look for one of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Texts {
    One(Text),
    Several(Vec<Text>),
}

impl Texts {
    fn all(&self) -> &[Text] {
        match self {
            Texts::One(text) => std::slice::from_ref(text),
            Texts::Several(texts) => texts,
        }
    }

    /// The length of the shortest text.
    fn least(&self) -> usize {
        self.all().iter().map(|text| text.len).min().unwrap_or(0)
    }
}

/// Characters in a row and what the pattern has before them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Text {
    units: [u8; MOST],
    len: usize,
    before: Before,
    /// The text ends where the match starts, and `before` has nothing.
    behind: bool,
}

/// The place where a pattern keeps its texts. A pattern that is used once on
/// a short subject does not look for them. A search looks when it has passed
/// `UNITS_FIRST` code units, and so does the second one without a match.
#[derive(Default)]
pub struct Place {
    needle: OnceLock<Option<Needle>>,
    /// A search had no match.
    failed: AtomicBool,
    /// The latest search had no match. This decides the order of the work
    /// alone and never a result.
    missed: AtomicBool,
    /// The latest look before a search found a text. It decides the order
    /// of the work alone, too.
    vain: AtomicBool,
}

impl Place {
    /// The texts, once a search has looked for them and found some.
    #[inline(always)]
    pub(super) fn known(&self) -> Option<&Needle> {
        self.needle.get().and_then(Option::as_ref)
    }

    /// The texts for a look before the search, which pays only when there is
    /// no match. The search before this one tells what to expect.
    #[inline(always)]
    pub(super) fn expected(&self) -> Option<&Needle> {
        self.known().filter(|_| self.missed.load(Ordering::Relaxed))
    }

    /// Whether a look before native code pays on this subject. That code
    /// fails so soon that looks in vain cost more than they save. After one,
    /// only about each eighth subject has a look, which its content picks,
    /// so that threads with one pattern share no count.
    pub(super) fn looks_before_native<U: CodeUnit>(&self, subject: &[U]) -> bool {
        const ONE_IN: usize = 8;
        !self.vain.load(Ordering::Relaxed)
            || subject
                .get(subject.len() / 2)
                .is_some_and(|unit| (unit.to_u32() as usize + subject.len()).is_multiple_of(ONE_IN))
    }

    /// Takes note of what a look before a search found.
    pub(super) fn note_look(&self, vain: bool) {
        if self.vain.load(Ordering::Relaxed) != vain {
            self.vain.store(vain, Ordering::Relaxed);
        }
    }

    /// Takes note of a search with a match. The look before it was not in
    /// vain for a pattern whose text is rare.
    #[inline(always)]
    pub(super) fn note_match(&self) {
        if self.missed.load(Ordering::Relaxed) {
            self.missed.store(false, Ordering::Relaxed);
            self.note_look(false);
        }
    }

    /// The texts, which this looks for when no search did.
    pub(crate) fn look<U: CodeUnit>(&self, re: &RealCode<'_, U>) -> Option<&Needle> {
        self.needle.get_or_init(|| Needle::of(re, 0)).as_ref()
    }

    /// Takes note of a search without a match in a subject of a length.
    #[inline(always)]
    pub(super) fn note<U: CodeUnit>(&self, re: &RealCode<'_, U>, length: usize) {
        if !self.missed.load(Ordering::Relaxed) {
            self.missed.store(true, Ordering::Relaxed);
        }
        if length >= UNITS_FIRST && self.needle.get().is_none() {
            self.note_first(re);
        }
    }

    #[cold]
    #[inline(never)]
    fn note_first<U: CodeUnit>(&self, re: &RealCode<'_, U>) {
        // A pattern without the optimizations of the start keeps nothing.
        if re.optimization_flags & PCRE2_OPTIM_START_OPTIMIZE != 0
            && self.failed.swap(true, Ordering::Relaxed)
        {
            self.look(re);
        }
    }
}

/// What a match has from its start up to the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Before {
    /// The code units that it can have. The bits from 128 on stand for the
    /// larger ones too.
    map: [u8; 32],
    /// The least count of its code units.
    least: usize,
    /// It has a repeat without a count, which makes a failed try long.
    long: bool,
}

/// The parts of a bound on the frames that one try makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cost {
    /// The items of the pattern, each of which makes one frame at most on
    /// the way to any place of the match.
    items: u64,
    /// The product of the choices with a count.
    choices: u64,
    /// The repeats without a count that share the subject after the start,
    /// and the ones in assertions, each of which can go over all of it.
    repeats: u32,
    ahead: u32,
}

impl Cost {
    /// Reads the whole pattern. Gives nothing for one with an item that has
    /// no such bound or an effect that a skipped try would not have.
    fn of<U: CodeUnit>(code: &[U], utf: bool) -> Option<Cost> {
        let mut cost = Cost {
            items: 1,
            choices: 1,
            repeats: 0,
            ahead: 0,
        };
        let mut at = 0;
        let mut assertion = 0;
        loop {
            let c = op(code, at);
            let next = next_item(code, at, utf);
            let mut times = 1;
            match c {
                OP_END => return Some(cost),
                OP_RECURSE | OP_CALLOUT | OP_CALLOUT_STR | OP_SCRIPT_RUN | OP_ASSERT_SCS
                | OP_KETRMAX | OP_KETRMIN | OP_KETRPOS | OP_BRAPOS | OP_CBRAPOS | OP_SBRAPOS
                | OP_SCBRAPOS | OP_BRAPOSZERO => return None,
                OP_MARK..=OP_CLOSE => return None,
                OP_ASSERT..=OP_ASSERTBACK_NA => assertion = assertion.max(group_end(code, at)?),
                OP_ALT | OP_BRAZERO | OP_BRAMINZERO => times = 2,
                OP_VREVERSE => {
                    let least = imm2(code, at + 1);
                    let most = imm2(code, at + 1 + U::IMM2_SIZE);
                    times = u64::from(most.saturating_sub(least)) + 1;
                }
                _ => {
                    if let Some(repeat) = Repeat::at(code, at) {
                        match repeat.most {
                            _ if repeat.possessive => {}
                            Some(most) => times = u64::from(most.saturating_sub(repeat.least)) + 1,
                            None if at < assertion => cost.ahead += 1,
                            None => cost.repeats += 1,
                        }
                    }
                }
            }
            cost.items += 1;
            cost.choices = cost.choices.saturating_mul(times);
            // Damaged code can have an item without a length.
            if next <= at || cost.repeats + cost.ahead > MAX_REPEATS {
                return None;
            }
            at = next;
        }
    }

    /// Whether a try with `room` code units after its start makes fewer
    /// frames than `limit`. Repeats that share the subject divide it among
    /// them, so their choices are the ways to do that.
    fn below(&self, limit: u32, room: usize) -> bool {
        // A product that is cut to 64 bits stays above the limit, as no
        // divisor is larger than `MAX_REPEATS`.
        let limit = u64::from(limit);
        let room = room as u64;
        let mut frames = self.items.saturating_mul(self.choices);
        for i in 1..=u64::from(self.repeats) {
            if frames >= limit {
                return false;
            }
            frames = frames.saturating_mul(room + i).div_ceil(i);
        }
        for _ in 0..self.ahead {
            if frames >= limit {
                return false;
            }
            frames = frames.saturating_mul(room + 1);
        }
        frames < limit
    }
}

/// The counts of a repeat of one item.
struct Repeat {
    least: u32,
    /// Nothing for a repeat without a limit.
    most: Option<u32>,
    possessive: bool,
}

/// The opcodes of a repeat for each kind of item, from `OP_STAR` to
/// `OP_POSUPTO`.
const KINDS: u8 = OP_STARI - OP_STAR;

impl Repeat {
    /// Reads the repeat at an index, which for a class and a back reference
    /// is an item after it.
    fn at<U: CodeUnit>(code: &[U], at: usize) -> Option<Repeat> {
        let c = op(code, at);
        let count = || imm2(code, at + 1);
        let (least, most) = match c {
            OP_STAR..=OP_TYPEPOSUPTO => match OP_STAR + (c - OP_STAR) % KINDS {
                OP_STAR | OP_MINSTAR | OP_POSSTAR => (0, None),
                OP_PLUS | OP_MINPLUS | OP_POSPLUS => (1, None),
                OP_QUERY | OP_MINQUERY | OP_POSQUERY => (0, Some(1)),
                OP_EXACT => (count(), Some(count())),
                _ => (0, Some(count())),
            },
            OP_CRSTAR | OP_CRMINSTAR | OP_CRPOSSTAR => (0, None),
            OP_CRPLUS | OP_CRMINPLUS | OP_CRPOSPLUS => (1, None),
            OP_CRQUERY | OP_CRMINQUERY | OP_CRPOSQUERY => (0, Some(1)),
            OP_CRRANGE | OP_CRMINRANGE | OP_CRPOSRANGE => {
                let most = imm2(code, at + 1 + U::IMM2_SIZE);
                (count(), (most != 0).then_some(most))
            }
            _ => return None,
        };
        let possessive = match c {
            OP_STAR..=OP_TYPEPOSUPTO => (c - OP_STAR) % KINDS >= OP_POSSTAR - OP_STAR,
            _ => c >= OP_CRPOSSTAR,
        };
        Some(Repeat {
            least,
            most,
            possessive,
        })
    }
}

impl Before {
    const NOTHING: Before = Before {
        map: [0; 32],
        least: 0,
        long: false,
    };

    fn has(&self, c: u32) -> bool {
        let c = c.min(255);
        self.map[(c / 8) as usize] & (1 << (c & 7)) != 0
    }

    fn has_all(&self) -> bool {
        self.map == [0xff; 32]
    }

    fn add(&mut self, c: u32) {
        match self.map.get_mut((c / 8) as usize) {
            Some(byte) if c < 128 => *byte |= 1 << (c & 7),
            _ => self.add_high(),
        }
    }

    /// Adds the code units from 128 on.
    fn add_high(&mut self) {
        self.map[16..].fill(0xff);
    }

    fn add_all(&mut self) {
        self.map = [0xff; 32];
    }

    /// Adds the code units below 128 that pass a test and all larger ones.
    fn add_if(&mut self, test: impl Fn(u32) -> bool) {
        for c in (0..128).filter(|&c| test(c)) {
            self.add(c);
        }
        self.add_high();
    }

    /// Adds what the item at an index can match once, or any count of times
    /// for a repeat. An item that is not known here can match anything.
    fn add_item<U: CodeUnit>(&mut self, re: &RealCode<'_, U>, at: usize, utf: bool) {
        let code = re.code;
        let c = op(code, at);
        let next = next_item(code, at, utf);
        // A repeat has the item after its opcode and count.
        let (kind, item) = match c {
            OP_STAR..=OP_TYPEPOSUPTO => {
                let counted = matches!(
                    OP_STAR + (c - OP_STAR) % KINDS,
                    OP_UPTO | OP_MINUPTO | OP_EXACT | OP_POSUPTO
                );
                let kind = match (c - OP_STAR) / KINDS {
                    0 => OP_CHAR,
                    1 => OP_CHARI,
                    2 => OP_NOT,
                    3 => OP_NOTI,
                    _ => OP_TYPESTAR,
                };
                (kind, at + 1 + usize::from(counted) * U::IMM2_SIZE)
            }
            _ => (c, at + 1),
        };
        let first = unit(code, item);
        match kind {
            OP_CHAR => {
                for i in item..next {
                    self.add(unit(code, i));
                }
            }
            // A character below 128 has its other cases there or among the
            // larger ones. The ones of a larger character can be letters
            // below 128.
            // The tables of a caller can have any pairs. The engine compares
            // the lower cases of a single character, and a repeat takes the
            // other case from its table.
            OP_CHARI => {
                let lower = |c: u32| re.tables.get(LCC_OFFSET + c as usize);
                let known = first < 256;
                self.add_if(|c| {
                    c == first
                        || known && lower(c) == lower(first)
                        || known && u32::from(re.tables[FCC_OFFSET + first as usize]) == c
                        || first < 128 && c == ucd_othercase(first)
                        || first >= 128 && c as u8 >= b'A'
                });
            }
            OP_NOT if first < 128 => self.add_if(|c| c != first),
            OP_TYPESTAR => self.add_type(re, item),
            OP_CLASS | OP_NCLASS | OP_XCLASS | OP_ECLASS => {
                let from = match kind {
                    OP_CLASS | OP_NCLASS => item,
                    _ => item + U::LINK_SIZE,
                };
                let data = code.get(from..next).unwrap_or_default();
                self.add_if(|c| class_matches(kind, c, data, re.char_lists, utf));
            }
            OP_NOT_DIGIT..=OP_VSPACE | OP_EXTUNI => self.add_type(re, at),
            // The text of a group that is in the map already, items that
            // match no text and the opcodes of groups.
            OP_REF | OP_DNREF | OP_END..=OP_NOT_WORD_BOUNDARY | OP_WORD_BOUNDARY => {}
            OP_NOT_UCP_WORD_BOUNDARY | OP_UCP_WORD_BOUNDARY | OP_EODN..=OP_CIRCM => {}
            OP_CRSTAR..=OP_CRPOSRANGE | OP_ALT..=OP_VREVERSE => {}
            OP_ASSERT..=OP_ASSERTBACK_NA | OP_ONCE | OP_BRA..=OP_BRAPOSZERO => {}
            OP_SKIPZERO | OP_DEFINE => {}
            _ => self.add_all(),
        }
    }

    /// Adds a type of characters such as `\d`.
    fn add_type<U: CodeUnit>(&mut self, re: &RealCode<'_, U>, at: usize) {
        let (bits, not) = match op(re.code, at) {
            c @ (OP_DIGIT | OP_NOT_DIGIT) => (CBIT_DIGIT, c == OP_NOT_DIGIT),
            c @ (OP_WHITESPACE | OP_NOT_WHITESPACE) => (CBIT_SPACE, c == OP_NOT_WHITESPACE),
            c @ (OP_WORDCHAR | OP_NOT_WORDCHAR) => (CBIT_WORD, c == OP_NOT_WORDCHAR),
            c @ (OP_PROP | OP_NOTPROP) => {
                let (ptype, value) = (op(re.code, at + 1), op(re.code, at + 2));
                return self.add_if(|unit| {
                    super::property::has_prop(unit, ptype, value)
                        .is_none_or(|has| has == (c == OP_PROP))
                });
            }
            OP_HSPACE => return self.add_if(|c| matches!(c, 0x09 | 0x20)),
            OP_VSPACE | OP_ANYNL => return self.add_if(|c| matches!(c, 0x0a..=0x0d)),
            _ => return self.add_all(),
        };
        let map = &re.tables[CBITS_OFFSET + bits..][..32];
        self.add_if(|c| (map[(c / 8) as usize] & (1 << (c & 7)) != 0) != not);
    }
}

/// The use of the text in one search. The search pays for one comparison at
/// each start until it has come to `until`.
pub(super) struct Seek {
    /// The start from which on the text has to be found, or found again.
    pub until: usize,
    /// The starts that are tried without the text after the last hunt.
    tries: usize,
    hunt: Option<Hunt>,
}

impl Seek {
    /// A search from `start`. One that counts its work gives the same count
    /// whether or not a search before it has found the text, so it does not
    /// read what the pattern keeps.
    #[inline(always)]
    pub fn new(place: Option<&Place>, start: usize, counts: bool, code_length: usize) -> Seek {
        let wait = match place.map(|place| place.needle.get().filter(|_| !counts)) {
            // A long try is worth a look at the text before it.
            Some(Some(Some(needle))) => match needle.texts.all() {
                [text] => usize::from(!text.before.long && !text.behind),
                _ => usize::MAX,
            },
            Some(Some(None)) => usize::MAX,
            Some(None) => UNITS_FIRST,
            None => UNITS_ALONE.max(code_length.saturating_mul(UNITS_FOR_CODE)),
        };
        Seek {
            until: start.saturating_add(wait),
            tries: 0,
            hunt: None,
        }
    }

    /// Notes the frames of a failed try and the code units that it passed,
    /// which a repeat may do in one frame. After a long one the search goes
    /// back to the text at once, without the tries that it left for later.
    #[inline(always)]
    pub fn note_try(&mut self, frames: u32, units: usize) {
        if self.tries > 0 && (frames as usize > LONG_TRY || units > LONG_TRY) {
            self.until = self.until.saturating_sub(self.tries);
            self.tries = 0;
        }
    }

    /// The next start from `start` on that can match, or nothing when there
    /// is none. A partial match can have a part of the text at the end, and
    /// is one of the searches that do not use the text.
    #[cold]
    #[inline(never)]
    pub fn next_start<U: CodeUnit, D: Frames + Results<U>>(
        &mut self,
        matcher: &mut Matcher<'_, U, D>,
        at: &StartSubject<'_, U>,
        place: Option<&Place>,
        start: usize,
        uses_text: bool,
    ) -> Option<usize> {
        let subject = at.subject.get(..at.end_subject)?;
        let hunt = match &mut self.hunt {
            Some(hunt) => hunt,
            none => {
                let own;
                let needle = match place {
                    _ if !uses_text || at.partial != 0 => None,
                    Some(place) => place.look(matcher.re),
                    None => {
                        // A search of its own has no use for several texts.
                        own = Needle::of(matcher.re, MOST_DEPTH);
                        own.as_ref()
                    }
                };
                let mb = &matcher.mb;
                let room = Room {
                    frames: mb.match_limit.min(mb.match_limit_depth),
                    heap: mb.heap_limit,
                    frame_words: matcher.frame_words,
                };
                // A search in fragments counts its tries over all of them.
                let length = at.subject.len();
                match needle.map(|needle| (needle.texts.all(), needle.fits(room, length))) {
                    Some((&[text], true)) => none.insert(Hunt { text, known: 0 }),
                    // Several texts do not tell the start of a match.
                    _ => {
                        self.until = usize::MAX;
                        return Some(start);
                    }
                }
            }
        };
        let lead = hunt.next_start(subject, start)?;
        let short = lead.start - start < FEW_PASSED && lead.until - start < FEW_STARTS;
        self.tries = if short {
            (2 * self.tries).clamp(1, MOST_TRIES)
        } else {
            0
        };
        self.until = lead.until.saturating_add(self.tries);
        matcher.passed(lead.passed);
        // The step after a failed try goes past the LF of a CRLF, so the CR
        // before it is the next start here.
        let back = lead.start > start && at.inside_crlf(lead.start);
        Some(lead.start - usize::from(back))
    }
}

/// The limits of a match, for `Needle::fits()`.
#[derive(Clone, Copy)]
pub(super) struct Room {
    pub frames: u32,
    pub heap: u32,
    pub frame_words: usize,
}

/// The search for the text in one subject.
struct Hunt {
    text: Text,
    /// The code units from the last start up to here are all ones that a
    /// match can have before the text.
    known: usize,
}

/// What a hunt gives.
struct Lead {
    /// The next start of a match that is possible.
    start: usize,
    /// The start from which on the next text has to be found.
    until: usize,
    /// The code units that were looked at.
    passed: usize,
}

impl Hunt {
    /// Looks for the first start from `start` on that has the text at a
    /// place where a match from it can have it. Gives nothing when none is
    /// left.
    fn next_start<U: CodeUnit>(&mut self, subject: &[U], mut start: usize) -> Option<Lead> {
        let text = self.text.units();
        if self.text.behind {
            let from = start.saturating_sub(text.len());
            let place = find_text(subject.get(from..)?, text)?;
            let start = from + place + text.len();
            return Some(Lead {
                start,
                until: start + 1,
                passed: place,
            });
        }
        let before = &self.text.before;
        let all = before.has_all();
        let mut passed = 0;
        let mut from = start.saturating_add(before.least);
        loop {
            let place = from + find_text(subject.get(from..)?, text)?;
            passed += place - from;
            if !all {
                let stop = start.max(self.known);
                let run = subject.get(stop..place).unwrap_or_default();
                let count = run
                    .iter()
                    .rev()
                    .take_while(|unit| before.has(unit.to_u32()))
                    .count();
                passed += count;
                if count < run.len() {
                    start = place - count;
                }
            }
            self.known = place;
            from = start.saturating_add(before.least);
            if from <= place {
                return Some(Lead {
                    start,
                    until: place - before.least + 1,
                    passed,
                });
            }
        }
    }
}

impl Needle {
    /// Finds the texts of a pattern. The groups at a depth of `MOST_DEPTH`
    /// are left out.
    pub(crate) fn of<U: CodeUnit>(re: &RealCode<'_, U>, depth: usize) -> Option<Needle> {
        let utf = re.overall_options & crate::consts::PCRE2_UTF != 0;
        // A match can go on inside a character after `\C`, so the place of
        // the text does not tell where it starts.
        if utf && U::WIDTH != 32 && re.flags & PCRE2_HASBKC != 0 {
            return None;
        }
        // Most patterns without a text end here, before the items are read
        // for their characters and the cost.
        let behind = Text::behind(re, utf);
        let texts = has_units(re.code, utf)
            .then(|| Self::texts(re, utf, 0, re.code.len(), depth))
            .flatten();
        let texts = match (texts, behind) {
            (Some(Texts::One(text)), Some(behind)) if text.worth() > behind.worth() => {
                Texts::One(text)
            }
            (_, Some(behind)) => Texts::One(behind),
            (texts, None) => texts?,
        };
        let cost = Cost::of(re.code, utf)?;
        Some(Needle { texts, cost })
    }

    /// The texts of the branches of a group that does not repeat.
    fn of_branches<U: CodeUnit>(
        re: &RealCode<'_, U>,
        utf: bool,
        mut branch: usize,
        depth: usize,
    ) -> Option<Texts> {
        let code = re.code;
        if depth == MOST_DEPTH || op(code, group_end(code, branch)?) != OP_KET {
            return None;
        }
        let mut texts = Vec::new();
        while op(code, branch) != OP_KET {
            let next = branch + link(code, branch + 1);
            let from = next_item(code, branch, utf);
            texts.extend_from_slice(Self::texts(re, utf, from, next, depth + 1)?.all());
            if texts.len() > MOST_TEXTS {
                return None;
            }
            branch = next;
        }
        Some(Texts::Several(texts))
    }

    /// The best text of the items from one index to another, or else the
    /// best texts of a group in them.
    fn texts<U: CodeUnit>(
        re: &RealCode<'_, U>,
        utf: bool,
        from: usize,
        to: usize,
        depth: usize,
    ) -> Option<Texts> {
        let code = re.code;
        let mut found = None;
        let mut choice: Option<Texts> = None;
        let mut text = Text::new(Before::NOTHING);
        let mut now = Before::NOTHING;
        let mut asserted = false;
        let mut at = from;
        while at < to {
            let c = op(code, at);
            let mut next = next_item(code, at, utf);
            match c {
                OP_END => break,
                OP_CHAR => {
                    if !(at + 1..next).all(|i| text.push(unit(code, i))) {
                        text.end(&mut found, now);
                    }
                    now.add_item(re, at, utf);
                    now.least += next - at - 1;
                    if text.len == 0 {
                        text.before = now;
                    }
                }
                // Items that match no text. A group of one branch that does
                // not repeat is passed item by item.
                OP_SOD..=OP_NOT_WORD_BOUNDARY | OP_WORD_BOUNDARY | OP_EODN..=OP_CIRCM => {}
                OP_NOT_UCP_WORD_BOUNDARY | OP_UCP_WORD_BOUNDARY | OP_KET => {}
                OP_BRA | OP_CBRA | OP_ONCE if op(code, at + link(code, at + 1)) == OP_KET => {}
                OP_ASSERT..=OP_ASSERTBACK_NA => {
                    let end = group_end(code, at).filter(|&end| end < to)?;
                    asserted |= has_group(code, at, end, utf);
                    next = next_item(code, end, utf);
                }
                _ => {
                    let mut end = next;
                    let mut least = 1;
                    match c {
                        OP_CLASS | OP_NCLASS | OP_XCLASS | OP_ECLASS | OP_REF | OP_DNREF
                        | OP_REFI | OP_DNREFI => {
                            // The item after it can have a repeat too.
                            let own = (OP_CRSTAR..=OP_CRPOSRANGE).contains(&op(code, next));
                            if let Some(repeat) = Repeat::at(code, next).filter(|_| own) {
                                next = next_item(code, next, utf);
                                least = repeat.least as usize;
                                now.long |= repeat.most.is_none();
                            }
                            if (OP_REF..=OP_DNREFI).contains(&c) {
                                least = 0;
                                now.long = true;
                            }
                        }
                        OP_BRAZERO | OP_BRAMINZERO | OP_SKIPZERO => {
                            end = group_end(code, next)?;
                            next = next_item(code, end, utf);
                            least = 0;
                            now.long = true;
                        }
                        OP_BRA..=OP_SCOND | OP_ONCE => {
                            if matches!(c, OP_BRA | OP_CBRA | OP_ONCE) && found.is_none() {
                                let texts = Self::of_branches(re, utf, at, depth);
                                if texts.as_ref().map(Texts::least)
                                    > choice.as_ref().map(Texts::least)
                                {
                                    choice = texts;
                                }
                            }
                            end = group_end(code, at)?;
                            next = next_item(code, end, utf);
                            least = 0;
                            now.long = true;
                        }
                        _ => {
                            if let Some(repeat) = Repeat::at(code, at) {
                                least = repeat.least as usize;
                                now.long |= repeat.most.is_none();
                            }
                        }
                    }
                    // Damaged code can have a link past its end.
                    if end > to {
                        return None;
                    }
                    let mut item = at;
                    while item < end {
                        now.add_item(re, item, utf);
                        // The group can be in an assertion, whose items are
                        // not in the map.
                        if asserted && (OP_REF..=OP_DNREFI).contains(&op(code, item)) {
                            now.add_all();
                        }
                        let after = next_item(code, item, utf);
                        if after <= item {
                            return None;
                        }
                        item = after;
                    }
                    now.least = now.least.saturating_add(least);
                    text.end(&mut found, now);
                }
            }
            if next <= at {
                return None;
            }
            at = next;
        }
        text.end(&mut found, now);
        found.map(Texts::One).or(choice)
    }

    /// Whether a search in a subject of a length may use the text under the
    /// limits of the match.
    #[inline]
    fn fits(&self, room: Room, length: usize) -> bool {
        let frame = (room.frame_words * WORD_BYTES) as u64;
        let heap = (self.cost.items + 2).saturating_mul(frame);
        heap <= u64::from(room.heap) * 1024 && self.cost.below(room.frames, length)
    }

    /// Whether a search of a subject finds no match, as none of the texts is
    /// there. The subject can have invalid UTF. Each part of it is searched
    /// for all texts before the next one, so that a text at hand ends the
    /// look.
    #[inline(never)]
    pub(super) fn rules_out<U: CodeUnit>(
        &self,
        subject: &[U],
        start: usize,
        anchored: bool,
        room: Room,
    ) -> bool {
        let rest = subject.get(start..).unwrap_or_default();
        if anchored && rest.len() > MOST_ANCHORED {
            return false;
        }
        let lacks = match self.texts.all() {
            [text] if text.behind => {
                let from = start.saturating_sub(text.len);
                find_text(subject.get(from..).unwrap_or_default(), text.units()).is_none()
            }
            [text] => find_text(rest, text.units()).is_none(),
            texts => (0..rest.len()).step_by(PART).all(|at| {
                texts.iter().all(|text| {
                    let end = rest.len().min(at + PART + text.len - 1);
                    find_text(&rest[at..end], text.units()).is_none()
                })
            }),
        };
        lacks && self.fits(room, subject.len())
    }
}

/// Whether a pattern has as many code units in its characters without a
/// repeat as a text needs.
fn has_units<U: CodeUnit>(code: &[U], utf: bool) -> bool {
    let (mut at, mut count) = (0, 0);
    while op(code, at) != OP_END {
        let next = next_item(code, at, utf);
        if op(code, at) == OP_CHAR {
            count += next.saturating_sub(at + 1);
        }
        if count >= LEAST {
            return true;
        }
        if next <= at {
            return false;
        }
        at = next;
    }
    false
}

/// Whether the items from one index to another have a capture group.
fn has_group<U: CodeUnit>(code: &[U], mut at: usize, end: usize, utf: bool) -> bool {
    while at < end {
        if matches!(op(code, at), OP_CBRA | OP_SCBRA | OP_CBRAPOS | OP_SCBRAPOS) {
            return true;
        }
        let next = next_item(code, at, utf);
        if next <= at {
            return true;
        }
        at = next;
    }
    false
}

impl Text {
    fn units(&self) -> &[u8] {
        &self.units[..self.len.min(MOST)]
    }

    fn new(before: Before) -> Text {
        Text {
            units: [0; MOST],
            len: 0,
            before,
            behind: false,
        }
    }

    /// The characters of a lookbehind at the start of the pattern, or the
    /// last ones when there are many. The lookbehind has one branch, which
    /// is these characters alone. A single code unit is worth a search too,
    /// as the search for the first one of a match does not see it.
    fn behind<U: CodeUnit>(re: &RealCode<'_, U>, utf: bool) -> Option<Text> {
        let code = re.code;
        let mut at = 0;
        // The groups around it have one branch and do not repeat.
        while matches!(op(code, at), OP_BRA | OP_CBRA | OP_ONCE) {
            if op(code, at + link(code, at + 1)) != OP_KET {
                return None;
            }
            at = next_item(code, at, utf);
        }
        if !matches!(op(code, at), OP_ASSERTBACK | OP_ASSERTBACK_NA) {
            return None;
        }
        let end = at + link(code, at + 1);
        at = next_item(code, at, utf);
        if op(code, end) != OP_KET || op(code, at) != OP_REVERSE {
            return None;
        }
        let count = imm2(code, at + 1);
        let mut text = Text::new(Before::NOTHING);
        let mut characters = 0;
        at = next_item(code, at, utf);
        while at < end && op(code, at) == OP_CHAR {
            let next = next_item(code, at, utf);
            for i in at + 1..next {
                if text.len == MOST {
                    text.units.copy_within(1.., 0);
                    text.len -= 1;
                }
                if !text.push(unit(code, i)) {
                    return None;
                }
            }
            characters += 1;
            at = next;
        }
        text.behind = true;
        (at == end && characters == count && text.len != 0).then_some(text)
    }

    /// How good a text is for a search. A longer one is better, and one that
    /// tells the start of a match is as good as one with a code unit more.
    fn worth(&self) -> usize {
        2 * self.len + usize::from(!self.before.has_all()) * 3 + usize::from(self.behind)
    }

    /// Adds a code unit when there is room for it.
    fn push(&mut self, unit: u32) -> bool {
        match (self.units.get_mut(self.len), u8::try_from(unit)) {
            (Some(place), Ok(unit)) => {
                *place = unit;
                self.len += 1;
                true
            }
            _ => false,
        }
    }

    /// Ends the text before an item that is no character.
    fn end(&mut self, found: &mut Option<Text>, now: Before) {
        if self.len >= LEAST && self.worth() > found.as_ref().map_or(0, Text::worth) {
            *found = Some(*self);
        }
        *self = Text::new(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::code_unit::skip_continuation;
    use crate::compile::{compile, Code, Compiled};
    use crate::consts::*;
    use crate::context::{CompileContext, MatchContext};
    use crate::match_data::MatchData;
    use crate::r#match::match_pattern;
    use crate::tables::Tables;
    use std::sync::Arc;

    fn needle(pattern: &str, options: u32) -> Option<Needle> {
        let code = compile(pattern.as_bytes(), options, None).unwrap();
        Needle::of(&code.real_code(), 0)
    }

    fn text_of(pattern: &str) -> Option<(String, usize, bool)> {
        let found = needle(pattern, 0)?;
        let text = String::from_utf8(found.texts.all()[0].units().to_vec()).unwrap();
        let before = found.texts.all()[0].before;
        assert_eq!(found.texts.all().len(), 1, "{pattern}");
        Some((text, before.least, before.has_all()))
    }

    #[test]
    fn finds_the_text_of_a_pattern() {
        for (pattern, text, least, all) in [
            (r"\d+ms", "ms", 1, false),
            (r"[[:alpha:]]+ in 7", " in 7", 1, false),
            (r"(\d)\1ms", "ms", 1, false),
            (r"^\d{4}-\d\d-\d\d .*reset$", "reset", 11, true),
            (r"NON[0-9]EXISTENT", "EXISTENT", 4, false),
            (r"(?<=worker-)\d+55\b", "worker-", 0, false),
            (r"(?<=r)\d+55\b", "55", 1, false),
            (r#"(?<=")[^"]+"#, "\"", 0, false),
            (r"((?>(?<=é=)\d))x", "é=", 0, false),
            (r"(?<=0123456789abcdefgh)\d", "23456789abcdefgh", 0, false),
            (r"a(?:bc)de\b f", "abcde f", 0, false),
            (r"\w(?:foo|bar)+?x{0,3}(?>abc)", "abc", 1, true),
            (r"[a-z]+abcdefghijklmnopqrst", "abcdefghijklmnop", 1, false),
        ] {
            let Some(found) = text_of(pattern) else {
                // A group that repeats without a count has no bound.
                assert!(pattern.contains(")+"), "{pattern}");
                continue;
            };
            assert_eq!(found, (text.to_string(), least, all), "{pattern}");
        }
        for pattern in [
            r"\d+m",
            r"abc|a",
            r"ab|cd|ef|gh|ij",
            r"(?:ab|cd)?",
            r"(?:ab|cd)*",
            r"(?:abc)?\d",
            r"\d(?!abc)x",
            r"\d+(?i)ms",
            r"\d+ms(*COMMIT)x",
            r"\d+ms(?C1)",
            r"\d+ms(?1)?(a)",
            r"(?:a|b)*ms",
            r"(*ACCEPT)\dms",
            r"(?<=ab|cd)\d",
            r"(?<=ab)x|\d",
            r"(?<=ab)?\d",
            r"(?<=a\d)\d",
            r"(?<=a{1,3})\d",
            r"(?<!ab)\d",
            r"(?i)(?<=ab)\d",
        ] {
            assert_eq!(text_of(pattern), None, "{pattern}");
        }
    }

    #[test]
    fn a_pattern_with_single_units_in_utf_keeps_no_text() {
        for (pattern, options, kept) in [
            (r"\Cx?ms", 0, true),
            (r"\Cx?ms", PCRE2_UTF, false),
            (r"\C{1,3}\X?b*?(\x{1f600})", PCRE2_UTF, false),
            (r"(?:\Cab|cd)", PCRE2_UTF, false),
            (r"(?<=ab)\C", PCRE2_UTF, false),
        ] {
            assert_eq!(needle(pattern, options).is_some(), kept, "{pattern}");
        }

        let code = compile(r"\C{1,3}\X?b*?(\x{1f600})".as_bytes(), PCRE2_UTF, None).unwrap();
        let mut data = MatchData::from_pattern(&code);
        let mut search = |subject: &str| {
            let rc = match_pattern(&code, subject.as_bytes(), 0, 0, &mut data, None);
            (rc, data.ovector()[..2].to_vec())
        };
        let first = search("\u{1f600}x11");
        assert_eq!(first, (2, vec![0, 4]));
        for _ in 0..3 {
            assert_eq!(search(&"a".repeat(100)).0, PCRE2_ERROR_NOMATCH);
        }
        assert_eq!(search("\u{1f600}x11"), first);
    }

    #[test]
    fn finds_a_text_of_each_branch() {
        for (pattern, texts) in [
            (r"ERROR|RAREHIT", &["ERROR", "RAREHIT"][..]),
            (r"(?<!\w)(?:abc|\d+ab)(?!\w)", &["abc", "ab"]),
            (r"\d(ab|x(?:cd|\wef))+?|gh", &[]),
            (r"\d(ab|x(?:cd|\wef))|gh", &["ab", "cd", "ef", "gh"]),
            (r"(?:ab|cd)(?>abc|cde)", &["abc", "cde"]),
            (r"(?:ab|cd)\d+xy", &["xy"]),
        ] {
            let found = needle(pattern, 0).map_or(Vec::new(), |needle| needle.texts.all().to_vec());
            let found: Vec<_> = found.iter().map(|text| text.units().to_vec()).collect();
            let texts: Vec<_> = texts.iter().map(|text| text.as_bytes().to_vec()).collect();
            assert_eq!(found, texts, "{pattern}");
        }
        let needle = needle("abc|xy", 0).unwrap();
        let room = Room {
            frames: 1000,
            heap: 1000,
            frame_words: 10,
        };
        for place in 0..1200 {
            let mut subject = vec![b'a'; 1200];
            assert!(needle.rules_out(&subject, 0, false, room));
            subject.splice(place..place, *b"xy");
            assert!(!needle.rules_out(&subject, place, false, room));
            assert!(needle.rules_out(&subject, place + 1, false, room));
        }
    }

    /// Numbers that look random and are the same on each run.
    struct Numbers(u64);

    impl Numbers {
        fn below(&mut self, limit: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 8) as usize % limit
        }

        fn some(&mut self, parts: &[&str], count: usize) -> String {
            (0..count).map(|_| parts[self.below(parts.len())]).collect()
        }
    }

    const PARTS: [&str; 54] = [
        "(?<=ab)",
        "(?<=é)",
        "((?<=ba1)a)",
        "ab",
        "ab",
        "ba",
        "a",
        "b",
        "é",
        "ab1",
        r"\d",
        r"\d+",
        r"\d*?",
        r"\w+",
        r"\w*+",
        ".",
        ".*",
        ".+?",
        r"\s",
        r"[a1]+",
        "[b1]",
        "[a-c]",
        r"(?:\1|b)",
        r"[^a]",
        r"[^b]{2,3}",
        r"[é\d]*",
        r"\W?",
        r"\b",
        r"\K",
        "$",
        "^",
        "(?=.*ab)",
        "(?!ab)",
        "(?<=a)",
        "(?<!1|ba)",
        "(a|b1)",
        r"(\w)",
        r"\1",
        r"(?i:k)",
        "(?i:é)",
        "(?:ab)?",
        "(?:a|1){2}",
        "(?>ab|a)",
        "x{2,}",
        "a{1,2}",
        r"\N",
        r"\R",
        r"\p{Ll}+",
        r"[^\W\d]",
        r"\X",
        r"(?(1)ab|b)",
        "(?=(a))",
        "(?:ab|ba|1a)",
        "(ab|b(?:a1|xx))",
    ];

    fn result<U: CodeUnit>(code: &Code<U>, subject: &[U], start: usize) -> (i32, Vec<usize>) {
        let mut data = MatchData::from_pattern(code);
        let rc = match_pattern(code, subject, start, 0, &mut data, None);
        let used = 2 * rc.max(0) as usize;
        (rc, data.ovector()[..used].to_vec())
    }

    /// Compares searches with the text to ones that try each start. Gives
    /// the count of the patterns with a text and of the matches.
    fn same_as_each_start<U: CodeUnit>(units: fn(&str) -> Vec<U>, options: u32) -> (usize, usize) {
        let mut numbers = Numbers(0x9e37_79b9_7f4a_7c15 ^ u64::from(options));
        let (mut texts, mut matches) = (0, 0);
        for _ in 0..1500 {
            let count = 2 + numbers.below(5);
            let pattern = numbers.some(&PARTS, count);
            let wide = units(&pattern);
            let Ok(fast) = compile(&wide, options, None) else {
                continue;
            };
            let each = compile(&wide, options | PCRE2_NO_START_OPTIMIZE, None).unwrap();
            // The text is there from the first start on.
            if !fast.needle_now() {
                continue;
            }
            texts += 1;
            for _ in 0..12 {
                let count = numbers.below(24);
                let parts = [
                    "ab", "a", "b", "1", " ", "\n", "é", "x", "K", "k", "ba", "\r\n", "-",
                ];
                let subject = units(&numbers.some(&parts, count));
                let start = skip_continuation(&subject, numbers.below(3), subject.len());
                let start = start.min(subject.len());
                let wanted = result(&each, &subject, start);
                matches += usize::from(wanted.0 > 0);
                assert_eq!(
                    result(&fast, &subject, start),
                    wanted,
                    "{pattern} {subject:?} {start}"
                );
            }
        }
        (texts, matches)
    }

    #[test]
    fn the_text_keeps_the_result_of_a_search() {
        for options in [
            0,
            PCRE2_MULTILINE,
            PCRE2_UTF | PCRE2_UCP,
            PCRE2_UTF | PCRE2_ANCHORED,
        ] {
            let counts = [
                same_as_each_start(|text| text.as_bytes().to_vec(), options),
                same_as_each_start(|text| text.encode_utf16().collect(), options),
                same_as_each_start(|text| text.chars().map(u32::from).collect(), options),
            ];
            for (texts, matches) in counts {
                assert!(texts > 200 && matches > 40, "{texts} {matches}");
            }
        }
    }

    #[test]
    fn a_fragment_of_invalid_utf_starts_again() {
        let options = PCRE2_UTF | PCRE2_MATCH_INVALID_UTF;
        for pattern in [
            r"\d+ab",
            r"é\w*ab",
            r"(?<=1)\w+ab",
            r"(?<=ab)\W*",
            r"(?<=\xc3\xa9).",
        ] {
            let fast = compile(pattern.as_bytes(), options, None).unwrap();
            assert!(fast.needle_now());
            let each = options | PCRE2_NO_START_OPTIMIZE;
            let each = compile(pattern.as_bytes(), each, None).unwrap();
            for subject in [
                &b"11a\xffb 1\xff1ab"[..],
                b"ab\xff\xffab1\xc3\xa9ab",
                b"1\xc3ab\xc3\xa91\x801xab\xff",
                b"\xff1ab",
            ] {
                for start in 0..subject.len() {
                    let wanted = result(&each, subject, start);
                    assert_eq!(result(&fast, subject, start), wanted, "{pattern} {start}");
                }
            }
        }
    }

    #[test]
    fn an_anchored_search_leaves_the_text_to_the_next_one() {
        let code = compile(&br"^\d+-.*reset$"[..], 0, None).unwrap();
        let failing = b"2024-01-15 10:30:00 INFO request handled";
        for known in [false, true, true] {
            assert_eq!(result(&code, failing, 0).0, PCRE2_ERROR_NOMATCH);
            let place = code.needle().unwrap();
            assert_eq!(place.known().is_some(), known);
        }
        let matching = b"2024-01-15 10:30:00 reset";
        assert_eq!(result(&code, matching, 0), (1, vec![0, 25]));
        // The text is there, and the pattern does not match before it.
        assert_eq!(result(&code, b"x2024-reset", 0).0, PCRE2_ERROR_NOMATCH);
        assert_eq!(result(&code, b"reset 2024", 0).0, PCRE2_ERROR_NOMATCH);
    }

    #[test]
    fn a_try_that_can_reach_a_limit_is_made() {
        let subject = [&b"1".repeat(200)[..], b"-s"].concat();
        let search = |limit, heap| {
            let code = compile(&br"\d+\d+x?ms"[..], 0, None).unwrap();
            assert!(code.needle_now());
            let mut context = MatchContext::new();
            context.set_match_limit(limit);
            context.set_heap_limit(heap);
            let mut data = MatchData::from_pattern(&code);
            match_pattern(&code, &subject, 0, 0, &mut data, Some(&context))
        };
        assert_eq!(search(100, 20_000), PCRE2_ERROR_MATCHLIMIT);
        assert_eq!(search(10_000_000, 20_000), PCRE2_ERROR_NOMATCH);
    }

    #[test]
    fn a_text_that_is_not_there_ends_a_search_at_once() {
        // The tries of each start would take the square of the length.
        let code = compile(&br"[a-c]+[a-d]*ms"[..], 0, None).unwrap();
        assert!(code.needle_now());
        let mut context = MatchContext::new();
        context.set_work_limit(2000);
        let subject = b"abcd".repeat(500);
        let mut data = MatchData::from_pattern(&code);
        let rc = match_pattern(&code, &subject, 0, 0, &mut data, Some(&context));
        assert_eq!(rc, PCRE2_ERROR_NOMATCH);
    }

    /// The least budget of work with which a search comes to its end.
    fn least_work(pattern: &[u8], subject: &[u8]) -> u64 {
        let code = compile(pattern, 0, None).unwrap();
        let mut data = MatchData::from_pattern(&code);
        let mut search = |limit| {
            let mut context = MatchContext::new();
            context.set_work_limit(limit);
            match_pattern(&code, subject, 0, 0, &mut data, Some(&context))
        };
        let (mut below, mut enough) = (0, 1 << 40);
        while enough - below > 1 {
            let limit = (below + enough) / 2;
            match search(limit) {
                PCRE2_ERROR_WORKLIMIT => below = limit,
                rc => {
                    assert_eq!(rc, PCRE2_ERROR_NOMATCH);
                    enough = limit;
                }
            }
        }
        enough
    }

    #[test]
    fn a_jump_to_the_text_counts_as_work() {
        let work = |length| {
            // The try at the last start looks at the work.
            let subject = [&b"1-".repeat(length / 2)[..], b"1ms--"].concat();
            least_work(br"\d+ms\d", &subject)
        };
        let more = 1 << 20;
        let units = work(more + 100) - work(100);
        // Both the units that the hunt looked at and the way to the start
        // that it found count.
        let once = (more / super::super::work::UNITS_PER_WORK) as u64;
        assert!(units > once * 3 / 2, "{units} {once}");
    }

    /// A text near each start stops the hunt for some tries. It has to come
    /// back before a long run, where each try takes the rest of the run.
    #[test]
    fn a_hunt_comes_back_after_texts_that_are_near() {
        let subject = [&b"1foo".repeat(1000)[..], &[b'1'; 20_000]].concat();
        let work = least_work(br"\d+foo\D", &subject);
        assert!(work < 100_000, "{work}");
    }

    /// The tries without the text stop at the first long one, as each of
    /// them would take the square of the run or more.
    #[test]
    fn a_long_try_brings_the_hunt_back() {
        for (pattern, length, most) in [
            (&br"1\d*\d*foo\D"[..], 1000, 50_000),
            (br"1\d*\d*\d*foo\D", 100, 50_000),
            (br"1\d*foo\D", 20_000, 1000),
        ] {
            let subject = [&b"1foo".repeat(30)[..], &vec![b'1'; length], b"o"].concat();
            let work = least_work(pattern, &subject);
            assert!(work < most, "{work} for {}", pattern.escape_ascii());
        }
    }

    /// The start of each match is behind items that are easy to miss.
    #[test]
    fn the_items_before_the_text_reach_the_start() {
        let k = "\u{212a}-ms";
        for (pattern, options, tail) in [
            (r"[+-]\d+ms", 0, "+15ms"),
            (r"[A-Z]\w+ing", 0, "Going"),
            (r"[a-c]\w*ms", 0, "a1cms"),
            (r"[a-c]x?ms", 0, "axms"),
            (r"[a-c]\d{2}ms", 0, "a12ms"),
            (r"(a)\1x*ms", 0, "aaxms"),
            (r"(?=(xy))\1ms", 0, "xyms"),
            (r"(?=(xy))(?:\1|z)ms", 0, "xyms"),
            (r"(?=(xy))(?:\1z?)?ms", 0, "xyms"),
            (r"(?=(xy))(?(1)\1|z)ms", 0, "xyms"),
            (r"-(?:a|\b)ms", 0, "-ms"),
            (r"-(?:ab){0}ms", 0, "-ms"),
            (r"-\hms", 0, "- ms"),
            (r"(x)(?i:\1)ms", 0, "xXms"),
            (r"(?i:k)-ms", PCRE2_UTF, k),
            (r"(?i:\x{17f})-ms", PCRE2_UTF, "S-ms"),
            (r"\x{263a}ms", PCRE2_UTF, "\u{263a}ms"),
            (r"(*CRLF)[^\r]ms", 0, "\r\nms"),
        ] {
            fn check<U: CodeUnit>(
                units: impl Fn(&str) -> Vec<U>,
                pattern: &str,
                options: u32,
                tail: &str,
            ) {
                let subject = units(&["_".repeat(40).as_str(), tail].concat());
                let fast = compile(&units(pattern), options, None).unwrap();
                assert!(fast.needle_now(), "{pattern}");
                let each =
                    compile(&units(pattern), options | PCRE2_NO_START_OPTIMIZE, None).unwrap();
                let wanted = result(&each, &subject, 0);
                assert_eq!(result(&fast, &subject, 0), wanted, "{pattern}");
            }
            check(|text| text.as_bytes().to_vec(), pattern, options, tail);
            check(|text| text.encode_utf16().collect(), pattern, options, tail);
            check(
                |text| text.chars().map(u32::from).collect(),
                pattern,
                options,
                tail,
            );
        }
    }

    #[test]
    fn the_limits_count_for_each_fragment() {
        let options = PCRE2_UTF | PCRE2_MATCH_INVALID_UTF;
        let code = compile(&br"\d*\d*x?ms"[..], options, None).unwrap();
        let subject = [&b"7-".repeat(20)[..], b"s\xff", &[b'7'; 3000], b"-s"].concat();
        for known in [false, true] {
            if known {
                assert!(code.needle_now());
            }
            let mut context = MatchContext::new();
            context.set_match_limit(1000);
            let mut data = MatchData::from_pattern(&code);
            let rc = match_pattern(&code, &subject, 0, 0, &mut data, Some(&context));
            assert_eq!(rc, PCRE2_ERROR_MATCHLIMIT, "{known}");
        }
    }

    #[test]
    fn the_cases_of_other_tables_reach_the_start() {
        let mut tables = crate::tables::DEFAULT_TABLES;
        tables[LCC_OFFSET + usize::from(b'1')] = 0xe9;
        tables[FCC_OFFSET + usize::from(b'1')] = 0xe9;
        tables[FCC_OFFSET + 0xe9] = b'1';
        tables[LCC_OFFSET + usize::from(b'Z')] = b'a';
        let mut context = CompileContext::new();
        context.set_character_tables(Some(Tables::Shared(Arc::new(tables))));
        for (pattern, tail) in [(&b"(?i:\xe9)-ms"[..], "1-ms"), (br"\d(?i:a)-ms", "7Z-ms")] {
            let code = compile(pattern, 0, Some(&context)).unwrap();
            assert!(code.needle_now());
            let subject = ["_".repeat(40).as_str(), tail].concat();
            let wanted = (1, vec![40, subject.len()]);
            assert_eq!(result(&code, subject.as_bytes(), 0), wanted);
        }
    }

    /// Many anchored searches can start in one subject, and a look through
    /// the rest of it for each would take the square of the length.
    #[test]
    fn an_anchored_search_looks_through_a_short_rest_alone() {
        let room = Room {
            frames: 1000,
            heap: 1000,
            frame_words: 10,
        };
        for pattern in ["1?ms", "while|return"] {
            let needle = needle(pattern, 0).unwrap();
            let subject = vec![b'7'; 10 * MOST_ANCHORED];
            assert!(needle.rules_out(&subject, 0, false, room));
            assert!(!needle.rules_out(&subject, 0, true, room));
            let near = subject.len() - MOST_ANCHORED;
            assert!(needle.rules_out(&subject, near, true, room));
        }
    }

    /// A search that knows the texts gives the errors of one that does not.
    #[test]
    fn a_known_text_keeps_the_errors() {
        let subject = b"no such thing here \xff";
        let each = |known: bool| {
            let code = compile(&br"\d+ms"[..], PCRE2_UTF, None).unwrap();
            if known {
                assert!(code.needle_now());
                assert_eq!(result(&code, b"nothing", 0).0, PCRE2_ERROR_NOMATCH);
                assert!(code.needle().unwrap().expected().is_some());
            }
            let search = |start, options, limit| {
                let mut context = MatchContext::new();
                context.set_offset_limit(limit);
                let mut data = MatchData::from_pattern(&code);
                match_pattern(&code, subject, start, options, &mut data, Some(&context))
            };
            [
                search(0, 0, PCRE2_UNSET),
                search(99, 0, PCRE2_UNSET),
                search(0, 0x0100_0000, PCRE2_UNSET),
                search(0, PCRE2_NO_UTF_CHECK, 99),
                search(0, PCRE2_NO_UTF_CHECK, 5),
                search(0, PCRE2_NO_UTF_CHECK | PCRE2_PARTIAL_HARD, PCRE2_UNSET),
            ]
        };
        assert_eq!(each(true), each(false));
    }

    #[test]
    fn the_look_before_a_search_follows_the_last_result() {
        let code = compile(&br"\d+ms"[..], 0, None).unwrap();
        assert!(code.needle_now());
        let expects = || code.needle().unwrap().expected().is_some();
        assert!(!expects());
        assert_eq!(result(&code, b"12", 0).0, PCRE2_ERROR_NOMATCH);
        assert!(expects());
        assert_eq!(result(&code, b"12ms", 0).0, 1);
        assert!(!expects());
    }

    #[test]
    fn looks_in_vain_before_native_code_become_rare() {
        let place = Place::default();
        let subjects: Vec<Vec<u8>> = (0..64).map(|n| vec![n; 9]).collect();
        let looks = || {
            let looks = |subject: &&Vec<u8>| place.looks_before_native(subject);
            subjects.iter().filter(looks).count()
        };
        assert_eq!(looks(), 64);
        place.note_look(true);
        assert_eq!(looks(), 8);
        assert!(!place.looks_before_native::<u8>(b""));
        place.note_look(false);
        assert_eq!(looks(), 64);
        // A match after a miss brings the looks back.
        place.missed.store(true, Ordering::Relaxed);
        place.note_look(true);
        place.note_match();
        assert_eq!(looks(), 64);
    }

    /// The errors of the arguments and of the limits do not depend on what
    /// the pattern knows.
    #[test]
    fn a_known_text_keeps_every_error() {
        // The digits at the end are a partial match.
        let long = [&b"1".repeat(200)[..], b"-s 12"].concat();
        let each = |known: bool| {
            let code = compile(&br"\d+\d+x?ms"[..], 0, None).unwrap();
            let search = |start, options, set: &dyn Fn(&mut MatchContext)| {
                if known {
                    assert!(code.needle_now());
                    assert_eq!(result(&code, b"nothing", 0).0, PCRE2_ERROR_NOMATCH);
                    assert!(code.needle().unwrap().expected().is_some());
                }
                let mut context = MatchContext::new();
                set(&mut context);
                let mut data = MatchData::from_pattern(&code);
                match_pattern(&code, &long, start, options, &mut data, Some(&context))
            };
            [
                search(0, 0, &|_| {}),
                search(999, 0, &|_| {}),
                search(0, 0x0100_0000, &|_| {}),
                search(0, PCRE2_PARTIAL_HARD, &|_| {}),
                search(0, PCRE2_PARTIAL_SOFT, &|_| {}),
                search(0, 0, &|context| {
                    context.set_offset_limit(999);
                }),
                search(0, 0, &|context| {
                    context.set_offset_limit(5);
                }),
                search(0, 0, &|context| {
                    context.set_match_limit(100);
                }),
                search(0, 0, &|context| {
                    context.set_depth_limit(2);
                }),
                search(0, 0, &|context| {
                    context.set_heap_limit(0);
                }),
                search(0, 0, &|context| {
                    context.set_work_limit(10);
                }),
            ]
        };
        let wanted = [
            PCRE2_ERROR_NOMATCH,
            PCRE2_ERROR_BADOFFSET,
            PCRE2_ERROR_BADOPTION,
            PCRE2_ERROR_PARTIAL,
            PCRE2_ERROR_PARTIAL,
            PCRE2_ERROR_BADOFFSETLIMITVALUE,
            PCRE2_ERROR_BADOFFSETLIMIT,
            PCRE2_ERROR_MATCHLIMIT,
            PCRE2_ERROR_DEPTHLIMIT,
            PCRE2_ERROR_HEAPLIMIT,
            PCRE2_ERROR_WORKLIMIT,
        ];
        assert_eq!(each(false), wanted);
        assert_eq!(each(true), wanted);
        // The limits that the pattern has of its own.
        for (pattern, wanted) in [
            (
                &br"(*LIMIT_MATCH=100)\d+\d+x?ms"[..],
                PCRE2_ERROR_MATCHLIMIT,
            ),
            (br"(*LIMIT_DEPTH=2)\d+\d+x?ms", PCRE2_ERROR_DEPTHLIMIT),
            (
                br"(*LIMIT_HEAP=1)(\d)(\d)(\d)(\d)(\d)(\d)(\d)x?ms",
                PCRE2_ERROR_HEAPLIMIT,
            ),
        ] {
            let code = compile(pattern, 0, None).unwrap();
            assert_eq!(result(&code, &long, 0).0, wanted);
            assert!(code.needle_now());
            assert_eq!(result(&code, b"", 0).0, PCRE2_ERROR_NOMATCH);
            assert!(code.needle().unwrap().expected().is_some());
            assert_eq!(result(&code, &long, 0).0, wanted);
        }
    }

    /// A conditional group with one branch can match nothing, and the text
    /// of a script run or of a scan of a substring is not looked for.
    #[test]
    fn some_groups_have_no_text() {
        for pattern in [
            r"(z)?\d(?(1)foo)",
            r"\d(?(?=f)foo)",
            r"\d(?(DEFINE)foo)",
            r"\d(*sr:foo|bar)",
            r"\d(*sr:foo)",
            r"(foo|x)\d(*scs:(1)foo|x)",
            r"(foo|x)\d(*scs:(1)foo)",
        ] {
            let code = compile(pattern.as_bytes(), 0, None).unwrap();
            assert!(!code.needle_now(), "{pattern}");
        }
    }

    /// The start of a match is behind characters that only one item has.
    #[test]
    fn more_items_before_the_text_reach_the_start() {
        for (pattern, tail) in [
            (r"\P{L}+ms", "15ms"),
            (r"\h+ms", "\t ms"),
            (r"\p{Lu}+ms", "GOms"),
        ] {
            let subject = ["_x".repeat(20).as_str(), tail].concat();
            let code = compile(pattern.as_bytes(), 0, None).unwrap();
            assert!(code.needle_now(), "{pattern}");
            assert_eq!(
                result(&code, subject.as_bytes(), 0),
                (1, vec![40, 44]),
                "{pattern}"
            );
        }
    }

    /// A text can start in one part of the subject and end in the next.
    #[test]
    fn several_texts_are_found_at_each_place() {
        let code = compile(&br"\d+while|\d+return"[..], 0, None).unwrap();
        assert!(code.needle_now());
        for text in ["1while", "1return"] {
            for at in PART - 8..PART + 8 {
                assert_eq!(result(&code, b"nothing", 0).0, PCRE2_ERROR_NOMATCH);
                assert!(code.needle().unwrap().expected().is_some());
                let subject = [&b"-".repeat(at)[..], text.as_bytes()].concat();
                assert_eq!(
                    result(&code, &subject, 0),
                    (1, vec![at, at + text.len()]),
                    "{text} {at}"
                );
            }
        }
    }

    /// A repeat of a character takes the other case of the table that swaps
    /// the cases.
    #[test]
    fn a_case_that_only_one_table_has_reaches_the_start() {
        let mut tables = crate::tables::DEFAULT_TABLES;
        tables[FCC_OFFSET + usize::from(b'x')] = b'y';
        let mut context = CompileContext::new();
        context.set_character_tables(Some(Tables::Shared(Arc::new(tables))));
        for pattern in ["(?i:x+)ms", "(?i:x*+)ms", "[-_](?i:x+)ms", "(?i:x{2})ms"] {
            let code = compile(pattern.as_bytes(), 0, Some(&context)).unwrap();
            let each =
                compile(pattern.as_bytes(), PCRE2_NO_START_OPTIMIZE, Some(&context)).unwrap();
            assert!(code.needle_now(), "{pattern}");
            let subject = ["_".repeat(40).as_str(), "yyms"].concat();
            let wanted = result(&each, subject.as_bytes(), 0);
            assert!(wanted.0 > 0, "{pattern}");
            assert_eq!(result(&code, subject.as_bytes(), 0), wanted, "{pattern}");
        }
    }

    /// Each kind of choice counts for the limit on the steps of a try.
    #[test]
    fn each_choice_counts_for_the_limits() {
        let subject = [&b"1".repeat(200)[..], b"-s"].concat();
        let branches = ["(?:1|1)".repeat(10).as_str(), "x?ms"].concat();
        for (pattern, limit) in [
            (branches.as_str(), 1000),
            (r"\d{0,9}\d{0,9}\d{0,9}\d{0,9}x?ms", 1000),
            (r"(?=\d*\d*\d*!)\d?ms", 1000),
            (r"(?<=\d{0,200}-)\d?ms", 100),
        ] {
            let code = compile(pattern.as_bytes(), 0, None).unwrap();
            assert!(code.needle_now(), "{pattern}");
            let mut data = MatchData::from_pattern(&code);
            let mut search = |limit| {
                let mut context = MatchContext::new();
                context.set_match_limit(limit);
                match_pattern(&code, &subject, 0, 0, &mut data, Some(&context))
            };
            // The second search looks for the text before its first try.
            assert_eq!(search(10_000_000), PCRE2_ERROR_NOMATCH, "{pattern}");
            assert_eq!(search(limit), PCRE2_ERROR_MATCHLIMIT, "{pattern}");
        }
    }

    /// The block has the frames of a search also when the text decides it.
    #[test]
    fn a_known_text_keeps_the_size_of_the_frames() {
        let code = compile(&br"\d+ms"[..], 0, None).unwrap();
        assert!(code.needle_now());
        assert_eq!(result(&code, b"nothing", 0).0, PCRE2_ERROR_NOMATCH);
        assert!(code.needle().unwrap().expected().is_some());
        let mut data = MatchData::from_pattern(&code);
        let rc = match_pattern(&code, b"nothing", 0, 0, &mut data, None);
        assert_eq!((rc, data.heapframes_size()), (PCRE2_ERROR_NOMATCH, 20480));
    }
}
