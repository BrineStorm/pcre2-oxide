//! The command line of the driver against the answers of the test program
//! of the original in `tests/original_driver.txt`, which
//! `maint/original_driver.py` writes.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use pcre2test::cli::{self, Streams};

/// Streams with a given standard input that keep what is written. Files
/// are found in the test data of the original, where its program ran.
struct Recorded {
    stdin: Vec<u8>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    testdata: PathBuf,
    /// The lines of a terminal, when the standard input is one.
    terminal: Option<Vec<&'static [u8]>>,
}

impl Streams for Recorded {
    fn read_stdin(&mut self) -> std::io::Result<Vec<u8>> {
        Ok(std::mem::take(&mut self.stdin))
    }

    fn stdout(&mut self, bytes: &[u8]) {
        self.stdout.extend_from_slice(bytes);
    }

    fn stderr(&mut self, bytes: &[u8]) {
        self.stderr.extend_from_slice(&cli::error_mode(bytes));
    }

    fn open_error(&mut self, path: &Path, write: bool) -> Option<String> {
        // The cases open no output file that exists.
        pcre2_capi::fopen_error(&self.testdata.join(path), write)
    }

    fn read_file(&mut self, path: &Path) -> std::io::Result<Vec<u8>> {
        std::fs::read(self.testdata.join(path))
    }

    fn write_file(&mut self, _path: &Path, _bytes: &[u8]) -> std::io::Result<()> {
        Ok(())
    }

    fn terminal_lines(&mut self) -> Option<pcre2test::LineSource<'static>> {
        let mut lines = self.terminal.take()?.into_iter();
        Some(Box::new(move || lines.next().map(<[u8]>::to_vec)))
    }
}

fn unhex(field: &str) -> Vec<u8> {
    if field == "-" {
        return Vec::new();
    }
    (0..field.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&field[i..i + 2], 16).unwrap())
        .collect()
}

// The answers come from the build of the original for Windows.
#[cfg(windows)]
#[test]
fn command_line_gives_the_answers_of_the_original() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let corpus = std::fs::read_to_string(root.join("tests/original_driver.txt")).unwrap();
    let mut cases = 0;
    let mut failures = Vec::new();
    for line in corpus.lines().filter(|line| !line.starts_with('#')) {
        let fields: Vec<&str> = line.split(' ').collect();
        let args: Vec<OsString> = unhex(fields[0])
            .split(|&c| c == 0)
            .filter(|arg| !arg.is_empty())
            .map(|arg| OsString::from(String::from_utf8(arg.to_vec()).unwrap()))
            .collect();
        let mut streams = Recorded {
            stdin: unhex(fields[1]),
            stdout: Vec::new(),
            stderr: Vec::new(),
            testdata: root.join("upstream/testdata"),
            terminal: None,
        };
        let exit_code = cli::main_with(&args, &mut streams);
        let expected = (
            fields[2].parse::<u8>().unwrap(),
            unhex(fields[3]),
            unhex(fields[4]),
        );
        if (exit_code, streams.stdout.clone(), streams.stderr.clone()) != expected {
            failures.push(format!(
                "{args:?}: exit {exit_code} for {}\nstdout {:?}\nwanted {:?}\nstderr {:?}\nwanted {:?}",
                expected.0,
                String::from_utf8_lossy(&streams.stdout),
                String::from_utf8_lossy(&expected.1),
                String::from_utf8_lossy(&streams.stderr),
                String::from_utf8_lossy(&expected.2),
            ));
        }
        cases += 1;
    }
    assert!(cases > 40, "only {cases} cases");
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

#[test]
fn terminal_gets_prompts_and_no_echo() {
    // From main() and extend_inputline() of pcre2test.c built without
    // readline: a prompt before each line, no copy of the line, no skip of
    // the lines after an error and an empty line at the end.
    let mut streams = Recorded {
        stdin: Vec::new(),
        stdout: Vec::new(),
        stderr: Vec::new(),
        testdata: PathBuf::new(),
        // A pattern over two lines, and a subject with an escaped newline.
        terminal: Some(vec![b"/a(/\n", b"  a\n", b"/b\n", b"c/\n", b"  b\\nc\n"]),
    };
    let exit_code = cli::main_with(&[OsString::from("-q")], &mut streams);
    assert_eq!(exit_code, 0);
    assert_eq!(
        String::from_utf8(streams.stdout).unwrap(),
        concat!(
            "  re>Failed: error 114 at offset 2: missing closing parenthesis\n",
            "        here: a( |<--|\n",
            "  re>** Invalid pattern delimiter ' ' (x20).\n",
            "  re>    > data> 0: b\\x0ac\n",
            "data>\n",
        )
    );
}
