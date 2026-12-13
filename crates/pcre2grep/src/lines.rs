//! The ends of lines. After `end_of_line()`, `previous_line()` and
//! `write_final_newline()` of pcre2grep.c. Positions are offsets in a
//! buffer.

use pcre2_oxide::raw::{
    PCRE2_NEWLINE_ANY, PCRE2_NEWLINE_ANYCRLF, PCRE2_NEWLINE_CR, PCRE2_NEWLINE_CRLF,
    PCRE2_NEWLINE_NUL,
};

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
        // In UTF mode NEL is 0xc2 0x85, and LS and PS are 0xe2 0x80 0xa8
        // and 0xa9. These exact bytes end a line, also inside invalid UTF-8.
        PCRE2_NEWLINE_ANY => {
            while p < end {
                let c = buffer[p];
                p += 1;
                let rest = &buffer[p..end];
                match c {
                    b'\n' | 0x0b | 0x0c => return (p, 1),
                    b'\r' if rest.starts_with(b"\n") => return (p + 1, 2),
                    b'\r' => return (p, 1),
                    0x85 if !utf => return (p, 1),
                    0xc2 if utf && rest.starts_with(&[0x85]) => return (p + 1, 2),
                    0xe2 if utf
                        && (rest.starts_with(&[0x80, 0xa8]) || rest.starts_with(&[0x80, 0xa9])) =>
                    {
                        return (p + 2, 3)
                    }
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
        PCRE2_NEWLINE_CR => {
            p -= 1;
            while p > start && buffer[p - 1] != b'\r' {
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
        // The bytes of the newlines are those of `end_of_line()`. The scan
        // looks for the last byte of a newline and then checks the bytes
        // before it.
        PCRE2_NEWLINE_ANY => {
            let line = &buffer[start..p];
            let ls_ps = line.ends_with(&[0xe2, 0x80, 0xa8]) || line.ends_with(&[0xe2, 0x80, 0xa9]);
            if line.ends_with(b"\r\n") || (utf && line.ends_with(&[0xc2, 0x85])) {
                p -= 2;
            } else if utf && ls_ps {
                p -= 3;
            } else if p > start {
                p -= 1;
            }
            while p > start {
                p -= 1;
                let before = &buffer[start..p];
                match buffer[p] {
                    b'\n' | 0x0b | 0x0c | b'\r' => return p + 1,
                    0x85 if !utf || before.ends_with(&[0xc2]) => return p + 1,
                    0xa8 | 0xa9 if utf && before.ends_with(&[0xe2, 0x80]) => return p + 1,
                    _ => {}
                }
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
        let cr = b"a\nb\rcd\r";
        assert_eq!(previous_line(cr, 7, 0, PCRE2_NEWLINE_CR, false), 4);
        assert_eq!(previous_line(cr, 4, 0, PCRE2_NEWLINE_CR, false), 0);
        let crlf = b"ab\r\ncd\r\n";
        assert_eq!(previous_line(crlf, 8, 0, PCRE2_NEWLINE_CRLF, false), 4);
    }

    /// In UTF mode the exact bytes of NEL, LS and PS end a line, also after
    /// or inside invalid UTF-8, and nothing else outside ASCII does.
    #[test]
    fn utf_newlines_are_their_exact_bytes() {
        let any = |text: &[u8], p| end_of_line(text, p, text.len(), PCRE2_NEWLINE_ANY, true);
        assert_eq!(any(b"a\xc2\x85b", 0), (3, 2));
        assert_eq!(any(b"a\xe2\x80\xa9b", 0), (4, 3));
        // A first byte of four bytes does not swallow the LF after it.
        assert_eq!(any(b"a\xf0\nb", 0), (3, 1));
        assert_eq!(any(b"a\xe2\x80\xa8", 0), (4, 3));
        // The byte 0x85 and broken sequences are no newlines.
        assert_eq!(any(b"a\x85b", 0), (3, 0));
        assert_eq!(any(b"a\xe2\x80", 0), (3, 0));
        assert_eq!(any(b"a\xe2\x80\xaab", 0), (5, 0));
        // Outside UTF mode 0x85 is NEL by itself.
        assert_eq!(
            end_of_line(b"a\x85b", 0, 3, PCRE2_NEWLINE_ANY, false),
            (2, 1)
        );

        let back = |text: &[u8], p| previous_line(text, p, 0, PCRE2_NEWLINE_ANY, true);
        let text = b"a\xc2\x85b\xe2\x80\xa8c\xf0\nd";
        assert_eq!(back(text, 10), 7);
        assert_eq!(back(text, 7), 3);
        assert_eq!(back(text, 3), 0);
        assert_eq!(back(b"x\x85y\n", 4), 0);
        assert_eq!(
            previous_line(b"x\x85y\n", 4, 0, PCRE2_NEWLINE_ANY, false),
            2
        );
    }
}
