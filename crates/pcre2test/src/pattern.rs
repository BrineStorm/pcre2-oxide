//! Pattern lines. After `process_pattern()` in pcre2test_inc.h.

use crate::modifiers::{
    show_controls, Ctx, CONVERT_UNSET, CTL_EXPAND, CTL_HEXPAT, CTL_JITFAST, CTL_JITVERIFY,
    CTL_POSIX, CTL_PUSH, CTL_PUSHCOPY, CTL_PUSHTABLESCOPY, CTL_UTF8_INPUT, JIT_DEFAULT,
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
        // pattern, which then ends with a backslash. The modifiers follow.
        let mut modifiers_start = end + 1;
        if self.buffer.get(modifiers_start) == Some(&b'\\') {
            modifiers_start += 1;
        }
        let modifiers = self.buffer[modifiers_start..].to_vec();
        if !self.decode_modifiers(&modifiers, Ctx::Pat) {
            return Ok(Outcome::Skip);
        }

        let control = self.pat_patctl.shared.control;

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

        // The rest of process_pattern() is absent so far. It goes on with
        // the hex and expand forms of the pattern and the compilation.
        self.not_implemented("pattern compilation");
        Ok(Outcome::Skip)
    }
}

#[cfg(test)]
mod tests {
    use pcre2_rs::{PCRE2_NEWLINE_CR, PCRE2_NEWLINE_LF};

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
}
