//! A grep with the regular expressions of the PCRE2 port, a port of
//! pcre2grep.c of PCRE2.
//!
//! The program behaves like the original built for Unix without JIT and
//! without compressed files, so that the tests of the original apply on
//! every system. Callouts with a string run programs as in the original.

#![forbid(unsafe_code)]

/// `eprintln!` through the standard error stream in the text mode of the
/// C library, as the original writes its messages.
macro_rules! errorln {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!($crate::output::err_text(), $($arg)*);
    }};
}

mod bzip2;
mod files;
mod grep;
mod gzip;
mod lines;
mod options;
mod output;

use std::ffi::OsString;
use std::io::{BufWriter, Stdout, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard};

use pcre2_oxide::raw::{
    compile, get_error_message, Code, CompileContext, MatchContext, MatchData, Tables,
    PCRE2_CASELESS, PCRE2_EXTRA_ALLOW_LOOKAROUND_BSK, PCRE2_EXTRA_ASCII_BSD,
    PCRE2_EXTRA_ASCII_DIGIT, PCRE2_EXTRA_CASELESS_RESTRICT, PCRE2_EXTRA_MATCH_LINE,
    PCRE2_EXTRA_MATCH_WORD, PCRE2_FIRSTLINE, PCRE2_LITERAL, PCRE2_MATCH_INVALID_UTF,
    PCRE2_MULTILINE, PCRE2_NEWLINE_LF, PCRE2_UCP, PCRE2_UTF,
};

use options::{decode_number, find_letter, find_long, help, usage, Id, Item, Kind};

/// The starting size of a third of the buffer, `PCRE2GREP_BUFSIZE`.
pub const BUFSIZE: usize = 20480;
/// The largest size of a third of the buffer, `PCRE2GREP_MAX_BUFSIZE`.
pub const MAX_BUFSIZE: usize = 1_048_576;
/// The longest pattern, `MAXPATLEN`.
pub const MAXPATLEN: usize = 8192;

/// `add_pattern()` of the original. Adds a pattern to a list, or says that
/// it is too long.
fn add_pattern(list: &mut Vec<Pattern>, text: &[u8]) -> bool {
    if text.len() > MAXPATLEN {
        errorln!("pcre2grep: pattern is too long (limit is {MAXPATLEN} bytes)");
        return false;
    }
    list.push(Pattern::new(text));
    true
}
/// The number of groups that `-o` can show by default.
const DEFAULT_CAPTURE_MAX: u32 = 50;

/// The names of the newline conventions, in the order of their values.
const NEWLINES: [&str; 7] = ["DEFAULT", "CR", "LF", "CRLF", "ANY", "ANYCRLF", "NUL"];

/// A match ran into a limit, which the exit explains.
static RESOURCE_ERROR: AtomicBool = AtomicBool::new(false);

/// The standard output. It is buffered like the standard output of C for a
/// file, so that messages on the standard error come in the same order
/// with it as in the original.
static STDOUT: LazyLock<Mutex<BufWriter<Stdout>>> =
    LazyLock::new(|| Mutex::new(BufWriter::with_capacity(4096, std::io::stdout())));

/// The standard output, for writing.
pub fn out() -> MutexGuard<'static, BufWriter<Stdout>> {
    STDOUT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Notes that a match ran into a limit.
pub fn note_resource_error() {
    RESOURCE_ERROR.store(true, Ordering::Relaxed);
}

/// `pcre2grep_exit()`. Writes what is left of the output and ends the
/// program, with an explanation after a match that ran into a limit.
pub fn exit(rc: i32) -> ! {
    let _ = out().flush();
    if RESOURCE_ERROR.load(Ordering::Relaxed) {
        errorln!(
            "pcre2grep: Error {}, {}, {} or {} means that a resource limit was exceeded.",
            pcre2_oxide::raw::PCRE2_ERROR_JIT_STACKLIMIT,
            pcre2_oxide::raw::PCRE2_ERROR_MATCHLIMIT,
            pcre2_oxide::raw::PCRE2_ERROR_DEPTHLIMIT,
            pcre2_oxide::raw::PCRE2_ERROR_HEAPLIMIT
        );
        errorln!("pcre2grep: Check your regex for nested unlimited loops.");
    }
    std::process::exit(rc)
}

/// The treatment of file names in the output, `FN_` of the original. A
/// name is shown for the values after `Default`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FileNames {
    None,
    Default,
    MatchOnly,
    NoMatchOnly,
    Force,
}

/// What to do with directories, `dee_` of the original.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Directories {
    Read,
    Skip,
    Recurse,
}

/// The treatment of binary files, `BIN_` of the original.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryFiles {
    Binary,
    NoMatch,
    Text,
}

/// A pattern with its compiled form, `patstr` of the original.
pub struct Pattern {
    pub text: Vec<u8>,
    pub code: Option<Code>,
}

impl Pattern {
    fn new(text: &[u8]) -> Pattern {
        Pattern {
            text: text.to_vec(),
            code: None,
        }
    }
}

/// The settings of a run, the global variables of the original.
pub struct Grep {
    pub colour_string: String,
    pub colour_option: Option<Vec<u8>>,
    pub dee_option: Option<Vec<u8>>,
    pub devices_option: Option<Vec<u8>>,
    pub locale: Option<Vec<u8>>,
    pub newline_arg: Option<Vec<u8>>,
    pub group_separator: Option<Vec<u8>>,
    pub om_separator: Option<Vec<u8>>,
    pub stdin_name: Vec<u8>,
    pub output_text: Option<Vec<u8>>,

    /// The text after a file name on a line of its own, a newline, or a
    /// zero for `-Z`.
    pub printname_nl: Option<&'static [u8]>,
    /// The characters after a file name before a matching line and before
    /// a line of context. With `-Z` both are zeros.
    pub printname_colon: u8,
    pub printname_hyphen: u8,

    pub after_context: usize,
    pub before_context: usize,
    pub both_context: usize,
    pub binary_files: BinaryFiles,
    pub endlinetype: u32,
    pub count_limit: i64,
    pub counts_printed: u64,
    pub total_count: u64,
    pub bufthird: usize,
    pub max_bufthird: usize,
    pub dee_action: Directories,
    pub devices_skip: bool,
    pub error_count: u32,
    pub filenames: FileNames,

    pub pcre2_options: u32,
    pub extra_options: u32,
    pub heap_limit: u32,
    pub match_limit: u32,
    pub depth_limit: u32,
    pub capture_max: u32,

    pub all_matches: bool,
    pub case_restrict: bool,
    pub count_only: bool,
    pub do_colour: bool,
    /// The attributes of a console of Windows for a match and to go back
    /// to, when the colour goes to a console.
    pub console_colour: Option<(u16, u16)>,
    pub file_offsets: bool,
    pub hyphenpending: bool,
    pub invert: bool,
    pub line_buffered: bool,
    pub line_offsets: bool,
    pub multiline: bool,
    pub no_ucp: bool,
    pub number: bool,
    pub omit_zero_count: bool,
    pub quiet: bool,
    pub show_total_count: bool,
    pub silent: bool,
    pub utf: bool,
    pub posix_digit: bool,
    pub posix_pattern_file: bool,

    /// The group numbers of `-o`, `only_matching` of the original.
    pub only_matching: Vec<u32>,
    pub only_matching_set: bool,
    pub only_matching_count: u32,

    pub exclude_from: Vec<Vec<u8>>,
    pub include_from: Vec<Vec<u8>>,
    pub file_lists: Vec<Vec<u8>>,
    pub pattern_files: Vec<Vec<u8>>,

    pub patterns: Vec<Pattern>,
    pub include_patterns: Vec<Pattern>,
    pub exclude_patterns: Vec<Pattern>,
    pub include_dir_patterns: Vec<Pattern>,
    pub exclude_dir_patterns: Vec<Pattern>,

    pub compile_context: CompileContext,
    pub match_context: MatchContext,
    /// The two blocks for the matches of several patterns, of which the
    /// one at `match_data_toggle` is in use.
    pub match_data_pair: [MatchData; 2],
    pub match_data_toggle: usize,
    /// The buffer for the data of a file.
    pub buffer: Vec<u8>,
}

impl Default for Grep {
    fn default() -> Self {
        Grep {
            colour_string: "1;31".to_string(),
            colour_option: None,
            dee_option: None,
            devices_option: None,
            locale: None,
            newline_arg: None,
            group_separator: Some(b"--".to_vec()),
            om_separator: None,
            stdin_name: b"(standard input)".to_vec(),
            output_text: None,
            printname_nl: Some(grep::STDOUT_NL),
            printname_colon: b':',
            printname_hyphen: b'-',
            after_context: 0,
            before_context: 0,
            both_context: 0,
            binary_files: BinaryFiles::Binary,
            endlinetype: PCRE2_NEWLINE_LF,
            count_limit: -1,
            counts_printed: 0,
            total_count: 0,
            bufthird: BUFSIZE,
            max_bufthird: MAX_BUFSIZE,
            // The original skips directories by default on Windows.
            dee_action: if cfg!(windows) {
                Directories::Skip
            } else {
                Directories::Read
            },
            devices_skip: false,
            error_count: 0,
            filenames: FileNames::Default,
            pcre2_options: 0,
            extra_options: 0,
            heap_limit: u32::MAX,
            match_limit: 0,
            depth_limit: 0,
            capture_max: DEFAULT_CAPTURE_MAX,
            all_matches: false,
            case_restrict: false,
            count_only: false,
            do_colour: false,
            console_colour: None,
            file_offsets: false,
            hyphenpending: false,
            invert: false,
            line_buffered: false,
            line_offsets: false,
            multiline: false,
            no_ucp: false,
            number: false,
            omit_zero_count: false,
            quiet: false,
            show_total_count: false,
            silent: false,
            utf: false,
            posix_digit: false,
            posix_pattern_file: false,
            only_matching: Vec::new(),
            only_matching_set: false,
            only_matching_count: 0,
            exclude_from: Vec::new(),
            include_from: Vec::new(),
            file_lists: Vec::new(),
            pattern_files: Vec::new(),
            patterns: Vec::new(),
            include_patterns: Vec::new(),
            exclude_patterns: Vec::new(),
            include_dir_patterns: Vec::new(),
            exclude_dir_patterns: Vec::new(),
            compile_context: CompileContext::new(),
            match_context: MatchContext::new(),
            match_data_pair: [MatchData::new(1), MatchData::new(1)],
            match_data_toggle: 0,
            buffer: Vec::new(),
        }
    }
}

/// The bytes of a command line argument. Arguments that are no valid
/// Unicode, which Windows can pass, are taken as far as they go.
fn bytes_of(argument: OsString) -> Vec<u8> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        argument.into_vec()
    }
    #[cfg(not(unix))]
    {
        argument.to_string_lossy().into_owned().into_bytes()
    }
}

/// `FNBUFSIZ` of pcre2grep.c, the size of the buffer for a line of a file
/// of names.
const FNBUFSIZ: usize = 2048;

/// The lines of a file of names as `fgets()` reads them into the buffer of
/// `FNBUFSIZ` bytes in pcre2grep.c, `main()`. A longer line comes in parts
/// that are names of their own.
fn fgets_lines(content: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = content;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let limit = rest.len().min(FNBUFSIZ - 1);
        let length = rest[..limit]
            .iter()
            .position(|&c| c == b'\n')
            .map_or(limit, |i| i + 1);
        let (line, after) = rest.split_at(length);
        rest = after;
        Some(line)
    })
}

/// "1st", "2nd" and so on, `ordin()`.
fn ordin(n: usize) -> String {
    let suffix = match n % 100 {
        11..=13 => "th",
        m => match m % 10 {
            1 => "st",
            2 => "nd",
            3 => "rd",
            _ => "th",
        },
    };
    format!("{n}{suffix}")
}

impl Grep {
    /// `handle_option()`, for an option without data.
    fn handle_option(&mut self, id: Id) {
        match id {
            Id::FileOffsets => self.file_offsets = true,
            Id::Help => {
                let _ = out().write_all(help().as_bytes());
                exit(0);
            }
            Id::LineBuffered => self.line_buffered = true,
            Id::LineOffsets => {
                self.line_offsets = true;
                self.number = true;
            }
            Id::NoJit | Id::Null => {}
            Id::AllowLookaroundBsk => self.extra_options |= PCRE2_EXTRA_ALLOW_LOOKAROUND_BSK,
            Id::NoGroupSeparator => self.group_separator = None,
            Id::PosixPatternFile => self.posix_pattern_file = true,
            Id::PosixDigit => self.posix_digit = true,
            Id::Letter(c) => match c {
                b'a' => self.binary_files = BinaryFiles::Text,
                b'c' => self.count_only = true,
                b'E' => self.case_restrict = true,
                b'F' => self.pcre2_options |= PCRE2_LITERAL,
                b'H' => self.filenames = FileNames::Force,
                b'I' => self.binary_files = BinaryFiles::NoMatch,
                b'h' => self.filenames = FileNames::None,
                b'i' => self.pcre2_options |= PCRE2_CASELESS,
                b'l' => {
                    self.omit_zero_count = true;
                    self.filenames = FileNames::MatchOnly;
                }
                b'L' => self.filenames = FileNames::NoMatchOnly,
                b'M' => {
                    self.multiline = true;
                    self.pcre2_options |= PCRE2_MULTILINE | PCRE2_FIRSTLINE;
                }
                b'n' => self.number = true,
                b'o' => self.add_only_matching(0),
                b'P' => self.no_ucp = true,
                b'q' => self.quiet = true,
                b'r' => self.dee_action = Directories::Recurse,
                b's' => self.silent = true,
                b't' => self.show_total_count = true,
                b'u' => {
                    self.pcre2_options |= PCRE2_UTF | PCRE2_UCP;
                    self.utf = true;
                }
                b'U' => {
                    self.pcre2_options |= PCRE2_UTF | PCRE2_MATCH_INVALID_UTF | PCRE2_UCP;
                    self.utf = true;
                }
                b'v' => self.invert = true,
                b'V' => {
                    let _ = write!(
                        out(),
                        "pcre2grep version {}.{} {}",
                        pcre2_oxide::raw::PCRE2_MAJOR,
                        pcre2_oxide::raw::PCRE2_MINOR,
                        pcre2_oxide::raw::PCRE2_DATE
                    );
                    let _ = out().write_all(grep::STDOUT_NL);
                    exit(0);
                }
                b'w' => self.extra_options |= PCRE2_EXTRA_MATCH_WORD,
                b'x' => self.extra_options |= PCRE2_EXTRA_MATCH_LINE,
                b'Z' => {
                    self.printname_colon = 0;
                    self.printname_hyphen = 0;
                    self.printname_nl = None;
                }
                _ => {
                    errorln!("pcre2grep: Unknown option -{}", char::from(c));
                    exit(usage(2));
                }
            },
            _ => {}
        }
    }

    fn add_only_matching(&mut self, n: u32) {
        self.only_matching.push(n);
        self.only_matching_set = true;
    }

    /// Stores the data of an option that has some.
    fn option_data(&mut self, op: &Item, data: &[u8], longop: bool) {
        match op.kind {
            Kind::OptNumbers => {
                let n = decode_number(data, op, longop);
                self.add_only_matching(n as u32);
            }
            Kind::PatList => {
                let list = match op.id {
                    Id::Exclude => &mut self.exclude_patterns,
                    Id::Include => &mut self.include_patterns,
                    Id::ExcludeDir => &mut self.exclude_dir_patterns,
                    Id::IncludeDir => &mut self.include_dir_patterns,
                    _ => &mut self.patterns,
                };
                if !add_pattern(list, data) {
                    exit(2);
                }
            }
            Kind::FileList => {
                let list = match op.id {
                    Id::ExcludeFrom => &mut self.exclude_from,
                    Id::IncludeFrom => &mut self.include_from,
                    Id::FileList => &mut self.file_lists,
                    _ => &mut self.pattern_files,
                };
                list.push(data.to_vec());
            }
            Kind::BinFiles => {
                self.binary_files = match data {
                    b"binary" => BinaryFiles::Binary,
                    b"without-match" => BinaryFiles::NoMatch,
                    b"text" => BinaryFiles::Text,
                    _ => {
                        errorln!(
                            "pcre2grep: unknown value \"{}\" for binary-files",
                            String::from_utf8_lossy(data)
                        );
                        exit(usage(2));
                    }
                }
            }
            Kind::Text | Kind::OptText => {
                let value = Some(data.to_vec());
                match op.id {
                    Id::Colour => self.colour_option = value,
                    Id::Letter(b'D') => self.devices_option = value,
                    Id::Letter(b'd') => self.dee_option = value,
                    Id::GroupSeparator => self.group_separator = value,
                    Id::Label => self.stdin_name = data.to_vec(),
                    Id::Locale => self.locale = value,
                    Id::Letter(b'N') => self.newline_arg = value,
                    Id::Letter(b'O') => self.output_text = value,
                    Id::OmSeparator => self.om_separator = value,
                    _ => {}
                }
            }
            Kind::Number | Kind::U32Number | Kind::Size | Kind::NoData => {
                let n = decode_number(data, op, longop);
                match op.id {
                    Id::Letter(b'A') => self.after_context = n as usize,
                    Id::Letter(b'B') => self.before_context = n as usize,
                    Id::Letter(b'C') => self.both_context = n as usize,
                    // The original keeps the count in an int.
                    Id::Letter(b'm') => self.count_limit = i64::from(n as i32),
                    Id::BufferSize => self.bufthird = n as usize,
                    Id::MaxBufferSize => self.max_bufthird = n as usize,
                    Id::HeapLimit => self.heap_limit = n as u32,
                    Id::MatchLimit => self.match_limit = n as u32,
                    Id::DepthLimit => self.depth_limit = n as u32,
                    Id::OmCapture => self.capture_max = n as u32,
                    _ => {}
                }
            }
        }
    }

    /// The option loop of `main()`. Returns the arguments after the
    /// options and whether `--` ended them.
    fn parse_options(&mut self, args: &[Vec<u8>]) -> (usize, bool) {
        let mut i = 0;
        let mut options_terminated = false;
        while i < args.len() {
            let arg = &args[i];
            if arg.first() != Some(&b'-') {
                break;
            }
            // A lone `-` is the standard input once there are patterns.
            if arg.len() == 1 {
                if !self.pattern_files.is_empty() || !self.patterns.is_empty() {
                    break;
                }
                exit(usage(2));
            }
            let (op, mut data, longop, longopwasequals): (&Item, Option<&[u8]>, bool, bool);
            if arg[1] == b'-' {
                if arg.len() == 2 {
                    options_terminated = true;
                    i += 1;
                    break;
                }
                let Some((found, found_data, equals)) = find_long(&arg[2..]) else {
                    errorln!("pcre2grep: Unknown option {}", String::from_utf8_lossy(arg));
                    exit(usage(2));
                };
                (op, data, longop, longopwasequals) = (found, found_data, true, equals);
            } else {
                // Letters without data may share an argument. The last one,
                // or one with data, is handled below.
                let mut s = 1;
                let found = loop {
                    let Some(found) = find_letter(arg[s]) else {
                        errorln!(
                            "pcre2grep: Unknown option letter '{}' in \"{}\"",
                            char::from(arg[s]),
                            String::from_utf8_lossy(arg)
                        );
                        exit(usage(2));
                    };
                    if s + 1 == arg.len() {
                        break found;
                    }
                    let has_data = match found.kind {
                        Kind::OptNumbers => arg[s + 1].is_ascii_digit(),
                        kind => kind != Kind::NoData,
                    };
                    if has_data {
                        break found;
                    }
                    self.handle_option(found.id);
                    s += 1;
                };
                let rest = &arg[s + 1..];
                (op, data, longop, longopwasequals) =
                    (found, (!rest.is_empty()).then_some(rest), false, false);
            }

            if op.kind == Kind::NoData {
                self.handle_option(op.id);
                i += 1;
                continue;
            }
            // An option whose data may be absent has it only in the same
            // argument.
            if data.is_none_or(<[u8]>::is_empty)
                && matches!(op.kind, Kind::OptText | Kind::OptNumbers)
            {
                match op.id {
                    Id::Colour => self.colour_option = Some(b"auto".to_vec()),
                    _ => self.add_only_matching(0),
                }
                i += 1;
                continue;
            }
            if data.is_none_or(<[u8]>::is_empty) {
                if i + 1 >= args.len() || longopwasequals {
                    errorln!(
                        "pcre2grep: Data missing after {}",
                        String::from_utf8_lossy(arg)
                    );
                    exit(usage(2));
                }
                i += 1;
                data = Some(&args[i]);
            }
            self.option_data(op, data.unwrap_or_default(), longop);
            i += 1;
        }
        (i, options_terminated)
    }
}

fn main() {
    let mut args: Vec<Vec<u8>> = std::env::args_os().skip(1).map(bytes_of).collect();
    let mut grep = Grep::default();
    let (first, options_terminated) = grep.parse_options(&args);
    // GNU grep also takes a `--` after the positional arguments. The first
    // one goes, unless `--` already ended the options.
    if !options_terminated {
        if let Some(at) = args[first..].iter().position(|arg| arg == b"--") {
            args.remove(first + at);
        }
    }
    let rc = grep.run(&args[first..]);
    exit(rc);
}

/// The lists of patterns that files can add to.
#[derive(Clone, Copy)]
enum PatternList {
    Match,
    Include,
    Exclude,
}

/// Where a pattern comes from, for the messages about errors in it.
enum Source<'a> {
    /// A line of a file.
    File(&'a [u8], usize),
    /// The command line, for patterns of some kind, with the number of the
    /// pattern among several or zero for a single one.
    CommandLine(&'a str, usize),
}

/// `compile_pattern()`. With `-F` a pattern may have several lines, and the
/// lines after the first become patterns of their own after it.
fn compile_pattern(
    list: &mut Vec<Pattern>,
    index: usize,
    options: u32,
    grep: &Grep,
    from: Source,
) -> bool {
    if list[index].code.is_some() {
        return true;
    }
    let mut length = list[index].text.len();
    if options & PCRE2_LITERAL != 0 {
        let text = &list[index].text;
        let (end, ellength) = lines::end_of_line(text, 0, text.len(), grep.endlinetype, grep.utf);
        if ellength != 0 {
            length = end - ellength;
            let rest = Pattern::new(&text[end..]);
            list.insert(index + 1, rest);
        }
    }
    let pattern = &list[index].text[..length];
    match compile(pattern, options, Some(&grep.compile_context)) {
        Ok(code) => {
            list[index].code = Some(code);
            true
        }
        Err(error) => {
            let offset = error.offset.min(length);
            let mut buffer = [0u8; 256];
            let n = get_error_message(error.code, &mut buffer).max(0) as usize;
            let message = String::from_utf8_lossy(&buffer[..n]);
            match from {
                Source::File(file, line) => errorln!(
                    "pcre2grep: Error in regex in line {line} of {} at offset {offset}: {message}",
                    String::from_utf8_lossy(file)
                ),
                Source::CommandLine(what, 0) => {
                    errorln!("pcre2grep: Error in {what} regex at offset {offset}: {message}")
                }
                Source::CommandLine(what, count) => errorln!(
                    "pcre2grep: Error in {} {what} regex at offset {offset}: {message}",
                    ordin(count)
                ),
            }
            false
        }
    }
}

impl Grep {
    fn list_of(&mut self, which: PatternList) -> &mut Vec<Pattern> {
        match which {
            PatternList::Match => &mut self.patterns,
            PatternList::Include => &mut self.include_patterns,
            PatternList::Exclude => &mut self.exclude_patterns,
        }
    }

    /// `read_pattern_file()`. Reads patterns, one in each line, and compiles
    /// them into a list. Without POSIX semantics, white space at the end of
    /// a line goes and empty lines are skipped.
    fn read_pattern_file(&mut self, name: &[u8], which: PatternList) -> bool {
        // Files of patterns are opened in text mode, `fopen(name, "r")`.
        let content = match files::read_whole(name, true) {
            Ok(content) => content,
            Err(error) => {
                errorln!(
                    "pcre2grep: Failed to open {}: {}",
                    String::from_utf8_lossy(name),
                    files::strerror(&error)
                );
                return false;
            }
        };
        let filename = if name == b"-" {
            self.stdin_name.clone()
        } else {
            name.to_vec()
        };
        let mut list = std::mem::take(self.list_of(which));
        let mut ok = true;
        let mut linenumber = 0;
        'lines: for mut line in
            files::pattern_lines(&content, MAXPATLEN + 20, self.posix_pattern_file)
        {
            if !self.posix_pattern_file {
                while line.last().is_some_and(options::is_space) {
                    line = &line[..line.len() - 1];
                }
            }
            linenumber += 1;
            if !self.posix_pattern_file && line.is_empty() {
                continue;
            }
            if !add_pattern(&mut list, line) {
                ok = false;
                break;
            }
            let mut index = list.len() - 1;
            while index < list.len() {
                let from = Source::File(&filename, linenumber);
                if !compile_pattern(&mut list, index, self.pcre2_options, self, from) {
                    ok = false;
                    break 'lines;
                }
                index += 1;
            }
        }
        *self.list_of(which) = list;
        ok
    }

    /// Compiles the patterns of the command line in a list.
    fn compile_list(&mut self, list: &mut Vec<Pattern>, what: &str) -> bool {
        let mut index = 0;
        while index < list.len() {
            let count = if index == 0 && list.len() == 1 {
                0
            } else {
                index + 1
            };
            if !compile_pattern(
                list,
                index,
                self.pcre2_options,
                self,
                Source::CommandLine(what, count),
            ) {
                return false;
            }
            index += 1;
        }
        true
    }

    /// Compiles one of the lists of the command line in place.
    fn compile_field(&mut self, field: fn(&mut Grep) -> &mut Vec<Pattern>, what: &str) -> bool {
        let mut list = std::mem::take(field(self));
        let ok = self.compile_list(&mut list, what);
        *field(self) = list;
        ok
    }

    /// The part of `main()` after the options. Returns the exit code.
    fn run(&mut self, args: &[Vec<u8>]) -> i32 {
        if self.both_context > 0 {
            if self.after_context == 0 {
                self.after_context = self.both_context;
            }
            if self.before_context == 0 {
                self.before_context = self.both_context;
            }
        }

        self.only_matching_count = u32::from(self.only_matching_set)
            + u32::from(self.output_text.is_some())
            + u32::from(self.file_offsets)
            + u32::from(self.line_offsets);
        if self.only_matching_count > 1 {
            errorln!(
                "pcre2grep: Cannot mix --only-matching, --output, --file-offsets and/or --line-offsets"
            );
            exit(usage(2));
        }
        for &n in &self.only_matching {
            if n > self.capture_max {
                errorln!("pcre2grep: Requested group {n} cannot be captured.");
                errorln!("pcre2grep: Use --om-capture to increase the size of the capture vector.");
                return 2;
            }
        }

        if let Some(text) = &self.output_text {
            if !output::syntax_check_output_text(text, false, self.utf) {
                return 2;
            }
        }

        let offset_size = self.capture_max.saturating_add(1);
        self.match_data_pair = [MatchData::new(offset_size), MatchData::new(offset_size)];

        if self.heap_limit != u32::MAX {
            self.match_context.set_heap_limit(self.heap_limit);
        }
        if self.match_limit > 0 {
            self.match_context.set_match_limit(self.match_limit);
        }
        if self.depth_limit > 0 {
            self.match_context.set_depth_limit(self.depth_limit);
        }

        // A locale gives the character tables of the C library for it.
        let (locale, from) = match &self.locale {
            Some(locale) => (Some(locale.clone()), "--locale"),
            None => match std::env::var_os("LC_ALL") {
                Some(locale) => (Some(bytes_of(locale)), "LC_ALL"),
                None => (std::env::var_os("LC_CTYPE").map(bytes_of), "LC_CTYPE"),
            },
        };
        if let Some(locale) = locale {
            let Some(tables) = pcre2_oxide_sys::tables_for_locale(&locale) else {
                errorln!(
                    "pcre2grep: Failed to set locale {} (obtained from {from})",
                    String::from_utf8_lossy(&locale)
                );
                return 2;
            };
            self.compile_context
                .set_character_tables(Some(Tables::Shared(std::sync::Arc::new(tables))));
        }

        if let Some(option) = self
            .colour_option
            .clone()
            .filter(|option| option != b"never")
        {
            match &option[..] {
                b"always" => self.do_colour = true,
                b"auto" => self.do_colour = pcre2_oxide_sys::c_isatty(1),
                _ => {
                    errorln!(
                        "pcre2grep: Unknown colour setting \"{}\"",
                        String::from_utf8_lossy(&option)
                    );
                    return 2;
                }
            }
            if self.do_colour {
                let colour = [
                    "PCRE2GREP_COLOUR",
                    "PCRE2GREP_COLOR",
                    "PCREGREP_COLOUR",
                    "PCREGREP_COLOR",
                ]
                .iter()
                .find_map(|name| std::env::var(name).ok())
                .or_else(|| {
                    std::env::var("GREP_COLORS")
                        .ok()
                        .and_then(|gc| parse_grep_colors(&gc))
                })
                .or_else(|| std::env::var("GREP_COLOR").ok());
                if let Some(colour) =
                    colour.filter(|c| c.bytes().all(|b| b == b';' || b.is_ascii_digit()))
                {
                    self.colour_string = colour;
                }
                // On Windows the original colours a console with its
                // attributes, and other output with the escapes of ANSI,
                // `init_colour_output()`. A colour that decodes to no
                // attributes turns colour off.
                if cfg!(windows) {
                    // Output that is no console gets escapes, and the
                    // attributes start from none.
                    let to_console = pcre2_oxide_sys::c_isatty(1);
                    let base = if to_console {
                        pcre2_oxide_sys::console_attributes().unwrap_or(0)
                    } else {
                        0
                    };
                    let matched = output::console_colour(&self.colour_string, base);
                    if matched == 0 {
                        self.do_colour = false;
                    } else if to_console {
                        self.console_colour = Some((matched, base));
                    }
                }
            }
        }
        self.all_matches = self.do_colour || self.only_matching_count != 0;

        if let Some(arg) = &self.newline_arg {
            match NEWLINES[1..]
                .iter()
                .position(|name| name.as_bytes().eq_ignore_ascii_case(arg))
            {
                Some(index) => {
                    self.endlinetype = index as u32 + 1;
                    self.compile_context.set_newline(self.endlinetype);
                }
                None => {
                    errorln!(
                        "pcre2grep: Invalid newline specifier \"{}\"",
                        String::from_utf8_lossy(arg)
                    );
                    return 2;
                }
            }
        } else {
            self.endlinetype = pcre2_oxide::raw::config::NEWLINE_DEFAULT;
        }

        if let Some(option) = &self.dee_option {
            self.dee_action = match &option[..] {
                b"read" => Directories::Read,
                b"recurse" => Directories::Recurse,
                b"skip" => Directories::Skip,
                _ => {
                    errorln!(
                        "pcre2grep: Invalid value \"{}\" for -d",
                        String::from_utf8_lossy(option)
                    );
                    return 2;
                }
            };
        }
        if let Some(option) = &self.devices_option {
            self.devices_skip = match &option[..] {
                b"read" => false,
                b"skip" => true,
                _ => {
                    errorln!(
                        "pcre2grep: Invalid value \"{}\" for -D",
                        String::from_utf8_lossy(option)
                    );
                    return 2;
                }
            };
        }

        if self.no_ucp {
            self.pcre2_options &= !PCRE2_UCP;
        }
        if self.case_restrict {
            self.extra_options |= PCRE2_EXTRA_CASELESS_RESTRICT;
        }
        if self.posix_digit {
            self.extra_options |= PCRE2_EXTRA_ASCII_BSD | PCRE2_EXTRA_ASCII_DIGIT;
        }
        self.compile_context
            .set_compile_extra_options(self.extra_options);

        // The callouts with strings run as in the original. The settings of
        // the output are final now.
        self.match_context
            .set_callout(Some(output::callout(self.style())));

        if self.bufthird == 0 {
            errorln!("pcre2grep: --buffer-size must be greater than zero");
            return 2;
        }

        // The main buffer is three times a third, and it grows up to three
        // times the largest third.
        if self.bufthird > usize::MAX / 3 {
            errorln!(
                "pcre2grep: Out-of-range number \"{}\" after --buffer-size",
                self.bufthird
            );
            usage(2);
            return 2;
        }
        self.max_bufthird = self.max_bufthird.min(usize::MAX / 3);

        // Without -e and -f, the first argument is the pattern.
        let mut args = args;
        if self.patterns.is_empty() && self.pattern_files.is_empty() {
            let Some((pattern, rest)) = args.split_first() else {
                return usage(2);
            };
            if !add_pattern(&mut self.patterns, pattern) {
                return 2;
            }
            args = rest;
        }

        if !self.compile_field(|grep| &mut grep.patterns, "command-line") {
            return 2;
        }
        for name in self.pattern_files.clone() {
            if !self.read_pattern_file(&name, PatternList::Match) {
                return 2;
            }
        }

        // -F, -w and -x are not for the patterns of file names.
        self.pcre2_options &= !PCRE2_LITERAL;
        self.compile_context.set_compile_extra_options(0);
        if !self.compile_field(|grep| &mut grep.include_patterns, "--include")
            || !self.compile_field(|grep| &mut grep.exclude_patterns, "--exclude")
            || !self.compile_field(|grep| &mut grep.include_dir_patterns, "--include-dir")
            || !self.compile_field(|grep| &mut grep.exclude_dir_patterns, "--exclude-dir")
        {
            return 2;
        }
        for name in self.include_from.clone() {
            if !self.read_pattern_file(&name, PatternList::Include) {
                return 2;
            }
        }
        for name in self.exclude_from.clone() {
            if !self.read_pattern_file(&name, PatternList::Exclude) {
                return 2;
            }
        }

        // Without files the standard input is searched.
        if self.file_lists.is_empty() && args.is_empty() {
            let name = self.stdin_name.clone();
            let printname = (self.filenames > FileNames::Default).then_some(&name[..]);
            let rc = self.grep_stdin(printname);
            if rc <= 1 {
                self.show_total();
            }
            return rc;
        }

        let mut rc = 1;
        let merge = |rc: &mut i32, frc: i32| {
            if frc > 1 {
                *rc = frc;
            } else if frc == 0 && *rc == 1 {
                *rc = 0;
            }
        };
        for list in self.file_lists.clone() {
            // The standard input is read a line at a time, so that a name
            // `-` in it searches the rest.
            let content = match list.as_slice() {
                b"-" => None,
                _ => match files::read_whole(&list, false) {
                    Ok(content) => Some(content),
                    Err(error) => {
                        errorln!(
                            "pcre2grep: Failed to open {}: {}",
                            String::from_utf8_lossy(&list),
                            files::strerror(&error)
                        );
                        return 2;
                    }
                },
            };
            let mut lines = content.as_deref().map(fgets_lines);
            loop {
                let line = match &mut lines {
                    Some(lines) => lines.next().map(<[u8]>::to_vec),
                    None => files::stdin_fgets(FNBUFSIZ),
                };
                let Some(line) = line else {
                    break;
                };
                // A name ends at a zero byte.
                let mut name = &line[..line.iter().position(|&c| c == 0).unwrap_or(line.len())];
                while name.last().is_some_and(options::is_space) {
                    name = &name[..name.len() - 1];
                }
                if !name.is_empty() {
                    let frc = self.grep_or_recurse(name, false);
                    merge(&mut rc, frc);
                }
            }
        }

        let only_one_at_top = args.len() == 1 && self.file_lists.is_empty();
        for arg in args {
            let frc = self.grep_or_recurse(arg, only_one_at_top);
            merge(&mut rc, frc);
        }

        self.show_total();
        rc
    }

    /// Shows the number of matches of all files for `-t`, unless it is the
    /// count of one file that was shown already.
    fn show_total(&self) {
        if !self.quiet
            && self.show_total_count
            && self.counts_printed != 1
            && self.filenames != FileNames::NoMatchOnly
        {
            if self.counts_printed != 0 && self.filenames >= FileNames::Default {
                grep::put(b"TOTAL:");
            }
            grep::put(format!("{}", self.total_count).as_bytes());
            grep::put(grep::STDOUT_NL);
        }
    }
}

/// The colour of `ms=` or `mt=` in `GREP_COLORS`, `parse_grep_colors()`.
fn parse_grep_colors(gc: &str) -> Option<String> {
    let at = gc.find("ms=").or_else(|| gc.find("mt="))?;
    Some(
        gc[at + 3..]
            .chars()
            .take_while(|&c| c != ':')
            .take(15)
            .collect(),
    )
}
