//! The callout function of the driver, `callout_function()` of
//! pcre2test_inc.h. It shows each callout and can make it fail or give an
//! error, as the modifiers of the subject line ask.

use std::sync::{Arc, Mutex};

use pcre2_oxide::raw::{
    Callout, CalloutBlock, CodeUnit, PCRE2_CALLOUT_BACKTRACK, PCRE2_CALLOUT_STARTMATCH,
    PCRE2_ERROR_CALLOUT, PCRE2_UNSET,
};

use crate::info::pchars;

/// What callouts share during one match, and the output they make, which
/// the driver takes over after the match.
#[derive(Debug, Default)]
pub(crate) struct CalloutState {
    first_callout: bool,
    /// The address of the last mark that a callout showed. The original
    /// compares the pointers, so two marks with one name differ.
    last_callout_mark: Option<usize>,
    callout_count: u32,
    /// The output is dropped while a match is repeated to find a limit.
    pub silent: bool,
    pub out: Vec<u8>,
}

impl CalloutState {
    /// `reset_callout_state()`, before each match.
    pub(crate) fn reset(&mut self) {
        self.first_callout = true;
        self.last_callout_mark = None;
        self.callout_count = 0;
    }
}

/// The settings of a subject line that the callouts use.
#[derive(Debug, Clone)]
pub(crate) struct CalloutSettings<U: CodeUnit> {
    pub utf: bool,
    /// Show the captured strings.
    pub capture: bool,
    /// Show the subject and the place in the pattern.
    pub show_where: bool,
    /// Show the start of a try and the backtracks.
    pub extra: bool,
    /// A result that every callout gives, if not zero.
    pub data: i32,
    /// The callout number and the count from which a callout gives an
    /// error or fails.
    pub error: [u32; 2],
    pub fail: [u32; 2],
    /// The text of the pattern, for the item after a callout.
    pub pattern: Vec<U>,
}

/// The delimiter that ends a callout string that starts with the given
/// one, `callout_end_delims` of pcre2_tables.c.
pub(crate) fn end_delimiter(start: u8) -> u8 {
    if start == b'{' {
        b'}'
    } else {
        start
    }
}

/// Prints a string when `print` is set, and gives its printed length in
/// either case, as `pchars()` does for a missing file.
fn pchars_if<U: CodeUnit>(out: &mut Vec<u8>, text: &[U], utf: bool, print: bool) -> usize {
    if print {
        pchars(out, text, utf)
    } else {
        crate::info::pchars_plain(&mut Vec::new(), text, utf)
    }
}

/// Ends the run when a check of a callout block fails. A callout cannot
/// give up the run with its result, so this is the `ASSERT` of
/// `callout_function()` in pcre2test_inc.h.
fn check_block(holds: bool, check: &str) {
    if !holds {
        eprint!("** Invalid callout block: {check}\n** pcre2test run abandoned\n");
        std::process::exit(1);
    }
}

/// The callout function for the settings of a line.
pub(crate) fn callout_function<U: CodeUnit>(
    state: Arc<Mutex<CalloutState>>,
    settings: CalloutSettings<U>,
) -> Callout<U> {
    Arc::new(move |cb: &CalloutBlock<U>| {
        let mut guard = state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let state = &mut *guard;
        if !state.silent {
            show(state, &settings, cb);
        }

        state.first_callout = false;
        state.last_callout_mark = cb.mark.map(|mark| mark.as_ptr() as usize);
        state.callout_count += 1;

        if settings.data != 0 {
            if !state.silent {
                state
                    .out
                    .extend_from_slice(format!("Callout data = {}\n", settings.data).as_bytes());
            }
            return settings.data;
        }
        if cb.callout_number == settings.error[0] && state.callout_count >= settings.error[1] {
            return PCRE2_ERROR_CALLOUT;
        }
        if cb.callout_number == settings.fail[0] && state.callout_count >= settings.fail[1] {
            return 1;
        }
        0
    })
}

/// Shows a callout. The subject is shown at the first callout of a match,
/// for a callout with a string or with captures, and with the extra
/// output for a new try or a backtrack.
fn show<U: CodeUnit>(
    state: &mut CalloutState,
    settings: &CalloutSettings<U>,
    cb: &CalloutBlock<U>,
) {
    let utf = settings.utf;
    let out = &mut state.out;
    let mut print_subject = state.first_callout || settings.capture || cb.callout_string.is_some();
    if settings.extra {
        match cb.callout_flags {
            PCRE2_CALLOUT_BACKTRACK => {
                out.extend_from_slice(b"Backtrack\n");
                print_subject = true;
            }
            flags if flags == PCRE2_CALLOUT_STARTMATCH | PCRE2_CALLOUT_BACKTRACK => {
                out.extend_from_slice(b"Backtrack\nNo other matching paths\nNew match attempt\n");
                print_subject = true;
            }
            PCRE2_CALLOUT_STARTMATCH => {
                out.extend_from_slice(b"New match attempt\n");
                print_subject = true;
            }
            _ => {}
        }
    }

    if let Some(string) = cb.callout_string {
        let delimiter = cb.callout_string_delimiter;
        out.extend_from_slice(format!("Callout ({}): ", cb.callout_string_offset).as_bytes());
        out.push(delimiter);
        pchars(out, string, utf);
        out.push(end_delimiter(delimiter));
        if !settings.capture {
            out.push(b'\n');
        }
    }

    if settings.capture {
        if cb.callout_string.is_none() {
            out.extend_from_slice(format!("Callout {}:", cb.callout_number).as_bytes());
        }
        out.extend_from_slice(format!(" last capture = {}\n", cb.capture_last).as_bytes());
        let top = 2 * cb.capture_top as usize;
        for i in (2..top.min(cb.offset_vector.len())).step_by(2) {
            out.extend_from_slice(format!("{:2}: ", i / 2).as_bytes());
            let offset = |at| cb.offset_vector.get(at).unwrap_or(PCRE2_UNSET);
            let (start, end) = (offset(i), offset(i + 1));
            if start == PCRE2_UNSET {
                out.extend_from_slice(b"<unset>");
            } else {
                check_block(
                    start <= end && end <= cb.subject.len(),
                    "cb->offset_vector[i] <= cb->offset_vector[i + 1] && \
                     cb->offset_vector[i + 1] <= cb->subject_length",
                );
                if print_subject {
                    pchars(out, cb.subject.get(start..end).unwrap_or_default(), utf);
                }
            }
            out.push(b'\n');
        }
    }

    // The arithmetic below relies on the bounds.
    check_block(
        cb.start_match <= cb.subject.len(),
        "cb->start_match <= cb->subject_length",
    );
    check_block(
        cb.current_position <= cb.subject.len(),
        "cb->current_position <= cb->subject_length",
    );
    let unset = |at| cb.offset_vector.get(at).unwrap_or(PCRE2_UNSET) == PCRE2_UNSET;
    check_block(
        unset(0) && unset(1),
        "cb->offset_vector[0] == PCRE2_UNSET && cb->offset_vector[1] == PCRE2_UNSET",
    );

    if settings.show_where {
        if print_subject {
            out.extend_from_slice(b"--->");
        }
        let subject = cb.subject;
        let start = cb.start_match.min(subject.len());
        let pre_start = pchars_if(out, &subject[..start], utf, print_subject);
        // A lookbehind can put the position before the start of the try.
        let current = cb.current_position.max(start).min(subject.len());
        let post_start = pchars_if(out, &subject[start..current], utf, print_subject);
        pchars_if(out, &subject[current..], utf, print_subject);
        let subject_length = pchars_if(out, subject, utf, false);
        if print_subject {
            out.push(b'\n');
        }

        if cb.callout_number == 255 {
            out.extend_from_slice(format!("{:+3} ", cb.pattern_position).as_bytes());
            if cb.pattern_position > 99 {
                out.extend_from_slice(b"\n    ");
            }
        } else if settings.capture || cb.callout_string.is_some() {
            out.extend_from_slice(b"    ");
        } else {
            out.extend_from_slice(format!("{:3} ", cb.callout_number).as_bytes());
        }

        out.extend(std::iter::repeat_n(b' ', pre_start));
        out.push(b'^');
        if post_start > 0 {
            out.extend(std::iter::repeat_n(b' ', post_start - 1));
            out.push(b'^');
        }
        let gap = (subject_length + 4).saturating_sub(pre_start + post_start);
        out.extend(std::iter::repeat_n(b' ', gap));

        if cb.next_item_length != 0 {
            let item = settings
                .pattern
                .get(cb.pattern_position..cb.pattern_position + cb.next_item_length)
                .unwrap_or_default();
            pchars(out, item, utf);
        } else {
            out.extend_from_slice(b"End of pattern");
        }
        out.push(b'\n');
    }

    let mark = cb.mark.map(|mark| mark.as_ptr() as usize);
    if mark != state.last_callout_mark {
        match cb.mark {
            None => out.extend_from_slice(b"Latest Mark: <unset>\n"),
            Some(name) => {
                out.extend_from_slice(b"Latest Mark: ");
                pchars(out, name, utf);
                out.push(b'\n');
            }
        }
    }
}
