//! Tests of the DFA matcher. The expected values come from the library of
//! the original.

use super::*;
use crate::compile::compile;

/// The result of a DFA match: the return code and the offsets of the
/// matches, or of the part that a partial match has.
type Found = (i32, Vec<usize>);

/// What a test can set for a match.
struct Run<'a> {
    compile_options: u32,
    options: u32,
    offset: usize,
    pairs: u32,
    context: Option<&'a MatchContext>,
}

impl Default for Run<'_> {
    fn default() -> Self {
        Run {
            compile_options: 0,
            options: 0,
            offset: 0,
            pairs: 10,
            context: None,
        }
    }
}

impl Run<'_> {
    fn found_in(&self, pattern: &[u8], subject: &[u8], workspace: &mut [i32]) -> Found {
        let code = compile(pattern, self.compile_options, None).unwrap();
        let mut data = MatchData::new(self.pairs);
        let rc = dfa_match(
            &code,
            subject,
            self.offset,
            self.options,
            &mut data,
            self.context,
            workspace,
        );
        let pairs = match rc {
            PCRE2_ERROR_PARTIAL => 1,
            0 => self.pairs as usize,
            rc => usize::try_from(rc).unwrap_or(0),
        };
        (rc, data.ovector()[..2 * pairs].to_vec())
    }

    fn found(&self, pattern: &[u8], subject: &[u8]) -> Found {
        self.found_in(pattern, subject, &mut [0; 1000])
    }
}

fn found(pattern: &[u8], subject: &[u8]) -> Found {
    Run::default().found(pattern, subject)
}

fn with_options(options: u32) -> Run<'static> {
    Run {
        options,
        ..Run::default()
    }
}

fn compiled_with(compile_options: u32) -> Run<'static> {
    Run {
        compile_options,
        ..Run::default()
    }
}

fn failed(rc: i32) -> Found {
    (rc, vec![])
}

#[test]
fn arguments_are_checked_like_in_the_original() {
    let rc = |run: Run, workspace: &mut [i32]| run.found_in(b"", b"ab", workspace).0;
    let mut workspace = [0; 1000];
    assert_eq!(
        rc(with_options(PCRE2_NO_JIT), &mut workspace),
        PCRE2_ERROR_BADOPTION
    );
    assert_eq!(rc(Run::default(), &mut [0; 19]), PCRE2_ERROR_DFA_WSSIZE);
    let beyond = Run {
        offset: 3,
        ..Run::default()
    };
    assert_eq!(rc(beyond, &mut workspace), PCRE2_ERROR_BADOFFSET);
    assert_eq!(
        rc(
            with_options(PCRE2_PARTIAL_SOFT | PCRE2_ENDANCHORED),
            &mut workspace
        ),
        PCRE2_ERROR_BADOPTION
    );
    assert_eq!(
        rc(compiled_with(PCRE2_MATCH_INVALID_UTF), &mut workspace),
        PCRE2_ERROR_DFA_UINVALID_UTF
    );

    // An offset limit needs the option of the pattern for it.
    let mut context = MatchContext::new();
    context.set_offset_limit(1);
    let limited = Run {
        context: Some(&context),
        ..Run::default()
    };
    assert_eq!(rc(limited, &mut workspace), PCRE2_ERROR_BADOFFSETLIMIT);

    // A restart needs the workspace of a partial match.
    for (which, count) in [(-1, 1), (2, 1), (0, 0), (1, 167)] {
        workspace[0] = which;
        workspace[1] = count;
        assert_eq!(
            rc(with_options(PCRE2_DFA_RESTART), &mut workspace),
            PCRE2_ERROR_DFA_BADRESTART
        );
    }

    // A subject in UTF-8 is checked, and so is the offset into it.
    let utf = |offset| Run {
        compile_options: PCRE2_UTF,
        offset,
        ..Run::default()
    };
    assert_eq!(utf(0).found(b"", b"a\xc3"), failed(PCRE2_ERROR_UTF8_ERR1));
    assert_eq!(
        utf(2).found(b"", b"a\xc3\xa9"),
        failed(PCRE2_ERROR_BADUTFOFFSET)
    );
}

#[test]
fn groups_and_anchors_match_like_the_original() {
    assert_eq!(found(b"", b"abc"), (1, vec![0, 0]));
    assert_eq!(found(b"^$", b""), (1, vec![0, 0]));
    assert_eq!(found(b"^$", b"a"), failed(PCRE2_ERROR_NOMATCH));
    assert_eq!(found(b"(|)", b"ab"), (1, vec![0, 0]));
    assert_eq!(found(b"\\A\\z", b""), (1, vec![0, 0]));
    assert_eq!(found(b"\\Z", b"ab\n"), (1, vec![2, 2]));
    assert_eq!(found(b"\\z", b"ab\n"), (1, vec![3, 3]));

    let multiline = compiled_with(PCRE2_MULTILINE);
    assert_eq!(multiline.found(b"$", b"a\nb"), (1, vec![1, 1]));
    let from_one = |compile_options| Run {
        compile_options,
        offset: 1,
        ..Run::default()
    };
    assert_eq!(
        from_one(PCRE2_MULTILINE).found(b"^", b"a\nb"),
        (1, vec![2, 2])
    );
    assert_eq!(from_one(0).found(b"\\G", b"ab"), (1, vec![1, 1]));

    // An empty match can be refused, everywhere or at the start.
    assert_eq!(
        with_options(PCRE2_NOTEMPTY).found(b"", b"ab"),
        failed(PCRE2_ERROR_NOMATCH)
    );
    assert_eq!(
        with_options(PCRE2_NOTEMPTY_ATSTART).found(b"", b"ab"),
        (1, vec![1, 1])
    );

    // The same end of a match is found once.
    let one_pair = Run {
        pairs: 1,
        ..Run::default()
    };
    assert_eq!(one_pair.found(b"(?:|(?:|))", b"x"), (1, vec![0, 0]));
}
