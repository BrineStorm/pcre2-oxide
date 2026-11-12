//! Reading compiled code. The opcodes, the links between the parts of a
//! group and the values of `IMM2_SIZE` code units, after the macros `GET`
//! and `GET2` of pcre2_intmodedep.h, and the steps over an item and over
//! the branches of a group that several passes of the original take in
//! their own loops.
//!
//! Past the end of the code an opcode reads as `OP_END` and a number as
//! zero, so that damaged code ends a walk instead of a panic.

use crate::config::LINK_SIZE;
use crate::internal::*;

/// The opcode or code unit at an index of the code.
pub fn op(code: &[u8], index: usize) -> u8 {
    code.get(index).copied().unwrap_or(OP_END)
}

/// A link, the distance to another part of the same group, `GET`.
pub fn link(code: &[u8], index: usize) -> usize {
    (0..LINK_SIZE).fold(0, |value, i| value << 8 | usize::from(op(code, index + i)))
}

/// A value of `IMM2_SIZE` code units, such as a group number or a repeat
/// count, `GET2`.
pub fn imm2(code: &[u8], index: usize) -> u32 {
    (0..IMM2_SIZE).fold(0, |value, i| value << 8 | u32::from(op(code, index + i)))
}

/// The end of a group whose first branch starts at `index`, which is the
/// opcode of the `OP_KET` kind after the last branch. A link of zero, which
/// only damaged code has, gives `None`, as the walk would not end.
pub fn group_end(code: &[u8], mut index: usize) -> Option<usize> {
    loop {
        let next = link(code, index + 1);
        if next == 0 {
            return None;
        }
        index += next;
        if op(code, index) != OP_ALT {
            return Some(index);
        }
    }
}

/// The index of the item after the one at `index`. Most items have a fixed
/// length. The others have it in the code, or are followed by a property,
/// by the name of a verb or by a character of several code units.
pub fn next_item(code: &[u8], index: usize, utf: bool) -> usize {
    let c = op(code, index);

    // A class with a list of characters, a class with set operations and a
    // callout with a string have their length in the code.
    if c == OP_XCLASS || c == OP_ECLASS {
        return index + link(code, index + 1);
    }
    if c == OP_CALLOUT_STR {
        return index + link(code, index + 1 + 2 * LINK_SIZE);
    }

    let mut next = index;
    match c {
        // A repeat of a property has the two code units of the property.
        OP_TYPESTAR | OP_TYPEMINSTAR | OP_TYPEPLUS | OP_TYPEMINPLUS | OP_TYPEQUERY
        | OP_TYPEMINQUERY | OP_TYPEPOSSTAR | OP_TYPEPOSPLUS | OP_TYPEPOSQUERY => {
            let item = op(code, index + 1);
            if item == OP_PROP || item == OP_NOTPROP {
                next += 2;
            }
        }
        OP_TYPEUPTO | OP_TYPEMINUPTO | OP_TYPEEXACT | OP_TYPEPOSUPTO => {
            let item = op(code, index + 1 + IMM2_SIZE);
            if item == OP_PROP || item == OP_NOTPROP {
                next += 2;
            }
        }

        // A verb with a name has the length of the name.
        OP_MARK | OP_COMMIT_ARG | OP_PRUNE_ARG | OP_SKIP_ARG | OP_THEN_ARG => {
            next += usize::from(op(code, index + 1));
        }
        _ => {}
    }
    next += OP_LENGTHS[usize::from(c)];

    // In UTF mode the opcodes for a character and its repeats may be
    // followed by a character of several code units. The length in the
    // table is for one.
    if utf && (OP_CHAR..=OP_NOTPOSUPTOI).contains(&c) {
        let lead = op(code, next.saturating_sub(1));
        if lead >= 0xc0 {
            next += usize::from(UTF8_TABLE4[usize::from(lead & 0x3f)]);
        }
    }
    next
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_read_high_byte_first() {
        let code = [OP_BRA, 0x01, 0x02, OP_END];
        assert_eq!(link(&code, 1), 0x0102);
        assert_eq!(imm2(&code, 1), 0x0102);
        assert_eq!(op(&code, 9), OP_END);
        assert_eq!(link(&code, 3), 0);
    }

    #[test]
    fn group_end_follows_the_branches() {
        let code = [
            OP_BRA, 0, 5, OP_CHAR, b'a', OP_ALT, 0, 5, OP_CHAR, b'b', OP_KET, 0, 10, OP_END,
        ];
        assert_eq!(group_end(&code, 0), Some(10));
        // A link of zero stops the walk.
        assert_eq!(group_end(&[OP_BRA, 0, 0, OP_END], 0), None);
    }

    #[test]
    fn items_of_fixed_length_are_stepped_over_by_the_table() {
        let code = [OP_BRA, 0, 7, OP_CHAR, b'a', OP_ANY, OP_KET, 0, 7, OP_END];
        assert_eq!(next_item(&code, 0, false), 3);
        assert_eq!(next_item(&code, 3, false), 5);
        assert_eq!(next_item(&code, 5, false), 6);
        assert_eq!(next_item(&code, 6, false), 9);
    }

    #[test]
    fn character_of_several_code_units_is_stepped_over_in_utf_mode() {
        let code = [OP_CHAR, 0xc3, 0xa9, OP_PLUS, 0xe2, 0x82, 0xac, OP_END];
        assert_eq!(next_item(&code, 0, true), 3);
        assert_eq!(next_item(&code, 3, true), 7);
        // Without UTF the bytes are single characters.
        assert_eq!(next_item(&code, 0, false), 2);
    }

    #[test]
    fn items_with_data_of_variable_length_are_stepped_over() {
        let mark = [OP_MARK, 2, b'a', b'b', 0, OP_END];
        assert_eq!(next_item(&mark, 0, false), 5);
        let property = [OP_TYPESTAR, OP_PROP, 1, 2, OP_END];
        assert_eq!(next_item(&property, 0, false), 4);
        let digits = [OP_TYPESTAR, OP_DIGIT, OP_END];
        assert_eq!(next_item(&digits, 0, false), 2);
        let exact = [OP_TYPEEXACT, 0, 3, OP_NOTPROP, 1, 2, OP_END];
        assert_eq!(next_item(&exact, 0, false), 6);
        let class = [OP_XCLASS, 0, 5, 0, 0, OP_END];
        assert_eq!(next_item(&class, 0, false), 5);
        let callout = [
            OP_CALLOUT_STR,
            0,
            0,
            0,
            0,
            0,
            12,
            0,
            0,
            b'"',
            b'x',
            0,
            OP_END,
        ];
        assert_eq!(next_item(&callout, 0, false), 12);
    }
}
