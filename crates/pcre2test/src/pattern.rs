//! Pattern lines. After `process_pattern()` in pcre2test_inc.h.

use crate::{Outcome, Session};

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

        // The rest of process_pattern() is absent so far. It starts with the
        // backslash that may follow the closing delimiter, the modifiers and
        // the compilation.
        self.not_implemented("pattern compilation");
        Ok(Outcome::Skip)
    }
}
