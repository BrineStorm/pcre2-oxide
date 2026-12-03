//! The text of `--output` and the callouts of patterns. After
//! `decode_dollar_escape()`, `syntax_check_output_text()`,
//! `display_output_text()` and `pcre2grep_callout()` of pcre2grep.c.

use std::io::Write;
use std::sync::Arc;

use pcre2_oxide::raw::{Callout, CalloutBlock};

use crate::grep::put;
use crate::out;

/// The standard error stream in the text mode of the C library, which
/// writes each newline as `STDOUT_NL`.
pub struct ErrText(std::io::StderrLock<'static>);

pub fn err_text() -> ErrText {
    ErrText(std::io::stderr().lock())
}

impl Write for ErrText {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let mut lines = buf.split(|&b| b == b'\n');
        if let Some(first) = lines.next() {
            self.0.write_all(first)?;
        }
        for line in lines {
            self.0.write_all(crate::grep::STDOUT_NL)?;
            self.0.write_all(line)?;
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

/// What `$n` stands for, a newline of the output. It is no character.
const STDOUT_NL_CODE: u32 = 0x7fff_ffff;

/// The result of `decode_dollar_escape()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dollar {
    Error,
    Capture(u32),
    Char(u32),
}

/// The settings that the text of the output needs.
#[derive(Clone)]
pub struct Style {
    pub utf: bool,
    pub do_colour: bool,
    pub colour_string: String,
    /// On a console of Windows the original colours with the attributes
    /// of the console, these for a match and these to go back to.
    pub console: Option<(u16, u16)>,
}

impl Style {
    /// `print_match()`.
    fn print_match(&self, text: &[u8]) {
        print_match(text, self.do_colour, &self.colour_string, self.console);
    }
}

/// `print_match()`. A match in colour, by the escapes of ANSI or by the
/// attributes of a console of Windows.
pub fn print_match(text: &[u8], do_colour: bool, colour_string: &str, console: Option<(u16, u16)>) {
    if text.is_empty() {
        return;
    }
    let mut out = out();
    match (do_colour, console) {
        (false, _) => {
            let _ = out.write_all(text);
        }
        (true, Some((matched, normal))) => {
            let _ = out.flush();
            pcre2_oxide_sys::set_console_attribute(matched);
            let _ = out.write_all(text);
            let _ = out.flush();
            pcre2_oxide_sys::set_console_attribute(normal);
        }
        (true, None) => {
            let _ = write!(out, "\x1b[{colour_string}m");
            let _ = out.write_all(text);
            let _ = out.write_all(b"\x1b[0m");
        }
    }
}

/// `decode_ANSI_colour()`. The attributes of a console for a colour of
/// ANSI, from the attributes that it has.
pub fn console_colour(colour_string: &str, base: u16) -> u16 {
    let bgr =
        |x: u16| (if x & 1 != 0 { 4 } else { 0 }) | (x & 2) | (if x & 4 != 0 { 1 } else { 0 });
    let mut result = base;
    let bytes = colour_string.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let digits = bytes[i..].iter().take_while(|c| c.is_ascii_digit()).count();
            let code: u32 = std::str::from_utf8(&bytes[i..i + digits])
                .ok()
                .and_then(|text| text.parse().ok())
                .unwrap_or(u32::MAX);
            match code {
                1 => result |= 0x08,
                4 => result |= 0x8000,
                5 => result |= 0x80,
                30..=37 => result = (result & 0xF8) | bgr(code as u16 - 30),
                39 => result = (result & 0xF0) | (base & 0x0F),
                40..=47 => result = (result & 0x8F) | (bgr(code as u16 - 40) << 4),
                49 => result = (result & 0x0F) | (base & 0xF0),
                90..=97 => result = (result & 0xF0) | bgr(code as u16 - 90) | 0x08,
                100..=107 => result = (result & 0x0F) | (bgr(code as u16 - 100) << 4) | 0x80,
                _ => {}
            }
            i += digits;
        }
        if i < bytes.len() {
            i += 1;
        }
    }
    result
}

/// The byte at a position of a string, or zero past its end like the end
/// of a C string.
fn at(string: &[u8], i: usize) -> u8 {
    string.get(i).copied().unwrap_or(0)
}

/// Writes a character in UTF-8, `ord2utf8()`, for code points up to
/// 0x10ffff.
fn utf8_of(value: u32) -> Vec<u8> {
    const LIMITS: [u32; 3] = [0x7f, 0x7ff, 0xffff];
    const FIRST: [u8; 4] = [0, 0xc0, 0xe0, 0xf0];
    let extra = LIMITS.iter().position(|&limit| value <= limit).unwrap_or(3);
    let mut bytes = vec![0u8; extra + 1];
    let mut value = value;
    for byte in bytes[1..].iter_mut().rev() {
        *byte = 0x80 | (value & 0x3f) as u8;
        value >>= 6;
    }
    bytes[0] = FIRST[extra] | value as u8;
    bytes
}

/// `decode_dollar_escape()`. Decodes the escape at the `$` at `i`. Gives
/// what it is and the position of its last character. Errors are reported
/// unless the text is a callout.
pub fn decode_dollar_escape(
    string: &[u8],
    mut i: usize,
    callout: bool,
    utf: bool,
) -> (Dollar, usize) {
    let error = |at: usize, message: &str| {
        if !callout {
            errorln!("pcre2grep: Error in output text at offset {at}: {message}");
        }
    };
    let mut c: u32 = 0;
    let mut base = 10;
    let mut brace = false;
    let mut rc;
    i += 1;
    match at(string, i) {
        0 => {
            error(i, "no character after $");
            return (Dollar::Error, i);
        }
        b'&' => {
            rc = if callout {
                Dollar::Char(u32::from(b'0'))
            } else {
                Dollar::Capture(0)
            };
        }
        first @ (b'{' | b'0'..=b'9') => {
            if first == b'{' {
                brace = true;
                i += 1;
            }
            if !at(string, i).is_ascii_digit() {
                error(i, "decimal number expected");
                rc = Dollar::Error;
            } else {
                // Numbers past the largest group stop growing.
                loop {
                    if c <= 65535 {
                        c = c * 10 + u32::from(at(string, i) - b'0');
                    }
                    i += 1;
                    if !at(string, i).is_ascii_digit() {
                        break;
                    }
                }
                i -= 1;
                rc = if callout && c == 0 {
                    Dollar::Char(u32::from(b'0'))
                } else {
                    Dollar::Capture(c)
                };
            }
        }
        b'o' | b'x' => {
            let octal = at(string, i) == b'o';
            base = if octal { 8 } else { 16 };
            i += 1;
            let mut dcount = if octal { 3 } else { 2 };
            if at(string, i) == b'{' {
                brace = true;
                i += 1;
                dcount = if octal { 7 } else { 6 };
            }
            while dcount > 0 {
                let d = at(string, i);
                let digit = if octal {
                    (b'0'..=b'7').contains(&d).then(|| u32::from(d - b'0'))
                } else {
                    char::from(d).to_digit(16)
                };
                let Some(digit) = digit else { break };
                c = c * base + digit;
                i += 1;
                dcount -= 1;
            }
            i -= 1;
            rc = Dollar::Char(c);
        }
        b'a' => rc = Dollar::Char(0x07),
        b'b' => rc = Dollar::Char(0x08),
        b'e' => rc = Dollar::Char(0x1b),
        b'f' => rc = Dollar::Char(0x0c),
        b'n' => rc = Dollar::Char(STDOUT_NL_CODE),
        b'r' => rc = Dollar::Char(0x0d),
        b't' => rc = Dollar::Char(0x09),
        b'v' => rc = Dollar::Char(0x0b),
        other => rc = Dollar::Char(u32::from(other)),
    }
    // The original checks the closing brace also after an error in the
    // number, with a message of its own.
    if brace {
        let next = at(string, i + 1);
        if next != b'}' {
            let digit = (base == 8 && (b'0'..=b'7').contains(&next))
                || (base == 16 && next.is_ascii_hexdigit());
            if digit {
                let kind = if base == 8 { "octal" } else { "hex" };
                error(i, &format!("too many {kind} digits"));
            } else {
                error(i, "missing closing brace");
            }
            rc = Dollar::Error;
        } else {
            i += 1;
        }
    }
    if let Dollar::Char(value) = rc {
        let max = if utf { 0x10_ffff } else { 0xff };
        if value != STDOUT_NL_CODE && value > max {
            error(i, &format!("code point greater than 0x{max:x} is invalid"));
            rc = Dollar::Error;
        } else if utf && (0xd800..=0xdfff).contains(&value) {
            error(i, &format!("surrogate code point 0x{value:x} is invalid"));
            rc = Dollar::Error;
        }
    }
    (rc, i)
}

/// `syntax_check_output_text()`.
pub fn syntax_check_output_text(string: &[u8], callout: bool, utf: bool) -> bool {
    let mut i = 0;
    while i < string.len() && string[i] != 0 {
        if string[i] == b'$' {
            let (rc, last) = decode_dollar_escape(string, i, callout, utf);
            if rc == Dollar::Error {
                return false;
            }
            i = last;
        }
        i += 1;
    }
    true
}

/// The offsets of a group in order, as `\K` can put the end first.
fn group(ovector: &[usize], n: usize) -> (usize, usize) {
    let (start, end) = (ovector[2 * n], ovector[2 * n + 1]);
    (start.min(end), start.max(end))
}

/// `display_output_text()`. Writes a checked text with its escapes, and
/// says whether it wrote something after the last newline.
pub fn display_output_text(
    style: &Style,
    string: &[u8],
    callout: bool,
    subject: &[u8],
    ovector: &[usize],
    capture_top: usize,
) -> bool {
    let mut printed = false;
    let mut i = 0;
    while i < string.len() && string[i] != 0 {
        let value = if string[i] == b'$' {
            let (rc, last) = decode_dollar_escape(string, i, callout, style.utf);
            i = last;
            match rc {
                Dollar::Char(STDOUT_NL_CODE) => {
                    put(crate::grep::STDOUT_NL);
                    printed = false;
                    i += 1;
                    continue;
                }
                Dollar::Char(value) => value,
                Dollar::Capture(n) => {
                    if (n as usize) < capture_top {
                        let (start, end) = group(ovector, n as usize);
                        if end > start {
                            style.print_match(&subject[start..end]);
                            printed = true;
                        }
                    }
                    i += 1;
                    continue;
                }
                Dollar::Error => 0,
            }
        } else {
            u32::from(string[i])
        };
        if !style.utf || value <= 127 {
            put(&[value as u8]);
        } else {
            put(&utf8_of(value));
        }
        printed = true;
        i += 1;
    }
    printed
}

impl crate::Grep {
    /// The settings for the text of the output.
    pub fn style(&self) -> Style {
        Style {
            utf: self.utf,
            do_colour: self.do_colour,
            colour_string: self.colour_string.clone(),
            console: self.console_colour,
        }
    }

    /// `display_output_text()` for `--output`.
    pub fn display_output_text(
        &self,
        string: &[u8],
        callout: bool,
        subject: &[u8],
        ovector: &[usize],
        capture_top: i32,
    ) -> bool {
        display_output_text(
            &self.style(),
            string,
            callout,
            subject,
            ovector,
            capture_top.max(0) as usize,
        )
    }
}

/// The arguments of a callout that runs a program: the program and its
/// arguments, which `|` separates, with their escapes. Nothing for a
/// string with an error or with too many arguments.
fn program_arguments(
    style: &Style,
    string: &[u8],
    subject: &[u8],
    ovector: &[usize],
    capture_top: usize,
) -> Option<Vec<Vec<u8>>> {
    let mut arguments = vec![Vec::new()];
    let mut i = 0;
    while i < string.len() {
        match string[i] {
            b'|' => {
                arguments.push(Vec::new());
                if arguments.len() + 1 > 10000 {
                    return None;
                }
            }
            b'$' => {
                let (rc, last) = decode_dollar_escape(string, i, true, style.utf);
                let current = arguments.last_mut().expect("one argument");
                match rc {
                    Dollar::Capture(n) => {
                        if (n as usize) < capture_top {
                            let (start, end) = group(ovector, n as usize);
                            current.extend_from_slice(&subject[start..end]);
                        }
                    }
                    Dollar::Char(STDOUT_NL_CODE) => {
                        current.extend_from_slice(crate::grep::STDOUT_NL);
                    }
                    Dollar::Char(value) if style.utf && value > 127 => {
                        current.extend(utf8_of(value))
                    }
                    Dollar::Char(value) => current.push(value as u8),
                    Dollar::Error => return None,
                }
                i = last;
            }
            c => arguments.last_mut().expect("one argument").push(c),
        }
        i += 1;
    }
    Some(arguments)
}

/// Runs a program with arguments and waits for it. Gives whether it
/// failed, which fails the match at this point.
fn run_program(arguments: &[Vec<u8>]) -> bool {
    let _ = out().flush();
    let mut command = std::process::Command::new(pcre2_oxide_sys::ansi_to_os(&arguments[0]));
    for argument in &arguments[1..] {
        add_argument(&mut command, &pcre2_oxide_sys::ansi_to_os(argument));
    }
    !matches!(command.status(), Ok(status) if status.success())
}

/// Adds an argument to a command. On Windows the original runs the program
/// with `_spawnvp()`, which joins the arguments with spaces into one command
/// line and quotes none of them, so the port does the same.
fn add_argument(command: &mut std::process::Command, argument: &std::ffi::OsStr) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.raw_arg(argument);
    }
    #[cfg(not(windows))]
    command.arg(argument);
}

/// `pcre2grep_callout()`. A callout with a string that starts with `|`
/// writes the rest like `--output`. Any other string runs a program. A
/// callout with a number does nothing.
pub fn callout(style: Style) -> Callout {
    Arc::new(move |block: &CalloutBlock| {
        let Some(string) = block.callout_string.filter(|string| !string.is_empty()) else {
            return 0;
        };
        let capture_top = block.capture_top as usize;
        if let Some(text) = string.strip_prefix(b"|") {
            if syntax_check_output_text(text, true, style.utf) {
                display_output_text(
                    &style,
                    text,
                    true,
                    block.subject,
                    &block.offset_vector.to_vec(),
                    capture_top,
                );
            }
            return 0;
        }
        match program_arguments(
            &style,
            string,
            block.subject,
            &block.offset_vector.to_vec(),
            capture_top,
        ) {
            Some(arguments) => i32::from(run_program(&arguments)),
            None => 0,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_decode_like_the_original() {
        assert_eq!(
            decode_dollar_escape(b"$12x", 0, true, false),
            (Dollar::Capture(12), 2)
        );
        assert_eq!(
            decode_dollar_escape(b"${3}", 0, true, false),
            (Dollar::Capture(3), 3)
        );
        assert_eq!(
            decode_dollar_escape(b"$x41", 0, true, false),
            (Dollar::Char(0x41), 3)
        );
        assert_eq!(
            decode_dollar_escape(b"$o{101}", 0, true, false),
            (Dollar::Char(0o101), 6)
        );
        assert_eq!(
            decode_dollar_escape(b"$0", 0, true, false),
            (Dollar::Char(u32::from(b'0')), 1)
        );
        assert_eq!(
            decode_dollar_escape(b"$x{100}", 0, true, false).0,
            Dollar::Error
        );
        assert_eq!(
            decode_dollar_escape(b"$x{100}", 0, true, true).0,
            Dollar::Char(0x100)
        );
        assert_eq!(decode_dollar_escape(b"$", 0, true, false).0, Dollar::Error);
    }

    #[test]
    fn utf8_covers_long_forms() {
        assert_eq!(utf8_of(0xa6), [0xc2, 0xa6]);
        assert_eq!(utf8_of(0x10_ffff), [0xf4, 0x8f, 0xbf, 0xbf]);
    }
}
