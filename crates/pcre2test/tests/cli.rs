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
    fn stdout(&mut self, bytes: &[u8]) {
        self.stdout.extend_from_slice(bytes);
    }

    fn stderr(&mut self, bytes: &[u8]) {
        self.stderr.extend_from_slice(&cli::error_mode(bytes));
    }

    fn open_error(&mut self, path: &Path, write: bool) -> Option<String> {
        // The cases open no output file that exists.
        pcre2test::sys::fopen_error(&self.testdata.join(path), write)
    }

    fn read_file(&mut self, path: &Path) -> std::io::Result<Vec<u8>> {
        std::fs::read(self.testdata.join(path))
    }

    fn write_file(&mut self, _path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        // What goes to the output file counts as output, as in the corpus.
        self.stdout.extend_from_slice(bytes);
        Ok(())
    }

    fn stdin_lines(&mut self) -> (pcre2test::LineSource<'static>, bool) {
        match self.terminal.take() {
            Some(lines) => {
                let mut lines = lines.into_iter();
                (Box::new(move || lines.next().map(<[u8]>::to_vec)), true)
            }
            None => {
                let stdin = std::mem::take(&mut self.stdin);
                (cli::lines_of(std::io::Cursor::new(stdin)), false)
            }
        }
    }
}

#[cfg(windows)]
/// The output with each measured time before " microseconds" replaced by
/// '#', as the times differ from run to run.
fn mask_times(output: &[u8]) -> Vec<u8> {
    const UNIT: &[u8] = b" microseconds";
    let mut masked = Vec::new();
    let mut rest = output;
    while let Some(at) = rest.windows(UNIT.len()).position(|w| w == UNIT) {
        let number = rest[..at]
            .iter()
            .rev()
            .take_while(|&&c| c.is_ascii_digit() || matches!(c, b'.' | b'-' | b' '))
            .count();
        masked.extend_from_slice(&rest[..at - number]);
        masked.push(b'#');
        masked.extend_from_slice(UNIT);
        rest = &rest[at + UNIT.len()..];
    }
    masked.extend_from_slice(rest);
    masked
}

#[cfg(windows)]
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
        // Each argument ends with a zero, so an empty one can be given.
        let packed = unhex(fields[0]);
        let args: Vec<OsString> = match packed.split_last() {
            Some((_, packed)) => packed
                .split(|&c| c == 0)
                .map(|arg| OsString::from(String::from_utf8(arg.to_vec()).unwrap()))
                .collect(),
            None => Vec::new(),
        };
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
            mask_times(&unhex(fields[3])),
            unhex(fields[4]),
        );
        streams.stdout = mask_times(&streams.stdout);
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

/// The standard output of the driver with some arguments and input.
fn output_of(args: &[&str], stdin: &[u8]) -> Vec<u8> {
    let mut streams = Recorded {
        stdin: stdin.to_vec(),
        stdout: Vec::new(),
        stderr: Vec::new(),
        testdata: PathBuf::new(),
        terminal: None,
    };
    let args: Vec<OsString> = args.iter().map(OsString::from).collect();
    assert_eq!(cli::main_with(&args, &mut streams), 0);
    streams.stdout
}

/// The paths that the test files of the original leave out, with the
/// outputs of its test program in `tests/rare`.
#[test]
fn rare_paths_give_the_answers_of_the_original() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/rare");
    // Git can check the files out with the newlines of Windows.
    let read = |name: &str| {
        let text = std::fs::read(dir.join(name)).unwrap();
        String::from_utf8_lossy(&text).replace("\r\n", "\n")
    };
    for (width, input, output) in [
        ("-8", "input", "output-8"),
        ("-16", "input", "output-16"),
        ("-32", "input", "output-32"),
        ("-32", "input-wide", "output-wide"),
    ] {
        let got = output_of(&["-q", width], read(input).as_bytes());
        let got = String::from_utf8_lossy(&got).replace("\r\n", "\n");
        for (number, (got, wanted)) in got.lines().zip(read(output).lines()).enumerate() {
            assert_eq!(got, wanted, "line {} of {output}", number + 1);
        }
        assert_eq!(got, read(output), "{output}");
    }
}

/// Flags are pairs of regional indicators, counted from the start of the
/// subject in each width.
#[test]
fn flags_keep_their_pairs_at_a_start_offset() {
    let subject = r"    \x{1f1e6}\x{1f1e7}\x{1f1e8}\x{1f1e9}\x{1f1ea}\=offset=";
    let from_second = r" 0: \x{1f1e7}\x{1f1e8}\x{1f1e9}";
    let from_third = r" 0: \x{1f1e8}\x{1f1e9}\x{1f1ea}";
    for (width, offsets) in [("-8", [4, 8, 16]), ("-16", [2, 4, 8]), ("-32", [1, 2, 4])] {
        let lines = offsets.map(|offset| format!("{subject}{offset}\n"));
        let input = format!("/\\X\\X/utf\n{}", lines.concat());
        let got = output_of(&["-q", width], input.as_bytes());
        let got = String::from_utf8_lossy(&got).replace("\r\n", "\n");
        let [second, third, last] = &lines;
        let wanted =
            format!("/\\X\\X/utf\n{second}{from_second}\n{third}{from_third}\n{last}No match\n");
        assert_eq!(got, wanted, "{width}");
    }
}

#[test]
fn echo_writes_the_arguments_after_it() {
    assert_eq!(
        output_of(&["-q", "-echo", "a  b", "", "-C"], b""),
        b"a  b  -C\n"
    );
    assert_eq!(output_of(&["-echo"], b""), b"\n");
}

/// The input is binary on every system. A carriage return stays in the copy
/// of a line, and Ctrl-Z is a character like others.
#[test]
fn input_is_read_in_binary_mode() {
    assert_eq!(
        output_of(&["-q"], b"/a/\r\n    a\r\n    \x1a    a\n"),
        b"/a/\r\n    a\r\n 0: a\n    \x1a    a\n 0: a\n"
    );
}

/// `#load` of a file that ends before its size does, of one that claims more
/// than a GiB and of one shorter than its size.
#[test]
fn load_of_a_damaged_file_ends_the_run() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"));
    for (name, file, message) in [
        (
            "load_short",
            &b"\x01\x00"[..],
            "Unexpected end of file in #load",
        ),
        (
            "load_large",
            b"\xff\xff\xff\x7f",
            "Serialized data is too large for #load",
        ),
        (
            "load_cut",
            b"\x08\x00\x00\x00abc",
            "Wrong return from fread()",
        ),
    ] {
        std::fs::write(dir.join(name), file).unwrap();
        let run = pcre2test::run_in(format!("#load {name}\n/a/\n").as_bytes(), dir);
        assert_eq!(
            String::from_utf8(run.output).unwrap(),
            format!("#load {name}\n** {message}\n** pcre2test run abandoned\n")
        );
        assert_eq!(run.exit_code, 1);
    }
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
            "  re> Failed: error 114 at offset 2: missing closing parenthesis\n",
            "        here: a( |<--|\n",
            "  re> ** Invalid pattern delimiter ' ' (x20).\n",
            "  re>     >  data>  0: b\\x0ac\n",
            "data> \n",
        )
    );
}

/// `-S` sets the limit of the stack where the system has `setrlimit()`, and
/// the program goes on with the arguments after the number. The C interface
/// calls it on 64-bit systems, whose `struct rlimit` it knows.
#[cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    not(target_arch = "mips64")
))]
#[test]
fn stack_size_is_set_or_too_big() {
    let run = |args: &[&str]| {
        let mut streams = Recorded {
            stdin: b"/a/\n    a\n".to_vec(),
            stdout: Vec::new(),
            stderr: Vec::new(),
            testdata: PathBuf::new(),
            terminal: None,
        };
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        let exit_code = cli::main_with(&args, &mut streams);
        let text = |bytes: Vec<u8>| String::from_utf8(bytes).unwrap();
        (exit_code, text(streams.stdout), text(streams.stderr))
    };
    let (exit_code, stdout, stderr) = run(&["-S", "1", "-q"]);
    assert_eq!((exit_code, stderr.as_str()), (0, ""));
    assert_eq!(stdout, "/a/\n    a\n 0: a\n");
    let (exit_code, _, stderr) = run(&["-S", "2048", "-q"]);
    assert_eq!(
        (exit_code, stderr.as_str()),
        (1, "pcre2test: Argument for -S is too big\n")
    );

    // A limit above the soft one and below the hard one is set.
    let stack = || {
        let limits = std::fs::read_to_string("/proc/self/limits").unwrap();
        let line = limits
            .lines()
            .find(|l| l.starts_with("Max stack size"))
            .unwrap();
        let fields: Vec<&str> = line.split_whitespace().collect();
        (fields[3].parse::<u64>().ok(), fields[4].parse::<u64>().ok())
    };
    // The emulator of another processor leaves the limit of the stack alone.
    let emulated = std::env::var_os("QEMU_LD_PREFIX").is_some();
    if let (Some(soft), hard, false) = (stack().0, stack().1, emulated) {
        let mib = soft / (1024 * 1024) + 1;
        if mib <= 2047 && hard.is_none_or(|hard| mib * 1024 * 1024 <= hard) {
            let (exit_code, _, stderr) = run(&["-S", &mib.to_string(), "-q"]);
            assert_eq!((exit_code, stderr.as_str()), (0, ""));
            assert_eq!(stack().0, Some(mib * 1024 * 1024));
        }
    }
}

/// `-S` above the hard limit of the stack raises the stack to that limit.
#[cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    not(target_arch = "mips64")
))]
#[test]
fn stack_size_above_the_hard_limit() {
    for (soft, hard) in [("1024", "4096"), ("4097", "4097")] {
        let output = std::process::Command::new("sh")
            .args([
                "-c",
                "ulimit -Ss $1 && ulimit -Hs $2 && exec \"$0\" -S 5 -q /dev/null",
            ])
            .arg(env!("CARGO_BIN_EXE_pcre2test"))
            .args([soft, hard])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&output.stderr), "");
        assert_eq!(output.status.code(), Some(0));
    }
}
