//! What the `info` modifier shows about a compiled pattern, after
//! `show_pattern_info()` of pcre2test_inc.h, and the printing of characters
//! and options that it uses, after pcre2test.c.

use crate::colour::{self, Clr};
use pcre2_oxide::raw::internal::*;
use pcre2_oxide::raw::*;

use crate::display::{put_utf8, utf_to_ord};

fn put(out: &mut Vec<u8>, text: &str) {
    out.extend_from_slice(text.as_bytes());
}

fn printable(c: u32) -> bool {
    (32..127).contains(&c)
}

/// Prints a character as itself or as a hexadecimal escape, `pchar()`.
/// Returns the number of characters written.
pub(crate) fn pchar(out: &mut Vec<u8>, c: u32, utf: bool) -> usize {
    let start = out.len();
    if printable(c) {
        out.push(c as u8);
    } else if c < 0x100 && !utf {
        out.extend_from_slice(format!("\\x{c:02x}").as_bytes());
    } else {
        out.extend_from_slice(format!("\\x{{{c:02x}}}").as_bytes());
    }
    out.len() - start
}

/// Prints a string to the output file, `pchars()` with `clr_none`, which
/// resets the colour at its end.
pub(crate) fn pchars<U: CodeUnit>(out: &mut Vec<u8>, text: &[U], utf: bool) -> usize {
    pchars_in(out, Clr::None, text, utf)
}

/// Prints a string to the output file in a colour, `pchars()`.
pub(crate) fn pchars_in<U: CodeUnit>(out: &mut Vec<u8>, clr: Clr, text: &[U], utf: bool) -> usize {
    colour::coloured_with(out, colour::output_colour(), clr, |out| {
        pchars_plain(out, text, utf)
    })
}

/// Prints a string without colour, or counts its printed characters. In
/// UTF mode a character can have several code units. A code unit that
/// starts no valid character is printed by itself. Returns the number of
/// characters written.
pub(crate) fn pchars_plain<U: CodeUnit>(out: &mut Vec<u8>, text: &[U], utf: bool) -> usize {
    let mut written = 0;
    let mut p = 0;
    while p < text.len() {
        if utf {
            let (length, c) = utf_to_ord(&text[p..]);
            if length > 0 {
                p += length as usize;
                written += pchar(out, c, utf);
                continue;
            }
        }
        written += pchar(out, text[p].to_u32(), utf);
        p += 1;
    }
    written
}

/// The names of the bits that are set, each after a space, in the order of
/// a table.
fn names_of(bits: u32, table: &[(u32, &str)]) -> String {
    let mut text = String::new();
    for &(bit, name) in table {
        if bits & bit != 0 {
            text.push(' ');
            text.push_str(name);
        }
    }
    text
}

/// The compile options in the order in which the original shows them.
const COMPILE_OPTIONS: &[(u32, &str)] = &[
    (PCRE2_ALT_BSUX, "alt_bsux"),
    (PCRE2_ALT_CIRCUMFLEX, "alt_circumflex"),
    (PCRE2_ALT_EXTENDED_CLASS, "alt_extended_class"),
    (PCRE2_ALT_VERBNAMES, "alt_verbnames"),
    (PCRE2_ALLOW_EMPTY_CLASS, "allow_empty_class"),
    (PCRE2_ANCHORED, "anchored"),
    (PCRE2_AUTO_CALLOUT, "auto_callout"),
    (PCRE2_CASELESS, "caseless"),
    (PCRE2_DOLLAR_ENDONLY, "dollar_endonly"),
    (PCRE2_DOTALL, "dotall"),
    (PCRE2_DUPNAMES, "dupnames"),
    (PCRE2_ENDANCHORED, "endanchored"),
    (PCRE2_EXTENDED, "extended"),
    (PCRE2_EXTENDED_MORE, "extended_more"),
    (PCRE2_FIRSTLINE, "firstline"),
    (PCRE2_LITERAL, "literal"),
    (PCRE2_MATCH_INVALID_UTF, "match_invalid_utf"),
    (PCRE2_MATCH_UNSET_BACKREF, "match_unset_backref"),
    (PCRE2_MULTILINE, "multiline"),
    (PCRE2_NEVER_BACKSLASH_C, "never_backslash_c"),
    (PCRE2_NEVER_UCP, "never_ucp"),
    (PCRE2_NEVER_UTF, "never_utf"),
    (PCRE2_NO_AUTO_CAPTURE, "no_auto_capture"),
    (PCRE2_NO_AUTO_POSSESS, "no_auto_possess"),
    (PCRE2_NO_DOTSTAR_ANCHOR, "no_dotstar_anchor"),
    (PCRE2_NO_UTF_CHECK, "no_utf_check"),
    (PCRE2_NO_START_OPTIMIZE, "no_start_optimize"),
    (PCRE2_UCP, "ucp"),
    (PCRE2_UNGREEDY, "ungreedy"),
    (PCRE2_USE_OFFSET_LIMIT, "use_offset_limit"),
    (PCRE2_UTF, "utf"),
];

/// The extra compile options in the order in which the original shows
/// them.
const COMPILE_EXTRA_OPTIONS: &[(u32, &str)] = &[
    (PCRE2_EXTRA_ALLOW_LOOKAROUND_BSK, "allow_lookaround_bsk"),
    (
        PCRE2_EXTRA_ALLOW_SURROGATE_ESCAPES,
        "allow_surrogate_escapes",
    ),
    (PCRE2_EXTRA_ALT_BSUX, "alt_bsux"),
    (PCRE2_EXTRA_ASCII_BSD, "ascii_bsd"),
    (PCRE2_EXTRA_ASCII_BSS, "ascii_bss"),
    (PCRE2_EXTRA_ASCII_BSW, "ascii_bsw"),
    (PCRE2_EXTRA_ASCII_DIGIT, "ascii_digit"),
    (PCRE2_EXTRA_ASCII_POSIX, "ascii_posix"),
    (PCRE2_EXTRA_BAD_ESCAPE_IS_LITERAL, "bad_escape_is_literal"),
    (PCRE2_EXTRA_CASELESS_RESTRICT, "caseless_restrict"),
    (PCRE2_EXTRA_ESCAPED_CR_IS_LF, "escaped_cr_is_lf"),
    (PCRE2_EXTRA_MATCH_WORD, "match_word"),
    (PCRE2_EXTRA_MATCH_LINE, "match_line"),
    (PCRE2_EXTRA_NEVER_CALLOUT, "never_callout"),
    (PCRE2_EXTRA_NO_BS0, "no_bs0"),
    (PCRE2_EXTRA_PYTHON_OCTAL, "python_octal"),
    (PCRE2_EXTRA_TURKISH_CASING, "turkish_casing"),
];

/// The match options in the order in which the original shows them.
const MATCH_OPTIONS: &[(u32, &str)] = &[
    (PCRE2_ANCHORED, "anchored"),
    (PCRE2_COPY_MATCHED_SUBJECT, "copy_matched_subject"),
    (PCRE2_DFA_RESTART, "dfa_restart"),
    (PCRE2_DFA_SHORTEST, "dfa_shortest"),
    (PCRE2_DISABLE_RECURSELOOP_CHECK, "disable_recurseloop_check"),
    (PCRE2_ENDANCHORED, "endanchored"),
    (PCRE2_NO_JIT, "no_jit"),
    (PCRE2_NO_UTF_CHECK, "no_utf_check"),
    (PCRE2_NOTBOL, "notbol"),
    (PCRE2_NOTEMPTY, "notempty"),
    (PCRE2_NOTEMPTY_ATSTART, "notempty_atstart"),
    (PCRE2_NOTEOL, "noteol"),
    (PCRE2_PARTIAL_HARD, "partial_hard"),
    (PCRE2_PARTIAL_SOFT, "partial_soft"),
];

/// `show_match_options()`.
pub(crate) fn show_match_options(options: u32) -> String {
    names_of(options, MATCH_OPTIONS)
}

/// `show_compile_options()`.
pub(crate) fn show_compile_options(options: u32, before: &str, after: &str) -> String {
    if options == 0 {
        format!("{before} <none>{after}")
    } else {
        format!("{before}{}{after}", names_of(options, COMPILE_OPTIONS))
    }
}

/// `show_compile_extra_options()`.
pub(crate) fn show_compile_extra_options(options: u32, before: &str, after: &str) -> String {
    if options == 0 {
        format!("{before} <none>{after}")
    } else {
        format!(
            "{before}{}{after}",
            names_of(options, COMPILE_EXTRA_OPTIONS)
        )
    }
}

/// `show_optimize_flags()`. A comma follows a name when a flag with a
/// higher bit is set.
pub(crate) fn show_optimize_flags(flags: u32, before: &str, after: &str) -> String {
    if flags == 0 {
        return format!("{before}<none>{after}");
    }
    let mut text = String::from(before);
    if flags & PCRE2_OPTIM_AUTO_POSSESS != 0 {
        text.push_str("auto_possess");
        if flags >> 1 != 0 {
            text.push(',');
        }
    }
    if flags & PCRE2_OPTIM_DOTSTAR_ANCHOR != 0 {
        text.push_str("dotstar_anchor");
        if flags >> 2 != 0 {
            text.push(',');
        }
    }
    if flags & PCRE2_OPTIM_START_OPTIMIZE != 0 {
        text.push_str("start_optimize");
    }
    text.push_str(after);
    text
}

/// What the test program knows about a pattern besides its compiled form.
#[derive(Debug, Clone, Copy, Default)]
pub struct PatternModifiers {
    /// The compile options that the modifiers of the pattern ask for.
    pub options: u32,
    /// A modifier of the pattern sets what `\R` matches.
    pub bsr_set: bool,
}

/// Writes what the `info` modifier shows about a compiled pattern.
pub fn show_info<U: CodeUnit>(out: &mut Vec<u8>, re: RealCode<'_, U>, modifiers: PatternModifiers) {
    let utf = re.overall_options & PCRE2_UTF != 0;

    put(out, &format!("Capture group count = {}\n", re.top_bracket));
    if re.top_backref > 0 {
        put(out, &format!("Max back reference = {}\n", re.top_backref));
    }
    if re.max_lookbehind > 0 {
        put(out, &format!("Max lookbehind = {}\n", re.max_lookbehind));
    }
    // A limit of the greatest value was not set in the pattern.
    if re.limit_heap != u32::MAX {
        put(out, &format!("Heap limit = {}\n", re.limit_heap));
    }
    if re.limit_match != u32::MAX {
        put(out, &format!("Match limit = {}\n", re.limit_match));
    }
    if re.limit_depth != u32::MAX {
        put(out, &format!("Depth limit = {}\n", re.limit_depth));
    }

    if re.name_count > 0 {
        out.extend_from_slice(b"Named capture groups:\n");
        let entry_size = usize::from(re.name_entry_size);
        for entry in re
            .name_table
            .chunks(entry_size.max(1))
            .take(usize::from(re.name_count))
        {
            let name = entry.get(U::IMM2_SIZE..).unwrap_or(&[]);
            let length = name
                .iter()
                .position(|&c| c.to_u32() == 0)
                .unwrap_or(name.len());
            let name = &name[..length];
            out.extend_from_slice(b"  ");
            // In UTF mode a name can have letters and digits outside ASCII
            // and is written in UTF-8. Otherwise every character outside
            // ASCII is written as an escape.
            if utf && U::WIDTH == 8 {
                out.extend(name.iter().map(|&c| c.to_u32() as u8));
            } else if utf {
                let mut p = 0;
                while p < name.len() {
                    let (length, mut c) = utf_to_ord(&name[p..]);
                    if length <= 0 {
                        c = name[p].to_u32();
                    }
                    p += length.max(1) as usize;
                    put_utf8(out, c);
                }
            } else {
                pchars(out, name, false);
            }
            let padding = entry_size.saturating_sub(U::IMM2_SIZE + length);
            out.extend(std::iter::repeat_n(b' ', padding));
            let number = pcre2_oxide::raw::reader::imm2(entry, 0);
            out.extend_from_slice(format!("{number:3}\n").as_bytes());
        }
    }

    if re.flags & PCRE2_HASCRORLF != 0 {
        put(out, "Contains explicit CR or LF match\n");
    }
    if re.flags & PCRE2_HASBKC != 0 {
        put(out, "Contains \\C\n");
    }
    if re.flags & PCRE2_MATCH_EMPTY != 0 {
        put(out, "May match empty string\n");
    }

    // The options that lock UTF and UCP out are shown only when the pattern
    // asked for them. A test file can set them for all its patterns.
    let mut compile_options = re.compile_options;
    let mut overall_options = re.overall_options;
    for lock in [PCRE2_NEVER_UTF, PCRE2_NEVER_UCP] {
        if modifiers.options & lock == 0 {
            compile_options &= !lock;
            overall_options &= !lock;
        }
    }
    if compile_options | overall_options != 0 {
        if compile_options == overall_options {
            colour::cout(
                out,
                Clr::None,
                show_compile_options(compile_options, "Options:", "\n").as_bytes(),
            );
        } else {
            colour::cout(
                out,
                Clr::None,
                show_compile_options(compile_options, "Compile options:", "\n").as_bytes(),
            );
            colour::cout(
                out,
                Clr::None,
                show_compile_options(overall_options, "Overall options:", "\n").as_bytes(),
            );
        }
    }
    if re.extra_options != 0 {
        colour::cout(
            out,
            Clr::None,
            show_compile_extra_options(re.extra_options, "Extra options:", "\n").as_bytes(),
        );
    }
    if re.optimization_flags != PCRE2_OPTIMIZATION_ALL {
        colour::cout(
            out,
            Clr::None,
            show_optimize_flags(re.optimization_flags, "Optimizations: ", "\n").as_bytes(),
        );
    }

    if re.flags & PCRE2_JCHANGED != 0 {
        put(out, "Duplicate name status changes\n");
    }
    if modifiers.bsr_set || re.flags & PCRE2_BSR_SET != 0 {
        let what = if u32::from(re.bsr_convention) == PCRE2_BSR_UNICODE {
            "any Unicode newline"
        } else {
            "CR, LF, or CRLF"
        };
        put(out, &format!("\\R matches {what}\n"));
    }
    if re.flags & PCRE2_NL_SET != 0 {
        let newline = match u32::from(re.newline_convention) {
            PCRE2_NEWLINE_CR => "CR",
            PCRE2_NEWLINE_LF => "LF",
            PCRE2_NEWLINE_CRLF => "CRLF",
            PCRE2_NEWLINE_ANYCRLF => "CR, LF, or CRLF",
            PCRE2_NEWLINE_ANY => "any Unicode newline",
            PCRE2_NEWLINE_NUL => "NUL",
            _ => "",
        };
        if !newline.is_empty() {
            put(out, &format!("Forced newline is {newline}\n"));
        }
    }

    // The start of a match. A first code unit is known, or the match
    // starts at the start of a line, or a set of starting code units is
    // known.
    if re.flags & PCRE2_FIRSTSET != 0 {
        let caseless = if re.flags & PCRE2_FIRSTCASELESS != 0 {
            " (caseless)"
        } else {
            ""
        };
        let first = re.first_codeunit;
        if first != 0xff && printable(first) {
            put(
                out,
                &format!("First code unit = '{}'{caseless}\n", first as u8 as char),
            );
        } else {
            out.extend_from_slice(b"First code unit = ");
            if first == 0xff {
                out.extend_from_slice(b"\\xff");
            } else {
                pchar(out, first, false);
            }
            out.extend_from_slice(format!("{caseless}\n").as_bytes());
        }
    } else if re.flags & PCRE2_STARTLINE != 0 {
        put(out, "First code unit at start or follows newline\n");
    } else if re.flags & PCRE2_FIRSTMAPSET != 0 {
        let mut text = String::from("Starting code units:");
        let mut column = 24;
        for c in 0..256usize {
            if re.start_bitmap[c / 8] & (1 << (c & 7)) == 0 {
                continue;
            }
            if column > 75 {
                text.push_str("\n ");
                column = 2;
            }
            if printable(c as u32) && c != usize::from(b' ') {
                text.push(' ');
                text.push(c as u8 as char);
                column += 2;
            } else {
                text.push_str(&format!(" \\x{c:02x}"));
                column += 5;
            }
        }
        text.push('\n');
        put(out, &text);
    }

    if re.flags & PCRE2_LASTSET != 0 {
        let caseless = if re.flags & PCRE2_LASTCASELESS != 0 {
            " (caseless)"
        } else {
            ""
        };
        let last = re.last_codeunit;
        if printable(last) {
            put(
                out,
                &format!("Last code unit = '{}'{caseless}\n", last as u8 as char),
            );
        } else {
            out.extend_from_slice(b"Last code unit = ");
            pchar(out, last, false);
            out.extend_from_slice(format!("{caseless}\n").as_bytes());
        }
    }

    if re.optimization_flags & PCRE2_OPTIM_START_OPTIMIZE != 0 {
        put(
            out,
            &format!("Subject length lower bound = {}\n", re.minlength),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// The options that a function of pcre2test.c shows, as the value of
    /// each option from pcre2.h with its name, in their order.
    fn shown_options(source: &str, header: &str, function: &str) -> Vec<(u32, String)> {
        let start = source
            .find(&format!("\n{function}("))
            .expect("the function in pcre2test.c");
        let body = &source[start..start + source[start..].find("\n}\n").expect("its end")];
        let value = |name: &str| {
            header
                .lines()
                .find_map(|line| {
                    let rest = line.strip_prefix("#define ")?.strip_prefix(name)?;
                    if !rest.starts_with(' ') {
                        return None;
                    }
                    let number = rest.split_whitespace().next()?.trim_end_matches('u');
                    u32::from_str_radix(number.strip_prefix("0x")?, 16).ok()
                })
                .unwrap_or_else(|| panic!("{name} is missing from pcre2.h"))
        };
        body.lines()
            .filter_map(|line| {
                let rest = line.split_once("(options & ")?.1;
                let (constant, rest) = rest.split_once(')')?;
                let name = rest.split_once("\" ")?.1.split_once('"')?.0;
                Some((value(constant), name.to_string()))
            })
            .collect()
    }

    #[test]
    fn option_names_are_the_ones_of_the_original() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let source = std::fs::read_to_string(root.join("upstream/src/pcre2test.c"))
            .expect("upstream/src/pcre2test.c is missing");
        let header = std::fs::read_to_string(root.join("upstream/src/pcre2.h.generic"))
            .expect("upstream/src/pcre2.h.generic is missing");
        for (function, table) in [
            ("show_compile_options", COMPILE_OPTIONS),
            ("show_compile_extra_options", COMPILE_EXTRA_OPTIONS),
        ] {
            let ours: Vec<(u32, String)> = table
                .iter()
                .map(|&(bit, name)| (bit, name.to_string()))
                .collect();
            assert_eq!(
                ours,
                shown_options(&source, &header, function),
                "{function}"
            );
        }
    }
}
