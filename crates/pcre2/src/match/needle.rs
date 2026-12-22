//! The text that every match of a pattern has, such as the `ms` of `\d+ms`.
//! The original knows the last code unit of such a text alone. A search for
//! all of it rules out a subject without it at once, and where it is found,
//! the items before it tell how far to the left of it a match can start.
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

/// The most repeats without a count of a pattern that uses its needle.
const MAX_REPEATS: u32 = 8;

/// The text and what the pattern has before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Needle {
    text: [u8; MOST],
    len: usize,
    before: Before,
    cost: Cost,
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
            OP_CHARI if first < 128 => {
                self.add(first);
                self.add(u32::from(re.tables[FCC_OFFSET + first as usize]));
                self.add(ucd_othercase(first));
                self.add_high();
            }
            OP_CHARI => self.add_if(|c| c as u8 >= b'A'),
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

/// The place where a pattern keeps its text.
type Place = OnceLock<Option<Needle>>;

/// The use of the text in one search. The search pays for one comparison at
/// each start until it has come to `until`.
pub(super) struct Seek {
    /// The start from which on the text has to be found, or found again.
    pub until: usize,
    hunt: Option<Hunt>,
}

impl Seek {
    /// A search from `start`. One that counts its work gives the same count
    /// whether or not a search before it has found the text, so it does not
    /// read what the pattern keeps.
    #[inline(always)]
    pub fn new(place: Option<&Place>, start: usize, counts: bool) -> Seek {
        let wait = match place.map(|place| place.get().filter(|_| !counts)) {
            // A long try is worth a look at the text before it.
            Some(Some(Some(needle))) => usize::from(!needle.before.long),
            Some(Some(None)) => usize::MAX,
            Some(None) => UNITS_FIRST,
            None => UNITS_ALONE,
        };
        Seek {
            until: start.saturating_add(wait),
            hunt: None,
        }
    }

    /// The search goes on in another part of the subject.
    pub fn restart(&mut self, start: usize) {
        if let Some(hunt) = &mut self.hunt {
            hunt.known = 0;
            self.until = start;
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
                let look = || Needle::of(matcher.re);
                let needle = match place {
                    _ if !uses_text || at.partial != 0 => None,
                    Some(place) => *place.get_or_init(look),
                    None => look(),
                };
                match needle.filter(|needle| needle.fits(matcher, subject.len())) {
                    Some(needle) => none.insert(Hunt { needle, known: 0 }),
                    None => {
                        self.until = usize::MAX;
                        return Some(start);
                    }
                }
            }
        };
        let lead = hunt.next_start(subject, start)?;
        self.until = lead.until;
        matcher.passed(lead.passed);
        // The step after a failed try goes past the LF of a CRLF, so the CR
        // before it is the next start here.
        let back = lead.start > start && at.inside_crlf(lead.start);
        Some(lead.start - usize::from(back))
    }
}

/// Looks for the text of a pattern after a try failed in a subject of a
/// length, when the pattern can keep it for the next search. A search with
/// one try never comes to `Seek::until`.
#[inline(always)]
pub(super) fn look_for_next<U: CodeUnit>(
    re: &RealCode<'_, U>,
    place: Option<&Place>,
    length: usize,
) {
    if let Some(place) = place.filter(|place| length >= UNITS_FIRST && place.get().is_none()) {
        look(re, place);
    }
}

#[cold]
#[inline(never)]
fn look<U: CodeUnit>(re: &RealCode<'_, U>, place: &Place) {
    // A pattern that is searched without the optimizations keeps nothing.
    if re.optimization_flags & PCRE2_OPTIM_START_OPTIMIZE != 0 {
        place.get_or_init(|| Needle::of(re));
    }
}

/// The search for the text in one subject.
struct Hunt {
    needle: Needle,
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
        let Needle {
            text, len, before, ..
        } = &self.needle;
        let text = text.get(..*len)?;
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
    /// Finds the best text of a pattern with one branch.
    pub(crate) fn of<U: CodeUnit>(re: &RealCode<'_, U>) -> Option<Needle> {
        let code = re.code;
        let utf = re.overall_options & crate::consts::PCRE2_UTF != 0;
        if op(code, 0) != OP_BRA || op(code, link(code, 1)) != OP_KET {
            return None;
        }
        // Most patterns without a text end here, before the cost is read.
        let mut found = None;
        let mut text = Text::new(Before::NOTHING);
        let mut now = Before::NOTHING;
        let mut asserted = false;
        let mut at = 0;
        loop {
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
                    let end = group_end(code, at)?;
                    asserted |= has_group(code, at, end, utf);
                    next = next_item(code, end, utf);
                }
                _ => {
                    let mut end = next;
                    let mut least = 1;
                    match c {
                        OP_CLASS | OP_NCLASS | OP_XCLASS | OP_ECLASS | OP_REF | OP_DNREF
                        | OP_REFI | OP_DNREFI => {
                            let repeat = Repeat::at(code, next);
                            if let Some(repeat) = repeat {
                                next = next_item(code, next, utf);
                                least = repeat.least as usize;
                                now.long |= repeat.most.is_none();
                            }
                            if (OP_REF..=OP_DNREFI).contains(&c) {
                                least = 0;
                                now.long = true;
                                if asserted {
                                    now.add_all();
                                }
                            }
                        }
                        OP_BRAZERO | OP_BRAMINZERO | OP_SKIPZERO => {
                            end = group_end(code, next)?;
                            next = next_item(code, end, utf);
                            least = 0;
                            now.long = true;
                        }
                        OP_BRA..=OP_SCOND | OP_ONCE => {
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
                    let mut item = at;
                    while item < end {
                        now.add_item(re, item, utf);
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
        let (text, len, before) = found?;
        Some(Needle {
            text,
            len,
            before,
            cost: Cost::of(code, utf)?,
        })
    }

    /// Whether a search in a subject of a length may use the text under the
    /// limits of the match.
    fn fits<U: CodeUnit, D: Frames + Results<U>>(
        &self,
        matcher: &Matcher<'_, U, D>,
        length: usize,
    ) -> bool {
        let mb = &matcher.mb;
        let frame = (matcher.frame_words * WORD_BYTES) as u64;
        let heap = (self.cost.items + 2).saturating_mul(frame);
        let frames = mb.match_limit.min(mb.match_limit_depth);
        heap <= u64::from(mb.heap_limit) * 1024 && self.cost.below(frames, length)
    }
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

/// The characters in a row that the walk is in.
struct Text {
    units: [u8; MOST],
    len: usize,
    before: Before,
}

/// The best text so far.
type Found = Option<([u8; MOST], usize, Before)>;

impl Text {
    fn new(before: Before) -> Text {
        Text {
            units: [0; MOST],
            len: 0,
            before,
        }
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

    /// Ends the text before an item that is no character. A longer text is
    /// better, and one that tells the start of a match is as good as one
    /// with a code unit more.
    fn end(&mut self, found: &mut Found, now: Before) {
        let worth = |len: usize, before: &Before| 2 * len + usize::from(!before.has_all()) * 3;
        let best = found
            .as_ref()
            .map_or(0, |(_, len, before)| worth(*len, before));
        if self.len >= LEAST && worth(self.len, &self.before) > best {
            *found = Some((self.units, self.len, self.before));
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
    use crate::context::MatchContext;
    use crate::match_data::MatchData;
    use crate::r#match::match_pattern;

    fn needle(pattern: &str, options: u32) -> Option<Needle> {
        let code = compile(pattern.as_bytes(), options, None).unwrap();
        Needle::of(&code.real_code())
    }

    fn text_of(pattern: &str) -> Option<(String, usize, bool)> {
        let found = needle(pattern, 0)?;
        let text = String::from_utf8(found.text[..found.len].to_vec()).unwrap();
        Some((text, found.before.least, found.before.has_all()))
    }

    #[test]
    fn finds_the_text_of_a_pattern() {
        for (pattern, text, least, all) in [
            (r"\d+ms", "ms", 1, false),
            (r"[[:alpha:]]+ in 7", " in 7", 1, false),
            (r"(\d)\1ms", "ms", 1, false),
            (r"^\d{4}-\d\d-\d\d .*reset$", "reset", 11, true),
            (r"NON[0-9]EXISTENT", "EXISTENT", 4, false),
            (r"(?<=worker-)\d+55\b", "55", 1, false),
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
            r"abc|abd",
            r"(?:abc)?\d",
            r"\d(?!abc)x",
            r"\d+(?i)ms",
            r"\d+ms(*COMMIT)x",
            r"\d+ms(?C1)",
            r"\d+ms(?1)?(a)",
            r"(?:a|b)*ms",
            r"(*ACCEPT)\dms",
        ] {
            assert_eq!(text_of(pattern), None, "{pattern}");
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

    const PARTS: [&str; 46] = [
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
            if fast.needle_now().is_none() {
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
        for pattern in [r"\d+ab", r"é\w*ab", r"(?<=1)\w+ab"] {
            let fast = compile(pattern.as_bytes(), options, None).unwrap();
            assert!(fast.needle_now().is_some());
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
        for _ in 0..2 {
            assert_eq!(result(&code, failing, 0).0, PCRE2_ERROR_NOMATCH);
            assert!(code.needle().is_some_and(|place| place.get().is_some()));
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
            assert!(code.needle_now().is_some());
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
        assert!(code.needle_now().is_some());
        let mut context = MatchContext::new();
        context.set_work_limit(2000);
        let subject = b"abcd".repeat(500);
        let mut data = MatchData::from_pattern(&code);
        let rc = match_pattern(&code, &subject, 0, 0, &mut data, Some(&context));
        assert_eq!(rc, PCRE2_ERROR_NOMATCH);
    }
}
