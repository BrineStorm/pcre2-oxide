//! Colour in the output, `cfprintf()`, `colour_begin()` and `colour_end()`
//! of pcre2test.c. Each piece of output that the original prints with a
//! colour is wrapped in the escape sequences of that colour when colour is
//! on for its stream.

use std::cell::Cell;

/// The colours of the original, by the kind of output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Clr {
    /// No colour, `clr_none`.
    None,
    /// An input line that is a comment.
    Comment,
    /// Another input line.
    Input,
    /// A prompt.
    Prompt,
    /// An error of the library.
    ApiError,
    /// An error of the test itself.
    TestError,
    /// Measures that have no right answer, such as times and sizes.
    Profiling,
}

impl Clr {
    fn code(self) -> Option<u8> {
        match self {
            Clr::None => None,
            Clr::Comment => Some(37),
            Clr::Input => Some(32),
            Clr::Prompt => Some(34),
            Clr::ApiError => Some(35),
            Clr::TestError => Some(31),
            Clr::Profiling => Some(36),
        }
    }
}

/// When colour is on, `--colour` and its values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColourSetting {
    Never,
    Always,
    /// On for a stream that is a terminal.
    #[default]
    Auto,
}

// Colour is on for the output file. The original keeps its colour state
// in globals too. A session sets it before it writes.
// The lint asks for the const initializer that is there already.
#[allow(clippy::missing_const_for_thread_local)]
mod output_colour {
    use std::cell::Cell;

    thread_local! {
        pub(super) static OUTPUT_COLOUR: Cell<bool> = const { Cell::new(false) };
    }
}
use output_colour::OUTPUT_COLOUR;

/// Turns colour in the output file on or off for the session of this
/// thread.
pub(crate) fn set_output_colour(on: bool) {
    OUTPUT_COLOUR.with(|colour| colour.set(on));
}

/// Whether colour is on for the output file.
pub(crate) fn output_colour() -> bool {
    OUTPUT_COLOUR.with(Cell::get)
}

/// Writes a piece of output in a colour when `on`, as `cfprintf()` does.
/// The end of a piece resets the colour even for output without one, as
/// `colour_end()` does.
pub(crate) fn coloured(out: &mut Vec<u8>, on: bool, clr: Clr, text: &[u8]) {
    coloured_with(out, on, clr, |out| out.extend_from_slice(text));
}

/// Writes output that a function produces in a colour when `on`, as the
/// original does around `pchars()` and the like.
pub(crate) fn coloured_with<T>(
    out: &mut Vec<u8>,
    on: bool,
    clr: Clr,
    write: impl FnOnce(&mut Vec<u8>) -> T,
) -> T {
    if let Some(code) = clr.code().filter(|_| on) {
        out.extend_from_slice(format!("\x1b[{code}m").as_bytes());
    }
    let result = write(out);
    if on {
        out.extend_from_slice(b"\x1b[0m");
    }
    result
}

/// Writes a piece of the output file in a colour, `cfprintf(clr, outfile)`.
pub(crate) fn cout(out: &mut Vec<u8>, clr: Clr, text: &[u8]) {
    coloured(out, output_colour(), clr, text);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colour_wraps_a_piece_of_output() {
        let mut out = Vec::new();
        coloured(&mut out, true, Clr::TestError, b"** x\n");
        coloured(&mut out, true, Clr::None, b"plain");
        coloured(&mut out, false, Clr::Input, b"y");
        coloured_with(&mut out, true, Clr::ApiError, |_| {});
        assert_eq!(out, b"\x1b[31m** x\n\x1b[0mplain\x1b[0my\x1b[35m\x1b[0m");
    }
}
