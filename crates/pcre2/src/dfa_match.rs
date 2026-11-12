//! The match of a compiled pattern by the alternative algorithm that finds
//! all the matches at a position at once, `pcre2_dfa_match()` of
//! pcre2_dfa_match.c. This part checks the arguments and tries the start
//! positions one after another. `internal` runs the pattern at one of them.

mod frame;
mod groups;
mod internal;
mod repeats;
mod single;
#[cfg(test)]
mod tests;

use crate::compile::{Code, RealCode};
use crate::consts::*;
use crate::context::MatchContext;
use crate::internal::*;
use crate::match_data::MatchData;
use crate::newline::{Newline, NLTYPE_ANY, NLTYPE_ANYCRLF, NLTYPE_FIXED};
use crate::r#match::callout::CalloutBlock;
use crate::r#match::{StartSubject, StartUnits};
use crate::utf::valid_utf;
use frame::Frame;
use groups::{RecursionInfo, RwsBlock};

/// The options that a DFA match accepts, `PUBLIC_DFA_MATCH_OPTIONS`.
const PUBLIC_DFA_MATCH_OPTIONS: u32 = PCRE2_ANCHORED
    | PCRE2_ENDANCHORED
    | PCRE2_NOTBOL
    | PCRE2_NOTEOL
    | PCRE2_NOTEMPTY
    | PCRE2_NOTEMPTY_ATSTART
    | PCRE2_NO_UTF_CHECK
    | PCRE2_PARTIAL_HARD
    | PCRE2_PARTIAL_SOFT
    | PCRE2_DFA_SHORTEST
    | PCRE2_DFA_RESTART
    | PCRE2_COPY_MATCHED_SUBJECT;

/// The number of integers that a state takes in the workspace,
/// `INTS_PER_STATEBLOCK`.
const INTS_PER_STATEBLOCK: usize = 3;

/// The data of a match that does not change from one start position to
/// the next, `dfa_match_block` of the original.
pub(crate) struct MatchBlock<'a> {
    re: &'a RealCode,
    code: &'a [u8],
    /// The subject. Its start is the start of the processed string.
    subject: &'a [u8],
    end_subject: usize,
    /// The offset at which the search started.
    start_offset: usize,
    moptions: u32,
    poptions: u32,
    utf: bool,
    utf_or_ucp: bool,
    newline: Newline,
    bsr_convention: u16,
    match_limit: u32,
    match_limit_depth: u32,
    heap_limit: u32,
    /// The heap memory that the workspaces for nested calls take in the
    /// original, in kibibytes.
    heap_used: usize,
    match_call_count: u32,
    /// The leftmost and the rightmost place that the match looked at.
    start_used_ptr: usize,
    last_used_ptr: usize,
    /// A partial match may be empty, as the pattern has a lookbehind or
    /// can match an empty string.
    allowemptypartial: bool,
    callout: Option<&'a (dyn Fn(&CalloutBlock) -> i32 + Send + Sync)>,
    /// The calls of groups that are running, the innermost one last.
    recursive: Vec<RecursionInfo>,
    /// The blocks of workspace for nested calls, as the original chains
    /// them. Only their sizes are kept, for the heap limit.
    rws: Vec<RwsBlock>,
    /// The workspaces and the vectors of offsets of nested calls.
    nested_workspace: Vec<i32>,
    nested_offsets: Vec<usize>,
    /// The frames of the calls that wait for a nested one.
    frames: Vec<Frame>,
    /// A nested call that an opcode asks for.
    call: Option<Frame>,
}

/// Matches a compiled pattern against a subject from a start offset by
/// the DFA algorithm, `pcre2_dfa_match()`. Returns the number of matches
/// whose offsets are in the vector of `match_data`, the longest first, 0
/// when they do not all fit, or a negative error code such as
/// `PCRE2_ERROR_NOMATCH`.
///
/// The workspace takes the states of the match. After a partial match it
/// has what a later call with `PCRE2_DFA_RESTART` goes on from.
pub fn dfa_match(
    code: &Code,
    subject: &[u8],
    start_offset: usize,
    options: u32,
    match_data: &mut MatchData,
    mcontext: Option<&MatchContext>,
    workspace: &mut [i32],
) -> i32 {
    let rc = run_dfa_match(
        code,
        subject,
        start_offset,
        options,
        match_data,
        mcontext,
        workspace,
    );
    match_data.rc = rc;
    rc
}

/// The body of `pcre2_dfa_match()`. Every result goes into the match data
/// as its return code.
fn run_dfa_match(
    code: &Code,
    subject: &[u8],
    start_offset: usize,
    options: u32,
    match_data: &mut MatchData,
    mcontext: Option<&MatchContext>,
    workspace: &mut [i32],
) -> i32 {
    let re = &code.re;
    let original_options = options;
    let mut options = options;
    let length = subject.len();
    let wscount = workspace.len();

    if options & !PUBLIC_DFA_MATCH_OPTIONS != 0 {
        return PCRE2_ERROR_BADOPTION;
    }
    if wscount < 20 {
        return PCRE2_ERROR_DFA_WSSIZE;
    }
    if start_offset > length {
        return PCRE2_ERROR_BADOFFSET;
    }
    let partial = options & (PCRE2_PARTIAL_HARD | PCRE2_PARTIAL_SOFT) != 0;
    if partial && (re.overall_options | options) & PCRE2_ENDANCHORED != 0 {
        return PCRE2_ERROR_BADOPTION;
    }
    if re.overall_options & PCRE2_MATCH_INVALID_UTF != 0 {
        return PCRE2_ERROR_DFA_UINVALID_UTF;
    }

    // (*NOTEMPTY) and (*NOTEMPTY_ATSTART) in the pattern set the match
    // options of the same names.
    const SET: u32 = PCRE2_NOTEMPTY_SET | PCRE2_NE_ATST_SET;
    const NOTEMPTY: u32 = PCRE2_NOTEMPTY | PCRE2_NOTEMPTY_ATSTART;
    options |= (re.flags & SET) >> (SET.trailing_zeros() - NOTEMPTY.trailing_zeros());

    // A restart goes on from the states that a partial match left in the
    // workspace. The original checks the count against the room of both
    // lists of states together. The port checks it against the room of one
    // list, where the states are, so that it never reads past the end.
    if options & PCRE2_DFA_RESTART != 0 {
        let room = (wscount - 2) / (2 * INTS_PER_STATEBLOCK);
        let count = workspace[1];
        if workspace[0] & -2 != 0 || count < 1 || count as usize > room {
            return PCRE2_ERROR_DFA_BADRESTART;
        }
    }

    let utf = re.overall_options & PCRE2_UTF != 0;
    let ucp = re.overall_options & PCRE2_UCP != 0;
    let mut start_match = start_offset;
    let end_subject = length;
    let anchored = options & (PCRE2_ANCHORED | PCRE2_DFA_RESTART) != 0
        || re.overall_options & PCRE2_ANCHORED != 0;
    let firstline = !anchored && re.overall_options & PCRE2_FIRSTLINE != 0;

    let default_context = MatchContext::default();
    let mcontext = mcontext.unwrap_or(&default_context);
    let bumpalong_limit = match mcontext.offset_limit() {
        PCRE2_UNSET => end_subject,
        _ if re.overall_options & PCRE2_USE_OFFSET_LIMIT == 0 => {
            return PCRE2_ERROR_BADOFFSETLIMIT;
        }
        limit => limit,
    };

    let fixed = |units: &[u8]| Newline {
        nltype: NLTYPE_FIXED,
        nllen: units.len(),
        nl: [units[0], units.get(1).copied().unwrap_or(0)],
    };
    let varying = |nltype| Newline {
        nltype,
        nllen: 0,
        nl: [0, 0],
    };
    let newline = match u32::from(re.newline_convention) {
        PCRE2_NEWLINE_CR => fixed(b"\r"),
        PCRE2_NEWLINE_LF => fixed(b"\n"),
        PCRE2_NEWLINE_NUL => fixed(b"\0"),
        PCRE2_NEWLINE_CRLF => fixed(b"\r\n"),
        PCRE2_NEWLINE_ANY => varying(NLTYPE_ANY),
        PCRE2_NEWLINE_ANYCRLF => varying(NLTYPE_ANYCRLF),
        _ => return PCRE2_ERROR_INTERNAL,
    };

    // A UTF subject is checked from the start offset, less the longest
    // lookbehind, to its end.
    if utf && options & PCRE2_NO_UTF_CHECK == 0 {
        let mut check_subject = start_match;
        if start_offset > 0 {
            if start_match < end_subject && subject[start_match] & 0xc0 == 0x80 {
                return PCRE2_ERROR_BADUTFOFFSET;
            }
            for _ in 0..re.max_lookbehind {
                if check_subject == 0 {
                    break;
                }
                check_subject -= 1;
                while check_subject > 0 && subject[check_subject] & 0xc0 == 0x80 {
                    check_subject -= 1;
                }
            }
        }
        if let Err(error) = valid_utf(&subject[check_subject..]) {
            match_data.startchar = check_subject + error.offset;
            return error.code;
        }
    }

    let units = StartUnits::of(re, utf, ucp);
    match_data.mark = None;
    match_data.matched_by_dfa = true;
    match_data.options = original_options;

    let mut mb = MatchBlock {
        re,
        code: &re.code,
        subject,
        end_subject,
        start_offset,
        moptions: options,
        poptions: re.overall_options,
        utf,
        utf_or_ucp: utf || ucp,
        newline,
        bsr_convention: re.bsr_convention,
        match_limit: mcontext.match_limit().min(re.limit_match),
        match_limit_depth: mcontext.depth_limit().min(re.limit_depth),
        heap_limit: mcontext.heap_limit().min(re.limit_heap),
        heap_used: 0,
        match_call_count: 0,
        start_used_ptr: start_match,
        last_used_ptr: start_match,
        allowemptypartial: re.max_lookbehind > 0 || re.flags & PCRE2_MATCH_EMPTY != 0,
        callout: mcontext.callout(),
        recursive: Vec::new(),
        rws: vec![RwsBlock::base()],
        nested_workspace: Vec::new(),
        nested_offsets: Vec::new(),
        frames: Vec::new(),
        call: None,
    };
    let at = StartSubject {
        re,
        subject,
        end_subject,
        utf,
        partial,
        newline,
    };
    let offsetcount = 2 * usize::from(match_data.oveccount);

    // The start positions are tried one after another. The optimizations
    // of the start skip the ones where no match can begin. A restart has
    // none of them.
    let mut req_cu_ptr = None;
    loop {
        if re.optimization_flags & PCRE2_OPTIM_START_OPTIMIZE != 0
            && options & PCRE2_DFA_RESTART == 0
        {
            match units.skip(&at, start_match, start_offset, anchored, firstline) {
                Some(next) => start_match = next,
                None => break,
            }
            if !partial && !units.may_match(&at, start_match, anchored, &mut req_cu_ptr) {
                break;
            }
        }
        if start_match > bumpalong_limit {
            break;
        }

        mb.start_used_ptr = start_match;
        mb.last_used_ptr = start_match;
        mb.recursive.clear();
        let rc = mb.internal_dfa_match(
            start_match,
            start_offset,
            &mut match_data.ovector[..offsetcount],
            workspace,
        );

        // Anything but a failure ends the search, and so does a failure
        // of an anchored match.
        if rc != PCRE2_ERROR_NOMATCH || anchored {
            if rc == PCRE2_ERROR_NOMATCH {
                break;
            }
            if rc == PCRE2_ERROR_PARTIAL {
                match_data.ovector[0] = start_match;
                match_data.ovector[1] = end_subject;
            }
            if rc >= 0 || rc == PCRE2_ERROR_PARTIAL {
                match_data.subject_length = length;
                match_data.start_offset = start_offset;
                match_data.leftchar = mb.start_used_ptr;
                match_data.rightchar = mb.last_used_ptr;
                match_data.startchar = start_match;
            }
            return rc;
        }

        // With PCRE2_FIRSTLINE a match must start in the first line.
        if firstline && newline.at(subject, start_match, utf).is_some() {
            break;
        }
        start_match += 1;
        if utf {
            while start_match < end_subject && subject[start_match] & 0xc0 == 0x80 {
                start_match += 1;
            }
        }
        if start_match > end_subject {
            break;
        }

        // A start after CR goes past the LF of a CRLF, unless the pattern
        // has an explicit CR or LF.
        if subject[start_match - 1] == b'\r'
            && start_match < end_subject
            && subject[start_match] == b'\n'
            && re.flags & PCRE2_HASCRORLF == 0
            && (newline.nltype == NLTYPE_ANY
                || newline.nltype == NLTYPE_ANYCRLF
                || newline.nllen == 2)
        {
            start_match += 1;
        }
    }

    match_data.subject_length = length;
    match_data.start_offset = start_offset;
    PCRE2_ERROR_NOMATCH
}
