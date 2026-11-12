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

#[test]
fn all_matches_at_a_position_are_found_the_longest_first() {
    let plain = compiled_with(PCRE2_NO_AUTO_POSSESS);
    assert_eq!(
        plain.found(b"a*", b"aaa"),
        (4, vec![0, 3, 0, 2, 0, 1, 0, 0])
    );
    assert_eq!(
        plain.found(b"[a-c]{2,3}x?", b"abcx"),
        (3, vec![0, 4, 0, 3, 0, 2])
    );

    // A vector that is too small has the longest matches.
    let three_pairs = Run {
        pairs: 3,
        ..compiled_with(PCRE2_NO_AUTO_POSSESS)
    };
    assert_eq!(
        three_pairs.found(b"a*", b"aaaa"),
        (0, vec![0, 4, 0, 3, 0, 2])
    );

    // The shortest match ends the search.
    let shortest = Run {
        options: PCRE2_DFA_SHORTEST,
        ..compiled_with(PCRE2_NO_AUTO_POSSESS)
    };
    assert_eq!(shortest.found(b"a*", b"aaaa"), (1, vec![0, 0]));
}

#[test]
fn characters_types_and_classes_match_like_the_original() {
    assert_eq!(found(b"(?i)k+", b"Kk"), (1, vec![0, 2]));
    assert_eq!(found(b"\\w+\\s\\d", b"ab 1"), (1, vec![0, 4]));
    assert_eq!(found(b"a\\Rb", b"a\r\nb"), (1, vec![0, 4]));
    assert_eq!(found(b"a\\Cb", b"axb"), (1, vec![0, 3]));
    assert_eq!(
        compiled_with(PCRE2_DOTALL).found(b"a.b", b"a\r\nb"),
        failed(PCRE2_ERROR_NOMATCH)
    );

    let utf = compiled_with(PCRE2_UTF);
    assert_eq!(
        utf.found(b"\\X\\X", "e\u{301}a".as_bytes()),
        (1, vec![0, 4])
    );
    assert_eq!(
        utf.found(b"\\p{Lu}+", "a\u{c9}\u{c0}b".as_bytes()),
        (1, vec![1, 5])
    );
}

#[test]
fn items_without_support_are_errors() {
    assert_eq!(found(b"(a)\\1", b"aa"), failed(PCRE2_ERROR_DFA_UITEM));
    assert_eq!(found(b"a(*THEN)b", b"ab"), failed(PCRE2_ERROR_DFA_UITEM));
}

#[test]
fn partial_matches_go_on_in_a_restart() {
    let code = compile(b"abc\\d+", 0, None).unwrap();
    let mut data = MatchData::new(10);
    let mut workspace = [0; 1000];
    let mut run = |subject: &[u8], options| {
        let rc = dfa_match(&code, subject, 0, options, &mut data, None, &mut workspace);
        (rc, data.ovector()[..2].to_vec())
    };
    assert_eq!(
        run(b"xabc12", PCRE2_PARTIAL_HARD),
        (PCRE2_ERROR_PARTIAL, vec![1, 6])
    );
    assert_eq!(run(b"3x", PCRE2_DFA_RESTART), (1, vec![0, 1]));

    // A soft partial match prefers a complete one.
    assert_eq!(run(b"xabc12", PCRE2_PARTIAL_SOFT), (1, vec![1, 6]));

    // The first half of a newline of two at the end of the subject is a
    // partial match.
    let hard = with_options(PCRE2_PARTIAL_HARD);
    assert_eq!(hard.found(b"abc$", b"abc\r"), failed(PCRE2_ERROR_NOMATCH));
    assert_eq!(
        hard.found(b"(*CRLF)abc$", b"abc\r"),
        (PCRE2_ERROR_PARTIAL, vec![0, 4])
    );
    assert_eq!(
        hard.found(b"(*CRLF)a.", b"a\r"),
        (PCRE2_ERROR_PARTIAL, vec![0, 2])
    );
}

#[test]
fn small_workspace_is_an_error() {
    let run = compiled_with(PCRE2_NO_START_OPTIMIZE);
    let mut workspace = [0; 20];
    assert_eq!(
        run.found_in(b"a|b|c|d", b"d", &mut workspace),
        failed(PCRE2_ERROR_DFA_WSSIZE)
    );
    assert_eq!(
        run.found_in(b"a|b|c", b"c", &mut workspace),
        (1, vec![0, 1])
    );
}

#[test]
fn damaged_workspace_of_a_restart_does_not_panic() {
    // The states of a restart come from the caller. Whatever they are,
    // the match ends with some result.
    let patterns: [(u32, &[u8]); 4] = [
        (0, b"abc\\d+(?=x)|[a-z]{2,}z"),
        (PCRE2_UTF, b"(?>a+)(b|c)*+\\X\\R"),
        (0, b"^(a(?1)?b)$|(?(?=a)b|c)"),
        (PCRE2_UTF, b"z{3,5}\\p{L}+?"),
    ];
    let mut seed = 0x2545_f491_u32;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for (options, pattern) in patterns {
        let code = compile(pattern, options, None).unwrap();
        let length = code.re.code.len() as u32;
        let mut data = MatchData::new(4);
        for round in 0..2000 {
            let mut workspace = [0; 200];
            for unit in workspace.iter_mut() {
                // Offsets inside the code, around it and far from it.
                let value = next();
                *unit = match value % 8 {
                    0 => value as i32,
                    1 => -((value >> 8) % (length + 4)).cast_signed(),
                    2 => i32::MIN + (value % 3).cast_signed(),
                    _ => ((value >> 8) % (length + 4)).cast_signed(),
                };
            }
            workspace[0] = round & 1;
            workspace[1] = 1 + (next() % 33).cast_signed();
            let partial = if round & 2 == 0 {
                0
            } else {
                PCRE2_PARTIAL_HARD
            };
            let options = PCRE2_DFA_RESTART | partial;
            dfa_match(
                &code,
                b"ab1\r\nzzab",
                0,
                options,
                &mut data,
                None,
                &mut workspace,
            );
        }
    }
}
