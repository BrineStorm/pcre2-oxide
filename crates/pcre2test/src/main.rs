//! The test program, with the command line of pcre2test. See `cli.rs`.

#![forbid(unsafe_code)]

use std::io::{IsTerminal, Read, Write};
use std::path::Path;
use std::process::ExitCode;

use pcre2test::cli::{self, Streams};

/// The streams and files of the system. The standard error stream has the
/// text mode of the C library on Windows, as in the original.
struct System;

impl Streams for System {
    fn read_stdin(&mut self) -> std::io::Result<Vec<u8>> {
        let mut input = Vec::new();
        std::io::stdin().read_to_end(&mut input)?;
        Ok(input)
    }

    fn stdout(&mut self, bytes: &[u8]) {
        let stdout = std::io::stdout();
        // A Windows console rejects bytes outside UTF-8, and test output
        // contains such bytes. A failed write to a closed pipe is no
        // reason to complain.
        let _ = if stdout.is_terminal() {
            stdout
                .lock()
                .write_all(String::from_utf8_lossy(bytes).as_bytes())
        } else {
            stdout.lock().write_all(bytes)
        };
    }

    fn stderr(&mut self, bytes: &[u8]) {
        let _ = std::io::stderr().write_all(&cli::error_mode(bytes));
    }

    fn open_error(&mut self, path: &Path, write: bool) -> Option<String> {
        pcre2_capi::fopen_error(path, write)
    }

    fn read_file(&mut self, path: &Path) -> std::io::Result<Vec<u8>> {
        std::fs::read(path)
    }

    fn write_file(&mut self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        std::fs::write(path, bytes)
    }

    fn stdout_is_terminal(&mut self) -> bool {
        std::io::stdout().is_terminal()
    }

    fn stderr_is_terminal(&mut self) -> bool {
        std::io::stderr().is_terminal()
    }

    fn arg_text(&mut self, arg: &std::ffi::OsString) -> Vec<u8> {
        pcre2_capi::ansi_argument(arg)
    }

    fn no_color(&mut self) -> bool {
        std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty())
    }

    fn stdin_lines(&mut self) -> (pcre2test::LineSource<'static>, bool) {
        let stdin = std::io::stdin();
        let at_terminal = stdin.is_terminal();
        (cli::lines_of(stdin.lock()), at_terminal)
    }
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    ExitCode::from(cli::main_with(&args, &mut System))
}
