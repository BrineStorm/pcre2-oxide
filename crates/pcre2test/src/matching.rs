//! Matching a subject line and showing the result. After the second half of
//! `process_data()` in pcre2test_inc.h, from the setup of the match data to
//! the end of the loop for global matching.

use crate::colour::Clr;
use crate::TestCode;
use pcre2_oxide::raw::match_data::Results;
use pcre2_oxide::raw::{
    dfa_match_in, match_pattern, next_match, substring_copy_byname, substring_copy_bynumber,
    substring_get_byname, substring_get_bynumber, substring_length_byname,
    substring_length_bynumber, substring_list_bytes, substring_list_get,
    substring_number_from_name, CodeUnit, MatchData, MatchSettings, PCRE2_ERROR_BADUTFOFFSET,
    PCRE2_ERROR_DEPTHLIMIT, PCRE2_ERROR_HEAPLIMIT, PCRE2_ERROR_MATCHLIMIT, PCRE2_ERROR_NOMATCH,
    PCRE2_ERROR_NOMEMORY, PCRE2_ERROR_NOUNIQUESUBSTRING, PCRE2_ERROR_NULL, PCRE2_ERROR_PARTIAL,
    PCRE2_ERROR_UTF32_ERR2, PCRE2_ERROR_UTF8_ERR1, PCRE2_UNSET,
};

use crate::callout::{callout_function, CalloutSettings, CalloutState};
use crate::errors::print_error_message;
use crate::info::{pchars, pchars_in};
use crate::memory::{TestBlock, TestMemory};
use crate::modifiers::*;
use crate::{Outcome, Session};
use pcre2_oxide::raw::memory::Memory;
use pcre2_oxide_jit::{jit_code, JitError};
use std::any::Any;
use std::sync::Arc;

/// The value that an offset keeps when a match does not set it,
/// `JUNK_OFFSET`.
pub(crate) const JUNK_OFFSET: usize = 0xdead_beef;

/// The size of the workspace of a DFA match, `DFA_WS_DIMENSION`.
pub(crate) const DFA_WS_DIMENSION: usize = 1000;

/// The size of the first workspace for nested calls of a DFA match, in
/// kibibytes, `DFA_START_RWS_SIZE`. A DFA match that fits into it takes
/// no heap memory.
const DFA_START_RWS_KIB: u32 = 30;

/// The size of the buffer for the copy modifiers, in code units.
const COPY_BUFFER: usize = 256;

/// A part of the subject, or nothing for offsets that do not make one.
fn part<U>(text: &[U], start: usize, end: usize) -> &[U] {
    text.get(start..end).unwrap_or_default()
}

impl<U: CodeUnit> Session<'_, U> {
    /// Gives a pattern native code when the code generator covers it. A
    /// failure of the generator goes to the output, which then differs from
    /// the expected one.
    fn give_native_code(&mut self, code: &TestCode<U>) {
        // Only the 8-bit library has native code.
        let Some(code) = (code as &dyn Any).downcast_ref::<TestCode<u8>>() else {
            return;
        };
        if code.has_native() {
            return;
        }
        match jit_code(code) {
            Ok(()) if code.has_native() => self.native_patterns += 1,
            Ok(()) | Err(JitError::Unsupported) => {}
            Err(error) => self.cprint(Clr::TestError, &format!("** {error}\n")),
        }
    }

    /// Matches the pattern against a subject, as often as a global match
    /// asks, and shows the results.
    pub(crate) fn match_subject(&mut self, subject: &[U], utf: bool) -> Outcome {
        // The POSIX interface exists in 8 bits alone, where the code units
        // are the bytes that it takes.
        if self.pat_patctl.shared.control & CTL_POSIX != 0 {
            let bytes: Vec<u8> = subject.iter().map(|&c| c.to_u32() as u8).collect();
            return self.match_posix(&bytes, utf);
        }
        // A session without a compiled pattern, which only tests make, has
        // nothing to match.
        let Some(code) = self.compiled_code.clone() else {
            self.not_implemented("matching");
            return Outcome::Ok;
        };
        if self.native {
            self.give_native_code(&code);
        }
        let control = self.dat_datctl.shared.control;
        let control2 = self.dat_datctl.shared.control2;

        if self.dat_datctl.startend[0] != CFORE_UNSET {
            self.cprint(
                Clr::TestError,
                "** \\=posix_startend ignored for non-POSIX matching\n",
            );
        }
        // With \=memory the requests and returns of memory are shown up to
        // the end of the line.
        let show_memory = control & CTL_MEMORY != 0;
        self.memory.set_show(show_memory);
        if show_memory && self.pat_patctl.shared.control & control & CTL_NULLCONTEXT != 0 {
            self.cprint(
                Clr::TestError,
                "** \\=memory requires either a pattern or a subject context: ignored\n",
            );
        }

        // An ovector count of zero asks for a block that fits the pattern.
        // A smaller count than before uses the old block.
        let wanted = self.dat_datctl.oveccount;
        if wanted != 0 && wanted <= self.max_oveccount {
            self.match_data.set_ovector_count(wanted);
        } else {
            // The old block is given back before the new one is asked for.
            let placeholder = MatchData::new_in(1, TestMemory::malloc());
            drop(std::mem::replace(
                &mut self.match_data,
                placeholder.expect("memory for the results of a match"),
            ));
            let memory = self.memory.clone();
            let renewed = if wanted == 0 {
                MatchData::from_pattern_in(&code, memory)
            } else {
                MatchData::new_in(wanted, memory)
            };
            self.flush_callouts();
            let Some(renewed) = renewed else {
                self.cprint(
                    Clr::TestError,
                    &format!(
                        "** Failed to get memory for recording matching information \
                         (size requested: {wanted})\n"
                    ),
                );
                self.max_oveccount = 0;
                return Outcome::Abend;
            };
            self.match_data = renewed;
            self.max_oveccount = self.match_data.ovector_count();
        }
        let oveccount = self.match_data.ovector_count() as usize;

        if self.dat_datctl.shared.replacement.is_some()
            && control & CTL_DFA != 0
            && control2 & CTL2_SUBSTITUTE_MATCHED == 0
        {
            self.cprint(Clr::TestError, "** Ignored for DFA matching: replace\n");
            self.dat_datctl.shared.replacement = None;
        }
        // Each callout is shown, unless callout_none asks for no function.
        if control & CTL_CALLOUT_NONE == 0 {
            let settings = CalloutSettings {
                utf,
                capture: control & CTL_CALLOUT_CAPTURE != 0,
                show_where: control2 & CTL2_CALLOUT_NO_WHERE == 0,
                extra: control2 & CTL2_CALLOUT_EXTRA != 0,
                data: self.dat_datctl.callout_data,
                error: self.dat_datctl.cerror,
                fail: self.dat_datctl.cfail,
                pattern: self.pattern.clone(),
            };
            let callout = callout_function(Arc::clone(&self.callout_state), settings);
            self.dat_context.set_callout(Some(callout));
        } else {
            self.dat_context.set_callout(None);
        }

        // With a replacement the subject is not matched but substituted.
        if self.dat_datctl.shared.replacement.is_some() {
            return self.substitute_subject(&code, subject, utf);
        }

        let maxcapcount = usize::from(code.real_code().top_bracket);
        let options = self.dat_datctl.shared.options;
        let mut offset = self.dat_datctl.offset;
        let mut g_notempty = 0;
        // Altglobal matches the rest of the subject after each match.
        let mut base = 0;
        let mut ovecsave = (0, 0);

        for gmatched in 0.. {
            let text = &subject[base..];
            let ulen = text.len();
            // With zero_terminate the library sees the subject up to its
            // first zero.
            let matched_text = if control & CTL_ZERO_TERMINATE != 0 {
                let end = text.iter().position(|&c| c.to_u32() == 0).unwrap_or(ulen);
                &text[..end]
            } else {
                text
            };

            self.match_data.fill_ovector(JUNK_OFFSET);

            // With timing the subject is matched many times first, with
            // the output of callouts suppressed.
            if self.timing.timeitm > 0 {
                if control & CTL_DFA != 0 && options & pcre2_oxide::raw::PCRE2_DFA_RESTART != 0 {
                    self.cprint(Clr::TestError, "** Timing DFA restarts is not supported\n");
                    return Outcome::Abend;
                }
                if control & CTL_DFA != 0 {
                    self.prepare_dfa();
                }
                self.callouts().silent = true;
                let start = crate::timing::clock();
                for _ in 0..self.timing.timeitm {
                    self.match_once(&code, matched_text, offset, options | g_notempty);
                }
                let time_taken = crate::timing::clock() - start;
                let mut callouts = self.callouts();
                callouts.silent = false;
                callouts.out.clear();
                drop(callouts);
                self.timing.total_match_time += time_taken;
                let shown = crate::timing::microseconds(time_taken, self.timing.timeitm);
                self.cprint(
                    Clr::Profiling,
                    &format!("Match time {shown:7.4} microseconds\n"),
                );
            }

            let mut capcount;
            if control & (CTL_FINDLIMITS | CTL_FINDLIMITS_NOHEAP) != 0 {
                // The least limits are found with the options of the line
                // alone.
                let limits = [
                    (PCRE2_ERROR_HEAPLIMIT, "heap"),
                    (PCRE2_ERROR_MATCHLIMIT, "match"),
                    (PCRE2_ERROR_DEPTHLIMIT, "depth"),
                ];
                let skip_heap = usize::from(control & CTL_FINDLIMITS_NOHEAP != 0);
                capcount = 0;
                for (error, what) in limits.into_iter().skip(skip_heap) {
                    capcount =
                        self.check_match_limit(&code, matched_text, offset, options, error, what);
                }
                if capcount == 0 {
                    self.cprint(
                        Clr::ApiError,
                        "Matched, but offsets vector is too small to show all matches\n",
                    );
                    capcount = oveccount as i32;
                }
            } else {
                if control & CTL_DFA != 0 {
                    self.prepare_dfa();
                }
                if self.malloc_testing {
                    self.match_data.reset_heapframes();
                }
                self.callouts().reset();
                self.memory.reset_called();
                capcount = self.match_once(&code, matched_text, offset, options | g_notempty);
                self.flush_callouts();
                if capcount == 0 {
                    self.cprint(
                        Clr::ApiError,
                        if control & CTL_DFA != 0 {
                            "Matched, but offsets vector is too small to show all matches\n"
                        } else {
                            "Matched, but too many substrings\n"
                        },
                    );
                    capcount = oveccount as i32;
                }
                // With -malloc the match is repeated with a failure of each
                // request of memory in turn.
                if self.malloc_testing && control & CTL_CALLOUT_NONE != 0 {
                    let target = self.memory.called();
                    for i in 0..=target {
                        self.match_data.reset_heapframes();
                        self.callouts().reset();
                        self.memory.reset_called();
                        if control & CTL_DFA != 0 {
                            self.prepare_dfa();
                        }
                        // The repeated matches show nothing, as the
                        // original sets outfile to NULL.
                        self.callouts().silent = true;
                        self.memory.fail_after(Some(i));
                        capcount =
                            self.match_once(&code, matched_text, offset, options | g_notempty);
                        self.memory.fail_after(None);
                        self.callouts().silent = false;
                        self.flush_callouts();
                        if capcount == 0 {
                            capcount = oveccount as i32;
                        }
                        if i < target && capcount != PCRE2_ERROR_NOMEMORY {
                            self.cprint(
                                Clr::TestError,
                                &format!(
                                    "** malloc() match test did not fail as expected ({capcount})\n"
                                ),
                            );
                            return Outcome::Abend;
                        }
                    }
                }
            }
            if capcount >= 0 {
                if capcount as usize > oveccount {
                    self.cprint(
                        Clr::TestError,
                        &format!(
                        "** PCRE2 error: returned count {capcount} is too big for ovector count \
                         {oveccount}\n"
                    ),
                    );
                    return Outcome::Abend;
                }
                let ovector = self.match_data.ovector().to_vec();
                let (start, end) = (ovector[0], ovector[1]);

                // `\K` in a lookaround can make a match that starts before
                // the offset or after its end, and a global match can then
                // find it again.
                let well_behaved = offset <= start && start <= end;
                let duplicate = gmatched > 0
                    && !well_behaved
                    && base + start == ovecsave.0
                    && base + end == ovecsave.1;
                if duplicate {
                    self.cprint(
                        Clr::ApiError,
                        "global repeat returned the same match as previous\n",
                    );
                } else {
                    let progress = base + end > ovecsave.1
                        || (end == start && ovecsave.1 != ovecsave.0 && base + end == ovecsave.1);
                    if gmatched > 0 && well_behaved && !progress {
                        self.cprint(
                            Clr::TestError,
                            "** PCRE2 error: global repeat did not make progress\n",
                        );
                        return Outcome::Abend;
                    }
                    ovecsave = (base + start, base + end);
                    let mark = self.match_data.mark(&code).map(<[U]>::to_vec);
                    let shown = self.show_match(
                        text,
                        &ovector,
                        capcount,
                        maxcapcount,
                        utf,
                        mark.as_deref(),
                    );
                    if !self.copy_and_get(&code, matched_text, utf, shown) {
                        return Outcome::Abend;
                    }
                }
            } else if capcount == PCRE2_ERROR_PARTIAL {
                let ovector = self.match_data.ovector().to_vec();
                let mark = self.match_data.mark(&code).map(<[U]>::to_vec);
                self.show_partial(text, &ovector, utf, mark.as_deref());
                if control2 & CTL2_ALLVECTOR != 0 {
                    self.show_ovector(&ovector);
                }
                if !self.copy_and_get(&code, matched_text, utf, 1) {
                    return Outcome::Abend;
                }
                break;
            } else {
                let mark = self.match_data.mark(&code).map(<[U]>::to_vec);
                if !self.show_failure(capcount, gmatched, utf, mark.as_deref()) {
                    return Outcome::Abend;
                }
                break;
            }

            // A global match goes on after this one.
            if control & (CTL_GLOBAL | CTL_ALTGLOBAL) == 0 {
                break;
            }
            let Some((next_offset, next_options)) =
                next_match(&self.match_data, &code, matched_text)
            else {
                break;
            };
            g_notempty = next_options;
            if control & CTL_GLOBAL != 0 {
                offset = next_offset;
            } else {
                base += next_offset;
            }
        }

        if control2 & CTL2_HEAPFRAMES_SIZE != 0 && control & CTL_DFA == 0 {
            let size = self.match_data.heapframes_size();
            self.cprint(
                Clr::Profiling,
                &format!("Heapframes size in match_data: {size}\n"),
            );
        }
        self.memory.set_show(false);
        Outcome::Ok
    }

    /// Counts a DFA match. The first one of a pattern makes the workspace
    /// useless for a restart, so that a restart without a partial match
    /// before it is caught.
    fn prepare_dfa(&mut self) {
        if self.dfa_matched == 0 {
            self.dfa_workspace[0] = -1;
        }
        self.dfa_matched += 1;
    }

    /// Finds the least limit of one kind with which the match gives the
    /// same result, by halving the range, `check_match_limit()`. Returns
    /// the result of the last match.
    fn check_match_limit(
        &mut self,
        code: &TestCode<U>,
        subject: &[U],
        offset: usize,
        options: u32,
        error: i32,
        what: &str,
    ) -> i32 {
        let (mut min, mut mid, mut max) = (0u32, 64u32, u32::MAX);
        self.dat_context.set_match_limit(max);
        self.dat_context.set_depth_limit(max);
        self.dat_context.set_heap_limit(max);
        let dfa = self.dat_datctl.shared.control & CTL_DFA != 0;
        let stack_start = if dfa { DFA_START_RWS_KIB } else { 0 };
        let capcount = loop {
            match error {
                PCRE2_ERROR_HEAPLIMIT => {
                    // Each try starts without the frames of the one before.
                    self.dat_context.set_heap_limit(mid);
                    self.match_data.reset_heapframes();
                    self.flush_callouts();
                }
                PCRE2_ERROR_MATCHLIMIT => {
                    self.dat_context.set_match_limit(mid);
                }
                _ => {
                    self.dat_context.set_depth_limit(mid);
                }
            }
            self.callouts().reset();
            if dfa {
                self.prepare_dfa();
            }
            // The repeated matches show no callouts and no memory.
            self.callouts().silent = true;
            let capcount = self.match_once(code, subject, offset, options);
            self.callouts().silent = false;
            if capcount == error {
                if mid & 0x8000_0000 != 0 {
                    self.cprint(
                        Clr::TestError,
                        &format!(
                            "** Can't find minimum {what} limit: check pattern for restriction\n"
                        ),
                    );
                    break capcount;
                }
                min = mid;
                mid = if mid == max - 1 {
                    max
                } else if max != u32::MAX {
                    min.wrapping_add(max) / 2
                } else {
                    mid * 2
                };
            } else if capcount >= 0
                || capcount == PCRE2_ERROR_NOMATCH
                || capcount == PCRE2_ERROR_PARTIAL
            {
                // A match that did not reach the heap limit with a limit
                // below the memory that it has without the heap takes no
                // heap memory at all.
                if error == PCRE2_ERROR_HEAPLIMIT && mid < stack_start {
                    self.print(&format!("Minimum {what} limit = 0\n"));
                    break capcount;
                }
                if mid == min + 1 {
                    self.print(&format!("Minimum {what} limit = {mid}\n"));
                    break capcount;
                }
                max = mid;
                mid = min.wrapping_add(max) / 2;
            } else {
                break capcount;
            }
        };
        capcount
    }

    /// One match with the DFA algorithm or the standard one, with the
    /// context of the line or with none.
    pub(crate) fn match_once(
        &mut self,
        code: &TestCode<U>,
        subject: &[U],
        offset: usize,
        options: u32,
    ) -> i32 {
        let control = self.dat_datctl.shared.control;
        // A missing subject is an empty one only with a length of zero,
        // which zero_terminate never gives. Otherwise the match fails before
        // any request of memory.
        if self.dat_datctl.shared.control2 & CTL2_NULL_SUBJECT != 0
            && (control & CTL_ZERO_TERMINATE != 0 || !subject.is_empty())
        {
            Results::set_rc(&mut self.match_data, PCRE2_ERROR_NULL);
            return PCRE2_ERROR_NULL;
        }
        let null_context = control & CTL_NULLCONTEXT != 0;
        if control & CTL_DFA == 0 {
            let context = (!null_context).then_some(&self.dat_context);
            return match_pattern(
                code,
                subject,
                offset,
                options,
                &mut self.match_data,
                context,
            );
        }
        // The nested calls of a DFA match take the memory of the context,
        // or that of the pattern without one, pcre2_dfa_match.c.
        let (settings, memory) = if null_context {
            (MatchSettings::default(), code.memory().clone())
        } else {
            (self.dat_context.settings(), self.memory.clone())
        };
        dfa_match_in(
            code,
            subject,
            offset,
            options,
            &mut self.match_data,
            &settings,
            &mut self.dfa_workspace,
            &memory,
        )
    }

    /// Moves the output of the callouts and of the memory functions to the
    /// output of the session.
    pub(crate) fn flush_callouts(&mut self) {
        let shown = std::mem::take(&mut self.callouts().out);
        self.out.extend_from_slice(&shown);
    }

    /// The state of the callouts, which a callout function shares with the
    /// driver.
    pub(crate) fn callouts(&self) -> std::sync::MutexGuard<'_, CalloutState> {
        self.callout_state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Shows the captured strings of a match and its mark. Gives the count
    /// of strings shown.
    fn show_match(
        &mut self,
        text: &[U],
        ovector: &[usize],
        capcount: i32,
        maxcapcount: usize,
        utf: bool,
        mark: Option<&[U]>,
    ) -> usize {
        let control = self.dat_datctl.shared.control;
        let control2 = self.dat_datctl.shared.control2;
        let oveccount = ovector.len() / 2;
        let dfa = control & CTL_DFA != 0;
        let mut count = capcount as usize;
        if control & CTL_ALLCAPTURES != 0 && !dfa {
            count = (maxcapcount + 1).min(oveccount);
        }
        if control2 & CTL2_ALLVECTOR != 0 {
            count = oveccount;
        }

        for i in (0..2 * count).step_by(2) {
            let (mut start, mut end) = (ovector[i], ovector[i + 1]);
            // `\K` in an assertion can put the start after the end.
            if start > end {
                (start, end) = (end, start);
                self.cprint(
                    Clr::ApiError,
                    "Start of matched string is beyond its end - displaying from end to \
                     start.\n",
                );
            }
            self.print(&format!("{:2}: ", i / 2));
            if start == PCRE2_UNSET && end == PCRE2_UNSET {
                self.print("<unset>\n");
                continue;
            }
            if start > text.len() || end > text.len() {
                let beyond = dfa || i >= 2 * maxcapcount + 2;
                if beyond && start == JUNK_OFFSET && end == JUNK_OFFSET {
                    self.print("<unchanged>\n");
                } else {
                    self.cprint(
                        Clr::TestError,
                        &format!("** ERROR: bad value(s) for offset(s): {start:#x} {end:#x}\n"),
                    );
                }
                continue;
            }

            if i == 0 {
                self.show_matched_string(text, start, end, utf);
            } else {
                pchars(&mut self.out, &text[start..end], utf);
            }
            self.print("\n");

            if control & CTL_ALLAFTERTEXT != 0 || (i == 0 && control & CTL_AFTERTEXT != 0) {
                self.print(&format!("{:2}+ ", i / 2));
                pchars(&mut self.out, part(text, ovector[i + 1], text.len()), utf);
                self.print("\n");
            }
        }

        if control & CTL_MARK != 0 {
            if let Some(mark) = mark {
                self.print("MK: ");
                pchars(&mut self.out, mark, utf);
                self.print("\n");
            }
        }
        count
    }

    /// The block that the original takes for a captured string or a list of
    /// them, with its functions of memory in front, pcre2_substring.c. The
    /// library gives the strings in memory of Rust, and the block is taken
    /// so that `\=memory` shows the requests of the original.
    fn substring_block(&mut self, bytes: usize) -> Option<TestBlock<u8>> {
        const MEMCTL_BYTES: usize = 3 * size_of::<usize>();
        let block = self.memory.block::<u8>(MEMCTL_BYTES + bytes);
        self.flush_callouts();
        block
    }

    /// Returns the block of `substring_block()`.
    fn free_substring_block(&mut self, block: TestBlock<u8>) {
        drop(block);
        self.flush_callouts();
    }

    /// Reports a copy or a get that failed, with the message of the error.
    /// Returns false when the error has no message.
    fn substring_failed(&mut self, what: &str, id: &[u8], detail: &str, rc: i32) -> bool {
        let mut message = format!("{what} substring ").into_bytes();
        message.extend_from_slice(id);
        message.extend_from_slice(format!("{detail} failed ({rc}): ").as_bytes());
        self.cprint_bytes(Clr::ApiError, &message);
        print_error_message::<U>(&mut self.out, rc, "", "\n", false)
    }

    /// Shows the captured strings that the copy and get modifiers ask for,
    /// by number, by name and as a list, `copy_and_get()`. Returns false
    /// when an error has no message.
    pub(crate) fn copy_and_get(
        &mut self,
        code: &TestCode<U>,
        subject: &[U],
        utf: bool,
        capcount: usize,
    ) -> bool {
        let numbers = |list: &[i32]| -> Vec<u32> {
            list.iter()
                .take_while(|&&n| n >= 0)
                .map(|&n| n as u32)
                .collect()
        };
        let names = |list: &[u8]| -> Vec<Vec<u8>> {
            list.split(|&c| c == 0)
                .take_while(|name| !name.is_empty())
                .map(<[u8]>::to_vec)
                .collect()
        };
        let copy_numbers = numbers(&self.dat_datctl.copy_numbers);
        let copy_names = names(&self.dat_datctl.copy_names);
        let get_numbers = numbers(&self.dat_datctl.get_numbers);
        let get_names = names(&self.dat_datctl.get_names);

        for n in copy_numbers {
            let mut buffer = [U::default(); COPY_BUFFER];
            let copied = substring_copy_bynumber(&self.match_data, code, subject, n, &mut buffer);
            match copied {
                Err(rc) => {
                    if !self.substring_failed("Copy", n.to_string().as_bytes(), "", rc) {
                        return false;
                    }
                }
                Ok(length) => {
                    self.print(&format!("{n:2}C "));
                    pchars(&mut self.out, &buffer[..length], utf);
                    self.print(&format!(" ({length})\n"));
                }
            }
            match substring_length_bynumber(&self.match_data, code, n) {
                Err(rc) => {
                    if !self.substring_failed("Get", n.to_string().as_bytes(), " length", rc) {
                        return false;
                    }
                }
                Ok(length) => self.check_length(copied, length),
            }
        }

        for name in copy_names {
            let units = self.name_units(&name, utf);
            let group = self.group_of_name(code, &name, &units);
            let mut buffer = [U::default(); COPY_BUFFER];
            let copied =
                substring_copy_byname(&self.match_data, code, subject, &units, &mut buffer);
            match copied {
                Err(rc) => {
                    if !self.substring_failed("Copy", &quoted(&name), "", rc) {
                        return false;
                    }
                }
                Ok(length) => {
                    self.print("  C ");
                    pchars(&mut self.out, &buffer[..length], utf);
                    self.print(&format!(" ({length}) "));
                    self.show_group(&name, group);
                }
            }
            match substring_length_byname(&self.match_data, code, &units) {
                Err(rc) => {
                    if !self.substring_failed("Get", &quoted(&name), " length", rc) {
                        return false;
                    }
                }
                Ok(length) => self.check_length(copied, length),
            }
        }

        for n in get_numbers {
            let got =
                substring_get_bynumber(&self.match_data, code, subject, n).and_then(|string| {
                    let block = self.substring_block((string.len() + 1) * size_of::<U>());
                    Ok((string, block.ok_or(PCRE2_ERROR_NOMEMORY)?))
                });
            match got {
                Err(rc) => {
                    if !self.substring_failed("Get", n.to_string().as_bytes(), "", rc) {
                        return false;
                    }
                }
                Ok((string, block)) => {
                    self.print(&format!("{n:2}G "));
                    pchars(&mut self.out, &string, utf);
                    self.print(&format!(" ({})\n", string.len()));
                    self.free_substring_block(block);
                }
            }
        }

        for name in get_names {
            let units = self.name_units(&name, utf);
            let group = self.group_of_name(code, &name, &units);
            let got =
                substring_get_byname(&self.match_data, code, subject, &units).and_then(|string| {
                    let block = self.substring_block((string.len() + 1) * size_of::<U>());
                    Ok((string, block.ok_or(PCRE2_ERROR_NOMEMORY)?))
                });
            match got {
                Err(rc) => {
                    if !self.substring_failed("Get", &quoted(&name), "", rc) {
                        return false;
                    }
                }
                Ok((string, block)) => {
                    self.print("  G ");
                    pchars(&mut self.out, &string, utf);
                    self.print(&format!(" ({}) ", string.len()));
                    self.show_group(&name, group);
                    self.free_substring_block(block);
                }
            }
        }

        if self.dat_datctl.shared.control & CTL_GETALL != 0 {
            // The test program of the original asks for the lengths too.
            let got = substring_list_get(&self.match_data, subject).and_then(|list| {
                let bytes = substring_list_bytes(list.iter().map(Vec::as_slice), true);
                let block = bytes.and_then(|bytes| self.substring_block(bytes));
                Ok((list, block.ok_or(PCRE2_ERROR_NOMEMORY)?))
            });
            match got {
                Err(rc) => {
                    self.cprint(
                        Clr::ApiError,
                        &format!("get substring list failed ({rc}): "),
                    );
                    if !print_error_message::<U>(&mut self.out, rc, "", "\n", false) {
                        return false;
                    }
                }
                Ok((list, block)) => {
                    for (i, string) in list.iter().take(capcount).enumerate() {
                        self.print(&format!("{i:2}L "));
                        pchars(&mut self.out, string, utf);
                        self.print("\n");
                    }
                    if list.len() > capcount {
                        self.cprint(Clr::TestError, "** string list not terminated by NULL\n");
                    }
                    self.free_substring_block(block);
                }
            }
        }
        true
    }

    /// The name of a group for the copy and get modifiers in code units of
    /// the width, as `to16()` and `to32()` make it for the wide modes. A
    /// name that cannot be converted is taken as an empty one.
    fn name_units(&mut self, name: &[u8], utf: bool) -> Vec<U> {
        self.units_of(name, utf).unwrap_or_default()
    }

    /// The number of the group with a name, with a report when the name is
    /// absent. `units` is the name in code units.
    fn group_of_name(&mut self, code: &TestCode<U>, name: &[u8], units: &[U]) -> Result<u32, i32> {
        let group = substring_number_from_name(code, units);
        if matches!(group, Err(rc) if rc != PCRE2_ERROR_NOUNIQUESUBSTRING) {
            let mut message = b"Number not found for group \"".to_vec();
            message.extend_from_slice(name);
            message.extend_from_slice(b"\"\n");
            self.cprint_bytes(Clr::ApiError, &message);
        }
        group
    }

    /// Ends the line of a string copied or got by name.
    fn show_group(&mut self, name: &[u8], group: Result<u32, i32>) {
        self.out.extend_from_slice(name);
        match group {
            Ok(number) => self.print(&format!(" (group {number})\n")),
            Err(_) => self.print(" (non-unique)\n"),
        }
    }

    /// Reports a length of a string that differs from the copied one.
    fn check_length(&mut self, copied: Result<usize, i32>, length: usize) {
        if let Ok(copied) = copied {
            if copied != length {
                self.cprint(
                    Clr::TestError,
                    &format!("** Mismatched substring lengths: {copied} {length}\n"),
                );
            }
        }
    }

    /// Shows the string of the whole match, with the characters around it
    /// that the match looked at or with the start that `\K` moved.
    fn show_matched_string(&mut self, text: &[U], start: usize, end: usize, utf: bool) {
        let control = self.dat_datctl.shared.control;
        let leftchar = self.match_data.leftchar();
        let rightchar = self.match_data.rightchar();
        if control & CTL_ALLUSEDTEXT != 0 && (leftchar < start || rightchar > end) {
            let left = pchars(&mut self.out, part(text, leftchar, start), utf);
            let middle = pchars(&mut self.out, &text[start..end], utf);
            let right = pchars(&mut self.out, part(text, end, rightchar), utf);
            let marks = format!(
                "\n    {}{}{}",
                "<".repeat(left),
                " ".repeat(middle),
                ">".repeat(right)
            );
            self.print(&marks);
        } else if control & CTL_STARTCHAR != 0 {
            let startchar = self.match_data.startchar();
            let left = pchars(&mut self.out, part(text, startchar, start), utf);
            pchars(&mut self.out, &text[start..end], utf);
            if startchar != start {
                self.print(&format!("\n    {}", "^".repeat(left)));
            }
        } else {
            pchars(&mut self.out, &text[start..end], utf);
        }
    }

    /// Shows a partial match. The start is where the match started, before
    /// any `\K`. With allusedtext the characters before it that the match
    /// looked at are shown too.
    fn show_partial(&mut self, text: &[U], ovector: &[usize], utf: bool, mark: Option<&[U]>) {
        let control = self.dat_datctl.shared.control;
        let leftchar = if control & CTL_ALLUSEDTEXT != 0 {
            self.match_data.leftchar()
        } else {
            ovector[0]
        };
        self.cprint(Clr::ApiError, "Partial match");
        let mut rubric = 0;
        if control & CTL_MARK != 0 {
            if let Some(mark) = mark {
                self.print(", mark=");
                rubric = pchars(&mut self.out, mark, utf) + 7;
            }
        }
        self.print(": ");
        rubric += 15;

        let back = pchars_in(
            &mut self.out,
            Clr::Input,
            part(text, leftchar, ovector[0]),
            utf,
        );
        pchars_in(
            &mut self.out,
            Clr::Input,
            part(text, ovector[0], ovector[1]),
            utf,
        );
        self.print("\n");
        if back != 0 {
            let marks = format!("{}{}\n", " ".repeat(rubric), "<".repeat(back));
            self.print(&marks);
        }
        if text.len() != ovector[1] {
            self.cprint(
                Clr::TestError,
                &format!(
                    "** ovector[1] is not equal to the subject length: {} != {}\n",
                    ovector[1],
                    text.len()
                ),
            );
        }
    }

    /// Shows a failed match. Returns false when the error has no message.
    fn show_failure(&mut self, rc: i32, gmatched: usize, utf: bool, mark: Option<&[U]>) -> bool {
        let control = self.dat_datctl.shared.control;
        match rc {
            PCRE2_ERROR_NOMATCH => {
                // A global match shows nothing after its first match.
                if gmatched == 0 {
                    self.cprint(Clr::ApiError, "No match");
                    if control & CTL_MARK != 0 {
                        if let Some(mark) = mark {
                            self.print(", mark = ");
                            pchars(&mut self.out, mark, utf);
                        }
                    }
                    self.print("\n");
                    if self.dat_datctl.shared.control2 & CTL2_ALLVECTOR != 0 {
                        let ovector = self.match_data.ovector().to_vec();
                        self.show_ovector(&ovector);
                    }
                }
            }
            PCRE2_ERROR_BADUTFOFFSET => {
                self.cprint(
                    Clr::ApiError,
                    &format!("Error {rc} (bad UTF-{} offset)\n", U::WIDTH),
                );
            }
            _ => {
                self.cprint(Clr::ApiError, &format!("Failed: error {rc}: "));
                if !print_error_message::<U>(&mut self.out, rc, "", "", false) {
                    return false;
                }
                if (PCRE2_ERROR_UTF32_ERR2..=PCRE2_ERROR_UTF8_ERR1).contains(&rc) {
                    let startchar = self.match_data.startchar();
                    self.cprint(Clr::ApiError, &format!(" at offset {startchar}"));
                }
                self.print("\n");
            }
        }
        true
    }

    /// Shows the whole vector of offsets, `show_ovector()`.
    pub(crate) fn show_ovector(&mut self, ovector: &[usize]) {
        for (i, pair) in ovector.chunks(2).enumerate() {
            let line = match (pair[0], pair[1]) {
                (PCRE2_UNSET, PCRE2_UNSET) => "<unset>".to_string(),
                (JUNK_OFFSET, JUNK_OFFSET) => "<unchanged>".to_string(),
                (start, end) => format!("{start} {end}"),
            };
            self.print(&format!("{i:2}: {line}\n"));
        }
    }
}

/// A name in quotes, as the messages about copies and gets show it.
fn quoted(name: &[u8]) -> Vec<u8> {
    [b"\"", name, b"\""].concat()
}
