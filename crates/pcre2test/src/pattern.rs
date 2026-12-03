//! Pattern lines. After `process_pattern()` in pcre2test_inc.h.

use pcre2_oxide::raw::internal::{PCRE2_HASBKPORX, PCRE2_NL_SET};
use pcre2_oxide::raw::memory::Memory;
use pcre2_oxide::raw::{
    callout_enumerate, compile_in, pattern_convert, pattern_convert_into, serialize_encode,
    CodeUnit, CompileError, ConvertContext, ConvertError, StackGuard, Tables,
    PCRE2_CONVERT_NO_UTF_CHECK, PCRE2_CONVERT_UTF, PCRE2_ERROR_HEAP_FAILED,
    PCRE2_ERROR_JIT_BADOPTION, PCRE2_ERROR_NOMEMORY, PCRE2_ERROR_NULL, PCRE2_ERROR_NULL_PATTERN,
    PCRE2_LITERAL, PCRE2_MATCH_INVALID_UTF, PCRE2_NEVER_UCP, PCRE2_NEVER_UTF, PCRE2_NO_UTF_CHECK,
    PCRE2_UTF,
};
use std::rc::Rc;
use std::sync::Arc;

use crate::callout::end_delimiter;
use crate::colour::Clr;
use crate::display::{error_direction, ptrunc_in, utf8_to_ord, utf_to_ord};
use crate::errors::print_error_message;
use crate::info::{pchars, show_info, PatternModifiers};
use crate::input::is_space;
use crate::memory::TestMemory;
use crate::modifiers::{
    show_controls, strtoul, u32_overflow, Ctx, CONVERT_UNSET, CTL2_BSR_SET, CTL2_FRAMESIZE,
    CTL2_HEAPFRAMES_SIZE, CTL2_NL_SET, CTL2_NULL_PATTERN, CTL_BINCODE, CTL_CALLOUT_INFO,
    CTL_EXPAND, CTL_FULLBINCODE, CTL_HEXPAT, CTL_INFO, CTL_JITFAST, CTL_JITVERIFY, CTL_MEMORY,
    CTL_NULLCONTEXT, CTL_POSIX, CTL_PUSH, CTL_PUSHCOPY, CTL_PUSHTABLESCOPY, CTL_USE_LENGTH,
    CTL_UTF8_INPUT, JIT_DEFAULT,
};
use crate::printint::{print_code, Listing, FRAME};
use crate::tables::{TABLES1, TABLES2};
use crate::TestCode;
use crate::{Outcome, Session, PATSTACKSIZE};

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

/// Why the bytes of a pattern cannot become code units of a wide mode, with
/// the result codes of `to16()` and `to32()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WideError {
    /// The bytes are no valid UTF-8, -1.
    Malformed,
    /// A character above 0x10ffff in UTF mode, -2.
    AboveUtf,
    /// A character above 0xffff in 16 bits without UTF mode, -3.
    AboveUnit,
}

/// Converts the bytes of a pattern into code units of the width, `to16()`
/// and `to32()` of pcre2test_inc.h. In 8 bits the bytes are the code
/// units. In the wide modes they are too, unless UTF mode or the
/// utf8_input modifier asks to read them as UTF-8, in the old form with up
/// to six bytes. Surrogates pass, so that invalid UTF strings can be made.
/// In 32 bits without UTF mode the byte 0xff sets the top bit of the
/// character after it.
fn to_units<U: CodeUnit>(bytes: &[u8], utf: bool, utf8_input: bool) -> Result<Vec<U>, WideError> {
    if U::WIDTH == 8 || !(utf || utf8_input) {
        return Ok(bytes.iter().map(|&c| U::from_u32(u32::from(c))).collect());
    }
    let mut units = Vec::with_capacity(bytes.len());
    let mut p = 0;
    while p < bytes.len() {
        let mut topbit = 0;
        if U::WIDTH == 32 && !utf && bytes[p] == 0xff && bytes.len() - p > 1 {
            topbit = 0x8000_0000;
            p += 1;
        }
        let (length, c) = utf8_to_ord(&bytes[p..]);
        if length <= 0 {
            return Err(WideError::Malformed);
        }
        if U::WIDTH == 16 && !utf && c > 0xffff {
            return Err(WideError::AboveUnit);
        }
        if (U::WIDTH == 16 || utf) && c > 0x10_ffff {
            return Err(WideError::AboveUtf);
        }
        p += length as usize;
        let mut buffer = [U::default(); 2];
        let count = U::ord2utf(c | topbit, &mut buffer);
        units.extend_from_slice(&buffer[..count]);
    }
    Ok(units)
}

impl<U: CodeUnit> Session<'_, U> {
    /// Converts bytes of the input into code units for the current pattern
    /// and keeps the buffer of the wide modes large enough for them, as
    /// `to16()` and `to32()` do.
    pub(crate) fn units_of(&mut self, bytes: &[u8], utf: bool) -> Result<Vec<U>, WideError> {
        let unit_bytes = U::WIDTH as usize / 8;
        if unit_bytes > 1 {
            let needed = unit_bytes * (bytes.len() + 1);
            if self.wide_buffer_size < needed {
                self.wide_buffer_size = needed.max(2048 * unit_bytes);
            }
        }
        let utf8_input = self.pat_patctl.shared.control & CTL_UTF8_INPUT != 0;
        to_units(bytes, utf, utf8_input)
    }

    /// The size in bytes of the buffer that has the pattern in code units,
    /// `pbuffer_size` of pcre2test_inc.h.
    fn pattern_buffer_size(&self) -> usize {
        if U::WIDTH == 8 {
            self.pbuffer_size
        } else {
            self.wide_buffer_size
        }
    }

    /// Processes the pattern line in `buffer`. `Err` is the exit code after
    /// input that the original refuses to read.
    pub(crate) fn process_pattern(&mut self) -> Result<Outcome, i32> {
        let delimiter = self.buffer[0];

        // The perltest.sh script supports only / as a delimiter.
        if self.restrict_for_perl_test && delimiter != b'/' {
            self.cprint(
                Clr::TestError,
                "** The only allowed delimiter after #perltest is '/'\n",
            );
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
            let Some(line) = self.read_line(self.buffer.len(), "    > ")? else {
                self.cprint(Clr::TestError, "** Unexpected EOF\n");
                return Ok(Outcome::Abend);
            };
            self.echo(Clr::Input, &line);
            self.buffer.extend_from_slice(&line);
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
        // The match_invalid_utf option sets UTF mode in the compiler too.
        let options = self.pat_patctl.shared.options;
        let utf = options & (PCRE2_UTF | PCRE2_MATCH_INVALID_UTF) != 0;

        // The utf8_input modifier is for the 16-bit and 32-bit libraries,
        // without UTF mode.
        if control & CTL_UTF8_INPUT != 0 {
            if U::WIDTH == 8 {
                self.cprint(
                    Clr::TestError,
                    "** The utf8_input modifier is not allowed in 8-bit mode\n",
                );
                return Ok(Outcome::Skip);
            }
            if utf {
                self.cprint(
                    Clr::TestError,
                    "** The utf and utf8_input modifiers are mutually exclusive\n",
                );
                return Ok(Outcome::Skip);
            }
        }

        if self.pat_patctl.convert_type != CONVERT_UNSET && control & CTL_POSIX != 0 {
            self.cprint(
                Clr::TestError,
                "** The convert and posix modifiers are mutually exclusive\n",
            );
            return Ok(Outcome::Skip);
        }

        // A group of exclusive controls may have one bit set at most.
        for &exclusive in EXCLUSIVE_PAT_CONTROLS {
            let set = control & exclusive;
            if set.count_ones() > 1 {
                let text = show_controls(set, 0, "** Not allowed together:");
                self.cprint(Clr::TestError, &text);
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
        let text = if control & CTL_HEXPAT != 0 {
            match hex_pattern(&text) {
                Ok(pattern) => pattern,
                Err(message) => {
                    self.cprint_bytes(Clr::TestError, &message);
                    return Ok(Outcome::Skip);
                }
            }
        } else if control & CTL_EXPAND != 0 {
            let tail = decoded_modifiers(&modifiers);
            let pattern =
                match expand_pattern(&text, tail, &mut self.pbuffer_size, &mut system_block) {
                    Ok(pattern) => pattern,
                    Err(ExpandError::Message(message)) => {
                        self.cprint(Clr::TestError, message);
                        return Ok(Outcome::Skip);
                    }
                    // The original stops when it cannot get the memory.
                    Err(ExpandError::Memory(size)) => {
                        let message = format!("pcre2test: malloc({size}) failed\n");
                        let on = self.colour_errors;
                        crate::colour::coloured(
                            &mut self.err,
                            on,
                            Clr::TestError,
                            message.as_bytes(),
                        );
                        return Err(1);
                    }
                };
            // The original prints the pattern as a string, up to a zero.
            if control & CTL_INFO != 0 {
                let end = pattern
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(pattern.len());
                self.out.extend_from_slice(b"Expanded: ");
                self.out.extend_from_slice(&pattern[..end]);
                self.out.push(b'\n');
            }
            pattern
        } else {
            // A line with a zero never gets here, so the copy of the
            // original with strncpy() changes nothing.
            text
        };

        // Sort out the character tables. A locale sets the locale of the C
        // library and makes its tables, which stay until another locale
        // comes. tables=1 and tables=2 select the tables of the test
        // program of the original.
        if let Some(locale) = self.pat_patctl.locale.clone() {
            if self.pat_patctl.tables_id != 0 {
                self.cprint(
                    Clr::TestError,
                    "** 'Locale' and 'tables' must not both be set\n",
                );
                return Ok(Outcome::Skip);
            }
            let tables = match &self.locale_tables {
                Some((name, tables, _)) if *name == locale => Some(tables.clone()),
                _ => crate::sys::tables_for_locale(&locale).map(Arc::new),
            };
            let Some(tables) = tables else {
                let mut message = b"** Failed to set locale \"".to_vec();
                message.extend_from_slice(&locale);
                message.extend_from_slice(b"\"\n");
                self.cprint_bytes(Clr::TestError, &message);
                return Ok(Outcome::Skip);
            };
            self.pat_context
                .set_character_tables(Some(Tables::Shared(tables.clone())));
            if self
                .locale_tables
                .as_ref()
                .is_none_or(|(name, ..)| *name != locale)
            {
                // New tables take the memory of the general context, after
                // the old ones are given back, pcre2_maketables().
                self.locale_tables = None;
                let block = self
                    .memory
                    .block::<u8>(pcre2_oxide::raw::internal::TABLES_LENGTH);
                self.flush_callouts();
                self.locale_tables = Some((locale, tables, block));
            }
        } else {
            match self.pat_patctl.tables_id {
                0 => {}
                1 => {
                    self.pat_context
                        .set_character_tables(Some(Tables::Static(&TABLES1)));
                }
                2 => {
                    self.pat_context
                        .set_character_tables(Some(Tables::Static(&TABLES2)));
                }
                3 => {
                    let Some(tables) = self.tables3.clone() else {
                        self.cprint(
                            Clr::TestError,
                            "** 'Tables = 3' is invalid: binary tables have not been loaded\n",
                        );
                        return Ok(Outcome::Skip);
                    };
                    self.pat_context
                        .set_character_tables(Some(Tables::Shared(tables)));
                }
                _ => {
                    self.cprint(Clr::TestError, "** 'Tables' must specify 0, 1, 2, or 3.\n");
                    return Ok(Outcome::Skip);
                }
            }
        }

        // The stackguard modifier sets a guard that refuses groups deeper
        // than its value.
        let guard_depth = self.pat_patctl.stackguard_test;
        if guard_depth != 0 {
            let guard: StackGuard = Arc::new(move |depth| depth > guard_depth);
            self.pat_context.set_compile_recursion_guard(Some(guard));
        }

        if control & CTL_POSIX != 0 {
            if U::WIDTH != 8 {
                self.cprint(
                    Clr::TestError,
                    "** The POSIX interface is available only in 8-bit mode\n",
                );
                return Ok(Outcome::Skip);
            }
            self.pattern = text.iter().map(|&c| U::from_u32(u32::from(c))).collect();
            return Ok(self.compile_posix(&text));
        }

        // Controls that act later are ignored with push. Replacements are
        // locked out.
        if control & (CTL_PUSH | CTL_PUSHCOPY | CTL_PUSHTABLESCOPY) != 0 {
            if self.pat_patctl.shared.replacement.is_some() {
                self.cprint(
                    Clr::TestError,
                    "** Replacement text is not supported with 'push'.\n",
                );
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
                self.cprint(Clr::TestError, &text);
                self.print("\n");
            }
            if control & PUSH_COMPILE_ONLY_CONTROLS != 0 {
                let text = show_controls(
                    control & PUSH_COMPILE_ONLY_CONTROLS,
                    0,
                    "** Applies only to compile when pattern is stacked with 'push':",
                );
                self.cprint(Clr::TestError, &text);
                self.print("\n");
            }
        }

        // The wide modes convert the bytes of the pattern.
        self.pattern = match self.units_of(&text, utf) {
            Ok(pattern) => pattern,
            Err(error) => {
                self.cprint(
                    Clr::TestError,
                    &match error {
                        WideError::Malformed => format!(
                        "** Failed: invalid UTF-8 string cannot be converted to {}-bit string\n",
                        U::WIDTH
                    ),
                        WideError::AboveUtf => "** Failed: character value greater than 0x10ffff \
                                            cannot be converted to UTF\n"
                            .to_string(),
                        WideError::AboveUnit => "** Failed: character value greater than 0xffff \
                                             cannot be converted to 16-bit in non-UTF mode\n"
                            .to_string(),
                    },
                );
                return Ok(Outcome::Skip);
            }
        };

        if self.pat_patctl.convert_type != CONVERT_UNSET {
            if let Some(outcome) = self.convert_pattern(utf) {
                return Ok(outcome);
            }
        }

        // A newline convention that #newline_default forces applies when the
        // pattern has no newline modifier.
        if control2 & CTL2_NL_SET == 0 && self.local_newline_default != 0 {
            self.pat_context.set_newline(self.local_newline_default);
        }

        // #forbid_utf locks UTF and UCP out. The lock options are invalid
        // with PCRE2_LITERAL.
        let forbid_utf = if self.forbid_utf && options & PCRE2_LITERAL == 0 {
            PCRE2_NEVER_UTF | PCRE2_NEVER_UCP
        } else {
            0
        };

        // The null_context modifier tests a call without a context. The
        // null_pattern modifier tests a call without a pattern, which is
        // valid with a length of zero only. A length is passed for a hex
        // pattern and with use_length.
        let context = (control & CTL_NULLCONTEXT == 0).then_some(&self.pat_context);
        // A call without a context takes the default memory functions.
        let memory = if context.is_some() {
            self.memory.clone()
        } else {
            TestMemory::malloc()
        };
        let compile_once = || {
            if control2 & CTL2_NULL_PATTERN != 0
                && (control & (CTL_HEXPAT | CTL_USE_LENGTH) == 0 || !self.pattern.is_empty())
            {
                Err(CompileError {
                    code: PCRE2_ERROR_NULL_PATTERN,
                    offset: 0,
                })
            } else {
                compile_in(
                    self.passed_pattern(control),
                    options | forbid_utf,
                    context,
                    &memory,
                )
            }
        };

        // With timing the pattern is compiled many times first.
        let mut compile_time = None;
        if self.timing.timeit > 0 {
            let mut time_taken = 0;
            for _ in 0..self.timing.timeit {
                let start = crate::timing::clock();
                let _ = compile_once();
                time_taken += crate::timing::clock() - start;
            }
            compile_time = Some(time_taken);
        }
        self.memory.reset_called();
        let mut compiled = compile_once();
        // With -malloc the pattern is compiled again with a failure of each
        // request of memory in turn.
        if self.malloc_testing {
            let target = self.memory.called();
            for i in 0..=target {
                drop(compiled);
                self.memory.fail_after(Some(i));
                compiled = compile_once();
                self.memory.fail_after(None);
                let failed =
                    matches!(&compiled, Err(error) if error.code == PCRE2_ERROR_HEAP_FAILED);
                if i < target && !failed {
                    let code = compiled.as_ref().err().map_or(0, |error| error.code);
                    self.flush_callouts();
                    self.cprint(
                        Clr::TestError,
                        &format!("** malloc() compile test did not fail as expected ({code})\n"),
                    );
                    return Ok(Outcome::Abend);
                }
            }
        }
        self.flush_callouts();
        if let Some(time_taken) = compile_time {
            self.timing.total_compile_time += time_taken;
            let shown = crate::timing::microseconds(time_taken, self.timing.timeit);
            self.cprint(
                Clr::Profiling,
                &format!("Compile time {shown:8.4} microseconds\n"),
            );
        }

        match compiled {
            Err(error) => Ok(self.compile_failed(error, utf)),
            Ok(code) => {
                // This build has no JIT, so the JIT compilation fails as in
                // a build of the original without it.
                if self.pat_patctl.jit != 0 && control & CTL_JITVERIFY != 0 {
                    self.cprint(Clr::ApiError, "JIT compilation was not successful");
                    if !print_error_message::<U>(
                        &mut self.out,
                        PCRE2_ERROR_JIT_BADOPTION,
                        " (",
                        ")\n",
                        false,
                    ) {
                        return Ok(Outcome::Abend);
                    }
                }

                // After #forbid_utf the Unicode items are refused too.
                if self.forbid_utf && code.real_code().flags & PCRE2_HASBKPORX != 0 {
                    self.cprint(
                        Clr::TestError,
                        "** \\P, \\p, and \\X are not allowed after the #forbid_utf command\n",
                    );
                    // The original has made it the compiled pattern by then,
                    // so its subject lines are skipped as subject lines.
                    self.compiled_code = Some(Rc::new(code));
                    self.active_pattern = true;
                    return Ok(Outcome::Skip);
                }

                // An explicit newline modifier is noted in the pattern, which
                // shows it with the information.
                let mut code = code;
                if control2 & CTL2_NL_SET != 0 {
                    code.header_mut().flags |= PCRE2_NL_SET;
                }

                self.show_pattern_info(&code);

                // Each pattern is checked to serialize. The original encodes
                // into a block of the general context, which a data line that
                // ended before it turned \=memory off shows, pcre2test_inc.h
                // after show_pattern_info(). The block starts with the memory
                // functions, three pointers, pcre2_serialize.c.
                let encoded = serialize_encode(&[&code]).and_then(|data| {
                    let bytes = data.len() + 3 * std::mem::size_of::<usize>();
                    let block = self.memory.block::<u8>(bytes);
                    block.map(drop).ok_or(PCRE2_ERROR_NOMEMORY)
                });
                self.flush_callouts();
                if let Err(rc) = encoded {
                    self.cprint(
                        Clr::TestError,
                        &format!("** pcre2_serialize_encode() returned {rc} instead of 1\n"),
                    );
                    return Ok(Outcome::Abend);
                }

                // The pattern itself can turn UTF mode on.
                self.pattern_utf = code.real_code().overall_options & PCRE2_UTF != 0;
                let code = Rc::new(code);

                // The push controls keep the pattern, or a copy of it, on a
                // stack for #save and #pop. A pushed pattern takes no
                // subject lines.
                if control & (CTL_PUSH | CTL_PUSHCOPY | CTL_PUSHTABLESCOPY) != 0 {
                    if self.patstack.len() >= PATSTACKSIZE {
                        self.cprint(
                            Clr::TestError,
                            &format!("** Too many pushed patterns (max {PATSTACKSIZE})\n"),
                        );
                        return Ok(Outcome::Abend);
                    }
                    // A copy takes the memory of the pattern and fails only
                    // when that runs out.
                    let pushed = if control & CTL_PUSH != 0 {
                        Some(Rc::clone(&code))
                    } else if control & CTL_PUSHCOPY != 0 {
                        code.copy().map(Rc::new)
                    } else {
                        code.try_copy_with_tables().map(Rc::new)
                    };
                    self.flush_callouts();
                    let Some(pushed) = pushed else {
                        return Ok(Outcome::Abend);
                    };
                    self.patstack.push(pushed);
                    if control & CTL_PUSH != 0 {
                        self.compiled_code = None;
                        self.active_pattern = false;
                        return Ok(Outcome::Ok);
                    }
                }
                self.compiled_code = Some(code);
                self.active_pattern = true;
                Ok(Outcome::Ok)
            }
        }
    }

    /// Converts the pattern with the convert modifiers and shows the result,
    /// which then replaces the pattern. The part of `process_pattern()` in
    /// pcre2test_inc.h that calls `pcre2_pattern_convert()`. Returns the
    /// outcome of a failed conversion.
    fn convert_pattern(&mut self, utf: bool) -> Option<Outcome> {
        let patctl = &self.pat_patctl;
        let control = patctl.shared.control;
        let mut options = patctl.convert_type;
        if utf {
            options |= PCRE2_CONVERT_UTF;
        }
        if patctl.shared.options & PCRE2_NO_UTF_CHECK != 0 {
            options |= PCRE2_CONVERT_NO_UTF_CHECK;
        }

        // The escape character 0 stands for no escape.
        let mut context = ConvertContext::new();
        let escape = patctl.convert_glob_escape;
        let separator = patctl.convert_glob_separator;
        let convert_length = patctl.convert_length;
        let value = if escape == u32::from(b'0') { 0 } else { escape };
        if escape != 0 && context.set_glob_escape(value) != 0 {
            let mut message = b"** Invalid glob escape '".to_vec();
            message.push(escape as u8);
            message.extend_from_slice(b"'\n");
            self.cprint_bytes(Clr::TestError, &message);
            return Some(Outcome::Skip);
        }
        if separator != 0 && context.set_glob_separator(separator) != 0 {
            let mut message = b"** Invalid glob separator '".to_vec();
            message.push(separator as u8);
            message.extend_from_slice(b"'\n");
            self.cprint_bytes(Clr::TestError, &message);
            return Some(Outcome::Skip);
        }

        // Without a pattern the length must be zero, as for the compiler. A
        // given length stands for a buffer of that size. A buffer larger
        // than any conversion of the pattern gives the result of a
        // conversion without a buffer, so a huge length allocates no more.
        let converted = if self.pat_patctl.shared.control2 & CTL2_NULL_PATTERN != 0
            && (control & (CTL_HEXPAT | CTL_USE_LENGTH) == 0 || !self.pattern.is_empty())
        {
            Err(ConvertError {
                code: PCRE2_ERROR_NULL,
                offset: 0,
            })
        } else if convert_length != CONVERT_UNSET {
            let pattern = self.passed_pattern(control);
            let most = 32 * pattern.len() + 64;
            let mut buffer = vec![U::default(); (convert_length as usize).min(most)];
            pattern_convert_into(pattern, options, &mut buffer, Some(&context)).map(|length| {
                buffer.truncate(length);
                buffer
            })
        } else {
            pattern_convert(self.passed_pattern(control), options, Some(&context))
        };

        match converted {
            Err(error) => {
                self.cprint(
                    Clr::ApiError,
                    &format!("** Pattern conversion error at offset {}: ", error.offset),
                );
                if print_error_message::<U>(&mut self.out, error.code, "", "\n", false) {
                    Some(Outcome::Skip)
                } else {
                    Some(Outcome::Abend)
                }
            }
            Ok(converted) => {
                let bytes = (converted.len() + 1) * (U::WIDTH as usize / 8);
                // Without a buffer the library takes the memory of the
                // context for the result, after the memory functions,
                // pcre2_convert.c. It is given back after the copy.
                let block = (convert_length == CONVERT_UNSET).then(|| {
                    self.memory
                        .block::<u8>(bytes + 3 * std::mem::size_of::<usize>())
                });
                self.flush_callouts();
                pchars(&mut self.out, &converted, utf);
                self.print("\n");
                // The original copies the result into its pattern buffer.
                let too_long = bytes > self.pattern_buffer_size();
                if too_long {
                    self.cprint(
                        Clr::TestError,
                        "** Pattern conversion is too long for the buffer\n",
                    );
                }
                drop(block);
                self.flush_callouts();
                if too_long {
                    return Some(Outcome::Skip);
                }
                self.pattern = converted;
                None
            }
        }
    }

    /// The part of the pattern that the library gets. The original passes
    /// the pattern with its length only for a hex pattern and with
    /// use_length, and otherwise up to its first zero.
    fn passed_pattern(&self, control: u32) -> &[U] {
        if control & (CTL_HEXPAT | CTL_USE_LENGTH) != 0 {
            return &self.pattern;
        }
        let end = self
            .pattern
            .iter()
            .position(|&unit| unit.to_u32() == 0)
            .unwrap_or(self.pattern.len());
        &self.pattern[..end]
    }

    /// Shows the code and the information that the controls ask for, and
    /// the callouts. `show_pattern_info()` of pcre2test_inc.h.
    pub(crate) fn show_pattern_info(&mut self, code: &TestCode<U>) {
        let control = self.pat_patctl.shared.control;
        let control2 = self.pat_patctl.shared.control2;
        let re = code.real_code();
        // `show_memory_info()`. The original subtracts the fixed block and
        // the name table from the whole size, which leaves the code.
        if control & CTL_MEMORY != 0 {
            // The lists of characters count as code, as in the original.
            let unit_bytes = U::WIDTH as usize / 8;
            let code_size = (re.code.len() + re.char_lists.len()) * unit_bytes;
            self.cprint(
                Clr::Profiling,
                &format!("Memory allocation - code size : {code_size}\n"),
            );
            if !re.name_table.is_empty() {
                let data_size = re.name_table.len() * unit_bytes;
                self.cprint(
                    Clr::Profiling,
                    &format!("Memory allocation - data size : {data_size}\n"),
                );
            }
        }
        // `show_framesize()`.
        if control2 & CTL2_FRAMESIZE != 0 {
            if let Ok(pcre2_oxide::raw::PatternInfo::Size(size)) =
                pcre2_oxide::raw::pattern_info(code, pcre2_oxide::raw::PCRE2_INFO_FRAMESIZE)
            {
                self.cprint(
                    Clr::Profiling,
                    &format!("Frame size for pcre2_match(): {size}\n"),
                );
            }
        }
        if control & (CTL_BINCODE | CTL_FULLBINCODE) != 0 {
            let listing = Listing {
                code: re.code,
                name_table: re.name_table,
                name_entry_size: usize::from(re.name_entry_size),
                char_lists: re.char_lists,
                utf: re.overall_options & PCRE2_UTF != 0,
            };
            self.print(FRAME);
            print_code(&mut self.out, &listing, control & CTL_FULLBINCODE != 0);
        }
        if control & CTL_INFO != 0 {
            let modifiers = PatternModifiers {
                options: self.pat_patctl.shared.options,
                bsr_set: control2 & CTL2_BSR_SET != 0,
            };
            show_info(&mut self.out, re, modifiers);
            if self.pat_patctl.jit != 0 && control & CTL_JITVERIFY != 0 {
                self.cprint(
                    Clr::ApiError,
                    "JIT support is not available in this version of PCRE2\n",
                );
            }
        }
        if control & CTL_CALLOUT_INFO != 0 {
            self.show_callouts(code);
        }
    }

    /// Lists the callouts of a pattern, each with the item after it.
    /// `callout_enumerate_function()` of pcre2test_inc.h.
    fn show_callouts(&mut self, code: &TestCode<U>) {
        let utf = code.real_code().overall_options & PCRE2_UTF != 0;
        let pattern = &self.pattern;
        let out = &mut self.out;
        let rc = callout_enumerate(code, |cb| {
            out.extend_from_slice(b"Callout ");
            if let Some(string) = cb.callout_string {
                let delimiter = cb.callout_string_delimiter;
                out.push(delimiter);
                pchars(out, string, utf);
                out.push(end_delimiter(delimiter));
                out.extend_from_slice(b"  ");
            } else {
                out.extend_from_slice(format!("{}  ", cb.callout_number).as_bytes());
            }
            // An item of no length at the end is shown as nothing, else
            // as one code unit.
            let start = cb.pattern_position.min(pattern.len());
            let mut length = cb.next_item_length;
            if length == 0 && start < pattern.len() && pattern[start].to_u32() != 0 {
                length = 1;
            }
            let end = (start + length).min(pattern.len());
            pchars(out, &pattern[start..end], utf);
            out.push(b'\n');
            0
        });
        if rc != 0 {
            self.cprint(
                Clr::ApiError,
                &format!("Callout enumerate failed: error {rc}: "),
            );
            print_error_message::<U>(&mut self.out, rc, "", "\n", false);
        }
    }

    /// Reports a compile error with the part of the pattern around the
    /// error offset.
    fn compile_failed(&mut self, error: CompileError, utf: bool) -> Outcome {
        let CompileError { code, offset } = error;
        let direction = error_direction(code, offset);

        self.cprint(
            Clr::ApiError,
            &format!("Failed: error {code} at offset {offset}: "),
        );
        if !print_error_message::<U>(&mut self.out, code, "", "\n", false) {
            return Outcome::Abend;
        }

        // The error offset must not cut a character of UTF-8 or UTF-16 in
        // two. The text to the left of it is valid even when the pattern
        // is not.
        if utf {
            let mut rest = &self.pattern[..offset.min(self.pattern.len())];
            while !rest.is_empty() {
                let (length, _) = utf_to_ord(rest);
                if length <= 0 {
                    self.cprint(
                        Clr::TestError,
                        &format!("** Erroroffset {offset} splits a UTF character\n"),
                    );
                    return Outcome::Abend;
                }
                rest = &rest[length as usize..];
            }
        }

        // Show the surroundings of the error offset.
        if direction < 0 {
            self.cprint(
                Clr::TestError,
                &format!("** Error code {code} not implemented in error_direction().\n"),
            );
            self.cprint(
                Clr::TestError,
                "   error_direction() should usually return '1' for newly-added errors,\n",
            );
            self.cprint(
                Clr::TestError,
                "   and the offset should be just to the right of the bad character.\n",
            );
            return Outcome::Abend;
        } else if direction != 0 {
            self.cprint(Clr::ApiError, "        here: ");
            if offset > 0 {
                ptrunc_in(&mut self.out, Clr::Input, &self.pattern, offset, true, utf);
                self.print(" ");
            }
            self.cprint(
                Clr::ApiError,
                match direction {
                    1 => "|<--|",
                    2 => "|-->|",
                    _ => "|<-->|",
                },
            );
            if offset < self.pattern.len() {
                self.print(" ");
                ptrunc_in(&mut self.out, Clr::Input, &self.pattern, offset, false, utf);
            }
            self.print("\n");
        } else if offset != 0 {
            self.cprint(
                Clr::TestError,
                &format!("** Unexpected non-zero erroroffset {offset} for error code {code}\n"),
            );
            return Outcome::Abend;
        }

        Outcome::Skip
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
    /// The buffer could not grow to this size.
    Memory(usize),
}

/// The text after a pattern as the original has it when it expands the
/// pattern. Its modifier decoder has ended the last modifier with a zero,
/// right after the modifier and before the white space that follows it.
fn decoded_modifiers(modifiers: &[u8]) -> &[u8] {
    let last = modifiers
        .iter()
        .rposition(|&c| c == b',')
        .map_or(0, |comma| comma + 1);
    let item = &modifiers[last..];
    match item.iter().rposition(|&c| !crate::input::is_space(c)) {
        Some(end) => &modifiers[..last + end + 1],
        None => modifiers,
    }
}

/// A block of memory for `expand_pattern()`, or none when the system has
/// no such memory, as `malloc()` returns NULL.
fn system_block(size: usize) -> Option<Vec<u8>> {
    let mut block = Vec::new();
    block.try_reserve_exact(size).ok()?;
    Some(block)
}

/// Expands the repeated parts of a pattern. `\[abc]{3}` stands for
/// `abcabcabc`. A sequence that is no such repeat is copied as it is.
///
/// The original keeps the pattern in its line buffer, ended by a zero in
/// place of the closing delimiter and followed by the modifiers. A count
/// that ends at the end of the pattern lets its scan step over that zero
/// and go on in the modifiers, so the expansion takes `tail` into account
/// in the same way. Its buffer doubles from `buffer_size` as it fills, and
/// `block` gives the memory of each doubled size.
fn expand_pattern(
    text: &[u8],
    tail: &[u8],
    buffer_size: &mut usize,
    block: &mut dyn FnMut(usize) -> Option<Vec<u8>>,
) -> Result<Vec<u8>, ExpandError> {
    let line = [text, &[0], tail, &[0]].concat();
    let at = |index: usize| line.get(index).copied().unwrap_or(0);
    let mut pattern = Vec::new();
    // The line buffer of the original, which grows with the pattern.
    let mut _line_block = Vec::new();
    let mut pp = 0;
    while at(pp) != 0 {
        // Without a repeat one character is copied.
        let mut start = pp;
        let mut count = 1;
        let mut length = 1;

        if at(pp) == b'\\' && at(pp + 1) == b'[' {
            let mut pe = pp + 2;
            while at(pe) != 0 {
                if at(pe) == b']' && at(pe + 1) == b'{' {
                    let repeated = pe - pp - 2;
                    pe += 2;
                    let (number, used, range) = strtoul(line.get(pe..).unwrap_or(&[]));
                    if u32_overflow(number, range) {
                        return Err(ExpandError::Message("** Pattern repeat count too large\n"));
                    }
                    let number = number as u32;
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
                pe += 1;
            }
        }

        // The buffer doubles until the copies fit. As
        // expand_input_buffers() in pcre2test.c, each step asks for two
        // blocks of the doubled size, for the line and for the pattern,
        // while the two old ones are still there. So the size that fails
        // depends on the memory of the system as in the original.
        let total = count
            .checked_mul(length)
            .and_then(|total| total.checked_add(pattern.len()))
            .ok_or(ExpandError::Memory(buffer_size.saturating_mul(2)))?;
        while total > *buffer_size {
            let size = buffer_size.saturating_mul(2);
            let (Some(new_line), Some(mut new_pattern)) = (block(size), block(size)) else {
                return Err(ExpandError::Memory(size));
            };
            new_pattern.extend_from_slice(&pattern);
            (_line_block, pattern) = (new_line, new_pattern);
            *buffer_size = size;
        }
        // A repeat of nothing adds nothing, however large its count.
        let part = &line[start..start + length];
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
    use pcre2_oxide::raw::{CompileError, PCRE2_NEWLINE_CR, PCRE2_NEWLINE_CRLF, PCRE2_NEWLINE_LF};

    use super::{decoded_modifiers, expand_pattern, hex_pattern, ExpandError};

    /// Expands a pattern without modifiers after it.
    fn expand(text: &[u8]) -> Result<Vec<u8>, ExpandError> {
        expand_pattern(text, b"", &mut 50_000, &mut super::system_block)
    }
    use crate::modifiers::{CTL_MARK, JIT_DEFAULT};
    use crate::{Outcome, Session};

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
    fn forced_newline_applies_without_a_newline_modifier() {
        let session = session_after(b"#newline_default cr\n/a/\n");
        assert_eq!(session.pat_context.newline(), PCRE2_NEWLINE_CR);
        let session = session_after(b"#newline_default cr\n/a/newline=crlf\n");
        assert_eq!(session.pat_context.newline(), PCRE2_NEWLINE_CRLF);
        // The default of the build is in the list, so nothing is forced.
        let session = session_after(b"#newline_default cr lf\n/a/\n");
        assert_eq!(session.pat_context.newline(), PCRE2_NEWLINE_LF);
    }

    /// Reports a made-up compile error for a pattern.
    fn failure(pattern: &[u8], code: i32, offset: usize, utf: bool) -> (Outcome, String) {
        let mut session = Session::new(b"");
        session.pattern = pattern.to_vec();
        let outcome = session.compile_failed(CompileError { code, offset }, utf);
        (outcome, String::from_utf8_lossy(&session.out).into_owned())
    }

    #[test]
    fn mark_of_the_context_line_shows_the_direction() {
        assert_eq!(
            failure(b"abc(?<=d*)e", 125, 3, false),
            (
                Outcome::Skip,
                "Failed: error 125 at offset 3: length of lookbehind assertion is not limited\n\
                 \x20       here: abc |-->| (?<=d*)e\n"
                    .to_string()
            )
        );
        assert_eq!(
            failure(b"a\\2b", 115, 3, false),
            (
                Outcome::Skip,
                "Failed: error 115 at offset 3: reference to non-existent subpattern\n\
                 \x20       here: a\\2 |<-->| b\n"
                    .to_string()
            )
        );
        // At the start of the pattern nothing is shown on the left.
        assert_eq!(
            failure(b"abc", 125, 0, false).1,
            "Failed: error 125 at offset 0: length of lookbehind assertion is not limited\n\
             \x20       here: |-->| abc\n"
        );
    }

    #[test]
    fn unexpected_errors_abandon_the_run() {
        // A number that is no error number.
        assert_eq!(
            failure(b"abc", 50, 1, false),
            (
                Outcome::Abend,
                "Failed: error 50 at offset 1: \n\
                 ** pcre2test internal error: cannot interpret error number\n\
                 ** Unexpected return (-29) from pcre2_get_error_message()\n"
                    .to_string()
            )
        );
        // An error whose direction the original does not know.
        assert_eq!(
            failure(b"abc", 110, 1, false),
            (
                Outcome::Abend,
                "Failed: error 110 at offset 1: internal error: unexpected repeat\n\
                 ** Error code 110 not implemented in error_direction().\n\
                 \x20  error_direction() should usually return '1' for newly-added errors,\n\
                 \x20  and the offset should be just to the right of the bad character.\n"
                    .to_string()
            )
        );
    }

    #[test]
    fn error_offset_must_not_split_a_utf_character() {
        let pattern = "aé(b".as_bytes();
        assert_eq!(
            failure(pattern, 114, 2, true),
            (
                Outcome::Abend,
                "Failed: error 114 at offset 2: missing closing parenthesis\n\
                 ** Erroroffset 2 splits a UTF character\n"
                    .to_string()
            )
        );
        assert_eq!(failure(pattern, 114, 3, true).0, Outcome::Skip);
        // Without UTF the bytes are characters.
        assert_eq!(failure(pattern, 114, 2, false).0, Outcome::Skip);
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
    fn wide_patterns_are_bytes_or_utf8() {
        use super::{to_units, WideError};
        let text = "aé€😀";
        let bytes = text.as_bytes();
        // Without UTF mode and utf8_input a byte is a code unit.
        let plain: Vec<u16> = bytes.iter().map(|&c| u16::from(c)).collect();
        assert_eq!(to_units::<u16>(bytes, false, false), Ok(plain));
        assert_eq!(to_units::<u8>(bytes, true, true), Ok(bytes.to_vec()));
        let utf16: Vec<u16> = text.encode_utf16().collect();
        assert_eq!(to_units::<u16>(bytes, true, false), Ok(utf16));
        let utf32: Vec<u32> = text.chars().map(u32::from).collect();
        assert_eq!(to_units::<u32>(bytes, true, false), Ok(utf32.clone()));
        assert_eq!(to_units::<u32>(bytes, false, true), Ok(utf32));

        // A surrogate passes, so that an invalid string can be made.
        assert_eq!(
            to_units::<u16>(b"\xed\xa0\x80", true, false),
            Ok(vec![0xd800])
        );
        assert_eq!(
            to_units::<u16>(b"a\xff", true, false),
            Err(WideError::Malformed)
        );
        assert_eq!(
            to_units::<u16>("😀".as_bytes(), false, true),
            Err(WideError::AboveUnit)
        );
        // The old form of UTF-8 has characters above the last code point.
        let above = b"\xf4\x90\x80\x80";
        assert_eq!(
            to_units::<u16>(above, true, false),
            Err(WideError::AboveUtf)
        );
        assert_eq!(
            to_units::<u32>(above, true, false),
            Err(WideError::AboveUtf)
        );
        assert_eq!(to_units::<u32>(above, false, true), Ok(vec![0x11_0000]));
        // In 32 bits the byte 0xff sets the top bit of the next character.
        assert_eq!(
            to_units::<u32>(b"\xffa", false, true),
            Ok(vec![0x8000_0061])
        );
        assert_eq!(
            to_units::<u32>(b"\xff", false, true),
            Err(WideError::Malformed)
        );
        assert_eq!(
            to_units::<u32>(b"\xffa", true, false),
            Err(WideError::Malformed)
        );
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
        assert_eq!(expand(b"").unwrap(), b"");
        assert_eq!(expand(b"abc").unwrap(), b"abc");
        assert_eq!(expand(b"x\\[ab]{3}y").unwrap(), b"xabababy");
        assert_eq!(expand(b"\\[a]{1}\\[b]{2}").unwrap(), b"abb");
        assert_eq!(expand(b"\\[]{5}x").unwrap(), b"x");
        assert_eq!(expand(b"\\[a]{ +2}").unwrap(), b"aa");
        // The first "]{" with a number and a closing brace ends the repeat.
        assert_eq!(expand(b"\\[a]{x}b]{2}").unwrap(), b"a]{x}ba]{x}b");
        // The character after a count without a closing brace is skipped by
        // the scan, so a "]{" that starts with it is not seen.
        assert_eq!(expand(b"\\[a]{ ]{3}").unwrap(), b"a]{ a]{ a]{ ");
        for text in [&b"\\[a]{2]{3}"[..], b"\\[]{]{2}"] {
            assert_eq!(expand(text).unwrap(), text);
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
            assert_eq!(expand(text).unwrap(), text);
        }
    }

    #[test]
    fn invalid_repeat_counts_are_reported() {
        assert_eq!(
            expand(b"\\[a]{0}"),
            Err(ExpandError::Message("** Zero repeat not allowed\n"))
        );
        assert_eq!(
            expand(b"\\[a]{4294967296}"),
            Err(ExpandError::Message("** Pattern repeat count too large\n"))
        );
        // The greatest count of 32 bits is valid. No memory is given here
        // for its copies.
        let without_memory =
            |text: &[u8]| expand_pattern(text, b"", &mut 50_000, &mut |_: usize| None);
        assert!(matches!(
            without_memory(b"\\[a]{4294967295}"),
            Err(ExpandError::Memory(_))
        ));
        // A long of 32 bits, as on Windows, reads -1 as that count.
        if cfg!(any(windows, target_pointer_width = "32")) {
            assert!(matches!(
                without_memory(b"\\[a]{-1}"),
                Err(ExpandError::Memory(_))
            ));
        } else {
            assert_eq!(
                expand(b"\\[a]{-1}"),
                Err(ExpandError::Message("** Pattern repeat count too large\n"))
            );
        }
        // The count is checked before the closing brace is looked for.
        assert_eq!(
            expand(b"\\[a]{99999999999"),
            Err(ExpandError::Message("** Pattern repeat count too large\n"))
        );
    }

    #[test]
    fn scan_of_a_count_goes_on_in_the_modifiers() {
        // The answers of the test program of the original. A pattern that
        // ends right after "]{" lets the scan go on in the modifiers, past
        // the zero that ends the pattern.
        let expand_with = |text: &[u8], modifiers: &[u8]| {
            expand_pattern(
                text,
                decoded_modifiers(modifiers),
                &mut 50_000,
                &mut super::system_block,
            )
            .unwrap()
        };
        assert_eq!(
            expand_with(b"a\\[b]{", b"expand,info,replace=]{2}x\n"),
            b"ab]{\0expand,info,replace=b]{\0expand,info,replace=x"
        );
        assert_eq!(expand_with(b"a\\[b]{", b"expand,info\n"), b"a\\[b]{");
        assert_eq!(
            expand_with(b"a\\[b]{", b"expand,info,replace=]{2},\n"),
            b"ab]{\0expand,info,replace=b]{\0expand,info,replace=,\n"
        );
    }

    #[test]
    fn modifiers_end_where_the_decoder_ends_them() {
        assert_eq!(decoded_modifiers(b"expand,info  \n"), b"expand,info");
        assert_eq!(decoded_modifiers(b"expand,\n"), b"expand,\n");
        assert_eq!(decoded_modifiers(b""), b"");
    }

    #[test]
    fn expansion_stops_at_the_first_doubled_size_that_does_not_fit() {
        // A system that gives blocks up to 1 MB. The buffer doubles from
        // 50000 to 1600000, and both blocks of each size are asked for.
        let mut asked = Vec::new();
        let mut block = |size: usize| {
            asked.push(size);
            (size <= 1 << 20).then(Vec::new)
        };
        let mut size = 50_000;
        let result = expand_pattern(b"\\[ab]{500000}", b"", &mut size, &mut block);
        assert!(matches!(result, Err(ExpandError::Memory(1_600_000))));
        let doubled = [100_000, 200_000, 400_000, 800_000, 1_600_000];
        let pairs: Vec<usize> = doubled.iter().flat_map(|&size| [size, size]).collect();
        assert_eq!(asked, pairs);
        assert_eq!(size, 800_000);
        // With the memory the pattern is complete.
        let mut size = 50_000;
        let pattern = expand_pattern(b"\\[ab]{500000}", b"", &mut size, &mut super::system_block);
        assert_eq!(pattern.map(|p| p.len()).ok(), Some(1_000_000));
        assert_eq!(size, 1_600_000);
    }
}
