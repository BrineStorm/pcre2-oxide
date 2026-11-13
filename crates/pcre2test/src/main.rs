//! The test program, with the command line of pcre2test. See `cli.rs`.

#![forbid(unsafe_code)]

use std::io::{IsTerminal, Read, Write};
use std::path::Path;
use std::process::ExitCode;

use pcre2test::cli::{self, Streams};

/// The streams and files of the system, with the modes of the C library
/// that the original uses on Windows: the input in text mode, the standard
/// output in binary mode and the standard error stream in text mode.
struct System;

impl Streams for System {
    fn read_stdin(&mut self) -> std::io::Result<Vec<u8>> {
        let mut input = Vec::new();
        std::io::stdin().read_to_end(&mut input)?;
        Ok(cli::read_mode(input))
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
        std::fs::read(path).map(cli::read_mode)
    }

    fn write_file(&mut self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        std::fs::write(path, bytes)
    }
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    ExitCode::from(cli::main_with(&args, &mut System))
}
