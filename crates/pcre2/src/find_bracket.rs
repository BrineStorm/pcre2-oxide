//! Steps through compiled code. After pcre2_find_bracket.c and
//! `find_recurse()` of pcre2_compile.c.

use crate::config::LINK_SIZE;
use crate::internal::*;

/// The code unit at an index of the code. Past the end it is the opcode
/// that ends the code.
pub(crate) fn at(code: &[u8], index: usize) -> u8 {
    code.get(index).copied().unwrap_or(OP_END)
}

/// A value of two code units in the code.
pub(crate) fn get2(code: &[u8], index: usize) -> usize {
    (usize::from(at(code, index)) << 8) | usize::from(at(code, index + 1))
}

/// The index of the item after the one at `index`. Most items have a fixed
/// length. The others have it in the code, or are followed by a property,
/// by the name of a verb or by a character of several code units.
pub(crate) fn next_item(code: &[u8], index: usize, utf: bool) -> usize {
    let c = at(code, index);

    // A class with a list of characters, a class with set operations and a
    // callout with a string have their length in the code.
    if c == OP_XCLASS || c == OP_ECLASS {
        return index + get2(code, index + 1);
    }
    if c == OP_CALLOUT_STR {
        return index + get2(code, index + 1 + 2 * LINK_SIZE);
    }

    let mut next = index;
    match c {
        // A repeat of a property has the two code units of the property.
        OP_TYPESTAR | OP_TYPEMINSTAR | OP_TYPEPLUS | OP_TYPEMINPLUS | OP_TYPEQUERY
        | OP_TYPEMINQUERY | OP_TYPEPOSSTAR | OP_TYPEPOSPLUS | OP_TYPEPOSQUERY => {
            let item = at(code, index + 1);
            if item == OP_PROP || item == OP_NOTPROP {
                next += 2;
            }
        }
        OP_TYPEUPTO | OP_TYPEMINUPTO | OP_TYPEEXACT | OP_TYPEPOSUPTO => {
            let item = at(code, index + 1 + IMM2_SIZE);
            if item == OP_PROP || item == OP_NOTPROP {
                next += 2;
            }
        }

        // A verb with a name has the length of the name.
        OP_MARK | OP_COMMIT_ARG | OP_PRUNE_ARG | OP_SKIP_ARG | OP_THEN_ARG => {
            next += usize::from(at(code, index + 1));
        }
        _ => {}
    }
    next += OP_LENGTHS[usize::from(c)];

    // In UTF mode the opcodes for a character and its repeats may be
    // followed by a character of several code units. The length in the
    // table is for one.
    if utf && (OP_CHAR..=OP_NOTPOSUPTOI).contains(&c) {
        let lead = at(code, next.saturating_sub(1));
        if lead >= 0xc0 {
            next += usize::from(UTF8_TABLE4[usize::from(lead & 0x3f)]);
        }
    }
    next
}

/// Finds the start of a capture group by its number, from an index in the
/// code. A negative number finds the next step back of a lookbehind
/// instead. `_pcre2_find_bracket()` of the original.
pub(crate) fn find_bracket(code: &[u8], mut index: usize, utf: bool, number: i32) -> Option<usize> {
    loop {
        let c = at(code, index);
        if c == OP_END {
            return None;
        }
        if (c == OP_REVERSE || c == OP_VREVERSE) && number < 0 {
            return Some(index);
        }
        if matches!(c, OP_CBRA | OP_SCBRA | OP_CBRAPOS | OP_SCBRAPOS)
            && get2(code, index + 1 + LINK_SIZE) as i32 == number
        {
            return Some(index);
        }
        let next = next_item(code, index, utf);
        if next <= index {
            return None;
        }
        index = next;
    }
}

/// Finds the next call of a group from an index in the code.
/// `find_recurse()` of the original.
pub(crate) fn find_recurse(code: &[u8], mut index: usize, utf: bool) -> Option<usize> {
    loop {
        let c = at(code, index);
        if c == OP_END {
            return None;
        }
        if c == OP_RECURSE {
            return Some(index);
        }
        let next = next_item(code, index, utf);
        if next <= index {
            return None;
        }
        index = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn capture_group_is_found_by_its_number() {
        let code = [
            OP_BRA, 0, 21, OP_CBRA, 0, 7, 0, 1, OP_CHAR, b'a', OP_KET, 0, 7, OP_SCBRA, 0, 5, 0, 2,
            OP_KET, 0, 5, OP_KET, 0, 21, OP_END,
        ];
        assert_eq!(find_bracket(&code, 0, false, 1), Some(3));
        assert_eq!(find_bracket(&code, 0, false, 2), Some(13));
        assert_eq!(find_bracket(&code, 4, false, 1), None);
        assert_eq!(find_bracket(&code, 0, false, 3), None);
        assert_eq!(find_bracket(&code, 0, false, -1), None);
    }

    #[test]
    fn step_back_of_a_lookbehind_is_found_with_a_negative_number() {
        let code = [
            OP_BRA,
            0,
            13,
            OP_ASSERTBACK,
            0,
            7,
            OP_REVERSE,
            0,
            1,
            OP_CHAR,
            b'a',
            OP_KET,
            0,
            7,
            OP_KET,
            0,
            13,
            OP_END,
        ];
        assert_eq!(find_bracket(&code, 0, false, -1), Some(6));
        assert_eq!(find_bracket(&code, 0, false, 1), None);
    }

    #[test]
    fn call_of_a_group_is_found() {
        let code = [
            OP_BRA, 0, 9, OP_CHAR, b'a', OP_RECURSE, 0, 0, OP_KET, 0, 9, OP_END,
        ];
        assert_eq!(find_recurse(&code, 0, false), Some(5));
        assert_eq!(find_recurse(&code, 6 + LINK_SIZE, false), None);
        // The search ends at the end of the code, also without its opcode.
        assert_eq!(find_recurse(&code[..5], 0, false), None);
    }
}
