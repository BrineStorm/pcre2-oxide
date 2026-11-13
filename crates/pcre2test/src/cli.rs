//! The command line of the test program, `main()` of pcre2test.c up to its
//! main loop. The options are read in the order of the original, with its
//! messages and exit codes. The port is built without JIT and without
//! readline.

use std::ffi::OsString;
use std::path::Path;

use crate::modifiers::{
    strtoul, u32_overflow, CTL2_CALLOUT_EXTRA, CTL_DEBUG, CTL_DFA, CTL_FULLBINCODE, CTL_INFO,
    CTL_JITFAST, CTL_JITVERIFY,
};
use std::cell::RefCell;

use crate::{
    default_modifier_errors, error_list_in_mode, run_streamed, run_with, ColourSetting, LineSource,
    Mode, Settings, Sink, Streamed,
};

/// Where the input comes from and where the output goes.
pub trait Streams {
    /// Reads the whole standard input as bytes.
    fn read_stdin(&mut self) -> std::io::Result<Vec<u8>>;
    /// Writes to the standard output.
    fn stdout(&mut self, bytes: &[u8]);
    /// Writes to the standard error stream.
    fn stderr(&mut self, bytes: &[u8]);
    /// Opens a file as the C library of the original does, which may
    /// create an output file. Gives the text of `strerror()` on failure.
    fn open_error(&mut self, path: &Path, write: bool) -> Option<String>;
    /// Reads a whole file as bytes.
    fn read_file(&mut self, path: &Path) -> std::io::Result<Vec<u8>>;
    /// Writes an output file.
    fn write_file(&mut self, path: &Path, bytes: &[u8]) -> std::io::Result<()>;
    /// The lines of the standard input one by one, with whether it is a
    /// terminal. `lines_of()` reads them as the C library does.
    fn stdin_lines(&mut self) -> (LineSource<'static>, bool);
    /// Whether the standard output and the standard error stream are
    /// terminals, where colour is on by default.
    fn stdout_is_terminal(&mut self) -> bool {
        false
    }
    fn stderr_is_terminal(&mut self) -> bool {
        false
    }
    /// An argument as the C library gives it to a program, in the code
    /// page of the system on Windows.
    fn arg_text(&mut self, arg: &OsString) -> Vec<u8> {
        arg.as_encoded_bytes().to_vec()
    }
    /// The environment variable NO_COLOR is set and not empty.
    fn no_color(&mut self) -> bool {
        false
    }
}

/// Writes a message of the program to the standard error stream in the
/// colour of a test error, as `cfprintf(clr_test_error, stderr, ...)`.
fn test_error(streams: &mut dyn Streams, colour: ColourSetting, text: &[u8]) {
    let on = match colour {
        ColourSetting::Always => true,
        ColourSetting::Never => false,
        ColourSetting::Auto => streams.stderr_is_terminal(),
    };
    let mut out = Vec::new();
    crate::colour::coloured(&mut out, on, crate::colour::Clr::TestError, text);
    streams.stderr(&out);
}

/// The text of `usage()` for a build without JIT and without readline.
pub const USAGE: &str = "\
Usage:     pcre2test [options] [<input file> [<output file>]]

Input and output default to stdin and stdout.
This version of pcre2test is not linked with readline().

Options:
  -8            use the 8-bit library
  -16           use the 16-bit library
  -32           use the 32-bit library
  -ac           set default pattern modifier PCRE2_AUTO_CALLOUT
  -AC           as -ac, but also set subject 'callout_extra' modifier
  -b            set default pattern modifier 'fullbincode'
  -C            show PCRE2 compile-time options and exit
  -C arg        show a specific compile-time option and exit with its
                  value if numeric (else 0). The arg can be:
     backslash-C    use of \\C is enabled [0, 1]
     bsr            \\R type [ANYCRLF, ANY]
     ebcdic         compiled for EBCDIC character code [0, 1]
     ebcdic-io      if compiled for EBCDIC, whether pcre2test's input
                      and output is EBCDIC or ASCII [0, 1]
     ebcdic-nl25    if compiled for EBCDIC, whether NL is 0x25 [0, 1]
     jit            just-in-time compiler supported [0, 1]
     jitusable      test JIT usability [0, 1, 2, 3]
     linksize       internal link size [2, 3, 4]
     newline        newline type [CR, LF, CRLF, ANYCRLF, ANY, NUL]
     pcre2-8        8 bit library support enabled [0, 1]
     pcre2-16       16 bit library support enabled [0, 1]
     pcre2-32       32 bit library support enabled [0, 1]
     unicode        Unicode and UTF support enabled [0, 1]
  --colo[u]r[=<always,auto,never>]
                show output in colour
  -d            set default pattern modifier 'debug'
  -dfa          set default subject modifier 'dfa'
  -E            preprocess input only (#if ... #endif)
  -error <n,m,..>  show messages for error numbers, then exit
  -help         show usage information
  -i            set default pattern modifier 'info'
  -jit          set default pattern modifier 'jit'
  -jitfast      set default pattern modifier 'jitfast'
  -jitverify    set default pattern modifier 'jitverify'
  -LM           list pattern and subject modifiers, then exit
  -LP           list non-script properties, then exit
  -LS           list supported scripts, then exit
  -malloc       exercise malloc() failures
  -q            quiet: do not output PCRE2 version number at start
  -pattern <s>  set default pattern modifier fields
  -subject <s>  set default subject modifier fields
  -S <n>        set stack size to <n> mebibytes
  -t [<n>]      time compilation and execution, repeating <n> times
  -tm [<n>]     time execution (matching) only, repeating <n> times
  -T            same as -t, but show total times at the end
  -TM           same as -tm, but show total time at the end
  -unittest     run unit tests, then exit
  -v|--version  show PCRE2 version and exit
";

/// Whether a text is a whole number for `strtoul()`, which may also be
/// empty, as the original checks `-S` and `-t`.
fn whole_number(text: &[u8]) -> Option<u64> {
    let (value, used) = strtoul(text);
    (used == text.len()).then_some(value)
}

/// Runs the test program with its arguments, without the name of the
/// program. Returns the exit code.
pub fn main_with(args: &[OsString], streams: &mut dyn Streams) -> u8 {
    // The original gets its arguments as bytes in the code page of the
    // system. The file names are opened by their names as given.
    let texts: Vec<Vec<u8>> = args.iter().map(|arg| streams.arg_text(arg)).collect();

    // The helpers of the grep test script for Windows come first.
    if cfg!(windows) {
        let first = texts.first().map(Vec::as_slice);
        match first {
            Some(b"-printf") if texts.len() > 1 => return helper_printf(&texts[1..], streams),
            Some(b"-tr") if texts.len() > 1 => return helper_tr(&texts[1..], streams),
            Some(b"-fixcrlf") if args.len() == 1 => return helper_fixcrlf(streams),
            _ => {}
        }
    }

    let mut settings = Settings::default();
    let mut error_list: Option<Vec<u8>> = None;
    // NO_COLOR turns colour off unless an option turns it on.
    let mut colour = if streams.no_color() {
        ColourSetting::Never
    } else {
        ColourSetting::Auto
    };
    let mut op = 0;

    // Options end at the first argument that does not start with '-' or
    // that is '-' alone.
    while let Some(bytes) = texts.get(op).map(Vec::as_slice) {
        if bytes.len() < 2 || bytes[0] != b'-' {
            break;
        }
        let next = texts.get(op + 1);
        // There is an argument after this one, `argc > 2` of the original.
        let more = next.is_some();
        match bytes {
            b"-LM" => {
                streams.stdout(crate::lists::modifiers_text().as_bytes());
                return 0;
            }
            b"-LP" | b"-LS" => {
                let text = crate::lists::properties_text(bytes == b"-LS");
                streams.stdout(text.as_bytes());
                return 0;
            }
            b"-unittest" => {
                let width = match settings.mode {
                    Mode::Bits8 => 8,
                    Mode::Bits16 => 16,
                    Mode::Bits32 => 32,
                };
                if let Err(failure) = pcre2_capi::unittest(width) {
                    let text = format!(
                        "pcre2test: Unit test error in {failure}
"
                    );
                    test_error(streams, colour, text.as_bytes());
                    return 1;
                }
                return 0;
            }
            b"-malloc" => {
                test_error(streams, colour, not_implemented(bytes).as_bytes());
                return 1;
            }
            b"-C" => {
                let name = next.and_then(|name| std::str::from_utf8(name).ok());
                let config = crate::config::c_option(name, settings.mode);
                streams.stdout(config.output.as_bytes());
                if !config.error.is_empty() {
                    test_error(streams, colour, config.error.as_bytes());
                }
                return config.exit_code;
            }
            b"-8" => settings.mode = Mode::Bits8,
            b"-16" => settings.mode = Mode::Bits16,
            b"-32" => settings.mode = Mode::Bits32,
            b"-E" => settings.preprocess_only = true,
            b"-q" => settings.quiet = true,
            b"-S" if more && next.and_then(|value| whole_number(value)).is_some() => {
                if cfg!(windows) {
                    test_error(
                        streams,
                        colour,
                        b"pcre2test: -S is not supported on this OS\n",
                    );
                } else {
                    test_error(streams, colour, not_implemented(bytes).as_bytes());
                }
                return 1;
            }
            b"-AC" => {
                settings.pattern_options |= pcre2_rs::PCRE2_AUTO_CALLOUT;
                settings.subject_control2 |= CTL2_CALLOUT_EXTRA;
            }
            b"-ac" => settings.pattern_options |= pcre2_rs::PCRE2_AUTO_CALLOUT,
            b"-b" => settings.pattern_control |= CTL_FULLBINCODE,
            b"-d" => settings.pattern_control |= CTL_DEBUG,
            b"-dfa" => settings.subject_control |= CTL_DFA,
            b"-i" => settings.pattern_control |= CTL_INFO,
            b"-jit" | b"-jitverify" | b"-jitfast" => {
                if bytes == b"-jitverify" {
                    settings.pattern_control |= CTL_JITVERIFY;
                } else if bytes == b"-jitfast" {
                    settings.pattern_control |= CTL_JITFAST;
                }
                settings.jit = true;
                test_error(
                    streams,
                    colour,
                    b"pcre2test: Warning: JIT support is not available: \
                      -jit[fast|verify] calls functions that do nothing.\n",
                );
            }
            b"-t" | b"-tm" | b"-T" | b"-TM" => {
                let both = bytes.len() == 2;
                settings.show_total_times = bytes[1] == b'T';
                let count = next.and_then(|value| whole_number(value));
                let repeats = match count {
                    Some(0) => {
                        let arg = String::from_utf8_lossy(bytes);
                        test_error(
                            streams,
                            colour,
                            format!("pcre2test: Argument for {arg} must not be zero\n").as_bytes(),
                        );
                        return 1;
                    }
                    Some(value) => {
                        if u32_overflow(value) {
                            let arg = String::from_utf8_lossy(bytes);
                            test_error(
                                streams,
                                colour,
                                format!("pcre2test: Argument for {arg} is too big\n").as_bytes(),
                            );
                            return 1;
                        }
                        op += 1;
                        // The original keeps the count in an int.
                        value as u32 as i32
                    }
                    None => crate::timing::LOOPREPEAT,
                };
                settings.timeitm = repeats;
                if both {
                    settings.timeit = repeats;
                }
            }
            b"-help" | b"--help" => {
                streams.stdout(USAGE.as_bytes());
                return 0;
            }
            _ if bytes.starts_with(b"-v") || bytes == b"--version" => {
                streams.stdout(version().as_bytes());
                return 0;
            }
            b"-error" | b"-subject" | b"-pattern" => {
                let Some(value) = next else {
                    let arg = String::from_utf8_lossy(bytes);
                    test_error(
                        streams,
                        colour,
                        format!("pcre2test: Missing value for {arg}\n").as_bytes(),
                    );
                    return 1;
                };
                let value = value.clone();
                match bytes {
                    b"-error" => error_list = Some(value),
                    b"-subject" => settings.subject_modifiers = Some(value),
                    _ => settings.pattern_modifiers = Some(value),
                }
                op += 1;
            }
            b"--color" | b"--colour" => colour = ColourSetting::Always,
            _ if bytes.starts_with(b"--color=") || bytes.starts_with(b"--colour=") => {
                let equals = bytes.iter().position(|&c| c == b'=').unwrap_or(0);
                let value = &bytes[equals + 1..];
                colour = match value {
                    b"always" => ColourSetting::Always,
                    b"never" => ColourSetting::Never,
                    b"auto" => ColourSetting::Auto,
                    _ => {
                        let name = String::from_utf8_lossy(&bytes[..equals]);
                        let message = format!("pcre2test: Invalid value for \"{name}\"\n");
                        test_error(streams, colour, message.as_bytes());
                        return 1;
                    }
                };
            }
            _ => {
                let mut message = b"pcre2test: Unknown or malformed option \"".to_vec();
                message.extend_from_slice(bytes);
                message.extend_from_slice(b"\"\n");
                test_error(streams, colour, &message);
                streams.stdout(USAGE.as_bytes());
                return 1;
            }
        }
        // `-S` with a number takes the number with it.
        op += 1;
    }

    let on = |colour: ColourSetting, terminal: bool| match colour {
        ColourSetting::Always => true,
        ColourSetting::Never => false,
        ColourSetting::Auto => terminal,
    };
    settings.colour_errors = on(colour, streams.stderr_is_terminal());
    let output_to_stdout = args[op..].len() < 2;
    settings.colour_output = on(colour, output_to_stdout && streams.stdout_is_terminal());

    // The list of error numbers is shown once the mode is known, on the
    // standard output.
    if let Some(list) = error_list {
        crate::colour::set_output_colour(on(colour, streams.stdout_is_terminal()));
        let (output, complaint) =
            error_list_in_mode(&String::from_utf8_lossy(&list), settings.mode);
        streams.stdout(&output);
        return match complaint {
            None => 0,
            Some(complaint) => {
                test_error(streams, colour, complaint.as_bytes());
                1
            }
        };
    }

    if let Some(errors) = default_modifier_errors(&settings) {
        streams.stderr(&errors);
        return 1;
    }

    // The input and the output default to the standard streams. Both
    // files are opened before anything is read, as in the original.
    let files = &args[op..];
    let input_name = files.first().filter(|_| texts[op] != b"-");
    if let Some(name) = input_name {
        if let Some(error) = streams.open_error(Path::new(name), false) {
            test_error(streams, colour, &failed_to_open(&texts[op], &error));
            return 1;
        }
    }
    let output_name = files.get(1);
    if let Some(name) = output_name {
        if let Some(error) = streams.open_error(Path::new(name), true) {
            test_error(streams, colour, &failed_to_open(&texts[op + 1], &error));
            return 1;
        }
    }

    // The standard input comes line by line, as the original reads it, so
    // that a program at the other end of a pipe gets the output of a line
    // before it sends the next one. At a terminal there are prompts too.
    let Some(name) = input_name else {
        let (lines, at_terminal) = streams.stdin_lines();
        let prompt_colour = at_terminal.then(|| on(colour, streams.stdout_is_terminal()));
        return streamed(lines, prompt_colour, output_name, &settings, streams);
    };

    let input = match streams.read_file(Path::new(name)) {
        Ok(input) => read_mode(input),
        Err(error) => {
            test_error(
                streams,
                colour,
                format!("pcre2test: Failed to read the input: {error}\n").as_bytes(),
            );
            return 1;
        }
    };
    let run = run_with(&input, Path::new("."), &settings);
    match output_name {
        Some(name) => {
            if let Err(error) = streams.write_file(Path::new(name), &run.output) {
                streams
                    .stderr(format!("pcre2test: Failed to write the output: {error}\n").as_bytes());
                return 1;
            }
        }
        None => streams.stdout(&run.output),
    }
    streams.stderr(&run.errors);
    u8::from(run.exit_code != 0)
}

/// Runs on lines of the standard input that come one by one. The output of
/// a line goes out before the next line is read. A terminal gets prompts,
/// in colour when `prompt_colour` says so.
fn streamed(
    lines: LineSource<'static>,
    prompt_colour: Option<bool>,
    output_name: Option<&OsString>,
    settings: &Settings,
    streams: &mut dyn Streams,
) -> u8 {
    let streams = RefCell::new(streams);
    let to_file = RefCell::new(Vec::new());
    let shared = &streams;
    let prompt: Option<Sink> = prompt_colour.map(|on| {
        Box::new(move |bytes: &[u8]| {
            let mut prompt = Vec::new();
            crate::colour::coloured(&mut prompt, on, crate::colour::Clr::Prompt, bytes);
            shared.borrow_mut().stdout(&prompt);
        }) as Sink
    });
    let streamed = Streamed {
        output: Box::new(|bytes| match output_name {
            Some(_) => to_file.borrow_mut().extend_from_slice(bytes),
            None => streams.borrow_mut().stdout(bytes),
        }),
        errors: Box::new(|bytes| streams.borrow_mut().stderr(bytes)),
        prompt,
    };
    let exit_code = run_streamed(lines, streamed, settings);
    if let Some(name) = output_name {
        let output = to_file.take();
        if let Err(error) = streams.borrow_mut().write_file(Path::new(name), &output) {
            let message = format!("pcre2test: Failed to write the output: {error}\n");
            streams.borrow_mut().stderr(message.as_bytes());
            return 1;
        }
    }
    u8::from(exit_code != 0)
}

/// The lines of an input, read as the C library of Windows reads them in
/// text mode: a carriage return before a line feed is dropped, and Ctrl-Z
/// ends the input. Elsewhere the lines are as they come.
pub fn lines_of(mut input: impl std::io::BufRead + 'static) -> LineSource<'static> {
    let mut ended = false;
    Box::new(move || {
        if ended {
            return None;
        }
        let mut line = Vec::new();
        match input.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return None,
            Ok(_) => {}
        }
        if cfg!(windows) {
            if let Some(stop) = line.iter().position(|&c| c == 0x1a) {
                line.truncate(stop);
                ended = true;
            }
            line = text_mode(&line);
        }
        (!line.is_empty()).then_some(line)
    })
}

/// The text of `print_version()` without the mode.
fn version() -> String {
    format!(
        "PCRE2 version {}.{} {}\n",
        pcre2_rs::PCRE2_MAJOR,
        pcre2_rs::PCRE2_MINOR,
        pcre2_rs::PCRE2_DATE
    )
}

fn failed_to_open(name: &[u8], error: &str) -> Vec<u8> {
    let mut message = b"pcre2test: Failed to open \"".to_vec();
    message.extend_from_slice(name);
    message.extend_from_slice(format!("\": {error}\n").as_bytes());
    message
}

/// The port lacks an option of the original as yet.
fn not_implemented(option: &[u8]) -> String {
    format!(
        "** Not implemented: option {}\n",
        String::from_utf8_lossy(option)
    )
}

/// The input as the C library reads a file for the original. On Windows it
/// reads in text mode (`INPUT_MODE` in pcre2test.c), which drops a carriage
/// return before a line feed and ends the file at Ctrl-Z.
pub fn read_mode(input: Vec<u8>) -> Vec<u8> {
    if cfg!(windows) {
        text_mode(&input)
    } else {
        input
    }
}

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

/// What the standard error stream gets for some bytes. The original leaves
/// it in text mode, which on Windows writes a line feed as a carriage
/// return and a line feed.
pub fn error_mode(bytes: &[u8]) -> Vec<u8> {
    if !cfg!(windows) {
        return bytes.to_vec();
    }
    let mut text = Vec::with_capacity(bytes.len());
    for &c in bytes {
        if c == b'\n' {
            text.push(b'\r');
        }
        text.push(c);
    }
    text
}

/// A byte given as itself or as a backslash with up to three octal
/// digits, `helper_byte()`.
fn helper_byte(text: &[u8]) -> Option<u8> {
    if text.first() == Some(&b'\\') && text.get(1).is_some_and(|c| (b'0'..=b'7').contains(c)) {
        let digits = text[1..]
            .iter()
            .take(3)
            .take_while(|c| (b'0'..=b'7').contains(c))
            .count();
        let value = text[1..=digits]
            .iter()
            .fold(0u32, |value, &c| value * 8 + u32::from(c - b'0'));
        return if text.len() == digits + 1 {
            u8::try_from(value).ok()
        } else {
            None
        };
    }
    match text {
        [byte] => Some(*byte),
        _ => None,
    }
}

/// `-printf`, which the grep test script for Windows uses: the format with
/// `\n`, `\r`, `\\`, octal escapes and `%s` for the second argument.
fn helper_printf(args: &[Vec<u8>], streams: &mut dyn Streams) -> u8 {
    let format = &args[0][..];
    let argument = args.get(1).map_or(&b""[..], Vec::as_slice);
    let at = |i: usize| format.get(i).copied().unwrap_or(0);
    let mut out = Vec::new();
    let mut i = 0;
    while i < format.len() && format[i] != 0 {
        let c = format[i];
        if c == b'%' && at(i + 1) == b's' {
            let end = argument
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(argument.len());
            out.extend_from_slice(&argument[..end]);
            i += 1;
        } else if c == b'\\' && (b'0'..=b'7').contains(&at(i + 1)) {
            let mut value = 0u32;
            let mut n = 0;
            while n < 3 && (b'0'..=b'7').contains(&at(i + 1)) {
                i += 1;
                value = value * 8 + u32::from(format[i] - b'0');
                n += 1;
            }
            let Ok(byte) = u8::try_from(value) else {
                streams.stdout(&out);
                streams.stderr(b"pcre2test: -printf octal escape is greater than \\377\n");
                return 1;
            };
            out.push(byte);
        } else if c == b'\\' && matches!(at(i + 1), b'n' | b'r' | b'\\') {
            i += 1;
            out.push(match format[i] {
                b'n' => b'\n',
                b'r' => b'\r',
                _ => b'\\',
            });
        } else {
            out.push(c);
        }
        i += 1;
    }
    streams.stdout(&out);
    0
}

/// `-tr`, which copies the standard input and changes one byte into
/// another.
fn helper_tr(args: &[Vec<u8>], streams: &mut dyn Streams) -> u8 {
    if args.len() < 2 {
        streams.stderr(b"pcre2test: -tr needs two arguments\n");
        return 1;
    }
    let (Some(from), Some(to)) = (helper_byte(&args[0]), helper_byte(&args[1])) else {
        streams.stderr(b"pcre2test: -tr arguments must each be a single byte\n");
        return 1;
    };
    let Ok(input) = streams.read_stdin() else {
        streams.stderr(b"pcre2test: -tr copy failed\n");
        return 1;
    };
    let output: Vec<u8> = input
        .iter()
        .map(|&c| if c == from { to } else { c })
        .collect();
    streams.stdout(&output);
    0
}

/// `-fixcrlf`, which copies the standard input and drops one carriage
/// return of a run of them that ends a line.
fn helper_fixcrlf(streams: &mut dyn Streams) -> u8 {
    let Ok(input) = streams.read_stdin() else {
        streams.stderr(b"pcre2test: -fixcrlf copy failed\n");
        return 1;
    };
    let mut output = Vec::with_capacity(input.len());
    let mut returns = 0usize;
    for &c in &input {
        if c == b'\r' {
            returns += 1;
            continue;
        }
        if c == b'\n' && returns >= 2 {
            returns -= 1;
        }
        output.extend(std::iter::repeat_n(b'\r', returns));
        returns = 0;
        output.push(c);
    }
    output.extend(std::iter::repeat_n(b'\r', returns));
    streams.stdout(&output);
    0
}

#[cfg(test)]
mod tests {
    use super::{helper_byte, text_mode};

    #[test]
    fn text_mode_drops_the_return_of_a_line_end_and_stops_at_ctrl_z() {
        assert_eq!(text_mode(b"a\r\nb\rc\r\r\nd"), b"a\nb\rc\r\nd");
        assert_eq!(text_mode(b"ab\x1acd\r\n"), b"ab");
        assert_eq!(text_mode(b"\r"), b"\r");
    }

    #[test]
    fn helper_byte_is_a_byte_or_an_octal_escape() {
        assert_eq!(helper_byte(b"x"), Some(b'x'));
        assert_eq!(helper_byte(b"\\0"), Some(0));
        assert_eq!(helper_byte(b"\\377"), Some(255));
        assert_eq!(helper_byte(b"\\400"), None);
        assert_eq!(helper_byte(b"\\1234"), None);
        assert_eq!(helper_byte(b"xy"), None);
        assert_eq!(helper_byte(b""), None);
        assert_eq!(helper_byte(b"\\"), Some(b'\\'));
    }
}
