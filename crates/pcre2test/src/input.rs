//! Reading of input lines, after `extend_inputline()` in pcre2test.c.

/// The input contains a binary zero. The original reads lines as C strings
/// and gives up on such input.
#[derive(Debug)]
pub struct BinaryZero;

/// Splits the input into lines. A line keeps its terminating newline. The
/// last line of the input may lack one.
pub struct LineReader<'a> {
    rest: &'a [u8],
    line_number: usize,
}

impl<'a> LineReader<'a> {
    pub fn new(input: &'a [u8]) -> Self {
        LineReader {
            rest: input,
            line_number: 0,
        }
    }

    /// The 1-based number of the line returned by the last call of `next_line`.
    pub fn line_number(&self) -> usize {
        self.line_number
    }

    /// Returns the next line, or `None` at the end of the input.
    pub fn next_line(&mut self) -> Result<Option<&'a [u8]>, BinaryZero> {
        if self.rest.is_empty() {
            return Ok(None);
        }
        let len = match self.rest.iter().position(|&b| b == b'\n') {
            Some(newline) => newline + 1,
            None => self.rest.len(),
        };
        let (line, rest) = self.rest.split_at(len);
        self.rest = rest;
        self.line_number += 1;
        let Some(zero) = line.iter().position(|&b| b == 0) else {
            return Ok(Some(line));
        };
        if line.ends_with(b"\n") {
            return Err(BinaryZero);
        }
        // The original takes a last line that lacks a newline as a C string
        // without complaint, so the line stops at the zero. Nothing before
        // the zero is the end of the input.
        if zero == 0 {
            return Ok(None);
        }
        Ok(Some(&line[..zero]))
    }
}

/// `isspace()` in the C locale. Unlike `u8::is_ascii_whitespace`, it accepts
/// the vertical tab.
pub fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// Returns the line without its leading white space.
pub fn skip_space(line: &[u8]) -> &[u8] {
    let start = line
        .iter()
        .position(|&c| !is_space(c))
        .unwrap_or(line.len());
    &line[start..]
}
