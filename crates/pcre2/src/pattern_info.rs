//! The callouts of a compiled pattern. After `pcre2_callout_enumerate()` in
//! pcre2_pattern_info.c. The other information about a pattern is in the
//! fields of its compiled code.

use crate::compile::Code;
use crate::config::LINK_SIZE;
use crate::consts::*;
use crate::internal::*;
use crate::opcodes::OP_LENGTHS;
use crate::utf::UTF8_TABLE4;

/// A callout of a compiled pattern. `pcre2_callout_enumerate_block` of the
/// original.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct CalloutEnumerateBlock<'a> {
    /// The version of the block, zero.
    pub version: u32,
    /// The offset in the pattern of the item after the callout.
    pub pattern_position: usize,
    /// The length of the item after the callout in the pattern.
    pub next_item_length: usize,
    /// The number of a callout with a number, otherwise zero.
    pub callout_number: u32,
    /// The offset in the pattern of the string of a callout with a string.
    pub callout_string_offset: usize,
    /// The string of a callout with a string.
    pub callout_string: Option<&'a [u8]>,
    /// The delimiter that the string starts with in the pattern. The
    /// original leaves it in the byte before the string.
    pub callout_string_delimiter: u8,
}

/// Calls `callback` for each callout of a pattern, in the order of the
/// pattern. A callback that returns a value other than zero ends the
/// enumeration with that value. Returns zero after the last callout.
pub fn callout_enumerate<F>(code: &Code, mut callback: F) -> i32
where
    F: FnMut(&CalloutEnumerateBlock) -> i32,
{
    let re = code.real_code();
    let utf = re.overall_options & PCRE2_UTF != 0;
    let code = &re.code;
    let at = |index: usize| code.get(index).copied().unwrap_or(OP_END);
    let link = |index: usize| (usize::from(at(index)) << 8) | usize::from(at(index + 1));
    let mut cc = 0;

    loop {
        let op = at(cc);
        let Some(&length) = OP_LENGTHS.get(usize::from(op)) else {
            return PCRE2_ERROR_INTERNAL;
        };
        match op {
            OP_END => return 0,

            // A character that a repeat may follow has more code units in
            // UTF mode than its fixed length counts.
            OP_CHAR..=OP_NOTPOSUPTOI => {
                cc += length;
                let last = at(cc - 1);
                if utf && last >= 0xc0 {
                    cc += usize::from(UTF8_TABLE4[usize::from(last & 0x3f)]);
                }
            }
            // A repeated property has its type and value after it.
            OP_TYPESTAR..=OP_TYPEPOSUPTO => {
                cc += length;
                let last = at(cc - 1);
                if last == OP_PROP || last == OP_NOTPROP {
                    cc += 2;
                }
            }
            OP_XCLASS | OP_ECLASS => cc += link(cc + 1),
            OP_MARK | OP_COMMIT_ARG | OP_PRUNE_ARG | OP_SKIP_ARG | OP_THEN_ARG => {
                cc += length + usize::from(at(cc + 1));
            }
            OP_CALLOUT => {
                let block = CalloutEnumerateBlock {
                    version: 0,
                    pattern_position: link(cc + 1),
                    next_item_length: link(cc + 1 + LINK_SIZE),
                    callout_number: u32::from(at(cc + 1 + 2 * LINK_SIZE)),
                    callout_string_offset: 0,
                    callout_string: None,
                    callout_string_delimiter: 0,
                };
                let rc = callback(&block);
                if rc != 0 {
                    return rc;
                }
                cc += length;
            }
            OP_CALLOUT_STR => {
                // The string ends with a zero, and its delimiter is the
                // code unit before it.
                let total = link(cc + 1 + 2 * LINK_SIZE);
                let start = cc + 1 + 4 * LINK_SIZE + 1;
                let string_length = total.saturating_sub(1 + 4 * LINK_SIZE + 2);
                let block = CalloutEnumerateBlock {
                    version: 0,
                    pattern_position: link(cc + 1),
                    next_item_length: link(cc + 1 + LINK_SIZE),
                    callout_number: 0,
                    callout_string_offset: link(cc + 1 + 3 * LINK_SIZE),
                    callout_string: code.get(start..start + string_length),
                    callout_string_delimiter: at(start - 1),
                };
                let rc = callback(&block);
                if rc != 0 {
                    return rc;
                }
                // A broken length must not stop the walk.
                cc += total.max(1);
            }
            _ => cc += length.max(1),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The callouts of a pattern, each as its number or its string with
    /// the delimiter, and its place in the pattern.
    fn callouts(pattern: &[u8], options: u32) -> Vec<(String, usize, usize)> {
        let code = crate::compile(pattern, options, None).expect("a valid pattern");
        let mut found = Vec::new();
        let rc = callout_enumerate(&code, |cb| {
            let name = match cb.callout_string {
                Some(string) => format!(
                    "{}{}",
                    char::from(cb.callout_string_delimiter),
                    String::from_utf8_lossy(string)
                ),
                None => cb.callout_number.to_string(),
            };
            found.push((name, cb.pattern_position, cb.next_item_length));
            0
        });
        assert_eq!(rc, 0);
        found
    }

    #[test]
    fn callouts_come_in_the_order_of_the_pattern() {
        assert_eq!(
            callouts(b"a(?C1)b(?C'x')c(?C)", 0),
            [
                ("1".to_string(), 6, 1),
                ("'x".to_string(), 14, 1),
                ("0".to_string(), 19, 0)
            ]
        );
    }

    #[test]
    fn walk_passes_items_of_varying_length() {
        // A UTF character after a repeat, a repeated property, an extended
        // class and a mark lie before the callout.
        let pattern = "é+\\p{L}*[\\x{100}z](*MARK:ab)(?C2)x".as_bytes();
        assert_eq!(callouts(pattern, PCRE2_UTF), [("2".to_string(), 34, 1)]);
    }

    #[test]
    fn callback_ends_the_walk() {
        let code = crate::compile(b"(?C1)(?C2)", 0, None).expect("a valid pattern");
        let mut count = 0;
        let rc = callout_enumerate(&code, |_| {
            count += 1;
            7
        });
        assert_eq!((rc, count), (7, 1));
    }
}
