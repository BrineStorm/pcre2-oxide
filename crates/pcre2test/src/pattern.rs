//! Pattern lines. After `process_pattern()` in pcre2test_inc.h.

use crate::input::is_space;
use crate::modifiers::{
    show_controls, strtoul, Ctx, CONVERT_UNSET, CTL2_BSR_SET, CTL2_FRAMESIZE, CTL2_HEAPFRAMES_SIZE,
    CTL2_NL_SET, CTL_BINCODE, CTL_CALLOUT_INFO, CTL_EXPAND, CTL_FULLBINCODE, CTL_HEXPAT, CTL_INFO,
    CTL_JITFAST, CTL_JITVERIFY, CTL_MEMORY, CTL_POSIX, CTL_PUSH, CTL_PUSHCOPY, CTL_PUSHTABLESCOPY,
    CTL_USE_LENGTH, CTL_UTF8_INPUT, JIT_DEFAULT,
};
use crate::{Outcome, Session};

/// The pattern controls that exclude each other. `CTL_POSIX_NOSUB` always
/// comes with `CTL_POSIX`, so it needs no entries.
const EXCLUSIVE_PAT_CONTROLS: &[u32] = &[
    CTL_POSIX | CTL_PUSH,
    CTL_POSIX | CTL_PUSHCOPY,
    CTL_POSIX | CTL_PUSHTABLESCOPY,
    CTL_PUSH | CTL_PUSHCOPY,
    CTL_PUSH | CTL_PUSHTABLESCOPY,
    CTL_PUSHCOPY | CTL_PUSHTABLESCOPY,
    CTL_EXPAND | CTL_HEXPAT,
];

/// The controls that are not ignored with `push`.
const PUSH_SUPPORTED_COMPILE_CONTROLS: u32 = CTL_BINCODE
    | CTL_CALLOUT_INFO
    | CTL_FULLBINCODE
    | CTL_HEXPAT
    | CTL_INFO
    | CTL_JITVERIFY
    | CTL_MEMORY
    | CTL_PUSH
    | CTL_PUSHCOPY
    | CTL_PUSHTABLESCOPY
    | CTL_USE_LENGTH;

const PUSH_SUPPORTED_COMPILE_CONTROLS2: u32 =
    CTL2_BSR_SET | CTL2_HEAPFRAMES_SIZE | CTL2_FRAMESIZE | CTL2_NL_SET;

/// The controls that apply only at compile time with `push`.
const PUSH_COMPILE_ONLY_CONTROLS: u32 = CTL_JITVERIFY;

impl Session<'_> {
    /// Processes the pattern line in `buffer`. `Err` is the exit code after
    /// input that the original refuses to read.
    pub(crate) fn process_pattern(&mut self) -> Result<Outcome, i32> {
        let delimiter = self.buffer[0];

        // The perltest.sh script supports only / as a delimiter.
        if self.restrict_for_perl_test && delimiter != b'/' {
            self.print("** The only allowed delimiter after #perltest is '/'\n");
            return Ok(Outcome::Abend);
        }

        // The context and the controls of this test start from the defaults.
        self.pat_context = self.default_pat_context.clone();
        self.pat_patctl = self.def_patctl.clone();

        // Find the end of the pattern, reading more lines if necessary. A
        // backslash protects the character after it, the delimiter included.
        let mut end = 1;
        loop {
            while end < self.buffer.len() {
                if self.buffer[end] == b'\\' && end + 1 < self.buffer.len() {
                    end += 1;
                } else if self.buffer[end] == delimiter {
                    break;
                }
                end += 1;
            }
            if end < self.buffer.len() {
                break;
            }
            let Some(line) = self.read_line()? else {
                self.print("** Unexpected EOF\n");
                return Ok(Outcome::Abend);
            };
            self.echo(line);
            self.buffer.extend_from_slice(line);
        }

        // A backslash right after the closing delimiter belongs to the
        // pattern, which then ends with a backslash. This gives a way of
        // testing the error for such a pattern. The modifiers follow.
        let mut text = self.buffer[1..end].to_vec();
        let mut modifiers_start = end + 1;
        if self.buffer.get(modifiers_start) == Some(&b'\\') {
            text.push(b'\\');
            modifiers_start += 1;
        }
        let modifiers = self.buffer[modifiers_start..].to_vec();
        if !self.decode_modifiers(&modifiers, Ctx::Pat) {
            return Ok(Outcome::Skip);
        }

        let control = self.pat_patctl.shared.control;
        let control2 = self.pat_patctl.shared.control2;

        // The utf8_input modifier is for the 16-bit and 32-bit libraries.
        if control & CTL_UTF8_INPUT != 0 {
            self.print("** The utf8_input modifier is not allowed in 8-bit mode\n");
            return Ok(Outcome::Skip);
        }

        if self.pat_patctl.convert_type != CONVERT_UNSET && control & CTL_POSIX != 0 {
            self.print("** The convert and posix modifiers are mutually exclusive\n");
            return Ok(Outcome::Skip);
        }

        // A group of exclusive controls may have one bit set at most.
        for &exclusive in EXCLUSIVE_PAT_CONTROLS {
            let set = control & exclusive;
            if set.count_ones() > 1 {
                let text = show_controls(set, 0, "** Not allowed together:");
                self.print(&text);
                self.print("\n");
                return Ok(Outcome::Skip);
            }
        }

        // jitverify and jitfast ask for a full JIT compilation when nothing
        // else was specified.
        if self.pat_patctl.jit == 0 && control & (CTL_JITVERIFY | CTL_JITFAST) != 0 {
            self.pat_patctl.jit = JIT_DEFAULT;
        }

        // The pattern may be given in hex, or with repeated parts that are
        // expanded here.
        self.pattern = if control & CTL_HEXPAT != 0 {
            match hex_pattern(&text) {
                Ok(pattern) => pattern,
                Err(message) => {
                    self.out.extend_from_slice(&message);
                    return Ok(Outcome::Skip);
                }
            }
        } else if control & CTL_EXPAND != 0 {
            let pattern = match expand_pattern(&text) {
                Ok(pattern) => pattern,
                Err(ExpandError::Message(message)) => {
                    self.print(message);
                    return Ok(Outcome::Skip);
                }
                // The original stops when it cannot get the memory.
                Err(ExpandError::Memory) => return Err(1),
            };
            if control & CTL_INFO != 0 {
                self.out.extend_from_slice(b"Expanded: ");
                self.out.extend_from_slice(&pattern);
                self.out.push(b'\n');
            }
            pattern
        } else {
            text
        };

        // Sort out the character tables. This build knows the C locale only.
        // The tables themselves are absent so far. The tables made for a
        // locale and the ones that tables=1 and tables=2 select come with
        // the compiler, and so does the stack guard of the stackguard
        // modifier, which the original sets up after the tables.
        if let Some(locale) = &self.pat_patctl.locale {
            if self.pat_patctl.tables_id != 0 {
                self.print("** 'Locale' and 'tables' must not both be set\n");
                return Ok(Outcome::Skip);
            }
            if locale != b"C" {
                let mut message = b"** Failed to set locale \"".to_vec();
                message.extend_from_slice(locale);
                message.extend_from_slice(b"\"\n");
                self.out.extend_from_slice(&message);
                return Ok(Outcome::Skip);
            }
        } else {
            match self.pat_patctl.tables_id {
                0..=2 => {}
                3 => {
                    // Binary tables are loaded by #loadtables, which is
                    // absent so far.
                    self.print("** 'Tables = 3' is invalid: binary tables have not been loaded\n");
                    return Ok(Outcome::Skip);
                }
                _ => {
                    self.print("** 'Tables' must specify 0, 1, 2, or 3.\n");
                    return Ok(Outcome::Skip);
                }
            }
        }

        if control & CTL_POSIX != 0 {
            self.not_implemented("the POSIX interface");
            return Ok(Outcome::Skip);
        }

        // Controls that act later are ignored with push. Replacements are
        // locked out.
        if control & (CTL_PUSH | CTL_PUSHCOPY | CTL_PUSHTABLESCOPY) != 0 {
            if self.pat_patctl.shared.replacement.is_some() {
                self.print("** Replacement text is not supported with 'push'.\n");
                return Ok(Outcome::Ok);
            }
            let ignored = control & !PUSH_SUPPORTED_COMPILE_CONTROLS;
            let ignored2 = control2 & !PUSH_SUPPORTED_COMPILE_CONTROLS2;
            if ignored != 0 || ignored2 != 0 {
                let text = show_controls(
                    ignored,
                    ignored2,
                    "** Ignored when compiled pattern is stacked with 'push':",
                );
                self.print(&text);
                self.print("\n");
            }
            if control & PUSH_COMPILE_ONLY_CONTROLS != 0 {
                let text = show_controls(
                    control & PUSH_COMPILE_ONLY_CONTROLS,
                    0,
                    "** Applies only to compile when pattern is stacked with 'push':",
                );
                self.print(&text);
                self.print("\n");
            }
        }

        if self.pat_patctl.convert_type != CONVERT_UNSET {
            self.not_implemented("pattern conversion");
            return Ok(Outcome::Skip);
        }

        // The rest of process_pattern() is absent so far. It goes on with
        // the compilation of the pattern.
        self.not_implemented("pattern compilation");
        Ok(Outcome::Skip)
    }
}

/// Decodes a pattern that is given as pairs of hex digits. White space
/// between the pairs is ignored, and text in single or double quotes is
/// taken as it is. `Err` is the message for an invalid pattern.
fn hex_pattern(text: &[u8]) -> Result<Vec<u8>, Vec<u8>> {
    fn non_hex_digit(c: u8, offset: usize) -> Vec<u8> {
        let mut message = b"** Unexpected non-hex-digit '".to_vec();
        message.push(c);
        message.extend_from_slice(
            format!("' at offset {offset} in hex pattern: quote missing?\n").as_bytes(),
        );
        message
    }
    fn hex_value(c: u8) -> u8 {
        match c {
            b'0'..=b'9' => c - b'0',
            _ => c.to_ascii_uppercase() - b'A' + 10,
        }
    }

    let mut pattern = Vec::new();
    let mut pp = 0;
    while pp < text.len() {
        let c = text[pp];
        if is_space(c) {
            pp += 1;
            continue;
        }
        pp += 1;

        if c == b'\'' || c == b'"' {
            let quote = pp - 1;
            loop {
                match text.get(pp) {
                    None => {
                        return Err(format!(
                            "** Missing closing quote in hex pattern: opening quote is at \
                             offset {quote}.\n"
                        )
                        .into_bytes())
                    }
                    Some(&d) if d == c => break,
                    Some(&d) => pattern.push(d),
                }
                pp += 1;
            }
        } else {
            if !c.is_ascii_hexdigit() {
                return Err(non_hex_digit(c, pp - 1));
            }
            let Some(&d) = text.get(pp) else {
                return Err(b"** Odd number of digits in hex pattern\n".to_vec());
            };
            if !d.is_ascii_hexdigit() {
                return Err(non_hex_digit(d, pp));
            }
            pattern.push((hex_value(c) << 4) | hex_value(d));
        }
        pp += 1;
    }
    Ok(pattern)
}

/// Why a pattern could not be expanded.
#[derive(Debug, PartialEq)]
enum ExpandError {
    /// The message for an invalid repeat count.
    Message(&'static str),
    /// The expanded pattern does not fit into memory.
    Memory,
}

/// Expands the repeated parts of a pattern. `\[abc]{3}` stands for
/// `abcabcabc`. A sequence that is no such repeat is copied as it is.
fn expand_pattern(text: &[u8]) -> Result<Vec<u8>, ExpandError> {
    let at = |index: usize| text.get(index).copied().unwrap_or(0);
    let mut pattern = Vec::new();
    let mut pp = 0;
    while pp < text.len() {
        // Without a repeat one character is copied.
        let mut start = pp;
        let mut count = 1;
        let mut length = 1;

        if text[pp] == b'\\' && at(pp + 1) == b'[' {
            let mut pe = pp + 2;
            while pe < text.len() {
                if text[pe] == b']' && at(pe + 1) == b'{' {
                    let repeated = pe - pp - 2;
                    pe += 2;
                    let (number, used) = strtoul(&text[pe..]);
                    let Ok(number) = u32::try_from(number) else {
                        return Err(ExpandError::Message("** Pattern repeat count too large\n"));
                    };
                    pe += used;
                    if at(pe) == b'}' {
                        if number == 0 {
                            return Err(ExpandError::Message("** Zero repeat not allowed\n"));
                        }
                        start = pp + 2;
                        count = number as usize;
                        length = repeated;
                        pp = pe;
                        break;
                    }
                }
                // When the text ends right after "]{" or a count, the
                // original steps over the end of the pattern here and scans
                // on through the modifiers. The port stops at the end.
                pe += 1;
            }
        }

        let part = &text[start..start + length];
        let total = count.checked_mul(length).ok_or(ExpandError::Memory)?;
        pattern
            .try_reserve(total)
            .map_err(|_| ExpandError::Memory)?;
        if !part.is_empty() {
            for _ in 0..count {
                pattern.extend_from_slice(part);
            }
        }
        pp += 1;
    }
    Ok(pattern)
}

#[cfg(test)]
mod tests {
    use pcre2_rs::{PCRE2_NEWLINE_CR, PCRE2_NEWLINE_LF};

    use super::{expand_pattern, hex_pattern, ExpandError};
    use crate::modifiers::{CTL_MARK, JIT_DEFAULT};
    use crate::Session;

    fn session_after(input: &'static [u8]) -> Session<'static> {
        let mut session = Session::new(input);
        assert_eq!(session.main_loop(), 0);
        session
    }

    #[test]
    fn jit_controls_ask_for_a_full_jit_compilation() {
        assert_eq!(session_after(b"/a/jitfast\n").pat_patctl.jit, JIT_DEFAULT);
        assert_eq!(session_after(b"/a/jitverify\n").pat_patctl.jit, JIT_DEFAULT);
        assert_eq!(session_after(b"/a/jitverify,jit=1\n").pat_patctl.jit, 1);
        assert_eq!(session_after(b"/a/\n").pat_patctl.jit, 0);

        let session = session_after(b"#pattern jitverify\n");
        assert_eq!(session.def_patctl.jit, JIT_DEFAULT);
        assert_eq!(session_after(b"#pattern jitfast\n").def_patctl.jit, 0);
    }

    #[test]
    fn every_pattern_starts_from_the_default_context() {
        let session = session_after(b"/a/newline=cr\n");
        assert_eq!(session.pat_context.newline(), PCRE2_NEWLINE_CR);
        let session = session_after(b"/a/newline=cr\n\n/b/\n");
        assert_eq!(session.pat_context.newline(), PCRE2_NEWLINE_LF);
        assert_eq!(session.pat_patctl.shared.control2, 0);

        let session = session_after(b"#pattern newline=cr\n/b/\n");
        assert_eq!(session.pat_context.newline(), PCRE2_NEWLINE_CR);
        assert_eq!(session.pat_context.parens_nest_limit(), 220);
    }

    #[test]
    fn subject_defaults_go_to_the_default_data_structures() {
        let session = session_after(b"#subject mark,match_limit=5\n");
        assert_eq!(session.def_datctl.shared.control, CTL_MARK);
        assert_eq!(session.default_dat_context.match_limit(), 5);
        assert_eq!(session.dat_datctl.shared.control, 0);
        assert_eq!(session.dat_context.match_limit(), 10_000_000);
    }

    #[test]
    fn pattern_text_is_kept_in_its_final_form() {
        assert_eq!(session_after(b"/a\\/b/i\n").pattern, b"a\\/b");
        assert_eq!(session_after(b"/abc/\\\n").pattern, b"abc\\");
        assert_eq!(session_after(b"/a\nb/\n").pattern, b"a\nb");
        assert_eq!(session_after(b"/41 42 'c d'/hex\n").pattern, b"ABc d");
        assert_eq!(session_after(b"/a\\[bc]{2}d/expand\n").pattern, b"abcbcd");
        assert_eq!(session_after(b"/a\\[bc]{2}d/\n").pattern, b"a\\[bc]{2}d");
    }

    #[test]
    fn hex_patterns_are_decoded() {
        assert_eq!(hex_pattern(b"").unwrap(), b"");
        assert_eq!(hex_pattern(b"61 62\t63\n").unwrap(), b"abc");
        assert_eq!(hex_pattern(b"00fFAa").unwrap(), [0x00, 0xff, 0xaa]);
        assert_eq!(hex_pattern(b"'a b'\"c'd\"41").unwrap(), b"a bc'dA");
        assert_eq!(hex_pattern(b"''").unwrap(), b"");
    }

    #[test]
    fn invalid_hex_patterns_are_reported_with_offsets() {
        let message = |text: &[u8]| String::from_utf8(hex_pattern(text).unwrap_err()).unwrap();
        assert_eq!(
            message(b"41 'abc"),
            "** Missing closing quote in hex pattern: opening quote is at offset 3.\n"
        );
        assert_eq!(
            message(b"41 x1"),
            "** Unexpected non-hex-digit 'x' at offset 3 in hex pattern: quote missing?\n"
        );
        assert_eq!(
            message(b"414g"),
            "** Unexpected non-hex-digit 'g' at offset 3 in hex pattern: quote missing?\n"
        );
        // White space is skipped between pairs only.
        assert_eq!(
            message(b"4 1"),
            "** Unexpected non-hex-digit ' ' at offset 1 in hex pattern: quote missing?\n"
        );
        assert_eq!(message(b"41 4"), "** Odd number of digits in hex pattern\n");
        assert_eq!(
            hex_pattern(b"\xe9").unwrap_err(),
            b"** Unexpected non-hex-digit '\xe9' at offset 0 in hex pattern: quote missing?\n"
        );
    }

    #[test]
    fn repeats_are_expanded() {
        assert_eq!(expand_pattern(b"").unwrap(), b"");
        assert_eq!(expand_pattern(b"abc").unwrap(), b"abc");
        assert_eq!(expand_pattern(b"x\\[ab]{3}y").unwrap(), b"xabababy");
        assert_eq!(expand_pattern(b"\\[a]{1}\\[b]{2}").unwrap(), b"abb");
        assert_eq!(expand_pattern(b"\\[]{5}x").unwrap(), b"x");
        assert_eq!(expand_pattern(b"\\[a]{ +2}").unwrap(), b"aa");
        // The first "]{" with a number and a closing brace ends the repeat.
        assert_eq!(expand_pattern(b"\\[a]{x}b]{2}").unwrap(), b"a]{x}ba]{x}b");
        // The character after a count without a closing brace is skipped by
        // the scan, so a "]{" that starts with it is not seen.
        assert_eq!(expand_pattern(b"\\[a]{ ]{3}").unwrap(), b"a]{ a]{ a]{ ");
        for text in [&b"\\[a]{2]{3}"[..], b"\\[]{]{2}"] {
            assert_eq!(expand_pattern(text).unwrap(), text);
        }
    }

    #[test]
    fn what_is_no_repeat_is_copied() {
        for text in [
            &b"\\[ab]"[..],
            b"\\[ab]{",
            b"\\[ab]{3",
            b"\\[ab]{x}",
            b"\\[ab}{3}",
            b"\\",
            b"a\\",
        ] {
            assert_eq!(expand_pattern(text).unwrap(), text);
        }
    }

    #[test]
    fn invalid_repeat_counts_are_reported() {
        assert_eq!(
            expand_pattern(b"\\[a]{0}"),
            Err(ExpandError::Message("** Zero repeat not allowed\n"))
        );
        assert_eq!(
            expand_pattern(b"\\[a]{4294967296}"),
            Err(ExpandError::Message("** Pattern repeat count too large\n"))
        );
        assert_eq!(
            expand_pattern(b"\\[a]{-1}"),
            Err(ExpandError::Message("** Pattern repeat count too large\n"))
        );
        // The count is checked before the closing brace is looked for.
        assert_eq!(
            expand_pattern(b"\\[a]{99999999999"),
            Err(ExpandError::Message("** Pattern repeat count too large\n"))
        );
    }

    // Other systems may grant the reservation and fail while it is filled.
    #[cfg(windows)]
    #[test]
    fn expansion_that_does_not_fit_is_refused() {
        let mut text = b"\\[".to_vec();
        text.extend([b'a'; 4096]);
        text.extend_from_slice(b"]{4294967295}");
        assert_eq!(expand_pattern(&text), Err(ExpandError::Memory));
    }
}
