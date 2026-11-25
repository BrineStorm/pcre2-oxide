//! The parts of the C library that the driver takes through the C interface
//! of the port: the tables of a locale, the unit tests, the terminal and the
//! texts of errors of `fopen()`. The C interface follows the 64-bit
//! little-endian build of the original, so on other targets the driver has
//! stand-ins over `std`. They know only the C locale and have no unit
//! tests, and the test files of the original skip what needs another locale.

#[cfg(all(target_pointer_width = "64", target_endian = "little"))]
pub use pcre2_oxide_sys::{
    ansi_argument, c_isatty, c_stdin_line, c_write_stdout, fopen_error, set_stack_size,
    tables_for_locale, unittest,
};

#[cfg(not(all(target_pointer_width = "64", target_endian = "little")))]
pub use stand_in::*;

#[cfg(not(all(target_pointer_width = "64", target_endian = "little")))]
mod stand_in {
    use pcre2_oxide::raw::internal::TABLES_LENGTH;
    use std::ffi::OsStr;
    use std::io::{BufRead, IsTerminal};
    use std::path::Path;

    /// The bytes of an argument as the program got them.
    pub fn ansi_argument(arg: &OsStr) -> Vec<u8> {
        arg.as_encoded_bytes().to_vec()
    }

    /// Whether one of the standard streams, 0 to 2, is a terminal.
    pub fn c_isatty(fd: i32) -> bool {
        match fd {
            0 => std::io::stdin().is_terminal(),
            1 => std::io::stdout().is_terminal(),
            2 => std::io::stderr().is_terminal(),
            _ => false,
        }
    }

    /// A line of the standard input with its newline. Nothing at the end.
    pub fn c_stdin_line() -> Option<Vec<u8>> {
        let mut line = Vec::new();
        match std::io::stdin().lock().read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(line),
        }
    }

    /// The C library is not at hand, so the caller writes through `std`.
    pub fn c_write_stdout(_bytes: &[u8]) -> bool {
        false
    }

    /// The text of the error of the system when the file cannot be opened,
    /// without the number that `std` adds to it.
    pub fn fopen_error(path: &Path, write: bool) -> Option<String> {
        let opened = if write {
            std::fs::File::create(path)
        } else {
            std::fs::File::open(path)
        };
        let error = opened.err()?;
        let text = error.to_string();
        Some(match text.find(" (os error ") {
            Some(end) => text[..end].to_string(),
            None => text,
        })
    }

    /// The tables of the C locale, which `pcre2_maketables()` of the
    /// original builds there. No other locale is known.
    pub fn tables_for_locale(name: &[u8]) -> Option<[u8; TABLES_LENGTH]> {
        matches!(name, b"C" | b"POSIX").then(pcre2_oxide::raw::maketables)
    }

    /// `-S`, which needs `setrlimit()` through the C interface.
    pub fn set_stack_size(_mib: u64) -> Result<(), String> {
        Err("-S is not supported on this OS".into())
    }

    /// The unit tests of the original run through the C interface.
    pub fn unittest(_width: u32) -> Result<(), &'static str> {
        Err("the C interface, which this target lacks")
    }
}
