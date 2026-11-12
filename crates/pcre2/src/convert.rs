//! The conversion of glob and POSIX patterns into patterns of PCRE2. After
//! pcre2_convert.c.
//!
//! A converter writes the new pattern into an output with an optional room.
//! The room stands for the buffer that a caller of the original passes. A
//! conversion without a buffer gets an output without a limit, which gives
//! the same result as the two runs of the original, first for the length
//! and then into memory of that length.

use crate::consts::*;
use crate::context::ConvertContext;
use crate::internal::{
    CBITS_OFFSET, CBIT_CNTRL, CBIT_DIGIT, CBIT_GRAPH, CBIT_LOWER, CBIT_PRINT, CBIT_PUNCT,
    CBIT_SPACE, CBIT_UPPER, CBIT_WORD, CBIT_XDIGIT, DEFAULT_TABLES,
};
use crate::utf::{get_char_inc, valid_utf};

const TYPE_OPTIONS: u32 =
    PCRE2_CONVERT_GLOB | PCRE2_CONVERT_POSIX_BASIC | PCRE2_CONVERT_POSIX_EXTENDED;

const ALL_OPTIONS: u32 = PCRE2_CONVERT_UTF
    | PCRE2_CONVERT_NO_UTF_CHECK
    | PCRE2_CONVERT_GLOB_NO_WILD_SEPARATOR
    | PCRE2_CONVERT_GLOB_NO_STARSTAR
    | TYPE_OPTIONS;

/// The literals that a converted pattern escapes with a backslash.
const ESCAPED_LITERALS: &[u8] = b"\\?*+|.^${}[]()";

/// The metacharacters that a backslash makes special in a basic POSIX
/// pattern.
const POSIX_META_ESCAPES: &[u8] = b"(){}123456789";

/// The names of the POSIX classes in the order of their numbers, which start
/// at 1.
const POSIX_CLASSES: [&[u8]; 14] = [
    b"alpha", b"lower", b"upper", b"alnum", b"ascii", b"blank", b"cntrl", b"digit", b"graph",
    b"print", b"punct", b"space", b"word", b"xdigit",
];

/// A failed conversion. The offset is in the input pattern.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConvertError {
    pub code: i32,
    pub offset: usize,
}

/// Whether a character is in a string, like `strchr()` of the original,
/// which also finds the terminating zero.
fn in_string(string: &[u8], c: u32) -> bool {
    c == 0 || u8::try_from(c).is_ok_and(|c| string.contains(&c))
}

fn is_escaped_literal(c: u32) -> bool {
    c < 255 && in_string(ESCAPED_LITERALS, c)
}

/// Converts a glob or a POSIX pattern into a pattern of PCRE2.
/// `pcre2_pattern_convert()` without a buffer. The options select one type
/// of input and may add UTF and the variants of globs.
pub fn pattern_convert(
    pattern: &[u8],
    options: u32,
    context: Option<&ConvertContext>,
) -> Result<Vec<u8>, ConvertError> {
    convert(pattern, options, None, context)
}

/// Converts a pattern into a buffer and ends it with a zero.
/// `pcre2_pattern_convert()` with a buffer of the caller. A converted
/// pattern that leaves no room for the zero is refused with
/// `PCRE2_ERROR_NOMEMORY`. Returns the length without the zero.
pub fn pattern_convert_into(
    pattern: &[u8],
    options: u32,
    buffer: &mut [u8],
    context: Option<&ConvertContext>,
) -> Result<usize, ConvertError> {
    let converted = convert(pattern, options, Some(buffer.len()), context)?;
    let length = converted.len();
    buffer[..length].copy_from_slice(&converted);
    buffer[length] = 0;
    Ok(length)
}

fn convert(
    pattern: &[u8],
    options: u32,
    room: Option<usize>,
    context: Option<&ConvertContext>,
) -> Result<Vec<u8>, ConvertError> {
    let at_start = |code| ConvertError { code, offset: 0 };
    let utf = options & PCRE2_CONVERT_UTF != 0;
    let pattype = options & TYPE_OPTIONS;

    // An unknown option, more than one type or no type.
    if options & !ALL_OPTIONS != 0 || pattype.count_ones() != 1 {
        return Err(at_start(PCRE2_ERROR_BADOPTION));
    }

    if utf && options & PCRE2_CONVERT_NO_UTF_CHECK == 0 {
        valid_utf(pattern).map_err(|error| ConvertError {
            code: error.code,
            offset: error.offset,
        })?;
    }

    let default_context = ConvertContext::default();
    let context = context.unwrap_or(&default_context);
    if pattype == PCRE2_CONVERT_GLOB {
        convert_glob(options & !PCRE2_CONVERT_GLOB, pattern, utf, room, context)
    } else {
        convert_posix(pattype, pattern, utf, room)
    }
}

/// The output of a POSIX conversion. The room leaves a code unit for the
/// zero at the end, and a write that does not fit fails at once.
struct PosixOutput {
    text: Vec<u8>,
    limit: Option<usize>,
}

impl PosixOutput {
    fn put(&mut self, string: &[u8]) -> Result<(), i32> {
        if self
            .limit
            .is_some_and(|limit| self.text.len() + string.len() > limit)
        {
            return Err(PCRE2_ERROR_NOMEMORY);
        }
        self.text.extend_from_slice(string);
        Ok(())
    }
}

// The states of a POSIX conversion. The order matters, the states from
// CLASS_NOT_STARTED on are inside a class.
const POSIX_START_REGEX: u8 = 0;
const POSIX_ANCHORED: u8 = 1;
const POSIX_NOT_BRACKET: u8 = 2;
const POSIX_CLASS_NOT_STARTED: u8 = 3;
const POSIX_CLASS_STARTING: u8 = 4;
const POSIX_CLASS_STARTED: u8 = 5;

/// What a character outside a class turns into. The labels and the cases
/// that fall through in `convert_posix()` of the original.
enum PosixItem {
    /// `ESCAPE_LITERAL`, a backslash and the character.
    EscapedLiteral,
    /// The default case, the character as it is.
    Literal,
    /// `COPY_SPECIAL`, the character as a metacharacter.
    Special,
    /// A metacharacter after which a `*` repeats.
    SpecialNotBracket,
    /// A second `*`, which is dropped.
    Nothing,
}

/// Converts a basic or an extended POSIX pattern. `convert_posix()`. The
/// offset of every error is the end of the pattern.
fn convert_posix(
    pattype: u32,
    pattern: &[u8],
    utf: bool,
    room: Option<usize>,
) -> Result<Vec<u8>, ConvertError> {
    let error = |code| ConvertError {
        code,
        offset: pattern.len(),
    };
    let mut out = PosixOutput {
        text: Vec::new(),
        limit: room.map(|room| room.saturating_sub(1)),
    };
    let extended = pattype & PCRE2_CONVERT_POSIX_EXTENDED != 0;
    let mut bracount = 0u32;
    let mut posix_state = POSIX_START_REGEX;
    let mut lastspecial = 0u32;
    let mut nextisliteral = false;
    let mut pos = 0;

    out.put(b"(*NUL)").map_err(error)?;

    while pos < pattern.len() {
        let start = pos;
        let c = get_char_inc(pattern, &mut pos, utf);
        let character = &pattern[start..pos];
        let next = pattern.get(pos).copied();
        let sc = if nextisliteral { 0 } else { c };
        nextisliteral = false;

        if posix_state >= POSIX_CLASS_NOT_STARTED {
            if c == u32::from(b']') {
                out.put(b"]").map_err(error)?;
                posix_state = POSIX_NOT_BRACKET;
                continue;
            }
            // Inside a class only `[:name:]` is special.
            let mut not_started = posix_state == POSIX_CLASS_NOT_STARTED;
            if posix_state == POSIX_CLASS_STARTED
                && !(u32::from(b'a')..=u32::from(b'z')).contains(&c)
            {
                posix_state = POSIX_CLASS_NOT_STARTED;
                if c == u32::from(b':') && next == Some(b']') {
                    out.put(b":]").map_err(error)?;
                    pos += 1;
                    continue;
                }
                not_started = true;
            } else if posix_state == POSIX_CLASS_STARTING && c == u32::from(b':') {
                posix_state = POSIX_CLASS_STARTED;
            }
            if not_started && c == u32::from(b'[') {
                posix_state = POSIX_CLASS_STARTING;
            }
            if c == u32::from(b'\\') {
                out.put(b"\\").map_err(error)?;
            }
            out.put(character).map_err(error)?;
            continue;
        }

        let default = || {
            if is_escaped_literal(c) {
                PosixItem::EscapedLiteral
            } else {
                PosixItem::Literal
            }
        };
        let item = match u8::try_from(sc).unwrap_or(0) {
            _ if sc > 0x7f => default(),
            b'[' => {
                out.put(b"[").map_err(error)?;
                posix_state = POSIX_CLASS_NOT_STARTED;
                // A `^` and then a `]` at the start of a class are literal.
                if pattern.get(pos) == Some(&b'^') {
                    pos += 1;
                    out.put(b"^").map_err(error)?;
                }
                if pattern.get(pos) == Some(&b']') {
                    pos += 1;
                    out.put(b"]").map_err(error)?;
                }
                continue;
            }
            b'\\' => {
                let Some(next) = next else {
                    return Err(error(PCRE2_ERROR_END_BACKSLASH));
                };
                if !extended && next < 255 && in_string(POSIX_META_ESCAPES, u32::from(next)) {
                    // A back reference keeps its backslash, a group or a
                    // repeat loses it.
                    if next.is_ascii_digit() {
                        out.put(b"\\").map_err(error)?;
                    }
                    out.put(&[next]).map_err(error)?;
                    lastspecial = u32::from(next);
                    pos += 1;
                } else {
                    nextisliteral = true;
                }
                continue;
            }
            b')' if !extended || bracount == 0 => PosixItem::EscapedLiteral,
            b')' => {
                bracount -= 1;
                PosixItem::Special
            }
            b'(' => {
                bracount += 1;
                if extended {
                    PosixItem::SpecialNotBracket
                } else {
                    PosixItem::EscapedLiteral
                }
            }
            b'?' | b'+' | b'{' | b'}' | b'|' if !extended => PosixItem::EscapedLiteral,
            b'?' | b'+' | b'{' | b'}' | b'|' | b'.' | b'$' => PosixItem::SpecialNotBracket,
            b'*' if lastspecial == u32::from(b'*') => PosixItem::Nothing,
            b'*' if !extended
                && (posix_state < POSIX_NOT_BRACKET || lastspecial == u32::from(b'(')) =>
            {
                PosixItem::EscapedLiteral
            }
            b'*' => PosixItem::Special,
            b'^' if extended => PosixItem::Special,
            b'^' if posix_state == POSIX_START_REGEX || lastspecial == u32::from(b'(') => {
                posix_state = POSIX_ANCHORED;
                PosixItem::Special
            }
            _ => default(),
        };

        match item {
            PosixItem::Nothing => {}
            PosixItem::Special | PosixItem::SpecialNotBracket => {
                if matches!(item, PosixItem::SpecialNotBracket) {
                    posix_state = POSIX_NOT_BRACKET;
                }
                lastspecial = c;
                out.put(character).map_err(error)?;
            }
            PosixItem::EscapedLiteral | PosixItem::Literal => {
                if matches!(item, PosixItem::EscapedLiteral) {
                    out.put(b"\\").map_err(error)?;
                }
                lastspecial = 0xff;
                out.put(character).map_err(error)?;
                posix_state = POSIX_NOT_BRACKET;
            }
        }
    }

    if posix_state >= POSIX_CLASS_NOT_STARTED {
        return Err(error(PCRE2_ERROR_MISSING_SQUARE_BRACKET));
    }
    Ok(out.text)
}

/// The output of a glob conversion. `pcre2_output_context` of the original.
/// The size counts every code unit, also the ones past the room, which are
/// dropped.
///
/// The original writes strings through a small buffer, `out_str`, and a
/// negative class in `parse_range` writes one code unit more from it than
/// it sets. That unit is left over from an earlier string. The port keeps
/// the buffer to give the same output.
struct GlobOutput {
    text: Vec<u8>,
    size: usize,
    room: Option<usize>,
    out_str: [u8; 8],
}

impl GlobOutput {
    /// `convert_glob_write()`, for code units one by one.
    fn write(&mut self, units: &[u8]) {
        for &c in units {
            self.size += 1;
            if self.room.is_none_or(|room| self.text.len() < room) {
                self.text.push(c);
            }
        }
    }

    /// `convert_glob_write_str()` with the string that the original puts
    /// into `out_str` first.
    fn write_str(&mut self, string: &[u8]) {
        self.out_str[..string.len()].copy_from_slice(string);
        self.write_out_str(string.len());
    }

    /// `convert_glob_write_str()`, the start of `out_str`.
    fn write_out_str(&mut self, length: usize) {
        let out_str = self.out_str;
        self.write(&out_str[..length]);
    }

    /// `convert_glob_print_commit()`.
    fn commit(&mut self) {
        self.write_str(b"(*COMMIT");
        self.write(b")");
    }

    /// `convert_glob_print_separator()`.
    fn separator(&mut self, separator: u8, with_escape: bool) {
        if with_escape {
            self.write(b"\\");
        }
        self.write(&[separator]);
    }

    /// `convert_glob_print_wildcard()`, any character but the separator.
    fn wildcard(&mut self, separator: u8, with_escape: bool) {
        self.write_str(b"[^");
        self.separator(separator, with_escape);
        self.write(b"]");
    }
}

/// Reads a POSIX class such as `[:alpha:]` inside a glob class and copies
/// it. `convert_glob_parse_class()`. `from` is at the colon. Returns the
/// number of the class, or 0 for none.
fn glob_parse_class(pattern: &[u8], from: &mut usize, out: &mut GlobOutput) -> usize {
    let start = *from + 1;
    let Some(length) = pattern[start..]
        .iter()
        .position(|c| !c.is_ascii_lowercase())
    else {
        return 0;
    };
    let colon = start + length;
    if pattern[colon] != b':' || pattern.get(colon + 1) != Some(&b']') {
        return 0;
    }
    let Some(index) = POSIX_CLASSES
        .iter()
        .position(|&name| name == &pattern[start..colon])
    else {
        return 0;
    };
    out.write(&pattern[start - 2..colon + 2]);
    *from = colon + 2;
    index + 1
}

/// Whether a character is in a POSIX class by the default tables.
/// `convert_glob_char_in_class()`. The tables of a later match are unknown
/// here.
fn glob_char_in_class(class_index: usize, c: u32) -> bool {
    if c > 0xff {
        return false;
    }
    let c = c as usize;
    let bit = |cbit: usize| DEFAULT_TABLES[CBITS_OFFSET + cbit + c / 8] & (1 << (c & 7)) != 0;
    let cbit = match class_index {
        1 => {
            // alpha
            if c == usize::from(b'_') || bit(CBIT_DIGIT) {
                return false;
            }
            CBIT_WORD
        }
        2 => CBIT_LOWER,
        3 => CBIT_UPPER,
        4 => {
            // alnum
            if c == usize::from(b'_') {
                return false;
            }
            CBIT_WORD
        }
        5 => {
            // ascii
            if bit(CBIT_CNTRL) {
                return true;
            }
            CBIT_PRINT
        }
        6 => {
            // blank
            if [b'\n', 0x0b, 0x0c, b'\r'].map(usize::from).contains(&c) {
                return false;
            }
            CBIT_SPACE
        }
        7 => CBIT_CNTRL,
        8 => CBIT_DIGIT,
        9 => CBIT_GRAPH,
        10 => CBIT_PRINT,
        11 => CBIT_PUNCT,
        12 => CBIT_SPACE,
        13 => CBIT_WORD,
        14 => CBIT_XDIGIT,
        _ => return false,
    };
    bit(cbit)
}

/// The settings of a glob conversion that the parts share.
struct Glob {
    utf: bool,
    separator: u32,
    escape: u32,
    with_escape: bool,
    no_wildsep: bool,
}

impl Glob {
    fn separator_unit(&self) -> u8 {
        self.separator as u8
    }

    /// Converts a class, from after its `[`. `convert_glob_parse_range()`.
    /// `from` moves to the end of the class, or to the place of an error.
    fn parse_range(&self, pattern: &[u8], from: &mut usize, out: &mut GlobOutput) -> i32 {
        let end = pattern.len();
        let separator = self.separator;
        let mut is_negative = false;
        let mut separator_seen = false;
        let mut pos = *from;

        if pos >= end {
            return PCRE2_ERROR_MISSING_SQUARE_BRACKET;
        }

        if pattern[pos] == b'!' || pattern[pos] == b'^' {
            pos += 1;
            if pos >= end {
                *from = pos;
                return PCRE2_ERROR_MISSING_SQUARE_BRACKET;
            }
            is_negative = true;
            // A negative class does not match the separator either. Without
            // the separator the original still writes a third unit.
            out.out_str[0] = b'[';
            out.out_str[1] = b'^';
            let mut length = 2;
            if !self.no_wildsep {
                if self.with_escape {
                    out.out_str[length] = b'\\';
                    length += 1;
                }
                out.out_str[length] = self.separator_unit();
            }
            out.write_out_str(length + 1);
        } else {
            out.write(b"[");
        }

        let mut has_prev_c = false;
        let mut prev_c = 0;

        if pattern[pos] == b']' {
            out.write_str(b"\\]");
            has_prev_c = true;
            prev_c = u32::from(b']');
            pos += 1;
        }

        while pos < end {
            let mut char_start = pos;
            let mut c = get_char_inc(pattern, &mut pos, self.utf);

            if c == u32::from(b']') {
                out.write(b"]");
                // A positive class that matches the separator must not
                // match it in a wildcard position.
                if !is_negative && !self.no_wildsep && separator_seen {
                    out.write_str(b"(?<!");
                    out.separator(self.separator_unit(), self.with_escape);
                    out.write(b")");
                }
                *from = pos;
                return 0;
            }

            if pos >= end {
                break;
            }

            if c == u32::from(b'[') && pattern[pos] == b':' {
                *from = pos;
                let class_index = glob_parse_class(pattern, from, out);
                if class_index != 0 {
                    pos = *from;
                    has_prev_c = false;
                    prev_c = 0;
                    if !is_negative && glob_char_in_class(class_index, separator) {
                        separator_seen = true;
                    }
                    continue;
                }
            } else if c == u32::from(b'-') && has_prev_c && pattern[pos] != b']' {
                out.write(b"-");
                char_start = pos;
                c = get_char_inc(pattern, &mut pos, self.utf);
                if pos >= end {
                    break;
                }
                if self.escape != 0 && c == self.escape {
                    char_start = pos;
                    c = get_char_inc(pattern, &mut pos, self.utf);
                } else if c == u32::from(b'[') && pattern[pos] == b':' {
                    *from = pos;
                    return PCRE2_ERROR_CONVERT_SYNTAX;
                }
                if prev_c > c {
                    *from = pos;
                    return PCRE2_ERROR_CONVERT_SYNTAX;
                }
                if prev_c < separator && separator < c {
                    separator_seen = true;
                }
                has_prev_c = false;
                prev_c = 0;
            } else {
                if self.escape != 0 && c == self.escape {
                    char_start = pos;
                    c = get_char_inc(pattern, &mut pos, self.utf);
                    if pos >= end {
                        break;
                    }
                }
                has_prev_c = true;
                prev_c = c;
            }

            if u8::try_from(c).is_ok_and(|c| b"[]\\-".contains(&c)) {
                out.write(b"\\");
            }
            if c == separator {
                separator_seen = true;
            }
            out.write(&pattern[char_start..pos]);
        }

        *from = pos;
        PCRE2_ERROR_MISSING_SQUARE_BRACKET
    }
}

/// Converts a glob of the bash shell. `convert_glob()`.
fn convert_glob(
    options: u32,
    pattern: &[u8],
    utf: bool,
    room: Option<usize>,
    context: &ConvertContext,
) -> Result<Vec<u8>, ConvertError> {
    let separator = context.glob_separator();
    let escape = context.glob_escape();
    let no_wildsep = options & PCRE2_CONVERT_GLOB_NO_WILD_SEPARATOR != 0;
    let no_starstar = options & PCRE2_CONVERT_GLOB_NO_STARSTAR != 0;

    // Only ASCII characters are supported in UTF mode.
    if utf && (separator >= 128 || escape >= 128) {
        return Err(ConvertError {
            code: PCRE2_ERROR_CONVERT_SYNTAX,
            offset: 0,
        });
    }

    let glob = Glob {
        utf,
        separator,
        escape,
        with_escape: in_string(ESCAPED_LITERALS, separator),
        no_wildsep,
    };
    let sep = glob.separator_unit();
    let with_escape = glob.with_escape;
    let is = |c: u8, value: u32| u32::from(c) == value;
    let end = pattern.len();
    let mut out = GlobOutput {
        text: Vec::new(),
        size: 0,
        room,
        out_str: [0; 8],
    };
    let mut in_atomic = false;
    let mut after_starstar = false;
    let mut no_slash_z = false;
    let mut result = 0;
    let mut pos = 0;

    out.write_str(b"(?s)");

    // A glob that starts with a wildcard that may match the empty string
    // or a separator is not anchored by \A.
    let mut is_start = !(pattern.first() == Some(&b'*')
        && (no_wildsep || (!no_starstar && pattern.get(1) == Some(&b'*'))));
    if is_start {
        out.write_str(b"\\A");
    }

    while pos < end {
        let mut c = pattern[pos];
        pos += 1;

        if c == b'*' {
            is_start = pos == 1;

            if in_atomic {
                out.write(b")");
                in_atomic = false;
            }

            // A `**` matches across separators.
            if !no_starstar && pattern.get(pos) == Some(&b'*') {
                let after_separator = is_start || is(pattern[pos - 2], separator);

                while pattern.get(pos) == Some(&b'*') {
                    pos += 1;
                }
                if pos >= end {
                    no_slash_z = true;
                    break;
                }

                after_starstar = true;

                if after_separator
                    && escape != 0
                    && is(pattern[pos], escape)
                    && pattern.get(pos + 1).is_some_and(|&c| is(c, separator))
                {
                    pos += 1;
                }

                if is_start {
                    if !is(pattern[pos], separator) {
                        continue;
                    }
                    out.write_str(b"(?:\\A|");
                    out.separator(sep, with_escape);
                    out.write(b")");
                    pos += 1;
                    continue;
                }

                out.commit();

                if !after_separator || !is(pattern[pos], separator) {
                    out.write_str(b".*?");
                    continue;
                }

                out.write_str(b"(?:.*?");
                out.separator(sep, with_escape);
                out.write_str(b")??");
                pos += 1;
                continue;
            }

            while pattern.get(pos) == Some(&b'*') {
                pos += 1;
            }

            if no_wildsep {
                if pos >= end {
                    no_slash_z = true;
                    break;
                }
                // The check of the start comes after the check of the end.
                if is_start {
                    continue;
                }
            }

            if !is_start {
                if after_starstar {
                    out.write_str(b"(?>");
                    in_atomic = true;
                } else {
                    out.commit();
                }
            }

            if no_wildsep {
                out.write(b".");
            } else {
                out.wildcard(sep, with_escape);
            }
            out.write_str(if pos >= end { b"*+" } else { b"*?" });
            continue;
        }

        if c == b'?' {
            if no_wildsep {
                out.write(b".");
            } else {
                out.wildcard(sep, with_escape);
            }
            continue;
        }

        if c == b'[' {
            result = glob.parse_range(pattern, &mut pos, &mut out);
            if result != 0 {
                break;
            }
            continue;
        }

        if escape != 0 && is(c, escape) {
            let Some(&next) = pattern.get(pos) else {
                result = PCRE2_ERROR_CONVERT_SYNTAX;
                break;
            };
            c = next;
            pos += 1;
        }

        if is_escaped_literal(u32::from(c)) {
            out.write(b"\\");
        }
        out.write(&[c]);
    }

    if result == 0 {
        if !no_slash_z {
            out.write_str(b"\\z");
        }
        if in_atomic {
            out.write(b")");
        }
        out.write(&[0]);
        if room.is_some() && out.size != out.text.len() {
            result = PCRE2_ERROR_NOMEMORY;
        }
    }

    if result != 0 {
        return Err(ConvertError {
            code: result,
            offset: pos,
        });
    }
    out.text.truncate(out.size - 1);
    Ok(out.text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn glob(pattern: &[u8]) -> Result<Vec<u8>, ConvertError> {
        let mut context = ConvertContext::new();
        assert_eq!(context.set_glob_separator(u32::from(b'/')), 0);
        assert_eq!(context.set_glob_escape(u32::from(b'\\')), 0);
        pattern_convert(pattern, PCRE2_CONVERT_GLOB, Some(&context))
    }

    #[test]
    fn globs_become_anchored_patterns() {
        assert_eq!(glob(b"abc").unwrap(), br"(?s)\Aabc\z");
        assert_eq!(glob(b"a*b?").unwrap(), br"(?s)\Aa(*COMMIT)[^/]*?b[^/]\z");
        assert_eq!(glob(b"**/a").unwrap(), br"(?s)(?:\A|/)a\z");
        assert_eq!(glob(b"a.(b)").unwrap(), br"(?s)\Aa\.\(b\)\z");
    }

    #[test]
    fn glob_classes_keep_the_separator_out() {
        assert_eq!(glob(b"[!a]").unwrap(), br"(?s)\A[^/a]\z");
        assert_eq!(glob(b"[.-0]").unwrap(), br"(?s)\A[.-0](?<!/)\z");
        assert_eq!(glob(b"[[:punct:]]").unwrap(), br"(?s)\A[[:punct:]](?<!/)\z");
    }

    #[test]
    fn a_negative_class_without_wild_separators_is_written_like_in_the_original() {
        // The third unit is the `s` of `(?s)`, left over in `out_str`.
        let context = ConvertContext::new();
        let options = PCRE2_CONVERT_GLOB_NO_WILD_SEPARATOR;
        let converted = pattern_convert(b"[!a]", options, Some(&context));
        assert_eq!(converted.unwrap(), br"(?s)\A[^sa]\z");
    }

    #[test]
    fn glob_errors_have_the_offsets_of_the_original() {
        let error = |code, offset| Err(ConvertError { code, offset });
        assert_eq!(glob(b"a[b"), error(PCRE2_ERROR_MISSING_SQUARE_BRACKET, 3));
        assert_eq!(glob(b"[z-a]"), error(PCRE2_ERROR_CONVERT_SYNTAX, 4));
        assert_eq!(glob(br"a\"), error(PCRE2_ERROR_CONVERT_SYNTAX, 2));
    }

    #[test]
    fn a_buffer_must_have_room_for_the_zero() {
        let options = PCRE2_CONVERT_POSIX_BASIC;
        let mut buffer = [0xffu8; 12];
        assert_eq!(
            pattern_convert_into(b"abc", options, &mut buffer[..10], None),
            Ok(9)
        );
        assert_eq!(&buffer[..10], b"(*NUL)abc\0");
        let refused = Err(ConvertError {
            code: PCRE2_ERROR_NOMEMORY,
            offset: 3,
        });
        assert_eq!(
            pattern_convert_into(b"abc", options, &mut buffer[..9], None),
            refused
        );
        assert_eq!(
            pattern_convert_into(b"abc", options, &mut [], None),
            refused
        );

        let context = ConvertContext::new();
        let glob_options = PCRE2_CONVERT_GLOB;
        let length = pattern_convert(b"abc", glob_options, Some(&context))
            .unwrap()
            .len();
        let mut buffer = vec![0; length + 1];
        assert!(pattern_convert_into(b"abc", glob_options, &mut buffer, Some(&context)).is_ok());
        let short = &mut buffer[..length];
        assert_eq!(
            pattern_convert_into(b"abc", glob_options, short, Some(&context)),
            refused
        );
    }

    #[test]
    fn posix_patterns_get_the_syntax_of_pcre2() {
        let basic = |p: &[u8]| pattern_convert(p, PCRE2_CONVERT_POSIX_BASIC, None);
        let extended = |p: &[u8]| pattern_convert(p, PCRE2_CONVERT_POSIX_EXTENDED, None);
        assert_eq!(basic(br"^a\(b\)*\1+").unwrap(), br"(*NUL)^a(b)*\1\+");
        assert_eq!(basic(b"*a").unwrap(), br"(*NUL)\*a");
        assert_eq!(basic(b"[]a[:digit:]]").unwrap(), b"(*NUL)[]a[:digit:]]");
        assert_eq!(extended(b"(a|b)+)").unwrap(), br"(*NUL)(a|b)+\)");
        assert_eq!(
            basic(b"a\\"),
            Err(ConvertError {
                code: PCRE2_ERROR_END_BACKSLASH,
                offset: 2
            })
        );
        assert_eq!(
            extended(b"[a"),
            Err(ConvertError {
                code: PCRE2_ERROR_MISSING_SQUARE_BRACKET,
                offset: 2
            })
        );
    }

    #[test]
    fn options_select_exactly_one_type() {
        let refused = Err(ConvertError {
            code: PCRE2_ERROR_BADOPTION,
            offset: 0,
        });
        assert_eq!(pattern_convert(b"a", 0, None), refused);
        assert_eq!(
            pattern_convert(
                b"a",
                PCRE2_CONVERT_POSIX_BASIC | PCRE2_CONVERT_POSIX_EXTENDED,
                None
            ),
            refused
        );
        assert_eq!(
            pattern_convert(b"a", PCRE2_CONVERT_GLOB | 0x100, None),
            refused
        );
        assert_eq!(
            pattern_convert(b"a\xff", PCRE2_CONVERT_GLOB | PCRE2_CONVERT_UTF, None),
            Err(ConvertError {
                code: PCRE2_ERROR_UTF8_ERR21,
                offset: 1
            })
        );
    }

    #[test]
    fn glob_settings_are_checked() {
        let mut context = ConvertContext::new();
        assert_eq!(
            context.set_glob_separator(u32::from(b'%')),
            PCRE2_ERROR_BADDATA
        );
        assert_eq!(
            context.set_glob_escape(u32::from(b'x')),
            PCRE2_ERROR_BADDATA
        );
        assert_eq!(context.set_glob_escape(0x1_0021), PCRE2_ERROR_BADDATA);
        assert_eq!(context.set_glob_escape(0), 0);
        assert_eq!(context.glob_escape(), 0);
        assert_eq!(context.set_glob_separator(u32::from(b'.')), 0);
        assert_eq!(context.glob_separator(), u32::from(b'.'));
    }
}
