//! The code units of patterns, subjects and compiled code. The original is
//! built three times, with `PCRE2_CODE_UNIT_WIDTH` 8, 16 and 32, and
//! `PCRE2_UCHAR` is the code unit of each build. The port has one generic
//! library over the types that implement `CodeUnit`, and the places where
//! the builds of the original differ ask for `U::WIDTH`.
//!
//! Only the 8-bit code unit exists so far.

use std::fmt::Debug;
use std::hash::Hash;

use crate::opcodes::{op_lengths, OP_TABLE_LENGTH};
use crate::utf::{self, UtfError};

mod sealed {
    pub trait Sealed {}
    impl Sealed for u8 {}
}

/// A code unit of one of the widths of the original. The trait is sealed.
pub trait CodeUnit:
    sealed::Sealed + Copy + Eq + Ord + Hash + Default + Debug + Send + Sync + 'static
{
    /// The width in bits, `PCRE2_CODE_UNIT_WIDTH`.
    const WIDTH: u32;
    /// The code units of a link in compiled code, `LINK_SIZE`.
    const LINK_SIZE: usize;
    /// The code units of a 16-bit value in compiled code, `IMM2_SIZE`.
    const IMM2_SIZE: usize;
    /// The most code units of one character in UTF mode.
    const MAX_UTF_UNITS: usize;
    /// The code units of the bitmap of a class, 32 bytes.
    const CLASS_MAP_SIZE: usize = 32 / (Self::WIDTH as usize / 8);
    /// The lengths of the opcodes, `OP_lengths` of this width.
    const OP_LENGTHS: [usize; OP_TABLE_LENGTH] =
        op_lengths(Self::LINK_SIZE, Self::IMM2_SIZE, Self::CLASS_MAP_SIZE);

    /// The value of the code unit.
    fn to_u32(self) -> u32;
    /// A code unit with the low bits of a value.
    fn from_u32(value: u32) -> Self;

    /// Checks a string for valid UTF of this width.
    fn valid_utf(text: &[Self]) -> Result<(), UtfError>;
    /// Reads the character at a position and moves the position after it,
    /// `GETCHARINC`. Without UTF a character is one code unit.
    fn get_char_inc(text: &[Self], ptr: &mut usize, utf: bool) -> u32;
    /// The number of code units after the first one of a character,
    /// `GET_EXTRALEN`, zero for a character of one code unit.
    fn extra_units(first: Self) -> usize;
    /// Whether a code unit continues a character in UTF mode,
    /// `NOT_FIRSTCU`.
    fn not_first_cu(unit: Self) -> bool;
    /// Moves a position in UTF mode back to the first code unit of its
    /// character, `BACKCHAR`. The start of the text stops the move.
    fn back_char(text: &[Self], ptr: usize) -> usize;
    /// Writes a character in UTF form, `PRIV(ord2utf)`, and returns the
    /// number of code units. The buffer has room for `MAX_UTF_UNITS`.
    fn ord2utf(c: u32, buffer: &mut [Self]) -> usize;
    /// A byte of code units in the order of memory, as the original reads
    /// the bitmap of a class through a pointer to bytes.
    fn byte_of(units: &[Self], index: usize) -> Option<u8>;
}

/// Reads the character at a position, `GETCHARINC`.
pub(crate) fn get_char_inc<U: CodeUnit>(text: &[U], ptr: &mut usize, utf: bool) -> u32 {
    U::get_char_inc(text, ptr, utf)
}

/// Reads the character at a position without a move and tells its length
/// in code units, `GETCHARLEN`.
pub(crate) fn get_char_len<U: CodeUnit>(text: &[U], ptr: usize, utf: bool) -> (u32, usize) {
    let mut end = ptr;
    let c = U::get_char_inc(text, &mut end, utf);
    (c, end - ptr)
}

/// Moves a position in UTF mode back to the start of its character,
/// `BACKCHAR`.
pub(crate) fn back_char<U: CodeUnit>(text: &[U], ptr: usize) -> usize {
    U::back_char(text, ptr)
}

/// Moves a position in UTF mode to the start of the next character,
/// `FORWARDCHARTEST` up to the end of the text.
pub(crate) fn forward_char<U: CodeUnit>(text: &[U], mut ptr: usize, utf: bool) -> usize {
    if utf {
        while ptr < text.len() && U::not_first_cu(text[ptr]) {
            ptr += 1;
        }
    }
    ptr
}

/// Moves a position over the code units that continue a character, but not
/// to `end` or beyond.
pub(crate) fn skip_continuation<U: CodeUnit>(text: &[U], mut ptr: usize, end: usize) -> usize {
    while ptr < end && U::not_first_cu(text[ptr]) {
        ptr += 1;
    }
    ptr
}

/// Writes a character in UTF form, `PRIV(ord2utf)`.
pub(crate) fn ord2utf<U: CodeUnit>(c: u32, buffer: &mut [U]) -> usize {
    U::ord2utf(c, buffer)
}

impl CodeUnit for u8 {
    const WIDTH: u32 = 8;
    const LINK_SIZE: usize = 2;
    const IMM2_SIZE: usize = 2;
    const MAX_UTF_UNITS: usize = 6;

    fn to_u32(self) -> u32 {
        u32::from(self)
    }

    fn from_u32(value: u32) -> Self {
        value as u8
    }

    fn valid_utf(text: &[Self]) -> Result<(), UtfError> {
        utf::valid_utf(text)
    }

    fn get_char_inc(text: &[Self], ptr: &mut usize, utf: bool) -> u32 {
        utf::get_char_inc(text, ptr, utf)
    }

    fn extra_units(first: Self) -> usize {
        utf::extra_units(first)
    }

    fn not_first_cu(unit: Self) -> bool {
        utf::not_first_cu(unit)
    }

    fn back_char(text: &[Self], ptr: usize) -> usize {
        utf::back_char(text, ptr)
    }

    fn byte_of(units: &[Self], index: usize) -> Option<u8> {
        units.get(index).copied()
    }

    fn ord2utf(c: u32, buffer: &mut [Self]) -> usize {
        let mut units = [0; 6];
        let length = utf::ord2utf(c, &mut units);
        buffer[..length].copy_from_slice(&units[..length]);
        length
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::LINK_SIZE;
    use crate::internal::IMM2_SIZE;

    #[test]
    fn the_8_bit_unit_has_the_sizes_of_the_original() {
        assert_eq!(<u8 as CodeUnit>::LINK_SIZE, LINK_SIZE);
        assert_eq!(<u8 as CodeUnit>::IMM2_SIZE, IMM2_SIZE);
        assert_eq!(u8::from_u32(0x1234), 0x34);
        assert_eq!(0xe9u8.to_u32(), 0xe9);
        let mut ptr = 0;
        assert_eq!(u8::get_char_inc("é".as_bytes(), &mut ptr, true), 0xe9);
        assert_eq!(ptr, 2);
        assert_eq!(u8::extra_units(0xe2), 2);
        assert!(u8::not_first_cu(0x80));
    }
}
