//! The code of a pattern decoded for native code.
//!
//! A pattern of the common opcodes of 8-bit code is decoded once into a
//! vector of instructions whose links are indexes. A native engine runs the
//! instructions in the order of `match()` in pcre2_match.c. A pattern with
//! any other opcode has no program and always runs in the engine of the
//! frames.
//!
//! In UTF a program knows the ASCII characters of each item, and of the
//! ones above them what `Wide` tells. An `Ask` answers for the characters
//! that have no place in the maps.

use std::sync::Arc;

use super::property::has_prop;
use super::repeat_char::{REPTYPE_MAX, REPTYPE_MIN, REPTYPE_POS, REP_MAX, REP_MIN, REP_TYP};
use crate::code_unit::CodeUnit;
use crate::compile::RealCode;
use crate::consts::*;
use crate::internal::*;
use crate::r#match::StartUnits;
use crate::reader;
use crate::tables::DEFAULT_TABLES;
use crate::utf::extra_units;
use crate::xclass::{class_matches, is_hspace, is_vspace};

/// No instruction, such as the next branch after the last one.
pub const NONE: u32 = u32::MAX;

/// No maximum of a repeat.
pub const UNLIMITED: u32 = u32::MAX;

/// The most instructions of a program. The time of a compiler of native
/// code grows faster than the size of the function, so a larger pattern
/// stays on the interpreter. The limit also bounds the decoding, in which
/// each class in UTF tests 2048 characters.
pub const MAX_INSTS: usize = 80;

/// The counts and kinds of the repeats of a character or a type, from
/// `OP_STAR` to `OP_POSUPTO`, `rep_min`, `rep_max` and `rep_typ` of the
/// original with the repeats that have a count. A count of 1 is the
/// maximum in the code, and 2 is both counts.
const ONE_MIN: [u32; 13] = [0, 0, 1, 1, 0, 0, 0, 0, 0, 0, 1, 0, 0];
const ONE_MAX: [u32; 13] = [
    UNLIMITED, UNLIMITED, UNLIMITED, UNLIMITED, 1, 1, 0, 0, 0, UNLIMITED, UNLIMITED, 1, 0,
];
const ONE_TYP: [u8; 13] = [
    REPTYPE_MAX,
    REPTYPE_MIN,
    REPTYPE_MAX,
    REPTYPE_MIN,
    REPTYPE_MAX,
    REPTYPE_MIN,
    REPTYPE_MAX,
    REPTYPE_MIN,
    REPTYPE_MAX,
    REPTYPE_POS,
    REPTYPE_POS,
    REPTYPE_POS,
    REPTYPE_POS,
];
const ONE_COUNT: [u8; 13] = [0, 0, 0, 0, 0, 0, 1, 1, 2, 0, 0, 0, 1];

/// A test of one character.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    /// `OP_CHAR`.
    Char(u8),
    /// `OP_CHARI`, with the character as the code has it.
    CharI(u8),
    /// `OP_NOT`.
    Not(u8),
    /// `OP_NOTI`.
    NotI(u8),
    /// `OP_ANY`, any character but a newline.
    Any,
    /// `OP_ALLANY` and `OP_ANYBYTE`.
    AllAny,
    /// A bit of the table of character types, and whether it is wanted,
    /// `\d \s \w` and their negations.
    Ctype(u8, bool),
    /// An index of a bitmap in `Program::classes`, `OP_CLASS` and
    /// `OP_NCLASS`. In UTF it is any set of characters, such as a property,
    /// and the bitmap has the ones below 128. The bits from 128 on are set
    /// for `Wide::All` alone.
    Class(u16),
}

/// What an item does with the characters from 128 on in UTF.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wide {
    /// It matches none of them.
    None,
    /// It matches all of them.
    All,
    /// It has maps of those of two bytes, and its `Ask` tells of any.
    Ask,
}

/// The test of the characters of an item that is `Wide::Ask`. It has its
/// own copy of the data, so it can outlive the pattern.
#[derive(Clone, Debug)]
pub struct Ask(Test);

#[derive(Clone, Debug)]
enum Test {
    /// A property by its type and value, and whether the item has the
    /// characters with it or those without it.
    Prop(u8, u8, bool),
    HSpace(bool),
    VSpace(bool),
    /// A class by its opcode, its data and the lists of characters.
    Class(u8, Box<[u8]>, Arc<[u8]>),
}

impl Ask {
    /// Whether the item matches a character, or `None` for a property that
    /// does not exist.
    pub fn has(&self, c: u32) -> Option<bool> {
        Some(match &self.0 {
            Test::Prop(kind, value, with) => has_prop(c, *kind, *value)? == *with,
            Test::HSpace(with) => is_hspace(c) == *with,
            Test::VSpace(with) => is_vspace(c) == *with,
            Test::Class(op, data, lists) => class_matches(*op, c, data, lists, true),
        })
    }
}

/// The bitmap of the units of an item, after it those of its characters
/// below `CHARS` for `Wide::Ask`, what it does with the others and its test
/// for `Wide::Ask`.
type Set = (Vec<[u8; 32]>, Wide, Option<Ask>);

/// The end of the characters of up to two bytes in UTF-8.
const CHARS: usize = 0x800;

/// The options of a pattern that its program depends on.
const MODE: u32 = PCRE2_UTF | PCRE2_UCP | PCRE2_MATCH_INVALID_UTF;

/// How a repeat backtracks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepMode {
    /// A lazy repeat takes one more character at a time.
    Min,
    /// A greedy repeat gives back what it took last, one at a time.
    Max,
    /// A possessive repeat gives nothing back.
    Possessive,
}

/// An instruction. The links are indexes of instructions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Inst {
    /// `OP_END`.
    End,
    /// A character without repeat.
    One(Item),
    /// `OP_SOD`, `OP_SOM`, `OP_EODN`, `OP_EOD`, `OP_DOLL`, `OP_DOLLM`,
    /// `OP_CIRC` and `OP_CIRCM`.
    Anchor(u8),
    /// `\b` when true, `\B` when false.
    WordBoundary(bool),
    /// `OP_ANYNL`, a newline sequence of `\R` without repeat.
    Newline {
        /// Whether it can be any newline of Unicode, or CR, LF and CRLF
        /// alone.
        unicode: bool,
    },
    /// A repeated character, type or class.
    Rep {
        /// The test of a character.
        item: Item,
        /// How the repeat backtracks.
        mode: RepMode,
        /// The least count.
        min: u32,
        /// The most count, `UNLIMITED` for no maximum.
        max: u32,
    },
    /// A repeated `\R`. A CRLF is given back as a whole.
    NewlineRep {
        /// Whether it can be any newline of Unicode, or CR, LF and CRLF
        /// alone.
        unicode: bool,
        /// How the repeat backtracks.
        mode: RepMode,
        /// The least count.
        min: u32,
        /// The most count, `UNLIMITED` for no maximum.
        max: u32,
    },
    /// The bracket of the whole pattern, which makes a frame for each
    /// branch, `GROUPLOOP` at depth 0.
    OuterBra {
        /// The `Alt` of the next branch, or `NONE`.
        next: u32,
    },
    /// A group without capture, whose last branch runs in place.
    Bra {
        /// The `Alt` of the next branch, or `NONE`.
        next: u32,
    },
    /// A capture group, a possessive group or a group that may match empty,
    /// which makes a frame of a group for each branch.
    Group {
        /// The `Alt` of the next branch, or `NONE`.
        next: u32,
    },
    /// `OP_ONCE`, an atomic group. It makes a frame of a group for each
    /// branch, and nothing goes back into it after its end.
    Once {
        /// The `Alt` of the next branch, or `NONE`.
        next: u32,
    },
    /// `OP_COND` or `OP_SCOND`, a conditional group. The instruction after
    /// it is the condition, an `IsSet`, a `Look` without captures or the
    /// `Fail` of `(?(DEFINE)...)`. The first branch starts after the condition. Without a second one a
    /// false condition goes on at the `Ket`. The frames of the assertion
    /// are gone after it.
    ///
    /// Conditions are adapted from FerricPHP, by Remo Laubacher.
    Cond {
        /// The `Alt` of the second branch, or `NONE`.
        next: u32,
    },
    /// `OP_CREF` or `OP_DNCREF`, a condition that is true when one of the
    /// captures has a value. After a `Call` it names a capture that the
    /// call gives back.
    IsSet(Caps),
    /// `OP_FAIL`, which never matches.
    Fail,
    /// `OP_RECURSE`, the call of a group or of the whole pattern. Native
    /// code leaves the match to the interpreter there.
    ///
    /// Adapted from FerricPHP, by Remo Laubacher.
    Call {
        /// The bracket of the group.
        group: u32,
    },
    /// The start of a branch after the first, where the branch before it
    /// goes on to the end of the group.
    Alt {
        /// The `Ket` of the group, or the `LookEnd` of the assertion.
        ket: u32,
        /// The `Alt` of the next branch, or `NONE`.
        next: u32,
    },
    /// The end of a group.
    Ket {
        /// `OP_KET`, `OP_KETRMAX`, `OP_KETRMIN` or `OP_KETRPOS`.
        kind: u8,
        /// The instruction of the start of the group.
        bra: u32,
        /// The number of the capture, or 0.
        cap: u16,
        /// Whether the group made a frame of a group, which the end pops.
        pops: bool,
    },
    /// `OP_BRAZERO` or `OP_BRAPOSZERO`, before a group.
    BraZero {
        /// The instruction after the group.
        after: u32,
    },
    /// `OP_BRAMINZERO`, before a group.
    BraMinZero {
        /// The instruction after the group.
        after: u32,
    },
    /// `OP_SKIPZERO`, before a group that never runs.
    SkipZero {
        /// The instruction after the group.
        after: u32,
    },
    /// `OP_SET_SOM`, `\K`, in a branch of the whole pattern alone.
    SetStart,
    /// An assertion, which has no other assertion in it.
    Look {
        /// Whether the text must not be there.
        negative: bool,
        /// The `Alt` of the next branch, or `NONE`.
        next: u32,
        /// Its `LookEnd`.
        end: u32,
    },
    /// The start of a branch of a lookbehind, whose text begins this many
    /// characters back.
    Behind(u32),
    /// The end of an assertion.
    LookEnd,
    /// The text of a capture once more, `OP_REF` to `OP_DNREFI`. A capture
    /// without a value never matches.
    Ref {
        /// The capture.
        caps: Caps,
        /// Whether the case does not matter, by the character tables, or by
        /// `same_without_case()` in UTF.
        caseless: bool,
    },
    /// A repeated reference. One to an empty capture goes on at once, and
    /// so does one to a capture without a value when the least count is 0.
    RefRep {
        /// The capture.
        caps: Caps,
        /// Whether the case does not matter, by the character tables, or by
        /// `same_without_case()` in UTF.
        caseless: bool,
        /// How the repeat backtracks.
        mode: RepMode,
        /// The least count.
        min: u32,
        /// The most count, `UNLIMITED` for no maximum.
        max: u32,
    },
}

/// The captures of a reference, for `Program::captures()`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caps {
    from: u16,
    to: u16,
}

/// The code units that can start a match, as the optimizations of the
/// start know them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FirstUnits {
    /// Nothing is known, or the optimizations are off.
    Any,
    /// One code unit, in its two cases.
    Unit(u8, u8),
    /// The code units of a bitmap.
    Map([u8; 32]),
}

/// The decoded code of a pattern.
#[derive(Clone, Debug)]
pub struct Program {
    first: FirstUnits,
    /// The code unit that every match has after its first one, in its two
    /// cases.
    required: Option<(u8, u8)>,
    insts: Vec<Inst>,
    classes: Vec<[u8; 32]>,
    /// `Wide` of each class.
    wides: Vec<Wide>,
    /// The tests of the classes that are `Wide::Ask`, with the index of the
    /// class.
    asks: Vec<(u16, Arc<Ask>)>,
    /// The numbers of the captures of all references.
    captures: Vec<u16>,
    utf: bool,
    /// The characters of words, when the edges of words depend on
    /// properties.
    edges: Option<Item>,
    fit: Fit,
    /// A search skips runs of a property at the start of the pattern,
    /// which the native code does not do when it tries the starts by
    /// itself.
    skips_runs: bool,
}

/// What a program takes from its pattern, which the pattern must still
/// have when a match runs the native code of the program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Fit {
    code_len: usize,
    top_bracket: u16,
    mode: u32,
}

impl Fit {
    /// Whether the program still fits the pattern. No option that it
    /// leaves to the engine of the frames was set after the program was
    /// made, as `pcre2_jit_compile()` sets `PCRE2_MATCH_INVALID_UTF`.
    #[inline]
    pub(crate) fn fits<U: CodeUnit>(&self, re: &RealCode<'_, U>) -> bool {
        U::WIDTH == 8
            && re.code.len() == self.code_len
            && re.top_bracket == self.top_bracket
            && re.overall_options & MODE == self.mode
            && re.flags & (PCRE2_HASTHEN | PCRE2_HASACCEPT) == 0
    }
}

impl Program {
    /// Decodes the code of a pattern, or gives `None` when it has an
    /// opcode that only the engine of the frames runs.
    pub fn build<U: CodeUnit>(re: &RealCode<'_, U>) -> Option<Program> {
        let fit = Fit {
            code_len: re.code.len(),
            top_bracket: re.top_bracket,
            mode: re.overall_options & MODE,
        };
        let utf = re.overall_options & PCRE2_UTF != 0;
        let ucp = re.overall_options & PCRE2_UCP != 0;
        let unicode = u32::from(re.bsr_convention) != PCRE2_BSR_ANYCRLF;
        if !fit.fits(re) || !utf && fit.mode != 0 {
            return None;
        }
        // The types of the built-in tables have no character from 128 on and
        // agree with the properties below it. Some of the newlines of the
        // convention for any newline take several bytes.
        if utf
            && (re.tables[..] != DEFAULT_TABLES[..]
                || u32::from(re.newline_convention) == PCRE2_NEWLINE_ANY)
        {
            return None;
        }
        if re.tables[..] != DEFAULT_TABLES[..] && !cases_pair(&re.tables[..]) {
            return None;
        }
        let code = U::as_bytes(re.code)?;
        if reader::op(code, 0) != OP_BRA {
            return None;
        }

        // The first pass finds where the instructions start.
        let mut index = vec![NONE; code.len()];
        let mut starts = Vec::new();
        let mut pos = 0;
        loop {
            *index.get_mut(pos)? = u32::try_from(starts.len()).ok().filter(|&i| i != NONE)?;
            // Each byte of a character from 128 on is an instruction.
            let bytes = match reader::op(code, pos) {
                OP_CHAR if utf => 1 + extra_units(*code.get(pos + 1)?),
                _ => 1,
            };
            starts.extend((0..bytes).map(|byte| (pos, byte)));
            if starts.len() > MAX_INSTS {
                return None;
            }
            if reader::op(code, pos) == OP_END {
                break;
            }
            pos = pos.checked_add(length(code, pos, utf)?)?;
        }

        let target = |pos: usize| index.get(pos).copied().filter(|&i| i != NONE);
        let next_alt = |pos: usize| {
            let link = reader::link(code, pos + 1);
            let next = pos.checked_add(link).filter(|_| link != 0)?;
            let i = target(next)?;
            Some(if reader::op(code, next) == OP_ALT {
                i
            } else {
                NONE
            })
        };
        let after_group = |pos: usize| {
            let op = reader::op(code, pos);
            if !is_bracket(op) && !is_possessive(op) {
                return None;
            }
            target(reader::group_end(code, pos)? + 1 + U::LINK_SIZE)
        };

        // The classes share one copy of the lists.
        let lists: Arc<[u8]> = U::as_bytes(re.char_lists)?.into();
        let units = StartUnits::of(*re, utf, ucp);
        let optimized = re.optimization_flags & PCRE2_OPTIM_START_OPTIMIZE != 0;
        let mut prog = Program {
            first: units.program(re.header),
            required: units
                .required
                .filter(|_| optimized)
                .map(|(cu, cu2)| (cu as u8, cu2 as u8)),
            insts: Vec::with_capacity(starts.len()),
            classes: Vec::new(),
            wides: Vec::new(),
            asks: Vec::new(),
            captures: Vec::new(),
            utf,
            edges: None,
            fit,
            skips_runs: !utf && super::leads::skips_property(re),
        };
        for &(p, byte) in &starts {
            let op = reader::op(code, p);
            let inst = match op {
                OP_END => Inst::End,
                OP_SET_SOM => Inst::SetStart,
                op if is_look(op) => {
                    let end = reader::group_end(code, p)?;
                    if reader::op(code, end) != OP_KET {
                        return None;
                    }
                    Inst::Look {
                        negative: matches!(op, OP_ASSERT_NOT | OP_ASSERTBACK_NOT),
                        next: next_alt(p)?,
                        end: target(end)?,
                    }
                }
                OP_REF | OP_REFI | OP_DNREF | OP_DNREFI => {
                    if re.overall_options & PCRE2_MATCH_UNSET_BACKREF != 0 {
                        return None;
                    }
                    let first = reader::imm2(code, p + 1);
                    let caps = if matches!(op, OP_REF | OP_REFI) {
                        prog.add_captures([first], re.top_bracket)?
                    } else {
                        let count = reader::imm2(code, p + 3) as usize;
                        let numbers = NameTable::of(*re).numbers(first as usize, count);
                        prog.add_captures(numbers, re.top_bracket)?
                    };
                    let caseless = matches!(op, OP_REFI | OP_DNREFI);
                    let after = p + reference_length(op);
                    // The other rules for case in UTF, restricted and Turkish.
                    if utf && caseless && code.get(after - 1) != Some(&0) {
                        return None;
                    }
                    match class_repeat(code, after) {
                        Some((_, min, max)) if min > max => return None,
                        Some((typ, min, max)) => Inst::RefRep {
                            caps,
                            caseless,
                            mode: rep_mode(typ),
                            min,
                            max,
                        },
                        None => Inst::Ref { caps, caseless },
                    }
                }
                OP_REVERSE => Inst::Behind(reader::imm2(code, p + 1)),
                OP_KET if is_look(before_ket(code, p)?) => Inst::LookEnd,
                OP_SOD | OP_SOM | OP_EODN | OP_EOD | OP_DOLL | OP_DOLLM | OP_CIRC | OP_CIRCM => {
                    Inst::Anchor(op)
                }
                OP_NOT_WORD_BOUNDARY => Inst::WordBoundary(false),
                OP_WORD_BOUNDARY => Inst::WordBoundary(true),
                OP_NOT_UCP_WORD_BOUNDARY | OP_UCP_WORD_BOUNDARY => {
                    if prog.edges.is_none() {
                        let set = set_of(Test::Prop(PT_WORD, 0, true))?;
                        prog.edges = Some(prog.add(set)?);
                    }
                    Inst::WordBoundary(op == OP_UCP_WORD_BOUNDARY)
                }
                op if is_set(op) => Inst::One(prog.add(type_set(code, p)?)?),
                OP_ANYNL => Inst::Newline { unicode },
                OP_NOT_DIGIT..=OP_ANYBYTE => Inst::One(type_item(op)?),
                OP_CHAR..=OP_NOTI => Inst::One(char_item(op, reader::op(code, p + 1 + byte))),
                OP_STAR..=OP_NOTPOSUPTOI => {
                    let r = usize::from((op - OP_STAR) % 13);
                    let item_op = OP_CHAR + (op - OP_STAR) / 13;
                    let (min, max, at) = counts(code, p, r);
                    let item = char_item(item_op, reader::op(code, at));
                    repeat(item, ONE_TYP[r], min, max)?
                }
                OP_TYPESTAR..=OP_TYPEPOSUPTO => {
                    let r = usize::from(op - OP_TYPESTAR);
                    let (min, max, at) = counts(code, p, r);
                    let item = match reader::op(code, at) {
                        OP_ANYNL => None,
                        op if is_set(op) && utf => Some(prog.add(type_set(code, at)?)?),
                        op => Some(type_item(op)?),
                    };
                    match item {
                        Some(item) => repeat(item, ONE_TYP[r], min, max)?,
                        None if min > max => return None,
                        None => Inst::NewlineRep {
                            unicode,
                            mode: rep_mode(ONE_TYP[r]),
                            min,
                            max,
                        },
                    }
                }
                OP_CLASS | OP_NCLASS | OP_XCLASS | OP_ECLASS => {
                    let at = p + class_length(code, p);
                    let item = prog.add(match utf {
                        true => class_set::<U>(code, p, &lists)?,
                        false => {
                            let map = code.get(p + 1..p + 33)?.try_into().ok()?;
                            (vec![map], Wide::None, None)
                        }
                    })?;
                    match class_repeat(code, at) {
                        Some((typ, min, max)) => repeat(item, typ, min, max)?,
                        None => Inst::One(item),
                    }
                }
                OP_ALT => Inst::Alt {
                    ket: target(reader::group_end(code, p)?)?,
                    next: next_alt(p)?,
                },
                OP_KET | OP_KETRMAX | OP_KETRMIN | OP_KETRPOS => {
                    let link = reader::link(code, p + 1);
                    let bra = p.checked_sub(link).filter(|_| link != 0)?;
                    let bra_op = reader::op(code, bra);
                    let fits = match op {
                        OP_KETRPOS => is_possessive(bra_op),
                        _ => is_bracket(bra_op),
                    };
                    if !fits || reader::group_end(code, bra)? != p || (bra == 0 && op != OP_KET) {
                        return None;
                    }
                    let mut cap = 0;
                    if matches!(bra_op, OP_CBRA | OP_SCBRA | OP_CBRAPOS | OP_SCBRAPOS) {
                        let number = reader::imm2(code, bra + 1 + U::LINK_SIZE);
                        if number == 0 || number > u32::from(re.top_bracket) {
                            return None;
                        }
                        cap = u16::try_from(number).ok()?;
                    }
                    Inst::Ket {
                        kind: op,
                        bra: target(bra)?,
                        cap,
                        pops: !matches!(bra_op, OP_BRA | OP_COND),
                    }
                }
                OP_BRA if p == 0 => Inst::OuterBra { next: next_alt(p)? },
                OP_BRA => Inst::Bra { next: next_alt(p)? },
                OP_CBRA | OP_SBRA | OP_SCBRA | OP_BRAPOS | OP_CBRAPOS | OP_SBRAPOS
                | OP_SCBRAPOS => Inst::Group { next: next_alt(p)? },
                OP_ONCE => Inst::Once { next: next_alt(p)? },
                OP_COND | OP_SCOND => {
                    let test = reader::op(code, p + 1 + U::LINK_SIZE);
                    // `(?(DEFINE)...)` is a group that no match goes into.
                    let defines = test == OP_FALSE && next_alt(p)? == NONE;
                    if !defines && !matches!(test, OP_CREF | OP_DNCREF) && !is_look(test) {
                        return None;
                    }
                    Inst::Cond { next: next_alt(p)? }
                }
                OP_CREF => {
                    let number = reader::imm2(code, p + 1);
                    Inst::IsSet(prog.add_captures([number], re.top_bracket)?)
                }
                OP_DNCREF => {
                    let first = reader::imm2(code, p + 1) as usize;
                    let count = reader::imm2(code, p + 1 + U::IMM2_SIZE) as usize;
                    let numbers = NameTable::of(*re).numbers(first, count);
                    Inst::IsSet(prog.add_captures(numbers, re.top_bracket)?)
                }
                OP_FAIL | OP_FALSE => Inst::Fail,
                OP_RECURSE => Inst::Call {
                    group: target(reader::link(code, p + 1))?,
                },
                OP_BRAZERO | OP_BRAPOSZERO | OP_BRAMINZERO
                    if (op == OP_BRAPOSZERO) != is_possessive(reader::op(code, p + 1)) =>
                {
                    return None
                }
                OP_BRAZERO | OP_BRAPOSZERO => Inst::BraZero {
                    after: after_group(p + 1)?,
                },
                OP_BRAMINZERO => Inst::BraMinZero {
                    after: after_group(p + 1)?,
                },
                OP_SKIPZERO => {
                    let after = after_group(p + 1)?;
                    // The native code trusts `first()` at the first start,
                    // which with these branches takes more than what
                    // follows the group.
                    if reader::op(code, p + 1 + reader::link(code, p + 2)) == OP_ALT {
                        return None;
                    }
                    Inst::SkipZero { after }
                }
                _ => return None,
            };
            prog.insts.push(inst);
        }
        // A `\K` in a group would need its old place back when the group
        // fails, and one in an assertion too.
        let mut depth = 0;
        let mut look = None;
        // The interpreter keeps the captures of a negative condition too,
        // so one with captures is left to it.
        let (mut before, mut condition) = (None, false);
        for inst in &prog.insts {
            match inst {
                Inst::Look { .. } => condition = matches!(before, Some(Inst::Cond { .. })),
                Inst::LookEnd => condition = false,
                Inst::Ket { cap: 1.., .. } if condition => return None,
                _ => {}
            }
            before = Some(*inst);
            match (look, inst) {
                (Some(_), Inst::Look { .. } | Inst::SetStart) => return None,
                (
                    Some(1..),
                    Inst::WordBoundary(_)
                    | Inst::Ref { .. }
                    | Inst::RefRep { .. }
                    | Inst::Call { .. },
                )
                | (None, Inst::Behind(_)) => return None,
                _ => {}
            }
            match inst {
                Inst::Look { .. } => look = Some(0),
                Inst::Behind(count) => look = look.max(Some(*count)),
                Inst::LookEnd => look = None,
                Inst::OuterBra { .. }
                | Inst::Bra { .. }
                | Inst::Group { .. }
                | Inst::Once { .. }
                | Inst::Cond { .. } => depth += 1,
                Inst::Ket { .. } => depth -= 1,
                Inst::SetStart if depth != 1 => return None,
                _ => {}
            }
        }
        // The interpreter would run every match once more.
        (!prog.always_calls()).then_some(prog)
    }

    /// Whether every way through the pattern comes to the call of a group.
    fn always_calls(&self) -> bool {
        /// An open bracket.
        struct Open {
            /// Whether all branches before this one have a call.
            before: bool,
            /// Whether this branch has one.
            this: bool,
            /// Whether a match can go past the bracket.
            passes: bool,
        }
        let mut open: Vec<Open> = Vec::new();
        let mut skips = false;
        for inst in &self.insts {
            let passes = match *inst {
                Inst::OuterBra { .. }
                | Inst::Bra { .. }
                | Inst::Group { .. }
                | Inst::Once { .. } => Some(skips),
                Inst::Cond { next } => Some(skips || next == NONE),
                Inst::Look { negative, .. } => Some(negative),
                _ => None,
            };
            open.extend(passes.map(|passes| Open {
                before: true,
                this: false,
                passes,
            }));
            skips = matches!(
                inst,
                Inst::BraZero { .. } | Inst::BraMinZero { .. } | Inst::SkipZero { .. }
            );
            match inst {
                Inst::Call { .. } => {
                    if let Some(group) = open.last_mut() {
                        group.this = true;
                    }
                }
                Inst::Alt { .. } => {
                    if let Some(group) = open.last_mut() {
                        group.before &= group.this;
                        group.this = false;
                    }
                }
                Inst::Ket { .. } | Inst::LookEnd => {
                    let Some(group) = open.pop() else { continue };
                    if group.before && group.this && !group.passes {
                        match open.last_mut() {
                            Some(outer) => outer.this = true,
                            None => return true,
                        }
                    }
                }
                _ => {}
            }
        }
        false
    }

    /// Adds a class.
    fn add(&mut self, (maps, wide, ask): Set) -> Option<Item> {
        let index = u16::try_from(self.classes.len()).ok()?;
        let item = Item::Class(index);
        self.asks.extend(ask.map(|ask| (index, Arc::new(ask))));
        self.classes.extend(maps);
        self.wides.resize(self.classes.len(), wide);
        Some(item)
    }

    /// Adds the captures of a reference.
    fn add_captures(
        &mut self,
        numbers: impl IntoIterator<Item = u32>,
        top_bracket: u16,
    ) -> Option<Caps> {
        let from = self.captures.len();
        for number in numbers {
            let known = (1..=u32::from(top_bracket)).contains(&number);
            self.captures
                .push(number.try_into().ok().filter(|_| known)?);
        }
        let to = self.captures.len();
        (from < to).then_some(Caps {
            from: from.try_into().ok()?,
            to: to.try_into().ok()?,
        })
    }

    /// The numbers of the captures of a reference, one or more. The first
    /// one with a value counts, as in `OP_DNREF`.
    pub fn captures(&self, caps: Caps) -> &[u16] {
        self.captures
            .get(usize::from(caps.from)..usize::from(caps.to))
            .unwrap_or_default()
    }

    /// Whether the subjects are UTF-8.
    pub fn utf(&self) -> bool {
        self.utf
    }

    /// What an item does with a character from 128 on in UTF. `Item::Char`
    /// is a byte, which can be a part of such a character.
    pub fn wide(&self, item: Item) -> Wide {
        match item {
            Item::Char(_) | Item::CharI(_) | Item::Ctype(_, true) => Wide::None,
            Item::Not(_) | Item::NotI(_) | Item::Ctype(_, false) => Wide::All,
            Item::Any | Item::AllAny => Wide::All,
            Item::Class(i) => self.wides.get(usize::from(i)).copied().unwrap_or(Wide::Ask),
        }
    }

    /// The index of the first map of the characters of an item that is
    /// `Wide::Ask`. The maps follow each other, a bit for each character
    /// below 0x800.
    pub fn characters(&self, item: Item) -> Option<usize> {
        match item {
            Item::Class(i) if self.wide(item) == Wide::Ask => Some(usize::from(i) + 1),
            _ => None,
        }
    }

    /// The test of the characters of an item that is `Wide::Ask`.
    pub fn ask(&self, item: Item) -> Option<&Arc<Ask>> {
        let Item::Class(i) = item else { return None };
        let found = self.asks.iter().find(|(index, _)| *index == i);
        found.map(|(_, ask)| ask)
    }

    /// The tests that `ask()` gives.
    pub fn asks(&self) -> impl Iterator<Item = &Arc<Ask>> {
        self.asks.iter().map(|(_, ask)| ask)
    }

    /// The characters of words for their edges, which is `Wide::Ask`.
    /// Without one no character from 128 on is in a word.
    pub fn edges(&self) -> Option<Item> {
        self.edges
    }

    /// The instructions, the first one at the start of the pattern.
    pub fn insts(&self) -> &[Inst] {
        &self.insts
    }

    /// The bitmaps of the classes, a bit for each character.
    pub fn classes(&self) -> &[[u8; 32]] {
        &self.classes
    }

    /// The code units that can start a match.
    pub fn first(&self) -> FirstUnits {
        self.first
    }

    /// The code unit that every match has after its first one, in its two
    /// cases, `PCRE2_LASTSET`.
    pub fn required(&self) -> Option<(u8, u8)> {
        self.required
    }

    /// What the program takes from its pattern.
    pub(crate) fn fit(&self) -> Fit {
        self.fit
    }

    /// Whether a search skips runs at the start of the pattern that the
    /// native code does not skip.
    pub(crate) fn skips_runs(&self) -> bool {
        self.skips_runs
    }
}

/// The length of an instruction of the program in the code, or `None` for
/// an opcode that the program does not have.
fn length(code: &[u8], p: usize, utf: bool) -> Option<usize> {
    let op = reader::op(code, p);
    if utf {
        // A character from 128 on has no repeat here, and no case.
        let character = match op {
            OP_CHARI..=OP_NOTI => p + 1,
            OP_STAR..=OP_NOTPOSUPTOI => counts(code, p, usize::from((op - OP_STAR) % 13)).2,
            _ => p,
        };
        if character != p && reader::op(code, character) >= 0x80 {
            return None;
        }
        let item = match op {
            OP_TYPESTAR..=OP_TYPEPOSUPTO => counts(code, p, usize::from(op - OP_TYPESTAR)).2,
            _ => p,
        };
        match reader::op(code, item) {
            OP_CHAR if item == p => return Some(2 + extra_units(reader::op(code, p + 1))),
            OP_PROP | OP_NOTPROP => return Some(item + 3 - p),
            op if is_set(op) => return Some(item + 1 - p),
            // One byte, which can be a part of a character.
            OP_ANYBYTE => return None,
            _ => {}
        }
    }
    Some(match op {
        OP_END | OP_SOD | OP_SOM | OP_NOT_WORD_BOUNDARY | OP_WORD_BOUNDARY | OP_EODN | OP_EOD
        | OP_DOLL | OP_DOLLM | OP_CIRC | OP_CIRCM | OP_BRAZERO | OP_BRAMINZERO | OP_SKIPZERO
        | OP_BRAPOSZERO | OP_SET_SOM | OP_FAIL | OP_FALSE => 1,
        OP_NOT_DIGIT..=OP_ANYBYTE | OP_ANYNL => 1,
        OP_CHAR..=OP_NOTI => 2,
        OP_STAR..=OP_NOTPOSUPTOI => {
            2 + 2 * usize::from(ONE_COUNT[usize::from((op - OP_STAR) % 13)] != 0)
        }
        OP_TYPESTAR..=OP_TYPEPOSUPTO => {
            2 + 2 * usize::from(ONE_COUNT[usize::from(op - OP_TYPESTAR)] != 0)
        }
        OP_UCP_WORD_BOUNDARY | OP_NOT_UCP_WORD_BOUNDARY if utf => 1,
        OP_XCLASS | OP_ECLASS if !utf => return None,
        OP_CLASS | OP_NCLASS | OP_XCLASS | OP_ECLASS => {
            let length = class_length(code, p);
            length + class_repeat_length(code, p + length)
        }
        OP_ALT | OP_KET | OP_KETRMAX | OP_KETRMIN | OP_KETRPOS | OP_BRA | OP_SBRA | OP_ONCE
        | OP_BRAPOS | OP_SBRAPOS | OP_COND | OP_SCOND | OP_CREF | OP_RECURSE => 3,
        OP_CBRA | OP_SCBRA | OP_CBRAPOS | OP_SCBRAPOS | OP_DNCREF => 5,
        OP_REF | OP_REFI | OP_DNREF | OP_DNREFI => {
            let length = reference_length(op);
            length + class_repeat_length(code, p + length)
        }
        OP_ASSERT | OP_ASSERT_NOT | OP_ASSERTBACK | OP_ASSERTBACK_NOT | OP_REVERSE => 3,
        _ => return None,
    })
}

/// Whether an opcode starts a group that a program can have, other than a
/// possessive one.
fn is_bracket(op: u8) -> bool {
    matches!(
        op,
        OP_BRA | OP_CBRA | OP_SBRA | OP_SCBRA | OP_ONCE | OP_COND | OP_SCOND
    )
}

/// Whether an opcode starts a possessive group without an upper limit.
fn is_possessive(op: u8) -> bool {
    matches!(op, OP_BRAPOS | OP_CBRAPOS | OP_SBRAPOS | OP_SCBRAPOS)
}

/// Whether an opcode starts an assertion that a program can have.
fn is_look(op: u8) -> bool {
    matches!(
        op,
        OP_ASSERT | OP_ASSERT_NOT | OP_ASSERTBACK | OP_ASSERTBACK_NOT
    )
}

/// The opcode of the bracket that the ket at `p` ends.
fn before_ket(code: &[u8], p: usize) -> Option<u8> {
    let link = reader::link(code, p + 1);
    Some(reader::op(code, p.checked_sub(link).filter(|_| link != 0)?))
}

/// The length of a class without its repeat.
fn class_length(code: &[u8], p: usize) -> usize {
    match reader::op(code, p) {
        OP_CLASS | OP_NCLASS => 33,
        _ => reader::link(code, p + 1),
    }
}

/// The length of a reference, without the repeat that may follow.
fn reference_length(op: u8) -> usize {
    match op {
        OP_REF => 3,
        OP_REFI => 4,
        OP_DNREF => 5,
        _ => 6,
    }
}

/// The length of the repeat that may follow a class or a reference.
fn class_repeat_length(code: &[u8], p: usize) -> usize {
    match reader::op(code, p) {
        OP_CRRANGE | OP_CRMINRANGE | OP_CRPOSRANGE => 5,
        OP_CRSTAR..=OP_CRPOSRANGE => 1,
        _ => 0,
    }
}

/// The type and the counts of the repeat that may follow a class or a
/// reference.
fn class_repeat(code: &[u8], p: usize) -> Option<(u8, u32, u32)> {
    let op = reader::op(code, p);
    let i = match op {
        OP_CRSTAR..=OP_CRPOSRANGE => usize::from(op - OP_CRSTAR),
        _ => return None,
    };
    let (mut min, mut max) = (REP_MIN[i], REP_MAX[i]);
    if matches!(op, OP_CRRANGE | OP_CRMINRANGE | OP_CRPOSRANGE) {
        min = reader::imm2(code, p + 1);
        max = reader::imm2(code, p + 3);
        // A maximum of 0 is no maximum, pcre2_match.c, OP_CRRANGE.
        if max == 0 {
            max = UNLIMITED;
        }
    }
    Some((REP_TYP[i], min, max))
}

/// Whether an opcode is a type that the tables do not define, which a
/// program has in UTF.
fn is_set(op: u8) -> bool {
    matches!(
        op,
        OP_PROP | OP_NOTPROP | OP_HSPACE | OP_NOT_HSPACE | OP_VSPACE | OP_NOT_VSPACE
    )
}

/// The set of the characters that `test` has.
fn set_of(test: Test) -> Option<Set> {
    let ask = Ask(test);
    let mut maps = vec![[0; 32]; 1 + CHARS / 256];
    for c in 0..CHARS {
        maps[1 + c / 256][c % 256 / 8] |= u8::from(ask.has(c as u32)?) << (c % 8);
    }
    // The units of the other characters are not in the first map.
    let (units, chars) = maps.split_at_mut(1);
    units[0][..16].copy_from_slice(&chars[0][..16]);
    Some((maps, Wide::Ask, Some(ask)))
}

/// The set of a type at `p` for which `is_set()` is true.
fn type_set(code: &[u8], p: usize) -> Option<Set> {
    let op = reader::op(code, p);
    set_of(match op {
        OP_PROP | OP_NOTPROP => {
            let (kind, value) = (reader::op(code, p + 1), reader::op(code, p + 2));
            Test::Prop(kind, value, op == OP_PROP)
        }
        OP_HSPACE | OP_NOT_HSPACE => Test::HSpace(op == OP_HSPACE),
        _ => Test::VSpace(op == OP_VSPACE),
    })
}

/// The set of a class in UTF, with the lists of the pattern.
fn class_set<U: CodeUnit>(code: &[u8], p: usize, lists: &Arc<[u8]>) -> Option<Set> {
    let op = reader::op(code, p);
    let end = p + class_length(code, p);
    if matches!(op, OP_XCLASS | OP_ECLASS) {
        let data = code.get(p + 1 + U::LINK_SIZE..end)?;
        return set_of(Test::Class(op, data.into(), Arc::clone(lists)));
    }
    let data = code.get(p + 1..end)?;
    let mut map: [u8; 32] = data.try_into().ok()?;
    let above = &mut map[16..];
    // The bitmap goes up to 255, and an `OP_NCLASS` has all after it.
    let wide = match op {
        OP_CLASS if above.iter().all(|&bits| bits == 0) => Wide::None,
        OP_NCLASS if above.iter().all(|&bits| bits == 0xff) => Wide::All,
        _ => return set_of(Test::Class(op, data.into(), [].into())),
    };
    // Each byte of a character that the set has is in the map as well.
    above.fill(if wide == Wide::All { 0xff } else { 0 });
    Some((vec![map], wide, None))
}

/// The counts of a repeat of a character or a type, and the place of its
/// item, after the count when it has one.
fn counts(code: &[u8], p: usize, r: usize) -> (u32, u32, usize) {
    let (mut min, mut max) = (ONE_MIN[r], ONE_MAX[r]);
    match ONE_COUNT[r] {
        0 => return (min, max, p + 1),
        2 => {
            max = reader::imm2(code, p + 1);
            min = max;
        }
        _ => max = reader::imm2(code, p + 1),
    }
    (min, max, p + 3)
}

/// A repeat, or `None` for counts out of order, which only damaged code
/// has.
fn repeat(item: Item, typ: u8, min: u32, max: u32) -> Option<Inst> {
    (min <= max).then_some(Inst::Rep {
        item,
        mode: rep_mode(typ),
        min,
        max,
    })
}

fn rep_mode(typ: u8) -> RepMode {
    match typ {
        REPTYPE_MIN => RepMode::Min,
        REPTYPE_MAX => RepMode::Max,
        _ => RepMode::Possessive,
    }
}

fn char_item(op: u8, c: u8) -> Item {
    match op {
        OP_CHAR => Item::Char(c),
        OP_CHARI => Item::CharI(c),
        OP_NOT => Item::Not(c),
        _ => Item::NotI(c),
    }
}

fn type_item(op: u8) -> Option<Item> {
    Some(match op {
        OP_NOT_DIGIT => Item::Ctype(CTYPE_DIGIT, false),
        OP_DIGIT => Item::Ctype(CTYPE_DIGIT, true),
        OP_NOT_WHITESPACE => Item::Ctype(CTYPE_SPACE, false),
        OP_WHITESPACE => Item::Ctype(CTYPE_SPACE, true),
        OP_NOT_WORDCHAR => Item::Ctype(CTYPE_WORD, false),
        OP_WORDCHAR => Item::Ctype(CTYPE_WORD, true),
        OP_ANY => Item::Any,
        OP_ALLANY | OP_ANYBYTE => Item::AllAny,
        _ => return None,
    })
}

/// Whether the code units with one lower case are at most a unit and its
/// other case, which are the two that a search for a start looks for.
fn cases_pair(tables: &[u8]) -> bool {
    let lower = &tables[LCC_OFFSET..LCC_OFFSET + 256];
    let other = &tables[FCC_OFFSET..FCC_OFFSET + 256];
    (0..256).all(|a| (0..256).all(|b| a == b || lower[a] != lower[b] || usize::from(other[a]) == b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raw::{compile, match_pattern, Code, CompileContext, MatchData, Tables};
    use std::sync::Arc;

    fn program(pattern: &str, options: u32) -> Option<Program> {
        let code = compile(pattern.as_bytes(), options, None).unwrap();
        Program::build(&code.real_code())
    }

    #[test]
    fn a_pattern_decodes_into_linked_instructions() {
        let prog = program("a(b|c)+?x*", PCRE2_NO_AUTO_POSSESS).unwrap();
        use Inst::*;
        assert_eq!(
            prog.insts(),
            [
                OuterBra { next: NONE },
                One(Item::Char(b'a')),
                Group { next: 4 },
                One(Item::Char(b'b')),
                Alt { ket: 6, next: NONE },
                One(Item::Char(b'c')),
                Ket {
                    kind: OP_KETRMIN,
                    bra: 2,
                    cap: 1,
                    pops: true
                },
                Rep {
                    item: Item::Char(b'x'),
                    mode: RepMode::Max,
                    min: 0,
                    max: UNLIMITED
                },
                Ket {
                    kind: OP_KET,
                    bra: 0,
                    cap: 0,
                    pops: false
                },
                End,
            ]
        );
    }

    #[test]
    fn repeats_keep_their_counts_and_modes() {
        let rep =
            |pattern: &str, i: usize| program(pattern, PCRE2_NO_AUTO_POSSESS).unwrap().insts()[i];
        let rep_of = |item, mode, min, max| Inst::Rep {
            item,
            mode,
            min,
            max,
        };
        // A range compiles to an exact count and a repeat of the rest.
        assert_eq!(
            rep("a{2,5}?", 1),
            rep_of(Item::Char(b'a'), RepMode::Max, 2, 2)
        );
        assert_eq!(
            rep("a{2,5}?", 2),
            rep_of(Item::Char(b'a'), RepMode::Min, 0, 3)
        );
        assert_eq!(
            rep("\\d{3,}+", 2),
            rep_of(
                Item::Ctype(CTYPE_DIGIT, true),
                RepMode::Possessive,
                0,
                UNLIMITED
            )
        );
        assert_eq!(
            rep("[ab]{2,}", 1),
            rep_of(Item::Class(0), RepMode::Max, 2, UNLIMITED)
        );
        assert_eq!(
            rep("(?i)[^x]*+", 1),
            rep_of(Item::NotI(b'x'), RepMode::Possessive, 0, UNLIMITED)
        );
    }

    #[test]
    fn repeats_of_newline_sequences_keep_their_counts_and_modes() {
        for (start, unicode) in [("", true), ("(*BSR_ANYCRLF)", false)] {
            for (repeat, i, mode, min, max) in [
                ("*", 1, RepMode::Max, 0, UNLIMITED),
                ("+?", 1, RepMode::Min, 1, UNLIMITED),
                ("?+", 1, RepMode::Possessive, 0, 1),
                ("{3}", 1, RepMode::Max, 3, 3),
                ("{2,5}?", 2, RepMode::Min, 0, 3),
            ] {
                let pattern = format!("{start}\\R{repeat}");
                for options in [0, PCRE2_UTF] {
                    let built = program(&pattern, options | PCRE2_NO_AUTO_POSSESS).unwrap();
                    let rep = Inst::NewlineRep {
                        unicode,
                        mode,
                        min,
                        max,
                    };
                    assert_eq!(built.insts()[i], rep, "{pattern}");
                }
            }
        }
    }

    #[test]
    fn repeats_of_references_keep_their_counts_and_modes() {
        for (repeat, mode, min, max) in [
            ("*", RepMode::Max, 0, UNLIMITED),
            ("+?", RepMode::Min, 1, UNLIMITED),
            ("?+", RepMode::Possessive, 0, 1),
            ("{3}", RepMode::Max, 3, 3),
            ("{2,}", RepMode::Max, 2, UNLIMITED),
            ("{2,5}?", RepMode::Min, 2, 5),
            ("{2,5}+", RepMode::Possessive, 2, 5),
        ] {
            let pattern = format!("(a)\\1{repeat}b");
            for (options, caseless) in [
                (0, false),
                (PCRE2_CASELESS, true),
                (PCRE2_UTF, false),
                (PCRE2_CASELESS | PCRE2_UTF, true),
            ] {
                let built = program(&pattern, options).unwrap();
                let rep = Inst::RefRep {
                    caps: Caps { from: 0, to: 1 },
                    caseless,
                    mode,
                    min,
                    max,
                };
                assert_eq!(built.insts()[4], rep, "{pattern}");
                assert!(matches!(built.insts()[5], Inst::One(_)), "{pattern}");
            }
        }
    }

    #[test]
    fn references_have_the_captures_of_their_name() {
        let pattern = r"(?J)(?<n>a)|(b)(?<n>c)|(?<m>d)\k<n>\k<m>*(?i)\k<n>+";
        let built = program(pattern, 0).unwrap();
        let references: Vec<_> = (built.insts().iter())
            .filter_map(|inst| match *inst {
                Inst::Ref { caps, caseless } | Inst::RefRep { caps, caseless, .. } => {
                    Some((built.captures(caps), caseless))
                }
                _ => None,
            })
            .collect();
        let expected = [(&[1, 3][..], false), (&[4], false), (&[1, 3], true)];
        assert_eq!(references, expected);
        let pattern = r"(?J)(?i)(?:(?<n>a)|(?<n>b))\k<n>";
        assert!(program(pattern, PCRE2_UTF).is_some());
        assert!(program(pattern, PCRE2_MATCH_UNSET_BACKREF).is_none());
    }

    #[test]
    fn a_conditional_group_starts_with_its_condition() {
        let prog = program("(a)?(?(1)b|c)(?(?!d).)(*FAIL)", 0).unwrap();
        let caps = Caps { from: 0, to: 1 };
        let ket = |bra| Inst::Ket {
            kind: OP_KET,
            bra,
            cap: 0,
            pops: false,
        };
        assert_eq!(
            prog.insts()[5..18],
            [
                Inst::Cond { next: 8 },
                Inst::IsSet(caps),
                Inst::One(Item::Char(b'b')),
                Inst::Alt {
                    ket: 10,
                    next: NONE
                },
                Inst::One(Item::Char(b'c')),
                ket(5),
                Inst::Cond { next: NONE },
                Inst::Look {
                    negative: true,
                    next: NONE,
                    end: 14
                },
                Inst::One(Item::Char(b'd')),
                Inst::LookEnd,
                Inst::One(Item::Any),
                ket(11),
                Inst::Fail,
            ]
        );
        assert_eq!(prog.captures(caps), [1]);
        let prog = program("(?(DEFINE)a)b", 0).unwrap();
        assert_eq!(
            prog.insts()[1..4],
            [
                Inst::Cond { next: NONE },
                Inst::Fail,
                Inst::One(Item::Char(b'a'))
            ]
        );
        // A repeated group that may match empty makes frames.
        let prog = program("(a)?(?(1)b)*", 0).unwrap();
        let pops = |inst: &Inst| {
            let Inst::Ket { kind, pops, .. } = *inst else {
                return false;
            };
            kind == OP_KETRMAX && pops
        };
        assert!(prog.insts().iter().any(pops));
        let prog = program("(?J)(?:(?<n>a)|(?<n>b))(?(<n>)c)", 0).unwrap();
        let found = prog.insts().iter().find_map(|inst| match *inst {
            Inst::IsSet(caps) => Some(prog.captures(caps)),
            _ => None,
        });
        assert_eq!(found, Some(&[1, 2][..]));
    }

    #[test]
    fn a_pattern_with_a_way_past_its_calls_has_a_program() {
        let prog = program("(a(?1)?b)|(?R)c", 0).unwrap();
        let calls: Vec<_> = (prog.insts().iter())
            .filter(|inst| matches!(inst, Inst::Call { .. }))
            .collect();
        let group = prog
            .insts()
            .iter()
            .position(|inst| matches!(inst, Inst::Group { .. }));
        assert_eq!(group, Some(1));
        assert_eq!(calls, [&Inst::Call { group: 1 }, &Inst::Call { group: 0 }]);
        for pattern in [
            "(a){0}(?:b|(?1))",
            "(a)(?:(?1)|b(?1)|c)",
            "(a)(?(?=b)(?1))",
            "(a)(?(1)b|(?1))",
            "(a)(?!b(?1))",
            "(a)(?:(?1))*",
            "(a)(?:(?1))??",
            "(a)(?:b(?1)){0}",
            "(a)(?1)|b",
        ] {
            assert!(program(pattern, 0).is_some(), "{pattern}");
        }
        for pattern in [
            "(a)(?1)",
            "(a){0}b(?1)",
            "(a)(?:(?1)|b(?1))",
            "(a)(?1)|b(?1)",
            "(a)((?>(?1)))+",
            "(a)(?=b(?1))",
            "(a)(?(1)(?1)|b(?1))",
            "(a)(?<!(?1))",
        ] {
            assert!(program(pattern, 0).is_none(), "{pattern}");
        }
    }

    #[test]
    fn other_opcodes_and_options_leave_no_program() {
        for pattern in [
            "(?<=(a)\\1{2})b",
            "(?<=(a)\\1)b",
            "(a\\Kb)",
            "(?:a|\\Kb)c",
            "(?=a(?!b))",
            "(?<=\\ba)b",
            "(?<=a|b\\b)b",
            "(?<=a{1,2})b",
            "(?>a\\Kb)",
            "(?:a\\Kb)*+",
            "(?:a\\Kb)++",
            "(?>(?=a(?=b)))",
            "(?:x|(?=d)){0}[abc]",
            "((?=c)|(?=d)){0}",
            "a(*THEN)b",
            "a(*ACCEPT)",
            "(?(?=(a))a|b)",
            "(?(?!(a))b|a)",
            "(?(?=a(?=b))a|b)",
            "(?=(?(?=a)a|b))",
            "(a)?(?(1)\\Kb|c)",
            "(?(R)a|b)",
            "(?(VERSION>=10)a|b)",
            "(?(?!)a|b)",
            "(?C1)a",
        ] {
            assert!(program(pattern, 0).is_none(), "{pattern}");
        }
        for pattern in [
            "é+",
            "(?i)é",
            "[^é]",
            "\\C",
            "\\C*",
            "\\X",
            "(*ANY)a",
            "(?i)(?r)(a)\\1",
            "(?i)(?r)(a)\\1+",
            "(*TURKISH_CASING)(?i)(a)\\1",
        ] {
            assert!(program(pattern, PCRE2_UTF).is_none(), "{pattern}");
        }
        assert!(program("a", PCRE2_UCP).is_none());
        assert!(program("(a)\\1", PCRE2_MATCH_UNSET_BACKREF).is_none());
        assert!(program("(a)\\1+", PCRE2_MATCH_UNSET_BACKREF).is_none());
        assert!(program("^a$", PCRE2_MULTILINE).is_some());
        for (pattern, unicode) in [("\\R", true), ("(*BSR_ANYCRLF)\\R", false)] {
            let built = program(pattern, 0).unwrap();
            assert!(built.insts().contains(&Inst::Newline { unicode }));
        }
        assert!(program("a", PCRE2_AUTO_CALLOUT).is_none());
    }

    #[test]
    fn a_group_of_one_branch_that_never_runs_has_a_program() {
        for pattern in ["(a){0}b", "(?:(a|b)c){0}d", "((?=c)){0}b"] {
            assert!(program(pattern, 0).is_some(), "{pattern}");
        }
    }

    #[test]
    fn tables_with_three_units_of_one_case_leave_no_program() {
        let built = |tables| {
            let mut context = CompileContext::new();
            context.set_character_tables(Some(Tables::Shared(Arc::new(tables))));
            let code = compile(b"(?i)a", 0, Some(&context)).unwrap();
            Program::build(&code.real_code()).is_some()
        };
        let mut tables = DEFAULT_TABLES;
        tables[LCC_OFFSET + usize::from(b'1')] = 0xe9;
        tables[FCC_OFFSET + usize::from(b'1')] = 0xe9;
        tables[FCC_OFFSET + 0xe9] = b'1';
        assert!(built(tables));
        tables[LCC_OFFSET + usize::from(b'b')] = b'a';
        assert!(!built(tables));
    }

    #[test]
    fn a_character_of_several_bytes_is_an_instruction_for_each() {
        let prog = program("(aé|€)", PCRE2_UTF).unwrap();
        let bytes = |text: &str| -> Vec<Inst> {
            let one = |byte| Inst::One(Item::Char(byte));
            text.bytes().map(one).collect()
        };
        assert_eq!(prog.insts()[2..5], bytes("aé"));
        assert_eq!(prog.insts()[5], Inst::Alt { ket: 9, next: NONE });
        assert_eq!(prog.insts()[6..9], bytes("€"));
    }

    /// Whether a pattern matches the whole of a character.
    fn matches(code: &Code, c: char) -> bool {
        let mut data = MatchData::from_pattern(code);
        let options = PCRE2_ANCHORED | PCRE2_ENDANCHORED;
        let subject = c.to_string();
        match_pattern(code, subject.as_bytes(), 0, options, &mut data, None) > 0
    }

    #[test]
    fn a_set_has_the_characters_that_the_interpreter_matches() {
        let sets = [
            r"\d",
            r"\D",
            r"\s",
            r"\S",
            r"\w",
            r"\W",
            r"\h",
            r"\H",
            r"\v",
            r"\V",
            r"\N",
            ".",
            r"\p{L}",
            r"\P{Lu}",
            r"\p{Greek}",
            "[a-f]",
            "[^a-f]",
            "[éà]",
            "[^éà]",
            "[à-ÿ]",
            "[a€]",
            "[^a€]",
            r"[\w-]",
            r"[^\w-]",
            r"[\p{Lu}x]",
            "[[:alpha:]]",
            "[[:^print:]]",
            "(?i)k",
            "(?i)s",
            "(?i)[k]",
            "(?i)[^k]",
            "(?i)[^x]",
            "[^x]",
            "(?i)[a-z]",
            "(*CRLF).",
            "(*NUL)[^a]",
        ];
        // The start of each block and characters all over Unicode.
        let mut wide: Vec<char> = (0x80..0x600).filter_map(char::from_u32).collect();
        wide.extend((0x600..0x11_0000).step_by(611).filter_map(char::from_u32));
        wide.extend(['\u{2028}', '\u{212a}', '\u{3000}', '€', '\u{10ffff}']);
        let mut kinds = [0; 3];
        for options in [PCRE2_UTF, PCRE2_UTF | PCRE2_UCP] {
            for set in sets {
                let what = format!("{set} {options:#x}");
                // The set repeats too, in the other opcodes of its kind.
                for pattern in [
                    set.to_string(),
                    format!("{set}{{1,3}}?"),
                    format!("{set}++"),
                ] {
                    let code = compile(pattern.as_bytes(), options, None).unwrap();
                    let prog = Program::build(&code.real_code()).expect(&what);
                    let (Inst::One(item) | Inst::Rep { item, .. }) = prog.insts()[1] else {
                        panic!("{what}: {:?}", prog.insts());
                    };
                    if let Item::Class(i) = item {
                        let map = &prog.classes()[usize::from(i)];
                        for c in 0..128u8 {
                            let has = map[usize::from(c / 8)] >> (c % 8) & 1 != 0;
                            assert_eq!(has, matches(&code, char::from(c)), "{what} {c}");
                        }
                        let above = 0xff * u8::from(prog.wide(item) == Wide::All);
                        assert_eq!(map[16..], [above; 16], "{what}");
                    }
                    let kind = prog.wide(item);
                    kinds[kind as usize] += 1;
                    if let (Some(n), true) = (prog.characters(item), pattern == set) {
                        for c in 0..0x800 {
                            let has = prog.classes()[n + c / 256][c % 256 / 8] >> (c % 8) & 1;
                            let c = char::from_u32(c as u32).unwrap();
                            assert_eq!(has != 0, matches(&code, c), "{what} {c:?}");
                        }
                    }
                    assert_eq!(prog.ask(item).is_some(), kind == Wide::Ask, "{what}");
                    if let (Some(ask), true) = (prog.ask(item), pattern == set) {
                        for &c in &wide {
                            let has = ask.has(u32::from(c));
                            assert_eq!(has, Some(matches(&code, c)), "{what} {c:?}");
                        }
                    }
                    if kind != Wide::Ask && pattern == set {
                        for &c in &wide {
                            assert_eq!(kind == Wide::All, matches(&code, c), "{what} {c:?}");
                        }
                    }
                }
            }
        }
        assert!(kinds.iter().all(|&count| count > 20), "{kinds:?}");
    }

    #[test]
    fn an_assertion_has_its_items_and_the_count_of_the_way_back() {
        use Inst::*;
        let prog = program("(?<!ab)(?=c+)", 0).unwrap();
        let one = |c| One(Item::Char(c));
        let look = |negative, next, end| Look {
            negative,
            next,
            end,
        };
        assert_eq!(
            prog.insts()[1..6],
            [
                look(true, NONE, 5),
                Behind(2),
                one(b'a'),
                one(b'b'),
                LookEnd
            ]
        );
        assert_eq!(prog.insts()[6], look(false, NONE, 8));
        assert_eq!(prog.insts()[8], LookEnd);

        let prog = program("(?<=a|(b)c)", 0).unwrap();
        assert_eq!(
            prog.insts()[1..4],
            [look(false, 4, 10), Behind(1), one(b'a')]
        );
        assert_eq!(
            prog.insts()[4],
            Alt {
                ket: 10,
                next: NONE
            }
        );
        assert_eq!(prog.insts()[5], Behind(2));
        assert_eq!(prog.insts()[10], LookEnd);
    }

    #[test]
    fn edges_of_words_ask_with_properties() {
        assert_eq!(program(r"\ba", PCRE2_UTF).unwrap().edges(), None);
        let prog = program(r"\ba\B", PCRE2_UTF | PCRE2_UCP).unwrap();
        assert_eq!(prog.wide(prog.edges().unwrap()), Wide::Ask);
        assert_eq!(prog.insts()[1], Inst::WordBoundary(true));
        assert_eq!(prog.insts()[3], Inst::WordBoundary(false));
    }

    #[test]
    fn a_program_stops_fitting_after_a_change_of_options() {
        let mut code = compile(b"ab", 0, None).unwrap();
        let fit = Program::build(&code.real_code()).unwrap().fit();
        assert!(fit.fits(&code.real_code()));
        code.allow_invalid_utf();
        assert!(!fit.fits(&code.real_code()));
    }
}
