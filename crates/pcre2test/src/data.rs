//! Processing of a subject line, after `process_data()` of pcre2test_inc.h.
//!
//! The line is turned into the subject string, with its escapes and
//! repeated parts resolved, and the modifiers after `\=` are decoded.

use crate::colour::Clr;
use pcre2_oxide::raw::internal::MAX_UTF_CODE_POINT;
use pcre2_oxide::raw::*;

use crate::display::{ord_to_utf8, utf8_to_ord};
use crate::input::is_space;
use crate::modifiers::{
    show_controls, strtol, Ctx, CTL2_ALLVECTOR, CTL2_HEAPFRAMES_SIZE,
    CTL2_NULL_SUBSTITUTE_MATCH_DATA, CTL2_SUBJECT_LITERAL, CTL2_SUBSTITUTE_CALLOUT,
    CTL2_SUBSTITUTE_CASE_CALLOUT, CTL2_SUBSTITUTE_EXTENDED, CTL2_SUBSTITUTE_LITERAL,
    CTL2_SUBSTITUTE_MATCHED, CTL2_SUBSTITUTE_OVERFLOW_LENGTH, CTL2_SUBSTITUTE_REPLACEMENT_ONLY,
    CTL2_SUBSTITUTE_UNKNOWN_UNSET, CTL2_SUBSTITUTE_UNSET_EMPTY, CTL_AFTERTEXT, CTL_ALLAFTERTEXT,
    CTL_ALLCAPTURES, CTL_ALLUSEDTEXT, CTL_ALTGLOBAL, CTL_DFA, CTL_FINDLIMITS,
    CTL_FINDLIMITS_NOHEAP, CTL_GLOBAL, CTL_JITFAST, CTL_MARK, CTL_NULLCONTEXT, CTL_STARTCHAR,
    CTL_UTF8_INPUT,
};
use crate::{Outcome, Session};

/// The options that the fast path of JIT takes.
const PUBLIC_JIT_MATCH_OPTIONS: u32 = PCRE2_NO_UTF_CHECK
    | PCRE2_NOTBOL
    | PCRE2_NOTEOL
    | PCRE2_NOTEMPTY
    | PCRE2_NOTEMPTY_ATSTART
    | PCRE2_PARTIAL_SOFT
    | PCRE2_PARTIAL_HARD;

/// The controls that can be set for a pattern and for a subject line. The
/// ones of the pattern are the defaults of its subject lines.
const CTL_ALLPD: u32 = CTL_AFTERTEXT
    | CTL_ALLAFTERTEXT
    | CTL_ALLCAPTURES
    | CTL_ALLUSEDTEXT
    | CTL_ALTGLOBAL
    | CTL_GLOBAL
    | CTL_MARK
    | CTL_STARTCHAR
    | CTL_UTF8_INPUT;

const CTL2_ALLPD: u32 = CTL2_SUBSTITUTE_CALLOUT
    | CTL2_SUBSTITUTE_EXTENDED
    | CTL2_SUBSTITUTE_LITERAL
    | CTL2_SUBSTITUTE_MATCHED
    | CTL2_SUBSTITUTE_OVERFLOW_LENGTH
    | CTL2_SUBSTITUTE_REPLACEMENT_ONLY
    | CTL2_SUBSTITUTE_UNKNOWN_UNSET
    | CTL2_SUBSTITUTE_UNSET_EMPTY
    | CTL2_ALLVECTOR
    | CTL2_SUBSTITUTE_CASE_CALLOUT
    | CTL2_NULL_SUBSTITUTE_MATCH_DATA
    | CTL2_HEAPFRAMES_SIZE;

/// The groups of subject controls of which one alone may be set.
const EXCLUSIVE_DAT_CONTROLS: &[u32] = &[
    CTL_ALLUSEDTEXT | CTL_STARTCHAR,
    CTL_FINDLIMITS | CTL_NULLCONTEXT,
    CTL_FINDLIMITS_NOHEAP | CTL_NULLCONTEXT,
];

/// How a character of a subject line is stored, whatever the mode of the
/// pattern is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Encoding {
    /// The mode of the pattern decides.
    None,
    /// As a character in the UTF form of the width.
    Utf,
    /// As one code unit.
    Raw,
}

/// Why the scan of a subject line stopped.
enum Stop {
    /// The line is used. `modifiers` is the list of modifiers after `\=`, if
    /// the line has one.
    Done { modifiers: Option<Vec<u8>> },
    /// The line is dropped. Its error was reported.
    Dropped,
    /// There is no memory for the subject.
    NoMemory,
}

impl<U: CodeUnit> Session<'_, U> {
    /// Doubles `dbuffer_size` until `needlen` bytes fit, as pcre2test.c
    /// does before each realloc() of `dbuffer`. A need of the whole address
    /// space, where the original wraps to zero and loops, asks for all of
    /// it.
    fn grow_dbuffer(&mut self, needlen: usize) {
        while needlen >= self.dbuffer_size {
            if self.dbuffer_size < usize::MAX / 2 {
                self.dbuffer_size *= 2;
            } else {
                self.dbuffer_size = needlen.saturating_add(1);
                break;
            }
        }
    }
}

fn hex_value(c: u8) -> u32 {
    u32::from(c.to_ascii_lowercase()) - if c.is_ascii_digit() { 0x30 } else { 0x61 - 10 }
}

/// `strtoul()` with base 16 for the number of `\N{U+...}`. The text starts
/// with a hexadecimal digit. Returns the value, or nothing when it does not
/// fit 64 bits, and the number of bytes used.
fn strtoul_hex(text: &[u8]) -> (Option<u64>, usize) {
    let is_hex = |at: usize| text.get(at).is_some_and(u8::is_ascii_hexdigit);
    // The function accepts the prefix of a hexadecimal number in C.
    let mut end = if text.starts_with(b"0x") || text.starts_with(b"0X") {
        if is_hex(2) {
            2
        } else {
            return (Some(0), 1);
        }
    } else {
        0
    };
    let mut value = Some(0u64);
    while is_hex(end) {
        let digit = u64::from(hex_value(text[end]));
        value = value
            .and_then(|value| value.checked_mul(16))
            .and_then(|value| value.checked_add(digit));
        end += 1;
    }
    (value, end)
}

impl<U: CodeUnit> Session<'_, U> {
    /// Processes the subject line in the buffer for the current pattern.
    /// `Err` is the exit code of a run that cannot go on.
    pub(crate) fn process_data(&mut self) -> Result<Outcome, i32> {
        // Start from the defaults that `#subject` set. The controls that
        // can be set for a pattern and for a subject come from the pattern
        // and can be overridden in the line. The options do not, because
        // the common ones apply to compiling and to matching apart.
        self.dat_context = self.default_dat_context.clone();
        self.dat_datctl = self.def_datctl.clone();
        let pattern = &self.pat_patctl.shared;
        let subject = &mut self.dat_datctl.shared;
        subject.control |= pattern.control & CTL_ALLPD;
        subject.control2 |= pattern.control2 & CTL2_ALLPD;
        subject.replacement = pattern.replacement.clone();
        if subject.jitstack == 0 {
            subject.jitstack = pattern.jitstack;
        }
        if subject.substitute_skip == 0 {
            subject.substitute_skip = pattern.substitute_skip;
        }
        if subject.substitute_stop == 0 {
            subject.substitute_stop = pattern.substitute_stop;
        }

        let utf = self.pattern_utf;
        let mut subject = Vec::new();
        match self.scan_data(utf, &mut subject) {
            Stop::Dropped => return Ok(Outcome::Ok),
            Stop::NoMemory => return Err(1),
            Stop::Done { modifiers } => {
                if let Some(list) = modifiers {
                    if !self.decode_modifiers(&list, Ctx::Dat) {
                        return Ok(Outcome::Ok);
                    }
                }
            }
        }

        if !self.check_data_modifiers() {
            return Ok(Outcome::Ok);
        }
        Ok(self.match_subject(&subject, utf))
    }

    /// Scans the subject line in the buffer, interprets the data escapes and
    /// writes the subject string.
    fn scan_data(&mut self, utf: bool, q: &mut Vec<U>) -> Stop {
        let subject_literal = self.pat_patctl.shared.control2 & CTL2_SUBJECT_LITERAL != 0;
        // The wide modes can read the line as UTF-8 without UTF mode.
        let utf8_input = self.pat_patctl.shared.control & CTL_UTF8_INPUT != 0;
        let unit_bytes = U::WIDTH as usize / 8;

        // The white space around the data is no part of it.
        let mut end = self.buffer.len();
        while end > 0 && is_space(self.buffer[end - 1]) {
            end -= 1;
        }
        let start = self.buffer[..end]
            .iter()
            .take_while(|&&c| is_space(c))
            .count();
        // A zero stands for the end of the line, like in the original.
        let line = self.buffer[..end].to_vec();
        let at = |p: usize| line.get(p).copied().unwrap_or(0);

        // The data must be well-formed UTF-8 in UTF mode. An invalid
        // subject can be made with `\x` escapes alone.
        if utf {
            let mut p = start;
            while p < end {
                let (n, _) = utf8_to_ord(&line[p..]);
                if n <= 0 {
                    self.cprint(
                        Clr::TestError,
                        "** Failed: invalid UTF-8 string cannot be used as input in UTF mode\n",
                    );
                    return Stop::Dropped;
                }
                p += n as usize;
            }
        }

        // The size in bytes that the subject can need. A repeat adds to it.
        let mut needlen = ((end - start) + 1) * unit_bytes;
        self.grow_dbuffer(needlen);
        let mut start_rep: Option<usize> = None;
        let mut p = start;

        loop {
            let mut c = u32::from(at(p));
            p += 1;
            if c == 0 {
                return Stop::Done { modifiers: None };
            }
            let mut i = 0;
            let mut encoding = Encoding::None;

            // ] may mark the end of a repeated sequence.
            if let (b']', Some(rep)) = (c as u8, start_rep) {
                if at(p) != b'{' {
                    self.cprint(Clr::TestError, "** Expected '{' after \\[....]\n");
                    return Stop::Dropped;
                }
                p += 1;
                let (count, used, range) = strtol(&line[p.min(end)..]);
                if crate::modifiers::s32_overflow(count, range) {
                    self.cprint(Clr::TestError, "** Repeat count too large\n");
                    return Stop::Dropped;
                }
                p += used;
                if at(p) != b'}' {
                    self.cprint(Clr::TestError, "** Expected '}' after \\[...]{...\n");
                    return Stop::Dropped;
                }
                p += 1;
                if count <= 0 {
                    self.cprint(Clr::TestError, "** Zero or negative repeat not allowed\n");
                    return Stop::Dropped;
                }

                // The sequence is in the subject once already.
                let copies = (count - 1) as usize;
                let units = q.len() - rep;
                let replen = units * unit_bytes;
                if copies > 0 && replen > (usize::MAX - needlen) / copies {
                    self.cprint(Clr::TestError, "** Expanded content too large\n");
                    return Stop::Dropped;
                }
                needlen += replen * copies;
                self.grow_dbuffer(needlen);
                // The subject takes the memory of the buffer of the
                // original, which it asks for with realloc(). The buffer has
                // room for the copies.
                let room = self.dbuffer_size / unit_bytes;
                if q.try_reserve_exact(room.saturating_sub(q.len())).is_err()
                    || q.try_reserve(units * copies).is_err()
                {
                    let message = format!("pcre2test: realloc({}) failed\n", self.dbuffer_size);
                    let on = self.colour_errors;
                    crate::colour::coloured(&mut self.err, on, Clr::TestError, message.as_bytes());
                    return Stop::NoMemory;
                }
                for _ in 0..copies {
                    q.extend_from_within(rep..rep + units);
                }
                start_rep = None;
                continue;
            }

            if c != u32::from(b'\\') || subject_literal {
                // A character that is no escape. In 32 bits the byte 0xff
                // sets the top bit of the character after it, which gives a
                // way to characters above 0x7fffffff.
                let mut topbit = 0;
                if U::WIDTH == 32 && c == 0xff && at(p) != 0 {
                    topbit = 0x8000_0000;
                    c = u32::from(at(p));
                    p += 1;
                }
                // A character in UTF-8 of RFC 2279, which the line has in
                // UTF mode or with utf8_input.
                if (utf || utf8_input) && c >= 0xc0 {
                    let (n, character) = utf8_to_ord(&line[p - 1..end]);
                    if n <= 0 {
                        self.cprint(
                            Clr::TestError,
                            "** Failed: invalid UTF-8 string cannot be used as input\n",
                        );
                        return Stop::Dropped;
                    }
                    c = character;
                    p += n as usize - 1;
                }
                c |= topbit;
            } else {
                c = u32::from(at(p));
                p += 1;
                match c as u8 {
                    b'\\' => {}
                    b'a' => c = 0x07,
                    b'b' => c = 0x08,
                    b'e' => c = 0x1b,
                    b'f' => c = 0x0c,
                    b'n' => c = 0x0a,
                    b'r' => c = 0x0d,
                    b't' => c = 0x09,
                    b'v' => c = 0x0b,

                    // Up to three octal digits.
                    b'0'..=b'7' => {
                        c -= u32::from(b'0');
                        while i < 2 && (b'0'..b'8').contains(&at(p)) {
                            c = c * 8 + u32::from(at(p) - b'0');
                            p += 1;
                            i += 1;
                        }
                        encoding = if utf && c > 255 {
                            Encoding::Utf
                        } else {
                            Encoding::Raw
                        };
                    }

                    // Without a brace after it, `\o` is the letter.
                    b'o' => {
                        if at(p) == b'{' {
                            let mut pt = p + 1;
                            c = 0;
                            while (b'0'..b'8').contains(&at(pt)) {
                                if c >= 0x2000_0000 {
                                    self.cprint(Clr::TestError, "** \\o{ escape too large\n");
                                    return Stop::Dropped;
                                }
                                c = c * 8 + u32::from(at(pt) - b'0');
                                i += 1;
                                pt += 1;
                            }
                            if i == 0 || at(pt) != b'}' {
                                self.cprint(Clr::TestError, "** Malformed \\o{ escape\n");
                                return Stop::Dropped;
                            }
                            p = pt + 1;
                        }
                    }

                    b'x' => {
                        c = 0;
                        if at(p) == b'{' {
                            let mut pt = p + 1;
                            while at(pt).is_ascii_hexdigit() {
                                i += 1;
                                if i == 9 {
                                    self.cprint(
                                        Clr::TestError,
                                        "** Too many hex digits in \\x{...} item; \
                                         using only the first eight.\n",
                                    );
                                    while at(pt).is_ascii_hexdigit() {
                                        pt += 1;
                                    }
                                    break;
                                }
                                c = c * 16 + hex_value(at(pt));
                                pt += 1;
                            }
                            if i == 0 || at(pt) != b'}' {
                                self.cprint(Clr::TestError, "** Malformed \\x{ escape\n");
                                return Stop::Dropped;
                            }
                            p = pt + 1;
                        } else {
                            // Without braces `\x` always gives one byte. So
                            // a character in UTF-8 can be made byte by byte,
                            // and a sequence that is no valid UTF-8 as well.
                            while i < 2 && at(p).is_ascii_hexdigit() {
                                c = c * 16 + hex_value(at(p));
                                p += 1;
                                i += 1;
                            }
                            if utf && U::WIDTH == 8 {
                                encoding = Encoding::Raw;
                            }
                        }
                    }

                    b'N' => {
                        let number = p + 3;
                        let mut found = false;
                        if line[p.min(end)..].starts_with(b"{U+") && at(number).is_ascii_hexdigit()
                        {
                            let (value, used) = strtoul_hex(&line[number..]);
                            if let Some(value) = value.filter(|&value| value <= u64::from(u32::MAX))
                            {
                                if at(number + used) == b'}' {
                                    c = value as u32;
                                    p = number + used + 1;
                                    encoding = Encoding::Utf;
                                    found = true;
                                }
                            }
                        }
                        if !found {
                            self.cprint(Clr::TestError, "** Malformed \\N{U+ escape\n");
                            return Stop::Dropped;
                        }
                    }

                    // A backslash at the end of the line allows for an empty
                    // line.
                    0 => return Stop::Done { modifiers: None },

                    // `\=` ends the data and starts the modifiers.
                    b'=' => {
                        return Stop::Done {
                            modifiers: Some(line[p..].to_vec()),
                        }
                    }

                    // `\[` starts a sequence to repeat.
                    b'[' => {
                        if start_rep.is_some() {
                            self.cprint(Clr::TestError, "** Nested replication is not supported\n");
                            return Stop::Dropped;
                        }
                        start_rep = Some(q.len());
                        continue;
                    }

                    other => {
                        if other.is_ascii_alphanumeric() {
                            let mut message = b"** Unrecognized escape sequence \"\\".to_vec();
                            message.push(other);
                            message.extend_from_slice(b"\"\n");
                            self.cprint_bytes(Clr::TestError, &message);
                            return Stop::Dropped;
                        }
                    }
                }
            }

            // The value in c can be greater than a code unit. The way it
            // was written can tell how to store it. Otherwise the mode of
            // the pattern decides.
            if !self.store_character(c, encoding, utf, q) {
                return Stop::Dropped;
            }
        }
    }

    /// Appends a character of a subject line to the subject, as one code
    /// unit or in the UTF form of the width. Returns false for a character
    /// that cannot be stored, after a report.
    fn store_character(&mut self, c: u32, encoding: Encoding, utf: bool, q: &mut Vec<U>) -> bool {
        let as_utf = utf || encoding == Encoding::Utf;
        let width = U::WIDTH;
        let mut units = [U::default(); 2];
        match width {
            // The way a character was written can ask for one byte in UTF
            // mode. The wide modes have no such form.
            8 if encoding == Encoding::Raw || !as_utf => {
                if c > 0xff {
                    self.cprint(
                        Clr::TestError,
                        &format!(
                            "** Character \\x{{{c:x}}} is greater than 255 and UTF-8 mode is not \
                         enabled.\n"
                        ),
                    );
                    self.cprint(
                        Clr::TestError,
                        "** Truncation will probably give the wrong result.\n",
                    );
                }
                q.push(U::from_u32(c));
            }
            8 => {
                if c > 0x7fff_ffff {
                    self.cprint(
                        Clr::TestError,
                        &format!(
                            "** Character \\N{{U+{c:x}}} is greater than 0x7fffffff and therefore \
                         cannot be encoded as UTF-8\n"
                        ),
                    );
                    return false;
                }
                if encoding == Encoding::Utf && c > MAX_UTF_CODE_POINT {
                    self.cprint(
                        Clr::TestError,
                        &format!(
                            "** Warning: character \\N{{U+{c:x}}} is greater than \
                         0x{MAX_UTF_CODE_POINT:x} and should not be encoded as UTF-8\n"
                        ),
                    );
                }
                let mut bytes = [0; 6];
                let length = ord_to_utf8(c, &mut bytes);
                q.extend(
                    bytes[..length]
                        .iter()
                        .map(|&byte| U::from_u32(u32::from(byte))),
                );
            }
            16 if !as_utf => {
                if c > 0xffff {
                    self.cprint(
                        Clr::TestError,
                        &format!(
                        "** Character \\x{{{c:x}}} is greater than 0xffff and UTF-16 mode is not \
                         enabled.\n"
                    ),
                    );
                    self.cprint(
                        Clr::TestError,
                        "** Truncation will probably give the wrong result.\n",
                    );
                }
                q.push(U::from_u32(c));
            }
            16 => {
                if c > MAX_UTF_CODE_POINT {
                    self.cprint(
                        Clr::TestError,
                        &format!(
                            "** Failed: character \\N{{U+{c:x}}} is greater than \
                         0x{MAX_UTF_CODE_POINT:x} and therefore cannot be encoded as UTF-16\n"
                        ),
                    );
                    return false;
                }
                if encoding == Encoding::Utf && (0xd800..0xe000).contains(&c) {
                    self.cprint(
                        Clr::TestError,
                        &format!(
                        "** Warning: character \\N{{U+{c:x}}} is a surrogate and should not be \
                         encoded as UTF-16\n"
                    ),
                    );
                }
                let length = U::ord2utf(c, &mut units);
                q.extend_from_slice(&units[..length]);
            }
            _ => {
                if encoding == Encoding::Utf && c > MAX_UTF_CODE_POINT {
                    self.cprint(
                        Clr::TestError,
                        &format!(
                            "** Warning: character \\N{{U+{c:x}}} is greater than \
                         0x{MAX_UTF_CODE_POINT:x} and should not be encoded as UTF-32\n"
                        ),
                    );
                }
                q.push(U::from_u32(c));
            }
        }
        true
    }

    /// Checks the modifiers of a subject line against each other. Returns
    /// false when the line cannot be used. The reason was reported.
    fn check_data_modifiers(&mut self) -> bool {
        let shared = &mut self.dat_datctl.shared;

        // A number of matches to skip or to stop after implies a callout.
        if shared.substitute_skip != 0 || shared.substitute_stop != 0 {
            shared.control2 |= CTL2_SUBSTITUTE_CALLOUT;
        }
        let control = shared.control;
        let control2 = shared.control2;
        let options = shared.options;
        let has_replacement = shared.replacement.is_some();
        let has_substitute_subject = self.dat_datctl.substitute_subject.is_some();

        // A group of exclusive controls may have one bit set at most.
        for &exclusive in EXCLUSIVE_DAT_CONTROLS {
            let set = control & exclusive;
            if set.count_ones() > 1 {
                let text = show_controls(set, 0, "** Not allowed together:");
                self.cprint(Clr::TestError, &text);
                self.print("\n");
                return false;
            }
        }

        if has_replacement {
            if control2 & CTL2_SUBSTITUTE_CALLOUT != 0 && control & CTL_NULLCONTEXT != 0 {
                self.cprint(
                    Clr::TestError,
                    "** Replacement callouts are not supported with null_context.\n",
                );
                return false;
            }
            if control2 & CTL2_SUBSTITUTE_CASE_CALLOUT != 0 && control & CTL_NULLCONTEXT != 0 {
                self.cprint(
                    Clr::TestError,
                    "** Replacement case callouts are not supported with null_context.\n",
                );
                return false;
            }
            if control & CTL_ALLCAPTURES != 0 {
                self.cprint(
                    Clr::TestError,
                    "** Ignored with replacement text: allcaptures\n",
                );
            }
            if has_substitute_subject && control2 & CTL2_SUBSTITUTE_MATCHED == 0 {
                self.cprint(
                    Clr::TestError,
                    "** substitute_subject requires substitute_matched.\n",
                );
                return false;
            }
        } else if has_substitute_subject {
            self.cprint(
                Clr::TestError,
                "** substitute_subject requires replacement text.\n",
            );
            return false;
        }

        // The fast path of JIT supports only some of the options of a match.
        // With no_jit the ordinary match runs instead.
        if self.pat_patctl.shared.control & CTL_JITFAST != 0
            && control & CTL_DFA == 0
            && options & PCRE2_NO_JIT == 0
            && options & !PUBLIC_JIT_MATCH_OPTIONS != 0
        {
            self.cprint(
                Clr::TestError,
                "** Option not supported by pcre2_jit_match() with jitfast\n",
            );
            return false;
        }

        // Warn for the modifiers that DFA matching ignores.
        if control & CTL_DFA != 0 {
            if control & CTL_ALLCAPTURES != 0 {
                self.cprint(Clr::TestError, "** Ignored for DFA matching: allcaptures\n");
            }
            if control2 & CTL2_HEAPFRAMES_SIZE != 0 {
                self.cprint(
                    Clr::TestError,
                    "** Ignored for DFA matching: heapframes_size\n",
                );
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modifiers::CTL_ZERO_TERMINATE;

    /// The subject of a line, or nothing for a line that is dropped, and
    /// what was reported.
    fn scan_with(line: &[u8], utf: bool, literal: bool) -> (Option<Vec<u8>>, String) {
        let mut session = Session::new(b"");
        session.buffer = line.to_vec();
        if literal {
            session.pat_patctl.shared.control2 |= CTL2_SUBJECT_LITERAL;
        }
        let mut subject = Vec::new();
        let used = matches!(session.scan_data(utf, &mut subject), Stop::Done { .. });
        let output = String::from_utf8_lossy(&session.out).into_owned();
        (used.then_some(subject), output)
    }

    /// The subject of a line that is used without a report.
    fn subject(line: &[u8], utf: bool) -> Vec<u8> {
        let (subject, output) = scan_with(line, utf, false);
        assert_eq!(output, "", "{}", String::from_utf8_lossy(line));
        subject.expect("a subject")
    }

    /// The report for a line that is dropped.
    fn dropped(line: &[u8], utf: bool) -> String {
        let (subject, output) = scan_with(line, utf, false);
        assert_eq!(subject, None, "{}", String::from_utf8_lossy(line));
        output
    }

    #[test]
    fn the_subject_buffer_doubles_up_to_the_address_space() {
        let mut session = Session::<u8>::new(b"");
        session.grow_dbuffer(1 << 14);
        assert_eq!(session.dbuffer_size, 1 << 15);
        session.grow_dbuffer(usize::MAX / 2);
        assert_eq!(session.dbuffer_size, usize::MAX / 2 + 1);
        session.grow_dbuffer(usize::MAX - 1);
        assert_eq!(session.dbuffer_size, usize::MAX);
        session.grow_dbuffer(usize::MAX);
        assert_eq!(session.dbuffer_size, usize::MAX);
    }

    #[test]
    fn white_space_around_the_data_is_dropped() {
        assert_eq!(subject(b"    abc\n", false), b"abc");
        assert_eq!(subject(b"abc", false), b"abc");
        assert_eq!(subject(b" \t a b \t\r\n", false), b"a b");
        assert_eq!(subject(b"\n", false), b"");
        // A backslash at the end of the line keeps nothing after it. It
        // allows for an empty subject.
        assert_eq!(subject(b"    \\\n", false), b"");
        assert_eq!(subject(b"    abc\\\n", false), b"abc");
        // An escaped space keeps the white space before it.
        assert_eq!(subject(b"    a  \\ \n", false), b"a  ");
    }

    #[test]
    fn simple_escapes() {
        assert_eq!(
            subject(b"\\a\\b\\e\\f\\n\\r\\t\\v\\\\", false),
            [0x07, 0x08, 0x1b, 0x0c, 0x0a, 0x0d, 0x09, 0x0b, 0x5c]
        );
        // An escaped character that is no letter or digit stands for itself.
        assert_eq!(subject(b"\\$\\]\\ \\\"x", false), b"$] \"x");
        assert_eq!(
            dropped(b"a\\qb", false),
            "** Unrecognized escape sequence \"\\q\"\n"
        );
        assert_eq!(
            dropped(b"\\8", false),
            "** Unrecognized escape sequence \"\\8\"\n"
        );
        assert_eq!(
            dropped(b"\\X", true),
            "** Unrecognized escape sequence \"\\X\"\n"
        );
    }

    #[test]
    fn octal_escapes() {
        assert_eq!(subject(b"\\0", false), [0]);
        assert_eq!(subject(b"\\101\\7x", false), b"A\x07x");
        // Three digits at most, and no digit above seven.
        assert_eq!(subject(b"\\1012", false), b"A2");
        assert_eq!(subject(b"\\18", false), b"\x018");
        // A value above 255 is a character in UTF mode and is cut off
        // without it.
        assert_eq!(subject(b"\\777", true), "\u{1ff}".as_bytes());
        assert_eq!(subject(b"\\377", true), [0xff]);
        let (cut, output) = scan_with(b"\\777", false, false);
        assert_eq!(cut, Some(vec![0xff]));
        assert_eq!(
            output,
            "** Character \\x{1ff} is greater than 255 and UTF-8 mode is not enabled.\n\
             ** Truncation will probably give the wrong result.\n"
        );

        assert_eq!(subject(b"\\o{101}\\o{0}", false), b"A\0");
        assert_eq!(subject(b"\\o{20254}", true), "€".as_bytes());
        // Without a brace the letter is taken.
        assert_eq!(subject(b"\\ox\\o", false), b"oxo");
        assert_eq!(dropped(b"\\o{}", false), "** Malformed \\o{ escape\n");
        assert_eq!(dropped(b"\\o{18}", false), "** Malformed \\o{ escape\n");
        assert_eq!(dropped(b"\\o{12", false), "** Malformed \\o{ escape\n");
        assert_eq!(
            dropped(b"\\o{77777777777}", true),
            "** \\o{ escape too large\n"
        );
        // The largest value that is accepted cannot be encoded.
        assert_eq!(
            dropped(b"\\o{37777777777}", true),
            "** Character \\N{U+ffffffff} is greater than 0x7fffffff and therefore cannot be \
             encoded as UTF-8\n"
        );
    }

    #[test]
    fn hexadecimal_escapes() {
        assert_eq!(subject(b"\\x41\\x4a\\x4Ax", false), b"AJJx");
        // Two digits at most, and none gives a zero byte.
        assert_eq!(subject(b"\\x414\\xg\\x", false), b"A4\0g\0");
        // Without braces the escape is one byte in UTF mode too, so a
        // string that is no valid UTF-8 can be made.
        assert_eq!(subject(b"\\xc3\\xa9\\xff", true), [0xc3, 0xa9, 0xff]);
        assert_eq!(subject(b"\\xe9", false), [0xe9]);

        assert_eq!(subject(b"\\x{41}\\x{e9}", false), [0x41, 0xe9]);
        assert_eq!(subject(b"\\x{41}\\x{e9}\\x{20AC}", true), "Aé€".as_bytes());
        assert_eq!(subject(b"\\x{1f600}", true), "😀".as_bytes());
        // A value above the last code point is written without a warning.
        assert_eq!(subject(b"\\x{110000}", true), b"\xf4\x90\x80\x80");
        assert_eq!(subject(b"\\x{7fffffff}", true), b"\xfd\xbf\xbf\xbf\xbf\xbf");
        assert_eq!(
            dropped(b"\\x{80000000}", true),
            "** Character \\N{U+80000000} is greater than 0x7fffffff and therefore cannot be \
             encoded as UTF-8\n"
        );
        let (cut, output) = scan_with(b"\\x{100}z", false, false);
        assert_eq!(cut, Some(b"\0z".to_vec()));
        assert_eq!(
            output,
            "** Character \\x{100} is greater than 255 and UTF-8 mode is not enabled.\n\
             ** Truncation will probably give the wrong result.\n"
        );

        assert_eq!(dropped(b"\\x{}", false), "** Malformed \\x{ escape\n");
        assert_eq!(dropped(b"\\x{41", false), "** Malformed \\x{ escape\n");
        assert_eq!(dropped(b"\\x{4g}", false), "** Malformed \\x{ escape\n");
        // Of more than eight digits the first eight are used.
        let (long, output) = scan_with(b"\\x{000000411}", false, false);
        assert_eq!(long, Some(b"A".to_vec()));
        assert_eq!(
            output,
            "** Too many hex digits in \\x{...} item; using only the first eight.\n"
        );
        assert_eq!(
            dropped(b"\\x{0000004112", false),
            "** Too many hex digits in \\x{...} item; using only the first eight.\n\
             ** Malformed \\x{ escape\n"
        );
    }

    #[test]
    fn named_code_points() {
        // The escape gives a character in UTF-8 without UTF mode too.
        assert_eq!(subject(b"\\N{U+41}\\N{U+e9}", false), "Aé".as_bytes());
        assert_eq!(subject(b"\\N{U+20ac}\\N{U+1F600}", true), "€😀".as_bytes());
        // The number is read like the C library reads it, with a prefix.
        assert_eq!(subject(b"\\N{U+0x41}", false), b"A");
        let (large, output) = scan_with(b"\\N{U+110000}", true, false);
        assert_eq!(large, Some(b"\xf4\x90\x80\x80".to_vec()));
        assert_eq!(
            output,
            "** Warning: character \\N{U+110000} is greater than 0x10ffff and should not be \
             encoded as UTF-8\n"
        );
        assert_eq!(
            dropped(b"\\N{U+80000000}", false),
            "** Character \\N{U+80000000} is greater than 0x7fffffff and therefore cannot be \
             encoded as UTF-8\n"
        );
        for line in [
            &b"\\N"[..],
            b"\\N{U+}",
            b"\\N{U+g}",
            b"\\N{U+41",
            b"\\N{U+41x}",
            b"\\N{u+41}",
            b"\\N{41}",
            b"\\N{U+100000000}",
            b"\\N{U+ffffffffffffffffff}",
            b"\\N{U+0x}",
        ] {
            assert_eq!(dropped(line, true), "** Malformed \\N{U+ escape\n");
        }
    }

    #[test]
    fn characters_in_utf_mode() {
        assert_eq!(subject("aé€😀".as_bytes(), true), "aé€😀".as_bytes());
        // Without UTF mode the bytes are taken as they are.
        assert_eq!(subject("é".as_bytes(), false), "é".as_bytes());
        assert_eq!(subject(b"a\xff\x80", false), b"a\xff\x80");
        for line in [&b"a\xff"[..], b"\x80", b"\xc3", b"ab\xe2\x82", b"\xc0\x80"] {
            assert_eq!(
                dropped(line, true),
                "** Failed: invalid UTF-8 string cannot be used as input in UTF mode\n"
            );
        }
        // The check looks at the modifiers as well.
        assert_eq!(
            dropped(b"abc\\=\xff", true),
            "** Failed: invalid UTF-8 string cannot be used as input in UTF mode\n"
        );
        // The first byte of a character after a backslash is taken as a
        // character of its own, like in the original, and so are the bytes
        // that follow it.
        assert_eq!(subject("\\é".as_bytes(), true), "\u{c3}\u{a9}".as_bytes());
    }

    #[test]
    fn repeated_sequences() {
        assert_eq!(subject(b"\\[abc]{3}", false), b"abcabcabc");
        assert_eq!(subject(b"x\\[ab]{2}y\\[c]{1}z", false), b"xababycz");
        assert_eq!(subject(b"\\[\\x41\\n]{2}", false), b"A\nA\n");
        assert_eq!(subject("\\[é]{2}".as_bytes(), true), "éé".as_bytes());
        assert_eq!(subject(b"\\[]{5}a", false), b"a");
        assert_eq!(subject(b"\\[a]{+2}", false), b"aa");
        // Without a sequence that was started a bracket is a character,
        // and a sequence that is not closed is plain text.
        assert_eq!(subject(b"a]{2}", false), b"a]{2}");
        assert_eq!(subject(b"\\[ab", false), b"ab");
        // An escaped bracket does not end the sequence.
        assert_eq!(subject(b"\\[a\\]b]{2}", false), b"a]ba]b");
        assert_eq!(
            subject(&[b"\\[ab]{".as_slice(), b"1000}"].concat(), false).len(),
            2000
        );

        assert_eq!(
            dropped(b"\\[abc]{0}", false),
            "** Zero or negative repeat not allowed\n"
        );
        assert_eq!(
            dropped(b"\\[X]{-10}", false),
            "** Zero or negative repeat not allowed\n"
        );
        assert_eq!(
            dropped(b"\\[X]{}", false),
            "** Zero or negative repeat not allowed\n"
        );
        assert_eq!(
            dropped(b"\\[abc]{10000000000000000000000000000}", false),
            "** Repeat count too large\n"
        );
        assert_eq!(
            dropped(b"\\[abc]{2147483648}", false),
            "** Repeat count too large\n"
        );
        assert_eq!(
            dropped(b"\\[abc]3", false),
            "** Expected '{' after \\[....]\n"
        );
        assert_eq!(
            dropped(b"\\[abc]", false),
            "** Expected '{' after \\[....]\n"
        );
        assert_eq!(
            dropped(b"\\[abc]{3", false),
            "** Expected '}' after \\[...]{...\n"
        );
        assert_eq!(
            dropped(b"\\[abc]{3x}", false),
            "** Expected '}' after \\[...]{...\n"
        );
        assert_eq!(
            dropped(b"\\[a\\[b]{2}]{2}", false),
            "** Nested replication is not supported\n"
        );
        // The size of the count is checked before its end and its sign.
        assert_eq!(
            dropped(b"\\[a]{-2147483649}", false),
            "** Repeat count too large\n"
        );
        assert_eq!(
            dropped(b"\\[a]{99999999999999999999", false),
            "** Repeat count too large\n"
        );
        assert_eq!(
            dropped(b"\\[a]{0", false),
            "** Expected '}' after \\[...]{...\n"
        );
    }

    #[test]
    fn largest_escapes_of_code_points() {
        // Ten octal digits fit, an eleventh is too many.
        assert_eq!(subject(b"\\o{4000000000}", true).len(), 6);
        assert_eq!(
            dropped(b"\\o{40000000000}", true),
            "** \\o{ escape too large\n"
        );
        // The last code point needs no warning.
        assert_eq!(subject(b"\\N{U+10ffff}", true), "\u{10ffff}".as_bytes());
    }

    #[test]
    fn literal_subjects_have_no_escapes() {
        let literal = |line: &[u8], utf| scan_with(line, utf, true);
        assert_eq!(
            literal(b"  a\\x41\\=b\\  \n", false),
            (Some(b"a\\x41\\=b\\".to_vec()), String::new())
        );
        assert_eq!(
            literal("\\é".as_bytes(), true),
            (Some("\\é".as_bytes().to_vec()), String::new())
        );
        // A bracket has no meaning, because no sequence can be started.
        assert_eq!(
            literal(b"\\[a]{2}", false),
            (Some(b"\\[a]{2}".to_vec()), String::new())
        );
    }

    /// The subject of a line in a wide mode, or nothing for a line that is
    /// dropped, and what was reported.
    fn wide_scan<U: CodeUnit>(line: &[u8], utf: bool, control: u32) -> (Option<Vec<U>>, String) {
        let mut session = Session::<U>::in_dir(b"", std::path::Path::new("."));
        session.buffer = line.to_vec();
        session.pat_patctl.shared.control = control;
        let mut subject = Vec::new();
        let used = matches!(session.scan_data(utf, &mut subject), Stop::Done { .. });
        let output = String::from_utf8_lossy(&session.out).into_owned();
        (used.then_some(subject), output)
    }

    #[test]
    fn wide_subjects_have_a_character_in_a_code_unit() {
        let quiet = |units: Vec<u32>| (Some(units), String::new());
        assert_eq!(
            wide_scan::<u16>(b"a\\x{100}\\xe9\\777", false, 0),
            (Some(vec![0x61, 0x100, 0xe9, 0x1ff]), String::new())
        );
        // In UTF-16 a character from 0x10000 on is a surrogate pair, and no
        // escape gives a single byte.
        assert_eq!(
            wide_scan::<u16>(b"\\x{10000}\\xe9\\x{d800}", true, 0),
            (Some(vec![0xd800, 0xdc00, 0xe9, 0xd800]), String::new())
        );
        assert_eq!(
            wide_scan::<u16>("é€😀".as_bytes(), true, 0),
            (Some("é€😀".encode_utf16().collect()), String::new())
        );
        assert_eq!(
            wide_scan::<u16>(b"\\x{10000}", false, 0),
            (
                Some(vec![0]),
                "** Character \\x{10000} is greater than 0xffff and UTF-16 mode is not enabled.\n\
                 ** Truncation will probably give the wrong result.\n"
                    .to_string()
            )
        );
        assert_eq!(
            wide_scan::<u16>(b"\\x{110000}", true, 0),
            (
                None,
                "** Failed: character \\N{U+110000} is greater than 0x10ffff and therefore \
                 cannot be encoded as UTF-16\n"
                    .to_string()
            )
        );
        assert_eq!(
            wide_scan::<u16>(b"\\N{U+d800}", false, 0),
            (
                Some(vec![0xd800]),
                "** Warning: character \\N{U+d800} is a surrogate and should not be encoded as \
                 UTF-16\n"
                    .to_string()
            )
        );

        assert_eq!(
            wide_scan::<u32>(b"\\x{ffffffff}\\x{110000}", true, 0),
            quiet(vec![0xffff_ffff, 0x11_0000])
        );
        assert_eq!(
            wide_scan::<u32>(b"\\N{U+110000}", false, 0),
            (
                Some(vec![0x11_0000]),
                "** Warning: character \\N{U+110000} is greater than 0x10ffff and should not be \
                 encoded as UTF-32\n"
                    .to_string()
            )
        );
        // A repeat copies code units.
        assert_eq!(
            wide_scan::<u32>(b"\\[\\x{100}b]{2}", false, 0),
            quiet(vec![0x100, 0x62, 0x100, 0x62])
        );
    }

    #[test]
    fn wide_subjects_read_utf8_with_utf8_input() {
        // Without the modifier and without UTF mode a byte is a code unit.
        assert_eq!(
            wide_scan::<u16>("é".as_bytes(), false, 0),
            (Some(vec![0xc3, 0xa9]), String::new())
        );
        assert_eq!(
            wide_scan::<u16>("aé€".as_bytes(), false, CTL_UTF8_INPUT),
            (Some(vec![0x61, 0xe9, 0x20ac]), String::new())
        );
        // In 32 bits the byte 0xff sets the top bit of the character after
        // it, with and without the modifier.
        assert_eq!(
            wide_scan::<u32>(b"\xffa\xff", false, 0),
            (Some(vec![0x8000_0061, 0xff]), String::new())
        );
        assert_eq!(
            wide_scan::<u32>(b"\xff\xc3\xa9", false, CTL_UTF8_INPUT),
            (Some(vec![0x8000_00e9]), String::new())
        );
        assert_eq!(
            wide_scan::<u16>(b"\xffa", false, 0),
            (Some(vec![0xff, 0x61]), String::new())
        );
    }

    /// Processes a subject line of a pattern with modifiers. Returns the
    /// session and what was written.
    fn process(pattern_modifiers: &[u8], line: &[u8]) -> (Session<'static>, String) {
        let mut session = Session::new(b"");
        assert!(session.decode_modifiers(pattern_modifiers, Ctx::Pat));
        session.buffer = line.to_vec();
        assert_eq!(session.process_data(), Ok(Outcome::Ok));
        let output = String::from_utf8_lossy(&session.out).into_owned();
        (session, output)
    }

    const MATCHING: &str = "** Not implemented: matching\n";

    #[test]
    fn modifiers_follow_the_data() {
        let (session, output) = process(b"", b"    abc\\=offset=2,zero_terminate\n");
        assert_eq!(output, MATCHING);
        assert_eq!(session.dat_datctl.offset, 2);
        assert_ne!(session.dat_datctl.shared.control & CTL_ZERO_TERMINATE, 0);

        // The white space at the end of the line is no part of the list.
        let (session, output) = process(b"", b"abc\\=offset=3  \n");
        assert_eq!(output, MATCHING);
        assert_eq!(session.dat_datctl.offset, 3);

        // A list can stand alone and can be empty.
        let (session, output) = process(b"", b"\\=offset=1");
        assert_eq!(output, MATCHING);
        assert_eq!(session.dat_datctl.offset, 1);
        assert_eq!(process(b"", b"abc\\=").1, MATCHING);

        // A bad list drops the line.
        let (_, output) = process(b"", b"abc\\=offset=x");
        assert!(output.starts_with("** "), "{output}");
        assert!(!output.contains("Not implemented"));
    }

    #[test]
    fn every_line_starts_from_the_defaults_and_the_pattern() {
        let mut session = Session::new(b"");
        assert!(session.decode_modifiers(b"offset=7,ovector=3", Ctx::DefDat));
        assert!(session.decode_modifiers(b"aftertext,global,replace=xyz", Ctx::Pat));
        session.buffer = b"abc\\=offset=1".to_vec();
        assert_eq!(session.process_data(), Ok(Outcome::Ok));
        assert_eq!(session.dat_datctl.offset, 1);
        assert_eq!(session.dat_datctl.oveccount, 3);

        // The next line does not see the modifiers of the line before.
        session.buffer = b"abc".to_vec();
        assert_eq!(session.process_data(), Ok(Outcome::Ok));
        assert_eq!(session.dat_datctl.offset, 7);
        let shared = &session.dat_datctl.shared;
        // The controls and the replacement of the pattern apply to the
        // line.
        assert_eq!(shared.control & CTL_AFTERTEXT, CTL_AFTERTEXT);
        assert_eq!(shared.control & CTL_GLOBAL, CTL_GLOBAL);
        assert_eq!(shared.replacement.as_deref(), Some(&b"xyz"[..]));
    }

    #[test]
    fn modifiers_are_checked_against_each_other() {
        assert_eq!(
            process(b"", b"    abcd\\=null_context,find_limits").1,
            "** Not allowed together: find_limits null_context\n"
        );
        assert_eq!(
            process(b"", b"    abcd\\=allusedtext,startchar").1,
            "** Not allowed together: allusedtext startchar\n"
        );
        // The control of the pattern counts.
        assert_eq!(
            process(b"startchar", b"abcd\\=allusedtext").1,
            "** Not allowed together: allusedtext startchar\n"
        );
        assert_eq!(
            process(b"replace=xyz,substitute_callout", b"    abc\\=null_context").1,
            "** Replacement callouts are not supported with null_context.\n"
        );
        // A number of matches to skip implies the callout.
        assert_eq!(
            process(b"replace=xyz", b"abc\\=null_context,substitute_skip=1").1,
            "** Replacement callouts are not supported with null_context.\n"
        );
        assert_eq!(
            process(
                b"replace=xyz,substitute_case_callout",
                b"XabcY\\=null_context"
            )
            .1,
            "** Replacement case callouts are not supported with null_context.\n"
        );
        assert_eq!(
            process(b"replace=xyz", b"abc\\=allcaptures").1,
            format!("** Ignored with replacement text: allcaptures\n{MATCHING}")
        );
        assert_eq!(
            process(b"replace=xyz", b"abc\\=substitute_subject=abd").1,
            "** substitute_subject requires substitute_matched.\n"
        );
        assert_eq!(
            process(
                b"replace=xyz",
                b"abc\\=substitute_subject=abd,substitute_matched"
            )
            .1,
            MATCHING
        );
        assert_eq!(
            process(b"", b"abc\\=substitute_subject=abd").1,
            "** substitute_subject requires replacement text.\n"
        );
        assert_eq!(
            process(b"", b"    aaa\\=allcaptures,dfa").1,
            format!("** Ignored for DFA matching: allcaptures\n{MATCHING}")
        );
        assert_eq!(
            process(b"", b"aaa\\=dfa,heapframes_size").1,
            format!("** Ignored for DFA matching: heapframes_size\n{MATCHING}")
        );
    }

    #[test]
    fn hexadecimal_numbers_are_read_like_strtoul_reads_them() {
        assert_eq!(strtoul_hex(b"41}"), (Some(0x41), 2));
        assert_eq!(strtoul_hex(b"fFg"), (Some(0xff), 2));
        assert_eq!(strtoul_hex(b"0x1f}"), (Some(0x1f), 4));
        assert_eq!(strtoul_hex(b"0X1f"), (Some(0x1f), 4));
        // A prefix without a digit after it is the digit zero.
        assert_eq!(strtoul_hex(b"0x}"), (Some(0), 1));
        assert_eq!(strtoul_hex(b"0"), (Some(0), 1));
        assert_eq!(strtoul_hex(b"ffffffffffffffff"), (Some(u64::MAX), 16));
        assert_eq!(strtoul_hex(b"10000000000000000}"), (None, 17));
    }
}
