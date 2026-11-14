//! The backtracking frame, `heapframe` of pcre2_intmodedep.h, and the
//! views through which the engine reads and writes it.
//!
//! The opcodes reach a frame through the methods of a view alone, as the
//! original reaches it through its `F` and `L` macros. Where the frames
//! and their vectors of offsets live is the business of this file.
//!
//! The state that an opcode keeps over `RMATCH` is the union `fields` of
//! the original, four words of eight bytes. Each opcode sees them through
//! an overlay with the name and the order of fields of its member of the
//! union. A pair of `uint32_t` shares a word, the first one in its low
//! half. The halves are kept as two numbers, so that a count or a
//! character is read and written on its own, without the other half.

use super::engine::Matcher;
use crate::code_unit::CodeUnit;
use std::ops::{Deref, DerefMut, Range};

/// The count of words in the union `fields`, the size of its largest
/// members `char_repeat`, `eclass_repeat`, `ref_repeat` and
/// `op_assert_scs`.
const FIELD_WORDS: usize = 4;

/// A backtracking frame, `heapframe` of the original without its vector of
/// offsets.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Frame {
    ecode: usize,
    back_frame: usize,
    rdepth: u32,
    group_frame_type: u32,
    return_id: u8,
    op: u8,
    byte1: u8,
    byte2: u8,
    fields: [Word; FIELD_WORDS],
    tail: Tail,
}

/// The fields of a frame from `eptr` on. A new frame starts with a copy of
/// them and of the vector of offsets, so they lie together and are copied
/// as one block, as the original copies them.
#[derive(Debug, Clone, Copy, Default)]
struct Tail {
    eptr: usize,
    start_match: usize,
    mark: Option<usize>,
    recurse_last_used: usize,
    current_recurse: u32,
    capture_last: u32,
    last_group_offset: usize,
    offset_top: usize,
}

/// A view of a frame. `F` is a shared borrow for reading or a unique one
/// for writing as well.
#[derive(Clone, Copy)]
pub(crate) struct View<F>(F);

/// A frame for reading.
pub(crate) type FrameRef<'a> = View<&'a Frame>;
/// A frame for reading and writing.
pub(crate) type FrameMut<'a> = View<&'a mut Frame>;

/// Makes the methods that read and write the fields of a frame outside the
/// union. `[tail]` marks a field of the tail.
macro_rules! frame_fields {
    ($($(#[$doc:meta])* $([$part:ident])? $get:ident, $set:ident: $type:ty;)*) => {
        impl<F: Deref<Target = Frame>> View<F> {
            $(
                $(#[$doc])*
                #[inline(always)]
                pub(crate) fn $get(&self) -> $type {
                    self.0.$($part.)?$get
                }
            )*
        }

        impl<F: DerefMut<Target = Frame>> View<F> {
            $(
                #[inline(always)]
                pub(crate) fn $set(&mut self, value: $type) {
                    self.0.$($part.)?$get = value;
                }
            )*
        }
    };
}

frame_fields! {
    /// The position in the code.
    ecode, set_ecode: usize;
    /// The number of frames to go back on `RRETURN`.
    back_frame, set_back_frame: usize;
    /// The index of this frame in the vector.
    rdepth, set_rdepth: u32;
    /// The kind of group that this frame starts, or 0.
    group_frame_type, set_group_frame_type: u32;
    /// Where this frame resumes after `RMATCH`.
    return_id, set_return_id: u8;
    /// The opcode that this frame works on.
    op, set_op: u8;
    /// A small value of an opcode, such as the length of a character.
    byte1, set_byte1: u8;
    /// Another small value, such as the length of the other case.
    byte2, set_byte2: u8;
    /// The position in the subject.
    [tail] eptr, set_eptr: usize;
    /// The start of the match, which `\K` can move.
    [tail] start_match, set_start_match: usize;
    /// The position of the name of the most recent mark in the code.
    [tail] mark, set_mark: Option<usize>;
    /// The last character used when a recursion started.
    [tail] recurse_last_used, set_recurse_last_used: usize;
    /// The number of the group of the innermost recursion.
    [tail] current_recurse, set_current_recurse: u32;
    /// The number of the most recent capture.
    [tail] capture_last, set_capture_last: u32;
    /// The index of the frame that started the innermost open group, or
    /// `PCRE2_UNSET`.
    [tail] last_group_offset, set_last_group_offset: usize;
    /// The count of offsets in the vector of this frame that are in use.
    [tail] offset_top, set_offset_top: usize;
}

impl<F: DerefMut<Target = Frame>> View<F> {
    /// Moves the code position forward.
    #[inline(always)]
    pub(crate) fn add_ecode(&mut self, count: usize) {
        self.0.ecode += count;
    }

    /// Moves the subject position forward.
    #[inline(always)]
    pub(crate) fn add_eptr(&mut self, count: usize) {
        self.0.tail.eptr += count;
    }

    /// Moves the subject position back.
    #[inline(always)]
    pub(crate) fn sub_eptr(&mut self, count: usize) {
        self.0.tail.eptr -= count;
    }
}

/// A word of the union, eight bytes. A pair of `uint32_t` of the original
/// is its two halves, and a pointer or a size takes both.
#[derive(Debug, Clone, Copy, Default)]
#[repr(C, align(8))]
pub(crate) struct Word {
    low: u32,
    high: u32,
}

/// A place in a word of the union.
pub(crate) trait Part {
    type Value;
    fn get(word: &Word) -> Self::Value;
    fn put(word: &mut Word, value: Self::Value);
}

/// A whole word, a position or a length.
pub(crate) struct Whole;
/// The low half of a word, the first `uint32_t` of a pair.
pub(crate) struct Low;
/// The high half of a word, the second `uint32_t` of a pair.
pub(crate) struct High;

impl Part for Whole {
    type Value = usize;

    // The compiler reads and writes the two halves as one number.
    #[inline(always)]
    fn get(word: &Word) -> usize {
        (u64::from(word.low) | u64::from(word.high) << 32) as usize
    }

    #[inline(always)]
    fn put(word: &mut Word, value: usize) {
        word.low = value as u32;
        word.high = (value as u64 >> 32) as u32;
    }
}

impl Part for Low {
    type Value = u32;

    #[inline(always)]
    fn get(word: &Word) -> u32 {
        word.low
    }

    #[inline(always)]
    fn put(word: &mut Word, value: u32) {
        word.low = value;
    }
}

impl Part for High {
    type Value = u32;

    #[inline(always)]
    fn get(word: &Word) -> u32 {
        word.high
    }

    #[inline(always)]
    fn put(word: &mut Word, value: u32) {
        word.high = value;
    }
}

/// Makes an overlay of the union: its type, the method of a view that
/// gives it, and the methods that read and write its fields. A field is
/// the number of its word, its part of the word and the names of the two
/// methods.
macro_rules! overlay {
    (
        $(#[$doc:meta])*
        $method:ident -> $name:ident {
            $($(#[$field_doc:meta])* $word:literal $part:ident $get:ident $set:ident,)*
        }
    ) => {
        $(#[$doc])*
        pub(crate) struct $name<F>(F);

        impl<F: Deref<Target = Frame>> View<F> {
            $(#[$doc])*
            #[inline(always)]
            pub(crate) fn $method(self) -> $name<F> {
                $name(self.0)
            }
        }

        // Some opcodes only write a field, or read it through another
        // method of the overlay.
        #[allow(dead_code)]
        impl<F: Deref<Target = Frame>> $name<F> {
            $(
                $(#[$field_doc])*
                #[inline(always)]
                pub(crate) fn $get(&self) -> <$part as Part>::Value {
                    <$part as Part>::get(&self.0.fields[$word])
                }
            )*
        }

        impl<F: DerefMut<Target = Frame>> $name<F> {
            $(
                #[inline(always)]
                pub(crate) fn $set(&mut self, value: <$part as Part>::Value) {
                    <$part as Part>::put(&mut self.0.fields[$word], value);
                }
            )*
        }

        #[cfg(test)]
        impl $name<&mut Frame> {
            /// Writes another value to each field and reads them all back,
            /// which fails when two fields share a place.
            fn check_fields() {
                let mut frame = Frame::default();
                let mut view = $name(&mut frame);
                let mut number = 0u32;
                $(
                    number += 1;
                    view.$set(number.try_into().unwrap());
                )*
                let mut number = 0u32;
                $(
                    number += 1;
                    assert_eq!(u64::from(number), view.$get() as u64, stringify!($name $get));
                )*
            }
        }
    };
}

/// Gives the overlay of a repeat the step of a minimizing repeat. The
/// counts are the two halves of the word with the given number.
macro_rules! count_up {
    ($($name:ident $word:literal,)*) => {
        $(
            impl<F: DerefMut<Target = Frame>> $name<F> {
                /// One more item for a minimizing repeat, `Lmin++ >= Lmax`
                /// of the original. False when the greatest count is
                /// reached.
                #[inline(always)]
                pub(crate) fn count_up(&mut self) -> bool {
                    let word = &mut self.0.fields[$word];
                    if word.low >= word.high {
                        return false;
                    }
                    word.low += 1;
                    true
                }
            }
        )*
    };
}

overlay! {
    /// The state of a repeat of one character, `char_repeat`. The frame
    /// has the lengths of the character and of its other case in `byte1`
    /// and `byte2`.
    char_repeat -> CharRepeat {
        /// The position in the subject where the repeat started.
        0 Whole start_eptr set_start_eptr,
        /// The position of a character of several code units in the code.
        1 Whole charptr set_charptr,
        /// The least and the greatest count. A minimizing repeat counts up
        /// in `min`.
        2 Low min set_min,
        2 High max set_max,
        /// The character and its other case.
        3 Low c set_c,
        3 High oc set_oc,
    }
}

overlay! {
    /// The state of a repeat of a character that must not match,
    /// `charnot_repeat`.
    charnot_repeat -> CharnotRepeat {
        0 Whole start_eptr set_start_eptr,
        1 Low min set_min,
        1 High max set_max,
        /// The character and its other case.
        2 Low c set_c,
        2 High oc set_oc,
    }
}

overlay! {
    /// The state of a repeat of a class. One overlay serves the three
    /// kinds of classes, which share their code here. It is
    /// `eclass_repeat` of the original, which has the length that
    /// `class_repeat` and `xclass_repeat` lack.
    class_repeat -> ClassRepeat {
        0 Whole start_eptr set_start_eptr,
        /// The position of the data of the class in the code and its
        /// length.
        1 Whole data set_data,
        2 Whole length set_length,
        3 Low min set_min,
        3 High max set_max,
    }
}

overlay! {
    /// The state of a repeat of a character type, of a property or of
    /// `\X`, `type_repeat`. The frame has the type of a property in
    /// `byte1`, where the original has a resume point for each type.
    type_repeat -> TypeRepeat {
        0 Whole start_eptr set_start_eptr,
        1 Low min set_min,
        1 High max set_max,
        /// The opcode of the type and the value of a property.
        2 Low ctype set_ctype,
        2 High propvalue set_propvalue,
    }
}

overlay! {
    /// The state of a repeat of a back reference, `ref_repeat`. The frame
    /// has the caseless flag and the case options in `byte1` and `byte2`.
    ref_repeat -> RefRepeat {
        /// The position in the subject where the repeat started.
        0 Whole start set_start,
        /// The index of the group in the vector of offsets and the length
        /// of its string.
        1 Whole offset set_offset,
        2 Whole length set_length,
        3 Low min set_min,
        3 High max set_max,
    }
}

count_up! {
    CharRepeat 2,
    CharnotRepeat 1,
    ClassRepeat 3,
    TypeRepeat 1,
    RefRepeat 3,
}

overlay! {
    /// The state of a group loop, `op_bra`.
    op_bra -> OpBra {
        /// The kind of frame that the loop gives to the frames of its
        /// branches.
        0 Low frame_type set_frame_type,
    }
}

overlay! {
    /// The state of a possessive group with an unlimited repeat,
    /// `op_brapos`. The frame has in `byte1` whether the group matched
    /// once and in `byte2` whether it may match zero times.
    op_brapos -> OpBrapos {
        /// The position in the subject where the repetition started.
        0 Whole start_eptr set_start_eptr,
        /// The position of the group in the code.
        1 Whole start_group set_start_group,
        2 Low frame_type set_frame_type,
    }
}

overlay! {
    /// The state of a call of a group, `op_recurse`.
    op_recurse -> OpRecurse {
        /// The position of the branch that runs in the code.
        0 Whole start_branch set_start_branch,
        1 Low frame_type set_frame_type,
    }
}

overlay! {
    /// The state of a scan of a substring, `op_assert_scs`: the end of the
    /// subject, the position, the distance to the true end of the subject
    /// and the options of the match from outside the scan.
    op_assert_scs -> OpAssertScs {
        0 Whole saved_end_subject set_saved_end_subject,
        1 Whole saved_eptr set_saved_eptr,
        2 Whole true_end_extra set_true_end_extra,
        3 Low saved_moptions set_saved_moptions,
    }
}

overlay! {
    /// The state of a conditional group whose condition is an assertion,
    /// `op_cond`. The frame has in `byte1` whether the assertion is a
    /// positive one.
    op_cond -> OpCond {
        /// The position of the branch of the assertion that runs.
        0 Whole start_branch set_start_branch,
        /// The way to the second branch of the group.
        1 Whole length set_length,
    }
}

overlay! {
    /// The state of a lookbehind of varying length, `op_vreverse`.
    op_vreverse -> OpVreverse {
        /// The least and the greatest count of characters to move back.
        0 Low min set_min,
        0 High max set_max,
    }
}

impl<U: CodeUnit> Matcher<'_, U> {
    /// The current frame, for reading.
    #[inline(always)]
    pub fn fr(&self) -> FrameRef<'_> {
        View(&self.frames[self.f])
    }

    /// The current frame, for writing.
    #[inline(always)]
    pub fn fm(&mut self) -> FrameMut<'_> {
        View(&mut self.frames[self.f])
    }

    /// The frame at an index, for reading.
    #[inline(always)]
    pub fn frame(&self, index: usize) -> FrameRef<'_> {
        View(&self.frames[index])
    }

    /// The frame at an index, for writing.
    #[inline(always)]
    pub fn frame_mut(&mut self, index: usize) -> FrameMut<'_> {
        View(&mut self.frames[index])
    }

    /// The range of the vector of offsets of a frame.
    #[inline(always)]
    fn ovec(&self, frame: usize) -> Range<usize> {
        frame * self.ovec_len..(frame + 1) * self.ovec_len
    }

    /// The vector of offsets of the current frame, `Fovector`.
    #[inline(always)]
    pub fn offsets(&self) -> &[usize] {
        &self.ovectors[self.ovec(self.f)]
    }

    /// Sets the pair of offsets at `at` in the vector of the current
    /// frame, which the caller has checked to be inside the vector.
    #[inline(always)]
    pub fn set_offset_pair(&mut self, at: usize, start: usize, end: usize) {
        let base = self.ovec(self.f).start;
        self.ovectors[base + at] = start;
        self.ovectors[base + at + 1] = end;
    }

    /// Copies the offsets in `range` from the vector of one frame to the
    /// same places in the vector of another.
    pub fn copy_offsets(&mut self, from: usize, to: usize, range: Range<usize>) {
        let (from, to) = (self.ovec(from).start, self.ovec(to).start);
        self.ovectors
            .copy_within(from + range.start..from + range.end, to + range.start);
    }

    /// Copies the first `count` offsets of the current frame into the
    /// vector of the caller, after its pair for the whole match.
    pub fn give_offsets(&mut self, count: usize) {
        let from = self.ovec(self.f).start;
        self.ovector[2..count + 2].copy_from_slice(&self.ovectors[from..from + count]);
    }

    /// Copies the part of a frame that a new frame takes over, the fields
    /// from `eptr` on and the vector of offsets, from the current frame to
    /// an earlier one.
    pub fn copy_tail_back(&mut self, to: usize) {
        self.frames[to].tail = self.frames[self.f].tail;
        self.copy_offsets(self.f, to, 0..self.ovec_len);
    }

    /// Gives the current frame and frame `n` after it, a new frame. The
    /// new one starts with the part of the current one that the original
    /// copies in `RMATCH`, the fields from `eptr` on and the vector of
    /// offsets.
    #[inline(always)]
    pub(super) fn frame_and_new(&mut self, n: usize) -> (FrameMut<'_>, FrameMut<'_>) {
        // The vectors are short, and a loop saves the call of memmove().
        let length = self.ovec_len;
        let (before, after) = self.ovectors.split_at_mut(n * length);
        let from = &before[self.f * length..][..length];
        for (to, &value) in after[..length].iter_mut().zip(from) {
            *to = value;
        }
        let (before, after) = self.frames.split_at_mut(n);
        let (parent, frame) = (&mut before[self.f], &mut after[0]);
        frame.tail = parent.tail;
        (View(parent), View(frame))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fields_of_an_overlay_have_places_of_their_own() {
        CharRepeat::check_fields();
        CharnotRepeat::check_fields();
        ClassRepeat::check_fields();
        TypeRepeat::check_fields();
        RefRepeat::check_fields();
        OpBra::check_fields();
        OpBrapos::check_fields();
        OpRecurse::check_fields();
        OpAssertScs::check_fields();
        OpCond::check_fields();
        OpVreverse::check_fields();
    }

    #[test]
    fn an_overlay_has_the_words_of_the_original() {
        // `char_repeat` of pcre2_intmodedep.h: two pointers, then `min`
        // and `max` in one word and `c` and `oc` in the next.
        let mut frame = Frame::default();
        let mut repeat = View(&mut frame).char_repeat();
        repeat.set_start_eptr(7);
        repeat.set_charptr(8);
        repeat.set_min(1);
        repeat.set_max(u32::MAX);
        repeat.set_c(0x10ffff);
        repeat.set_oc(3);
        // The union is four words of eight bytes for every size of pointer.
        assert_eq!(size_of_val(&frame.fields), 32);
        let words = |frame: &Frame| frame.fields.map(|word| Whole::get(&word) as u64);
        assert_eq!(
            words(&frame),
            [7, 8, 0xffff_ffff_0000_0001, 0x0000_0003_0010_ffff]
        );

        // `type_repeat`: one pointer, then the counts and the type with
        // the value of a property.
        let mut repeat = View(&mut frame).type_repeat();
        repeat.set_min(2);
        repeat.set_max(5);
        repeat.set_ctype(9);
        repeat.set_propvalue(4);
        assert_eq!(
            words(&frame)[1..3],
            [0x0000_0005_0000_0002, 0x0000_0004_0000_0009]
        );

        // The halves of a word do not disturb each other.
        let mut counts = View(&mut frame).op_vreverse();
        counts.set_max(6);
        counts.set_min(u32::MAX);
        counts.set_max(0);
        assert_eq!((counts.min(), counts.max()), (u32::MAX, 0));
    }

    #[test]
    fn a_minimizing_repeat_counts_up_to_its_greatest_count() {
        // The step works on the word that has the counts of the overlay.
        macro_rules! check {
            ($($overlay:ident)*) => {
                $(
                    let mut frame = Frame::default();
                    let mut repeat = View(&mut frame).$overlay();
                    repeat.set_min(1);
                    repeat.set_max(3);
                    assert!(repeat.count_up());
                    assert!(repeat.count_up());
                    assert!(!repeat.count_up());
                    assert_eq!((repeat.min(), repeat.max()), (3, 3));
                )*
            };
        }
        check!(char_repeat charnot_repeat class_repeat type_repeat ref_repeat);
    }
}
