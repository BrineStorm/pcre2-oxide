//! The test program, with the command line of pcre2test. See `cli.rs`.

#![forbid(unsafe_code)]

use std::io::{Read, Write};
use std::path::Path;
use std::process::ExitCode;

use pcre2test::cli::{self, Streams};

/// The streams and files of the system. The standard error stream has the
/// text mode of the C library on Windows, as in the original. A terminal is
/// one for `isatty()` of the C library, and it is read and written through
/// the C library, so that its bytes are those of the code page of the
/// console, as for the original.
struct System;

impl Streams for System {
    fn read_stdin(&mut self) -> std::io::Result<Vec<u8>> {
        let mut input = Vec::new();
        std::io::stdin().read_to_end(&mut input)?;
        Ok(input)
    }

    fn stdout(&mut self, bytes: &[u8]) {
        // Each piece goes out at once, as the original flushes its output
        // after each line and writes its prompts to a terminal. A failed
        // write to a closed pipe is no reason to complain.
        if pcre2_oxide_sys::c_isatty(1) && pcre2_oxide_sys::c_write_stdout(bytes) {
            return;
        }
        let mut stdout = std::io::stdout().lock();
        let _ = stdout.write_all(bytes).and_then(|()| stdout.flush());
    }

    fn stderr(&mut self, bytes: &[u8]) {
        let _ = std::io::stderr().write_all(&cli::error_mode(bytes));
    }

    fn open_error(&mut self, path: &Path, write: bool) -> Option<String> {
        pcre2_oxide_sys::fopen_error(path, write)
    }

    fn read_file(&mut self, path: &Path) -> std::io::Result<Vec<u8>> {
        std::fs::read(path)
    }

    fn write_file(&mut self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        std::fs::write(path, bytes)
    }

    fn stdout_is_terminal(&mut self) -> bool {
        pcre2_oxide_sys::c_isatty(1)
    }

    fn stderr_is_terminal(&mut self) -> bool {
        pcre2_oxide_sys::c_isatty(2)
    }

    fn arg_text(&mut self, arg: &std::ffi::OsString) -> Vec<u8> {
        pcre2_oxide_sys::ansi_argument(arg)
    }

    fn no_color(&mut self) -> bool {
        std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty())
    }

    fn stdin_lines(&mut self) -> (pcre2test::LineSource<'static>, bool) {
        if pcre2_oxide_sys::c_isatty(0) {
            return (Box::new(pcre2_oxide_sys::c_stdin_line), true);
        }
        (cli::lines_of(std::io::stdin().lock()), false)
    }
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    ExitCode::from(cli::main_with(&args, &mut System))
}
