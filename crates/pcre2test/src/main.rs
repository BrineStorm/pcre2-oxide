//! Command line of the test driver.
//!
//! `pcre2test [-q] [-8|-16|-32] [input [output]]` reads the input file, or
//! the standard input for `-` or no name, and writes to the output file or
//! the standard output. The library of 8-bit code units is tested unless
//! `-16` or `-32` selects another one. `pcre2test -error <list>` shows the
//! messages for error numbers, and `pcre2test -C [name]` how the library is
//! built.

#![forbid(unsafe_code)]

use std::ffi::OsString;
use std::io::{IsTerminal, Read, Write};
use std::path::Path;
use std::process::ExitCode;

use pcre2test::Mode;

fn main() -> ExitCode {
    let mut files: Vec<OsString> = Vec::new();
    let mut error_numbers = None;
    let mut mode = Mode::Bits8;
    let mut arguments = std::env::args_os().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.to_str() {
            // The driver always works the way the original does with -q.
            Some("-q") => {}
            // The last option for a width selects the library.
            Some("-8") => mode = Mode::Bits8,
            Some("-16") => mode = Mode::Bits16,
            Some("-32") => mode = Mode::Bits32,
            // The settings of the build end the run, with the options
            // before it in force.
            Some("-C") => {
                let name = arguments.next();
                let name = name.as_ref().and_then(|name| name.to_str());
                let config = pcre2test::config::c_option(name, mode);
                let _ = std::io::stdout().write_all(config.output.as_bytes());
                eprint!("{}", config.error);
                return ExitCode::from(config.exit_code);
            }
            // The list of error numbers is acted on after all options.
            Some("-error") => {
                let Some(list) = arguments.next() else {
                    eprintln!("pcre2test: Missing value for -error");
                    return ExitCode::FAILURE;
                };
                error_numbers = Some(list);
            }
            Some(option) if option.len() > 1 && option.starts_with('-') => {
                eprintln!("** Unknown or unsupported option '{option}'");
                return ExitCode::FAILURE;
            }
            _ => files.push(argument),
        }
    }
    // Show the messages for a list of error numbers and stop.
    if let Some(list) = error_numbers {
        let (output, complaint) = pcre2test::error_list_in_mode(&list.to_string_lossy(), mode);
        // A failed write to a closed pipe is no reason to complain.
        let _ = std::io::stdout().write_all(&output);
        return match complaint {
            None => ExitCode::SUCCESS,
            Some(complaint) => {
                eprint!("{complaint}");
                ExitCode::FAILURE
            }
        };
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
    if cfg!(windows) {
        input = text_mode(&input);
    }

    let run = pcre2test::run_in_mode(&input, Path::new("."), mode);
    let _ = std::io::stderr().write_all(&run.errors);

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

/// The input as the C library of Windows reads a file in text mode, which
/// the original uses for its input there (`INPUT_MODE` in pcre2test.c). A
/// carriage return before a line feed is dropped, and Ctrl-Z ends the file.
fn text_mode(input: &[u8]) -> Vec<u8> {
    let end = input.iter().position(|&c| c == 0x1a).unwrap_or(input.len());
    let input = &input[..end];
    let mut text = Vec::with_capacity(input.len());
    for (i, &c) in input.iter().enumerate() {
        if c == b'\r' && input.get(i + 1) == Some(&b'\n') {
            continue;
        }
        text.push(c);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::text_mode;

    #[test]
    fn text_mode_drops_the_return_of_a_line_end_and_stops_at_ctrl_z() {
        assert_eq!(text_mode(b"a\r\nb\rc\r\r\nd"), b"a\nb\rc\r\nd");
        assert_eq!(text_mode(b"ab\x1acd\r\n"), b"ab");
        assert_eq!(text_mode(b"\r"), b"\r");
    }
}
