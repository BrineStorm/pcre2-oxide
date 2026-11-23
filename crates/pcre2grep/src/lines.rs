//! The ends of lines. After `end_of_line()`, `previous_line()` and
//! `write_final_newline()` of pcre2grep.c. Positions are offsets in a
//! buffer.

use pcre2_oxide::raw::{
    PCRE2_NEWLINE_ANY, PCRE2_NEWLINE_ANYCRLF, PCRE2_NEWLINE_CR, PCRE2_NEWLINE_CRLF,
    PCRE2_NEWLINE_NUL,
};

/// The number of bytes after the first one of a UTF-8 character, by the
/// low six bits of a first byte from 0xc0, `utf8_table4`.
const UTF8_TABLE4: [u8; 64] = [
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 3, 3, 3, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5,
];

/// The bits of a first byte that belong to the character, `utf8_table3`.
const UTF8_TABLE3: [u32; 6] = [0xff, 0x1f, 0x0f, 0x07, 0x03, 0x01];

/// Reads a UTF-8 character at `p` that has `extra` more bytes.
fn utf8_char(buffer: &[u8], p: usize, extra: usize) -> u32 {
    let mut shift = 6 * extra;
    let mut c = (u32::from(buffer[p]) & UTF8_TABLE3[extra]) << shift;
    for i in 1..=extra {
        shift -= 6;
        c |= (u32::from(buffer[p + i]) & 0x3f) << shift;
    }
    c
}

/// `end_of_line()`. Finds the end of the line that starts at `p`, before
/// `end`. Gives the position after the line with its newline and the
/// length of the newline, which is zero at the end of the data.
pub fn end_of_line(
    buffer: &[u8],
    mut p: usize,
    end: usize,
    endlinetype: u32,
    utf: bool,
) -> (usize, usize) {
    let find = |p: usize, byte: u8| (p..end).find(|&i| buffer[i] == byte);
    match endlinetype {
        PCRE2_NEWLINE_CR => find(p, b'\r').map_or((end, 0), |i| (i + 1, 1)),
        PCRE2_NEWLINE_NUL => find(p, 0).map_or((end, 0), |i| (i + 1, 1)),
        PCRE2_NEWLINE_CRLF => loop {
            let Some(i) = find(p, b'\r') else {
                return (end, 0);
            };
            p = i + 1;
            if p < end && buffer[p] == b'\n' {
                return (p + 1, 2);
            }
        },
        PCRE2_NEWLINE_ANYCRLF => {
            while p < end {
                match buffer[p] {
                    b'\n' => return (p + 1, 1),
                    b'\r' if p + 1 < end && buffer[p + 1] == b'\n' => return (p + 2, 2),
                    b'\r' => return (p + 1, 1),
                    _ => p += 1,
                }
            }
            (end, 0)
        }
        PCRE2_NEWLINE_ANY => {
            while p < end {
                let mut extra = 0;
                let mut c = u32::from(buffer[p]);
                if utf && c >= 0xc0 {
                    extra = usize::from(UTF8_TABLE4[(c & 0x3f) as usize]);
                    if end - p < 1 + extra {
                        // The end comes halfway through a character.
                        return (end, 0);
                    }
                    c = utf8_char(buffer, p, extra);
                }
                p += 1 + extra;
                match c {
                    0x0a | 0x0b | 0x0c | 0x85 | 0x2028 | 0x2029 => return (p, 1 + extra),
                    0x0d if extra == 0 && p < end && buffer[p] == b'\n' => return (p + 1, 2),
                    0x0d => return (p, 1 + extra),
                    _ => {}
                }
            }
            (end, 0)
        }
        // LF, and anything else just in case.
        _ => find(p, b'\n').map_or((end, 0), |i| (i + 1, 1)),
    }
}

/// `previous_line()`. Finds the start of the line before the one that
/// starts at `p`, after `start`.
pub fn previous_line(
    buffer: &[u8],
    mut p: usize,
    start: usize,
    endlinetype: u32,
    utf: bool,
) -> usize {
    match endlinetype {
        // The original looks for LF before a line with CR newlines too.
        PCRE2_NEWLINE_CR => {
            p -= 1;
            while p > start && buffer[p - 1] != b'\n' {
                p -= 1;
            }
            p
        }
        PCRE2_NEWLINE_NUL => {
            p -= 1;
            while p > start && buffer[p - 1] != 0 {
                p -= 1;
            }
            p
        }
        PCRE2_NEWLINE_CRLF => {
            p = p.saturating_sub(2).max(start);
            loop {
                while p > start && buffer[p - 1] != b'\n' {
                    p -= 1;
                }
                if p == start || (p - start >= 2 && buffer[p - 2] == b'\r') {
                    return p;
                }
                p -= 1;
            }
        }
        PCRE2_NEWLINE_ANYCRLF => {
            if p - start >= 2 && buffer[p - 2] == b'\r' && buffer[p - 1] == b'\n' {
                p -= 2;
            } else {
                p -= 1;
            }
            while p > start && !matches!(buffer[p - 1], b'\n' | b'\r') {
                p -= 1;
            }
            p
        }
        PCRE2_NEWLINE_ANY => {
            if p - start >= 2 && buffer[p - 2] == b'\r' && buffer[p - 1] == b'\n' {
                p -= 2;
            } else {
                if utf {
                    while p > start && buffer[p - 1] & 0xc0 == 0x80 {
                        p -= 1;
                    }
                }
                if p > start {
                    p -= 1;
                }
            }
            while p > start {
                let mut pp = p - 1;
                let c = if utf {
                    while pp > start && buffer[pp] & 0xc0 == 0x80 {
                        pp -= 1;
                    }
                    let c = u32::from(buffer[pp]);
                    if c >= 0xc0 {
                        let extra = usize::from(UTF8_TABLE4[(c & 0x3f) as usize]);
                        if p - pp < 1 + extra {
                            // Go back over a broken character.
                            p = pp;
                            continue;
                        }
                        utf8_char(buffer, pp, extra)
                    } else {
                        c
                    }
                } else {
                    u32::from(buffer[pp])
                };
                if matches!(c, 0x0a | 0x0b | 0x0c | 0x0d | 0x85 | 0x2028 | 0x2029) {
                    return p;
                }
                p = pp;
            }
            p
        }
        _ => {
            p -= 1;
            while p > start && buffer[p - 1] != b'\n' {
                p -= 1;
            }
            p
        }
    }
}

/// The newline that `write_final_newline()` adds after a last line
/// without one.
pub fn final_newline(endlinetype: u32) -> &'static [u8] {
    match endlinetype {
        PCRE2_NEWLINE_CR => b"\r",
        PCRE2_NEWLINE_CRLF => b"\r\n",
        PCRE2_NEWLINE_NUL => b"\0",
        _ => b"\n",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pcre2_oxide::raw::PCRE2_NEWLINE_LF;

    #[test]
    fn lines_end_at_their_newlines() {
        let text = b"ab\r\ncd\ref";
        assert_eq!(
            end_of_line(text, 0, text.len(), PCRE2_NEWLINE_LF, false),
            (4, 1)
        );
        assert_eq!(
            end_of_line(text, 0, text.len(), PCRE2_NEWLINE_CRLF, false),
            (4, 2)
        );
        assert_eq!(
            end_of_line(text, 4, text.len(), PCRE2_NEWLINE_ANYCRLF, false),
            (7, 1)
        );
        assert_eq!(
            end_of_line(text, 7, text.len(), PCRE2_NEWLINE_ANY, false),
            (9, 0)
        );
        let utf = "a\u{2028}b".as_bytes();
        assert_eq!(
            end_of_line(utf, 0, utf.len(), PCRE2_NEWLINE_ANY, true),
            (4, 3)
        );
    }

    #[test]
    fn previous_lines_start_after_newlines() {
        let text = b"ab\ncd\nef";
        assert_eq!(previous_line(text, 6, 0, PCRE2_NEWLINE_LF, false), 3);
        assert_eq!(previous_line(text, 3, 0, PCRE2_NEWLINE_LF, false), 0);
        let crlf = b"ab\r\ncd\r\n";
        assert_eq!(previous_line(crlf, 8, 0, PCRE2_NEWLINE_CRLF, false), 4);
    }
}
