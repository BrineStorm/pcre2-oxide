//! Command line of the test driver.
//!
//! `pcre2test [-q] [input [output]]` reads the input file, or the standard
//! input for `-` or no name, and writes to the output file or the standard
//! output.

#![forbid(unsafe_code)]

use std::ffi::OsString;
use std::io::{IsTerminal, Read, Write};
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut files: Vec<OsString> = Vec::new();
    for argument in std::env::args_os().skip(1) {
        match argument.to_str() {
            // The driver always works the way the original does with -q.
            Some("-q" | "-8") => {}
            Some(option) if option.len() > 1 && option.starts_with('-') => {
                eprintln!("** Unknown or unsupported option '{option}'");
                return ExitCode::FAILURE;
            }
            _ => files.push(argument),
        }
    }
    if files.len() > 2 {
        eprintln!("** Too many file names");
        return ExitCode::FAILURE;
    }

    let mut input = Vec::new();
    let read = match files.first() {
        Some(name) if name != "-" => std::fs::read(name).map(|bytes| input = bytes),
        _ => std::io::stdin().read_to_end(&mut input).map(|_| ()),
    };
    if let Err(error) = read {
        eprintln!("** Failed to read the input: {error}");
        return ExitCode::FAILURE;
    }

    let run = pcre2test::run(&input);

    let stdout = std::io::stdout();
    let written = match files.get(1) {
        Some(name) => std::fs::write(name, &run.output),
        // A Windows console rejects bytes outside UTF-8, and test output
        // contains such bytes.
        None if stdout.is_terminal() => stdout
            .lock()
            .write_all(String::from_utf8_lossy(&run.output).as_bytes()),
        None => stdout.lock().write_all(&run.output),
    };
    if let Err(error) = written {
        eprintln!("** Failed to write the output: {error}");
        return ExitCode::FAILURE;
    }

    if run.exit_code == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
