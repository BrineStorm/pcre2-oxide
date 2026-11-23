//! Compiling and matching through the POSIX interface, for the `posix` and
//! `posix_nosub` modifiers. After the parts of `process_pattern()` and
//! `process_data()` in pcre2test_inc.h that call `regcomp()` and
//! `regexec()`.

use crate::colour::Clr;
use pcre2_oxide::raw::posix::{
    regcomp, regerror, regexec, RegMatch, REG_DOTALL, REG_ICASE, REG_INVARG, REG_NEWLINE,
    REG_NOSPEC, REG_NOSUB, REG_NOTBOL, REG_NOTEMPTY, REG_NOTEOL, REG_STARTEND, REG_UCP,
    REG_UNGREEDY, REG_UTF,
};
use pcre2_oxide::raw::{
    CodeUnit, PCRE2_CASELESS, PCRE2_DOTALL, PCRE2_LITERAL, PCRE2_MATCH_INVALID_UTF,
    PCRE2_MULTILINE, PCRE2_NOTBOL, PCRE2_NOTEMPTY, PCRE2_NOTEOL, PCRE2_UCP, PCRE2_UNGREEDY,
    PCRE2_UNSET, PCRE2_UTF,
};

use crate::info::{
    pchars, pchars_in, show_compile_extra_options, show_compile_options, show_match_options,
};
use crate::modifiers::*;
use crate::{Outcome, Session, PARENS_NEST_DEFAULT};

const SUPPORTED_COMPILE_OPTIONS: u32 = PCRE2_CASELESS
    | PCRE2_DOTALL
    | PCRE2_LITERAL
    | PCRE2_MULTILINE
    | PCRE2_UCP
    | PCRE2_UTF
    | PCRE2_UNGREEDY;
const SUPPORTED_COMPILE_CONTROLS: u32 = CTL_AFTERTEXT
    | CTL_ALLAFTERTEXT
    | CTL_EXPAND
    | CTL_HEXPAT
    | CTL_POSIX
    | CTL_POSIX_NOSUB
    | CTL_USE_LENGTH;
const SUPPORTED_MATCH_OPTIONS: u32 = PCRE2_NOTBOL | PCRE2_NOTEMPTY | PCRE2_NOTEOL;
const SUPPORTED_MATCH_CONTROLS: u32 = CTL_AFTERTEXT | CTL_ALLAFTERTEXT;
const SUPPORTED_MATCH_CONTROLS2: u32 = CTL2_NULL_SUBJECT;

const IGNORED: &str = "** Ignored with POSIX interface:";

/// The text up to the first zero, as a C function sees a string.
fn c_string(text: &[u8]) -> &[u8] {
    let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
    &text[..end]
}

impl<U: CodeUnit> Session<'_, U> {
    /// Names a modifier that the POSIX interface ignores, `prmsg()`. The
    /// heading comes before the first one only.
    fn ignored(&mut self, heading: &mut &'static str, name: &str) {
        self.cprint(Clr::TestError, &format!("{heading} {name}"));
        *heading = "";
    }

    /// Compiles the pattern with `regcomp()`.
    pub(crate) fn compile_posix(&mut self, pattern: &[u8]) -> Outcome {
        let mut heading = IGNORED;
        let options = self.pat_patctl.shared.options;
        let control = self.pat_patctl.shared.control;
        let control2 = self.pat_patctl.shared.control2;
        let utf = options & (PCRE2_UTF | PCRE2_MATCH_INVALID_UTF) != 0;

        if self.pat_patctl.locale.is_some() {
            self.ignored(&mut heading, "locale");
        }
        if self.pat_patctl.shared.replacement.is_some() {
            self.ignored(&mut heading, "replace");
        }
        if self.pat_patctl.tables_id != 0 {
            self.ignored(&mut heading, "tables");
        }
        if self.pat_patctl.stackguard_test != 0 {
            self.ignored(&mut heading, "stackguard");
        }
        if self.timing.timeit > 0 {
            self.ignored(&mut heading, "timing");
        }
        if self.pat_patctl.jit != 0 {
            self.ignored(&mut heading, "JIT");
        }
        if options & !SUPPORTED_COMPILE_OPTIONS != 0 {
            let text = show_compile_options(options & !SUPPORTED_COMPILE_OPTIONS, heading, "");
            self.cprint(Clr::TestError, &text);
            heading = "";
        }
        let extra = self.pat_context.compile_extra_options();
        if extra != 0 {
            let text = show_compile_extra_options(extra, heading, "");
            self.cprint(Clr::TestError, &text);
            heading = "";
        }
        if control & !SUPPORTED_COMPILE_CONTROLS != 0 || control2 != 0 {
            let text = show_controls(control & !SUPPORTED_COMPILE_CONTROLS, control2, heading);
            self.cprint(Clr::TestError, &text);
            heading = "";
            // The controls that also act on subjects are not named again.
            self.pat_patctl.shared.control &= SUPPORTED_COMPILE_CONTROLS;
            self.pat_patctl.shared.control2 = 0;
        }
        if self.local_newline_default != 0 {
            self.ignored(&mut heading, "#newline_default");
        }
        if self.pat_context.max_pattern_length() != PCRE2_UNSET {
            self.ignored(&mut heading, "max_pattern_length");
        }
        if self.pat_context.max_pattern_compiled_length() != PCRE2_UNSET {
            self.ignored(&mut heading, "max_pattern_compiled_length");
        }
        if self.pat_context.parens_nest_limit() != PARENS_NEST_DEFAULT {
            self.ignored(&mut heading, "parens_nest_limit");
        }
        if heading.is_empty() {
            self.print("\n");
        }

        let mut cflags = 0;
        if utf {
            cflags |= REG_UTF;
        }
        if control & CTL_POSIX_NOSUB != 0 {
            cflags |= REG_NOSUB;
        }
        for (option, flag) in [
            (PCRE2_UCP, REG_UCP),
            (PCRE2_CASELESS, REG_ICASE),
            (PCRE2_LITERAL, REG_NOSPEC),
            (PCRE2_MULTILINE, REG_NEWLINE),
            (PCRE2_DOTALL, REG_DOTALL),
            (PCRE2_UNGREEDY, REG_UNGREEDY),
        ] {
            if options & option != 0 {
                cflags |= flag;
            }
        }

        // Without a length the pattern ends at its first zero.
        let pattern = if control & (CTL_HEXPAT | CTL_USE_LENGTH) != 0 {
            pattern
        } else {
            c_string(pattern)
        };
        match regcomp(pattern, cflags) {
            Ok(regex) => {
                self.pattern_utf = regex.code().real_code().overall_options & PCRE2_UTF != 0;
                self.posix = Some(regex);
                self.active_pattern = true;
                Outcome::Ok
            }
            Err(error) => {
                // The message goes into a buffer of the size that the
                // regerror_buffsize modifier sets, or a large one.
                let wanted = usize::try_from(self.pat_patctl.regerror_buffsize).ok();
                let size = wanted
                    .filter(|&size| size <= self.pbuffer_size)
                    .unwrap_or(self.pbuffer_size);
                let mut buffer = vec![0; size];
                let needed = regerror(error.code, Some(error.erroffset), &mut buffer);
                self.cprint(
                    Clr::ApiError,
                    &format!("Failed: POSIX code {}: ", error.code),
                );
                if size > 0 {
                    let length = needed.min(size) - 1;
                    pchars_in(&mut self.out, Clr::ApiError, &buffer[..length], utf);
                }
                self.print("\n");
                if needed > size {
                    self.cprint(Clr::TestError, "** regerror() message truncated\n");
                }
                Outcome::Skip
            }
        }
    }

    /// Matches a subject with `regexec()` and shows the result.
    pub(crate) fn match_posix(&mut self, subject: &[u8], utf: bool) -> Outcome {
        let Some(regex) = self.posix.take() else {
            return Outcome::Ok;
        };
        let datctl = &self.dat_datctl;
        let options = datctl.shared.options;
        let control = datctl.shared.control;
        let control2 = datctl.shared.control2;
        let oveccount = datctl.oveccount as usize;
        let startend = datctl.startend;
        let mut heading = IGNORED;

        let names = [
            (datctl.cerror != [CFORE_UNSET; 2], "callout_error"),
            (datctl.cfail != [CFORE_UNSET; 2], "callout_fail"),
            (
                datctl.copy_numbers[0] >= 0 || datctl.copy_names[0] != 0,
                "copy",
            ),
            (
                datctl.get_numbers[0] >= 0 || datctl.get_names[0] != 0,
                "get",
            ),
            (datctl.shared.jitstack != 0, "jitstack"),
            (datctl.offset != 0, "offset"),
        ];
        for (set, name) in names {
            if set {
                self.ignored(&mut heading, name);
            }
        }
        if options & !SUPPORTED_MATCH_OPTIONS != 0 {
            self.cprint(Clr::TestError, heading);
            let text = show_match_options(options & !SUPPORTED_MATCH_OPTIONS);
            self.cprint(Clr::TestError, &text);
            heading = "";
        }
        if control & !SUPPORTED_MATCH_CONTROLS != 0 || control2 & !SUPPORTED_MATCH_CONTROLS2 != 0 {
            let text = show_controls(
                control & !SUPPORTED_MATCH_CONTROLS,
                control2 & !SUPPORTED_MATCH_CONTROLS2,
                heading,
            );
            self.cprint(Clr::TestError, &text);
            heading = "";
        }
        if heading.is_empty() {
            self.print("\n");
        }

        // posix_startend gives the part of the subject in the first entry,
        // which exists for it when no ovector count asks for more.
        let mut pmatch = vec![RegMatch::default(); oveccount];
        let mut eflags = 0;
        if startend[0] != CFORE_UNSET {
            if pmatch.is_empty() {
                pmatch.push(RegMatch::default());
            }
            pmatch[0].rm_so = startend[0] as i32;
            pmatch[0].rm_eo = if startend[1] != 0 {
                startend[1] as i32
            } else {
                subject.len() as i32
            };
            eflags |= REG_STARTEND;
        }
        for (option, flag) in [
            (PCRE2_NOTBOL, REG_NOTBOL),
            (PCRE2_NOTEOL, REG_NOTEOL),
            (PCRE2_NOTEMPTY, REG_NOTEMPTY),
        ] {
            if options & option != 0 {
                eflags |= flag;
            }
        }

        // Without posix_startend the subject ends at its first zero.
        let rc = if control2 & CTL2_NULL_SUBJECT != 0 {
            REG_INVARG
        } else {
            let string = if eflags & REG_STARTEND != 0 {
                subject
            } else {
                c_string(subject)
            };
            let pmatch = (!pmatch.is_empty()).then_some(&mut pmatch[..]);
            regexec(&regex, string, oveccount, pmatch, eflags)
        };

        if rc != 0 {
            let mut buffer = vec![0; self.pbuffer_size];
            let length = regerror(rc, None, &mut buffer) - 1;
            self.cprint(Clr::ApiError, &format!("No match: POSIX code {rc}: "));
            pchars_in(&mut self.out, Clr::ApiError, &buffer[..length], utf);
            self.print("\n");
        } else if self.pat_patctl.shared.control & CTL_POSIX_NOSUB != 0 {
            self.print("Matched with REG_NOSUB\n");
        } else if oveccount == 0 {
            self.print("Matched without capture\n");
        } else {
            self.show_posix_groups(subject, &pmatch[..oveccount], control, utf);
        }
        self.posix = Some(regex);
        Outcome::Ok
    }

    /// Shows the groups of a POSIX match, with `<unset>` for the unset ones
    /// between set ones.
    fn show_posix_groups(&mut self, subject: &[u8], pmatch: &[RegMatch], control: u32, utf: bool) {
        let part = |start: usize, end: usize| subject.get(start..end).unwrap_or_default();
        let mut last_printed = pmatch.len();
        for (i, entry) in pmatch.iter().enumerate() {
            let (Ok(so), Ok(eo)) = (usize::try_from(entry.rm_so), usize::try_from(entry.rm_eo))
            else {
                continue;
            };
            for j in last_printed + 1..i {
                self.print(&format!("{j:2}: <unset>\n"));
            }
            last_printed = i;
            let (start, end) = if so > eo {
                self.cprint(
                    Clr::ApiError,
                    "Start of matched string is beyond its end - displaying from end to start.\n",
                );
                (eo, so)
            } else {
                (so, eo)
            };
            self.print(&format!("{i:2}: "));
            pchars(&mut self.out, part(start, end), utf);
            self.print("\n");
            if (i == 0 && control & CTL_AFTERTEXT != 0) || control & CTL_ALLAFTERTEXT != 0 {
                self.print(&format!("{i:2}+ "));
                pchars(&mut self.out, part(eo, subject.len()), utf);
                self.print("\n");
            }
        }
    }
}
