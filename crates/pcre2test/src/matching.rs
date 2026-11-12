//! Matching a subject line and showing the result. After the second half of
//! `process_data()` in pcre2test_inc.h, from the setup of the match data to
//! the end of the loop for global matching.

use pcre2_rs::internal::ERROR_MATCH_NOT_IMPLEMENTED;
use pcre2_rs::{
    match_pattern, next_match, MatchData, PCRE2_ERROR_BADUTFOFFSET, PCRE2_ERROR_NOMATCH,
    PCRE2_ERROR_NULL, PCRE2_ERROR_PARTIAL, PCRE2_ERROR_UTF32_ERR2, PCRE2_ERROR_UTF8_ERR1,
    PCRE2_UNSET,
};

use crate::errors::print_error_message;
use crate::info::pchars;
use crate::modifiers::*;
use crate::{Outcome, Session};

/// The value that an offset keeps when a match does not set it,
/// `JUNK_OFFSET`.
const JUNK_OFFSET: usize = 0xdead_beef;

/// A part of the subject, or nothing for offsets that do not make one.
fn part(text: &[u8], start: usize, end: usize) -> &[u8] {
    text.get(start..end).unwrap_or_default()
}

impl Session<'_> {
    /// Matches the pattern against a subject, as often as a global match
    /// asks, and shows the results.
    pub(crate) fn match_subject(&mut self, subject: &[u8], utf: bool) -> Outcome {
        // A session without a compiled pattern, which only tests make, has
        // nothing to match.
        let Some(code) = self.compiled_code.clone() else {
            self.not_implemented("matching");
            return Outcome::Ok;
        };
        let control = self.dat_datctl.shared.control;
        let control2 = self.dat_datctl.shared.control2;

        if self.dat_datctl.startend[0] != CFORE_UNSET {
            self.print("** \\=posix_startend ignored for non-POSIX matching\n");
        }
        if control & CTL_MEMORY != 0 {
            self.not_implemented("memory");
            return Outcome::Ok;
        }

        // An ovector count of zero asks for a block that fits the pattern.
        // A smaller count than before uses the old block.
        let wanted = self.dat_datctl.oveccount;
        if wanted == 0 {
            self.match_data = MatchData::from_pattern(&code);
            self.max_oveccount = self.match_data.ovector_count();
        } else if wanted <= self.max_oveccount {
            self.match_data.set_ovector_count(wanted);
        } else {
            self.max_oveccount = wanted;
            self.match_data = MatchData::new(wanted);
        }
        let oveccount = self.match_data.ovector_count() as usize;

        if self.dat_datctl.shared.replacement.is_some()
            && control & CTL_DFA != 0
            && control2 & CTL2_SUBSTITUTE_MATCHED == 0
        {
            self.print("** Ignored for DFA matching: replace\n");
            self.dat_datctl.shared.replacement = None;
        }
        if self.dat_datctl.shared.replacement.is_some() {
            self.not_implemented("substitution");
            return Outcome::Ok;
        }
        if control & CTL_DFA != 0 {
            self.not_implemented("DFA matching");
            return Outcome::Ok;
        }
        if control & (CTL_FINDLIMITS | CTL_FINDLIMITS_NOHEAP) != 0 {
            self.not_implemented("find_limits");
            return Outcome::Ok;
        }
        if self.dat_datctl.copy_numbers[0] >= 0
            || self.dat_datctl.copy_names[0] != 0
            || self.dat_datctl.get_numbers[0] >= 0
            || self.dat_datctl.get_names[0] != 0
            || control & CTL_GETALL != 0
        {
            self.not_implemented("copy and get");
            return Outcome::Ok;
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
                let end = text.iter().position(|&c| c == 0).unwrap_or(ulen);
                &text[..end]
            } else {
                text
            };

            self.match_data.fill_ovector(JUNK_OFFSET);
            let context = (control & CTL_NULLCONTEXT == 0).then_some(&self.dat_context);
            let mut capcount = if control2 & CTL2_NULL_SUBJECT != 0 && !matched_text.is_empty() {
                // A missing subject is an empty one only with a length of
                // zero.
                PCRE2_ERROR_NULL
            } else {
                match_pattern(
                    &code,
                    matched_text,
                    offset,
                    options | g_notempty,
                    &mut self.match_data,
                    context,
                )
            };
            if capcount == ERROR_MATCH_NOT_IMPLEMENTED {
                self.not_implemented("matching");
                return Outcome::Ok;
            }
            if capcount == 0 {
                self.print("Matched, but too many substrings\n");
                capcount = oveccount as i32;
            }

            if capcount >= 0 {
                if capcount as usize > oveccount {
                    self.print(&format!(
                        "** PCRE2 error: returned count {capcount} is too big for ovector count \
                         {oveccount}\n"
                    ));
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
                    self.print("global repeat returned the same match as previous\n");
                } else {
                    let progress = base + end > ovecsave.1
                        || (end == start && ovecsave.1 != ovecsave.0 && base + end == ovecsave.1);
                    if gmatched > 0 && well_behaved && !progress {
                        self.print("** PCRE2 error: global repeat did not make progress\n");
                        return Outcome::Abend;
                    }
                    ovecsave = (base + start, base + end);
                    if let Err(outcome) =
                        self.show_match(text, &ovector, capcount, maxcapcount, utf)
                    {
                        return outcome;
                    }
                }
            } else if capcount == PCRE2_ERROR_PARTIAL {
                let ovector = self.match_data.ovector().to_vec();
                self.show_partial(text, &ovector, utf);
                if control2 & CTL2_ALLVECTOR != 0 {
                    self.show_ovector(&ovector);
                }
                break;
            } else {
                if !self.show_failure(capcount, gmatched, utf) {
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

        if control2 & CTL2_HEAPFRAMES_SIZE != 0 {
            let size = self.match_data.heapframes_size();
            self.print(&format!("Heapframes size in match_data: {size}\n"));
        }
        Outcome::Ok
    }

    /// Shows the captured strings of a match and its mark.
    fn show_match(
        &mut self,
        text: &[u8],
        ovector: &[usize],
        capcount: i32,
        maxcapcount: usize,
        utf: bool,
    ) -> Result<(), Outcome> {
        let control = self.dat_datctl.shared.control;
        let control2 = self.dat_datctl.shared.control2;
        let oveccount = ovector.len() / 2;
        let mut count = capcount as usize;
        if control & CTL_ALLCAPTURES != 0 {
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
                self.print(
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
                if i >= 2 * maxcapcount + 2 && start == JUNK_OFFSET && end == JUNK_OFFSET {
                    self.print("<unchanged>\n");
                } else {
                    self.print(&format!(
                        "** ERROR: bad value(s) for offset(s): {start:#x} {end:#x}\n"
                    ));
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
            if let Some(mark) = self.match_data.mark().map(<[u8]>::to_vec) {
                self.print("MK: ");
                pchars(&mut self.out, &mark, utf);
                self.print("\n");
            }
        }
        Ok(())
    }

    /// Shows the string of the whole match, with the characters around it
    /// that the match looked at or with the start that `\K` moved.
    fn show_matched_string(&mut self, text: &[u8], start: usize, end: usize, utf: bool) {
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
    fn show_partial(&mut self, text: &[u8], ovector: &[usize], utf: bool) {
        let control = self.dat_datctl.shared.control;
        let leftchar = if control & CTL_ALLUSEDTEXT != 0 {
            self.match_data.leftchar()
        } else {
            ovector[0]
        };
        self.print("Partial match");
        let mut rubric = 0;
        if control & CTL_MARK != 0 {
            if let Some(mark) = self.match_data.mark().map(<[u8]>::to_vec) {
                self.print(", mark=");
                rubric = pchars(&mut self.out, &mark, utf) + 7;
            }
        }
        self.print(": ");
        rubric += 15;

        let back = pchars(&mut self.out, part(text, leftchar, ovector[0]), utf);
        pchars(&mut self.out, part(text, ovector[0], ovector[1]), utf);
        self.print("\n");
        if back != 0 {
            let marks = format!("{}{}\n", " ".repeat(rubric), "<".repeat(back));
            self.print(&marks);
        }
        if text.len() != ovector[1] {
            self.print(&format!(
                "** ovector[1] is not equal to the subject length: {} != {}\n",
                ovector[1],
                text.len()
            ));
        }
    }

    /// Shows a failed match. Returns false when the error has no message.
    fn show_failure(&mut self, rc: i32, gmatched: usize, utf: bool) -> bool {
        let control = self.dat_datctl.shared.control;
        match rc {
            PCRE2_ERROR_NOMATCH => {
                // A global match shows nothing after its first match.
                if gmatched == 0 {
                    self.print("No match");
                    if control & CTL_MARK != 0 {
                        if let Some(mark) = self.match_data.mark().map(<[u8]>::to_vec) {
                            self.print(", mark = ");
                            pchars(&mut self.out, &mark, utf);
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
                self.print(&format!("Error {rc} (bad UTF-8 offset)\n"));
            }
            _ => {
                self.print(&format!("Failed: error {rc}: "));
                if !print_error_message(&mut self.out, rc, "", "", false) {
                    return false;
                }
                if (PCRE2_ERROR_UTF32_ERR2..=PCRE2_ERROR_UTF8_ERR1).contains(&rc) {
                    let startchar = self.match_data.startchar();
                    self.print(&format!(" at offset {startchar}"));
                }
                self.print("\n");
            }
        }
        true
    }

    /// Shows the whole vector of offsets, `show_ovector()`.
    fn show_ovector(&mut self, ovector: &[usize]) {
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
