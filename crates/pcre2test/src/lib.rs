//! A test driver compatible with `pcre2test` from PCRE2.
//!
//! The driver reads a test file, a sequence of patterns that are each
//! followed by subject lines, and writes what `pcre2test -q` writes. The
//! module layout follows pcre2test.c and pcre2test_inc.h of the original.
//!
//! The original includes pcre2test_inc.h once for each width of the code
//! units. Here the session and its modules are generic over the code unit,
//! and the places where the widths differ ask for `U::WIDTH`.
//!
//! A feature that the driver lacks so far reports itself with a line that
//! starts with `** Not implemented`. The original never prints such a line,
//! so the comparison with the expected output fails for the affected test.

#![forbid(unsafe_code)]

mod callout;
pub mod cli;
mod colour;
mod command;
pub mod config;
pub mod damage;
mod data;
mod display;
mod errors;
pub mod fuzz;
mod info;
mod input;
mod lists;
mod matching;
mod memory;
mod modifiers;
mod pattern;
mod posix;
mod printint;
mod substitute;
pub mod sys;
mod tables;
mod timing;

use crate::colour::Clr;
pub use errors::{error_list, error_list_in_mode};
pub use info::{show_info, PatternModifiers};
pub use input::LineSource;
use input::{is_space, skip_space, BinaryZero, LineReader};
use memory::{TestBlock, TestMemory};
use modifiers::{DatCtl, PatCtl, DEFAULT_OVECCOUNT};
use pcre2_oxide::raw::internal::TABLES_LENGTH;
use pcre2_oxide::raw::{Code, CodeUnit, CompileContext, MatchContext, MatchData};
pub use printint::{print_code, Listing};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

/// The limit on nested parentheses that the driver sets instead of the
/// default of the library.
pub(crate) const PARENS_NEST_DEFAULT: u32 = 220;

/// The characters that can delimit a pattern.
const PATTERN_DELIMITERS: &[u8] = b"/!\"'`%&-=_:;,@~";

/// The echo of one input line in the output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Echo {
    /// The 1-based number of the input line.
    pub line: usize,
    /// The offset in the output at which the echo starts.
    pub offset: usize,
}

/// The result of processing one test file.
#[derive(Debug)]
pub struct Run {
    /// Everything the driver wrote.
    pub output: Vec<u8>,
    /// What the original writes to its standard error stream.
    pub errors: Vec<u8>,
    /// The echoed input lines in input order. Lines inside a false `#if` are
    /// absent.
    pub echoes: Vec<Echo>,
    /// The 1-based numbers of the input lines that start a test, which is a
    /// pattern or a command line.
    pub test_starts: Vec<usize>,
    /// The exit code of the original for this input, 0 or 1.
    pub exit_code: i32,
    /// The patterns that got native code before their subject lines, with
    /// `run_native()`.
    pub native_patterns: usize,
}

/// The room of the stack of patterns, `PATSTACKSIZE` of pcre2test.c.
const PATSTACKSIZE: usize = 20;

/// The first size of the input buffers, `pbuffer8_size` of pcre2test.c.
const PBUFFER_START_SIZE: usize = 50000;

/// Processes a whole test file the way `pcre2test -q` does.
pub fn run(input: &[u8]) -> Run {
    run_in(input, Path::new("."))
}

/// Processes a whole test file like `run()`. The file names of commands
/// such as `#loadtables` start in the directory `files`.
pub fn run_in(input: &[u8], files: &Path) -> Run {
    run_session::<u8>(input, files)
}

/// The library that a run tests, by the width of its code units. The
/// options `-8`, `-16` and `-32` of pcre2test select it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Bits8,
    Bits16,
    Bits32,
}

/// Processes a whole test file like `run_in()`, with the library of a
/// mode.
pub fn run_in_mode(input: &[u8], files: &Path, mode: Mode) -> Run {
    match mode {
        Mode::Bits8 => run_session::<u8>(input, files),
        Mode::Bits16 => run_session::<u16>(input, files),
        Mode::Bits32 => run_session::<u32>(input, files),
    }
}

/// Processes a whole test file like `run_in()`, with native code for every
/// pattern that the code generator covers. The output tells nothing of it
/// and stays that of a library without JIT.
pub fn run_native(input: &[u8], files: &Path) -> Run {
    let mut session = Session::<u8>::in_dir(input, files);
    session.native = true;
    let exit_code = session.main_loop();
    session.into_run(exit_code)
}

/// What the command line of the original sets for a run, apart from the
/// files.
#[derive(Debug, Clone, Default)]
pub struct Settings {
    pub mode: Mode,
    /// `-q`, no version banner.
    pub quiet: bool,
    /// `-E`, only the lines that start with `#` are acted on.
    pub preprocess_only: bool,
    /// Options for every pattern, `PCRE2_AUTO_CALLOUT` of `-ac` and `-AC`.
    pub pattern_options: u32,
    /// Controls for every pattern, of `-b`, `-d`, `-i` and `-jit...`.
    pub pattern_control: u32,
    /// `-jit`, `-jitfast` and `-jitverify`.
    pub jit: bool,
    /// Controls for every subject, of `-dfa`.
    pub subject_control: u32,
    /// More controls for every subject, of `-AC`.
    pub subject_control2: u32,
    /// The text of `-pattern` and of `-subject`.
    pub pattern_modifiers: Option<Vec<u8>>,
    pub subject_modifiers: Option<Vec<u8>>,
    /// The repeats of compiling and of matching for `-t` and the like,
    /// and whether the totals are shown at the end.
    pub timeit: i32,
    pub timeitm: i32,
    pub show_total_times: bool,
    /// Colour in the output and in the standard error stream.
    pub colour_output: bool,
    pub colour_errors: bool,
    /// `-malloc`, each call is repeated with a failure of each request of
    /// memory in turn.
    pub malloc: bool,
    /// The output goes to a file, which is closed before the memory of the
    /// run is given back.
    pub output_to_file: bool,
}

/// A compiled pattern and a block of results with the memory functions of
/// the driver.
type TestCode<U> = Code<U, TestMemory>;
type TestMatchData<U> = MatchData<U, TestMemory>;

/// The name of a locale, its tables and the block that the original takes
/// for them.
type LocaleTables = (Vec<u8>, Arc<[u8; TABLES_LENGTH]>, Option<TestBlock<u8>>);

pub use colour::ColourSetting;

/// The streams of a run whose input comes line by line, from a terminal or
/// from a pipe: the output and the standard error stream, which get what a
/// line gives before the next line is read, and the prompts of a terminal.
/// With prompts the run is interactive, `INTERACTIVE()` of the original:
/// lines are not copied to the output, and an error skips no lines.
pub struct Streamed<'a> {
    pub output: Sink<'a>,
    pub errors: Sink<'a>,
    pub prompt: Option<Sink<'a>>,
}

/// Where bytes of the output go.
pub type Sink<'a> = Box<dyn FnMut(&[u8]) + 'a>;

/// Runs the test program on lines that come one by one. Returns the exit
/// code.
pub fn run_streamed<'a>(
    lines: input::LineSource<'a>,
    streamed: Streamed<'a>,
    settings: &Settings,
) -> i32 {
    match settings.mode {
        Mode::Bits8 => streamed_session::<u8>(lines, streamed, settings),
        Mode::Bits16 => streamed_session::<u16>(lines, streamed, settings),
        Mode::Bits32 => streamed_session::<u32>(lines, streamed, settings),
    }
}

fn streamed_session<'a, U: CodeUnit>(
    lines: input::LineSource<'a>,
    streamed: Streamed<'a>,
    settings: &Settings,
) -> i32 {
    let mut session = Session::<U>::in_dir(b"", Path::new("."));
    session.reader = LineReader::from_source(lines);
    session.streamed = Some(streamed);
    if session.apply(settings).is_err() {
        return 1;
    }
    if !settings.quiet {
        session.print(&format!(
            "PCRE2 version {}.{} {} ({}-bit)\n",
            pcre2_oxide::raw::PCRE2_MAJOR,
            pcre2_oxide::raw::PCRE2_MINOR,
            pcre2_oxide::raw::PCRE2_DATE,
            U::WIDTH
        ));
    }
    let exit_code = session.main_loop();
    session.flush();
    exit_code
}

/// Processes a whole test file with the settings of a command line. Its
/// banner, when not quiet, starts the output.
pub fn run_with(input: &[u8], files: &Path, settings: &Settings) -> Run {
    match settings.mode {
        Mode::Bits8 => run_session_with::<u8>(input, files, settings),
        Mode::Bits16 => run_session_with::<u16>(input, files, settings),
        Mode::Bits32 => run_session_with::<u32>(input, files, settings),
    }
}

/// The messages of the original for invalid `-pattern` and `-subject`
/// texts, which it writes to the standard error stream before it opens any
/// file. `None` when they are valid.
pub fn default_modifier_errors(settings: &Settings) -> Option<Vec<u8>> {
    let check = match settings.mode {
        Mode::Bits8 => Session::<u8>::in_dir(b"", Path::new(".")).apply(settings),
        Mode::Bits16 => Session::<u16>::in_dir(b"", Path::new(".")).apply(settings),
        Mode::Bits32 => Session::<u32>::in_dir(b"", Path::new(".")).apply(settings),
    };
    check.err()
}

fn run_session_with<U: CodeUnit>(input: &[u8], files: &Path, settings: &Settings) -> Run {
    let mut session = Session::<U>::in_dir(input, files);
    if let Err(errors) = session.apply(settings) {
        return Run {
            output: Vec::new(),
            errors,
            echoes: Vec::new(),
            test_starts: Vec::new(),
            exit_code: 1,
            native_patterns: 0,
        };
    }
    if !settings.quiet {
        // `print_version()` with the mode.
        session.print(&format!(
            "PCRE2 version {}.{} {} ({}-bit)\n",
            pcre2_oxide::raw::PCRE2_MAJOR,
            pcre2_oxide::raw::PCRE2_MINOR,
            pcre2_oxide::raw::PCRE2_DATE,
            U::WIDTH
        ));
    }
    let exit_code = session.main_loop();
    session.into_run(exit_code)
}

fn run_session<U: CodeUnit>(input: &[u8], files: &Path) -> Run {
    let mut session = Session::<U>::in_dir(input, files);
    let exit_code = session.main_loop();
    session.into_run(exit_code)
}

/// What the processing of a line asks the main loop to do next. The values
/// are those of the `PR_` enumeration in pcre2test.c.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Ok,
    /// Skip the subject lines up to the next blank line.
    Skip,
    /// Abandon the run.
    Abend,
    /// Skip the lines up to `#endif`.
    Endif,
}

struct Session<'a, U: CodeUnit = u8> {
    reader: LineReader<'a>,
    out: Vec<u8>,
    /// `-E`: only the lines that start with `#` are acted on.
    preprocess_only: bool,
    /// The input comes line by line, from a terminal or a pipe.
    streamed: Option<Streamed<'a>>,
    /// Colour in the output and in the standard error stream.
    colour_output: bool,
    colour_errors: bool,
    /// The timing of `-t` and the like.
    timing: timing::Timing,
    /// What goes to the standard error stream.
    err: Vec<u8>,
    echoes: Vec<Echo>,
    test_starts: Vec<usize>,
    /// Patterns get native code before their subject lines, and the number
    /// of those that got it.
    native: bool,
    native_patterns: usize,
    /// The current input line. A pattern that runs over several lines
    /// accumulates here, like in `buffer` of the original.
    buffer: Vec<u8>,
    /// The text of the current pattern in code units, after hex decoding
    /// or expansion, `pbuffer` of pcre2test_inc.h.
    pattern: Vec<U>,
    /// A compiled pattern is waiting for subject lines.
    active_pattern: bool,
    /// The compiled pattern is in UTF mode.
    pattern_utf: bool,
    inside_if: bool,
    forbid_utf: bool,
    restrict_for_perl_test: bool,
    /// The newline convention forced by `#newline_default`, or 0.
    local_newline_default: u32,
    /// The contexts and modifiers that `#pattern` and `#subject` set, and the
    /// ones of the current pattern and subject line, which start as copies
    /// of the defaults.
    default_pat_context: CompileContext,
    pat_context: CompileContext,
    default_dat_context: MatchContext<U>,
    dat_context: MatchContext<U>,
    def_patctl: PatCtl,
    pat_patctl: PatCtl,
    def_datctl: DatCtl,
    dat_datctl: DatCtl,
    /// The pattern that the subject lines are matched against.
    compiled_code: Option<Rc<TestCode<U>>>,
    /// The match data, which lives from one subject line to the next, and
    /// the count of pairs that it has room for.
    match_data: TestMatchData<U>,
    max_oveccount: u32,
    /// The workspace of the DFA matches, which a restart after a partial
    /// match goes on from, and the count of the DFA matches of the
    /// current pattern.
    dfa_workspace: Vec<i32>,
    dfa_matched: u32,
    /// The state of the callouts of the current match.
    callout_state: Arc<Mutex<callout::CalloutState>>,
    /// The stack of patterns of the push controls, `#save`, `#load` and
    /// `#pop`.
    patstack: Vec<Rc<TestCode<U>>>,
    /// The memory functions of the general context, which show the
    /// requests with `\=memory`, and `-malloc`, which fails them in turn.
    memory: TestMemory,
    malloc_testing: bool,
    output_to_file: bool,
    /// The directory in which the file names of commands start.
    files: PathBuf,
    /// The character tables that `#loadtables` loaded, `tables3` of the
    /// original.
    tables3: Option<Arc<[u8; TABLES_LENGTH]>>,
    /// The name of the last locale of a pattern with its tables,
    /// `locale_name` and `locale_tables` of the original.
    locale_tables: Option<LocaleTables>,
    /// The size of the input buffers of the original, `pbuffer8_size`. It
    /// limits a converted pattern.
    pbuffer_size: usize,
    /// The size of the buffer for a subject, `dbuffer_size` of the
    /// original. It grows with the subjects and goes into the message when
    /// a repeat in a subject does not fit into memory.
    dbuffer_size: usize,
    /// The size in bytes of the buffer for a pattern in wide code units,
    /// `pbuffer16_size` or `pbuffer32_size`. It grows with the patterns
    /// and limits a converted pattern in the wide modes.
    wide_buffer_size: usize,
    /// The pattern that the POSIX interface compiled, `preg` of the
    /// original.
    posix: Option<pcre2_oxide::raw::posix::RegexT>,
}

#[cfg(test)]
impl<'a> Session<'a> {
    fn new(input: &'a [u8]) -> Self {
        Self::in_dir(input, Path::new("."))
    }
}

/// The colour of the output belongs to the session. The functions of the
/// crate that print without one find it off again.
impl<U: CodeUnit> Drop for Session<'_, U> {
    fn drop(&mut self) {
        colour::set_output_colour(false);
    }
}

impl<'a, U: CodeUnit> Session<'a, U> {
    fn in_dir(input: &'a [u8], files: &Path) -> Self {
        colour::set_output_colour(false);
        let mut default_pat_context = CompileContext::new();
        default_pat_context.set_parens_nest_limit(PARENS_NEST_DEFAULT);
        let callout_state = Arc::default();
        let memory = TestMemory::new(Arc::clone(&callout_state));
        let match_data = MatchData::new_in(DEFAULT_OVECCOUNT, memory.clone());
        Session {
            reader: LineReader::new(input),
            out: Vec::new(),
            preprocess_only: false,
            streamed: None,
            colour_output: false,
            colour_errors: false,
            timing: timing::Timing::default(),
            err: Vec::new(),
            echoes: Vec::new(),
            test_starts: Vec::new(),
            native: false,
            native_patterns: 0,
            buffer: Vec::new(),
            pattern: Vec::new(),
            active_pattern: false,
            pattern_utf: false,
            inside_if: false,
            forbid_utf: false,
            restrict_for_perl_test: false,
            local_newline_default: 0,
            pat_context: default_pat_context.clone(),
            default_pat_context,
            default_dat_context: MatchContext::default(),
            dat_context: MatchContext::default(),
            def_patctl: PatCtl::default(),
            pat_patctl: PatCtl::default(),
            def_datctl: DatCtl::default(),
            dat_datctl: DatCtl::default(),
            compiled_code: None,
            match_data: match_data.expect("memory for the results of a match"),
            max_oveccount: DEFAULT_OVECCOUNT,
            dfa_workspace: vec![0; matching::DFA_WS_DIMENSION],
            dfa_matched: 0,
            callout_state,
            memory,
            malloc_testing: false,
            output_to_file: false,
            files: files.to_path_buf(),
            tables3: None,
            locale_tables: None,
            patstack: Vec::new(),
            pbuffer_size: PBUFFER_START_SIZE,
            dbuffer_size: 1 << 14,
            wide_buffer_size: 0,
            posix: None,
        }
    }

    /// What the session wrote, at its end.
    fn into_run(mut self, exit_code: i32) -> Run {
        Run {
            output: std::mem::take(&mut self.out),
            errors: std::mem::take(&mut self.err),
            echoes: std::mem::take(&mut self.echoes),
            test_starts: std::mem::take(&mut self.test_starts),
            exit_code,
            native_patterns: self.native_patterns,
        }
    }

    fn print(&mut self, text: &str) {
        self.out.extend_from_slice(text.as_bytes());
    }

    /// Prints in a colour, `cfprintf()` to the output file.
    fn cprint(&mut self, clr: colour::Clr, text: &str) {
        self.cprint_bytes(clr, text.as_bytes());
    }

    fn cprint_bytes(&mut self, clr: colour::Clr, text: &[u8]) {
        colour::cout(&mut self.out, clr, text);
    }

    fn not_implemented(&mut self, what: &str) {
        self.cprint(Clr::TestError, &format!("** Not implemented: {what}\n"));
    }

    /// Reads the next input line into the buffer from `start` on. `Err` is
    /// the exit code after input that the original refuses to read.
    fn read_line(&mut self, start: usize, prompt: &str) -> Result<Option<Vec<u8>>, i32> {
        if let Some(prompt_sink) = self.streamed.as_mut().and_then(|s| s.prompt.as_mut()) {
            prompt_sink(format!("{prompt} ").as_bytes());
        }
        match self.reader.next_line() {
            Ok(line) => {
                if let Some(line) = &line {
                    self.grow_for_line(start, line.len());
                }
                Ok(line)
            }
            Err(BinaryZero) => {
                self.cprint(Clr::TestError, "** Binary zero encountered in input\n");
                self.cprint(Clr::TestError, "** pcre2test run abandoned\n");
                Err(1)
            }
        }
    }

    /// Doubles the buffer size like `extend_inputline()` of the original,
    /// which reads with `fgets()` into the rest of the buffer and doubles the
    /// buffers whenever 1000 bytes or less are left.
    fn grow_for_line(&mut self, start: usize, length: usize) {
        let mut here = start;
        let mut left = length;
        while left > 0 {
            let rest = self.pbuffer_size.saturating_sub(here);
            if rest > 1000 {
                let read = left.min(rest - 1);
                here += read;
                left -= read;
            } else {
                self.pbuffer_size *= 2;
            }
        }
    }

    /// Copies an input line to the output and records where it went. Lines
    /// typed at a terminal are not copied.
    fn echo(&mut self, clr: colour::Clr, line: &[u8]) {
        if self.at_terminal() {
            return;
        }
        self.echoes.push(Echo {
            line: self.reader.line_number(),
            offset: self.out.len(),
        });
        self.cprint_bytes(clr, line);
    }

    /// Sets the defaults of a command line. The messages for invalid
    /// `-pattern` and `-subject` texts are the error.
    fn apply(&mut self, settings: &Settings) -> Result<(), Vec<u8>> {
        self.preprocess_only = settings.preprocess_only;
        self.malloc_testing = settings.malloc;
        self.output_to_file = settings.output_to_file;
        self.colour_output = settings.colour_output;
        self.colour_errors = settings.colour_errors;
        colour::set_output_colour(self.colour_output);
        self.timing.timeit = settings.timeit;
        self.timing.timeitm = settings.timeitm;
        self.timing.show_totals = settings.show_total_times;
        self.def_patctl.shared.options |= settings.pattern_options;
        self.def_patctl.shared.control |= settings.pattern_control;
        if settings.jit {
            self.def_patctl.jit = modifiers::JIT_DEFAULT;
        }
        self.def_datctl.shared.control |= settings.subject_control;
        self.def_datctl.shared.control2 |= settings.subject_control2;
        // The messages go to the standard error stream, with its colour.
        colour::set_output_colour(self.colour_errors);
        let start = self.out.len();
        let valid = settings
            .pattern_modifiers
            .as_ref()
            .is_none_or(|text| self.decode_modifiers(text, modifiers::Ctx::DefPat))
            && settings
                .subject_modifiers
                .as_ref()
                .is_none_or(|text| self.decode_modifiers(text, modifiers::Ctx::DefDat));
        colour::set_output_colour(self.colour_output);
        if valid {
            return Ok(());
        }
        Err(self.out.split_off(start))
    }

    /// The main loop of `main()` in pcre2test.c. Returns the exit code.
    fn main_loop(&mut self) -> i32 {
        let mut skipping = false;
        let mut skipping_endif = false;

        loop {
            self.flush();
            let expectdata = self.active_pattern;
            let prompt = if expectdata { "data>" } else { "  re>" };
            let line = match self.read_line(0, prompt) {
                Ok(Some(line)) => line,
                Ok(None) => break,
                Err(exit_code) => return exit_code,
            };
            let line = &line[..];

            // Lines inside a false #if are dropped without an echo.
            if skipping_endif {
                let is_endif =
                    line.starts_with(b"#endif") && line.get(6).is_none_or(|&c| is_space(c));
                if !is_endif {
                    continue;
                }
                skipping_endif = false;
            }

            let not_space = skip_space(line);
            let is_pattern_comment =
                line[0] == b'#' && line.get(1).is_none_or(|&c| is_space(c) || c == b'!');
            let is_data_comment = expectdata
                && not_space.starts_with(b"\\=")
                && not_space.get(2).is_none_or(|&c| is_space(c));

            let clr = if is_pattern_comment || is_data_comment {
                colour::Clr::Comment
            } else {
                colour::Clr::Input
            };
            self.echo(clr, line);
            // The original flushes its output after the copy of each line.
            self.flush();
            if self.preprocess_only && line[0] != b'#' {
                continue;
            }
            self.buffer.clear();
            self.buffer.extend_from_slice(line);

            let mut outcome = Outcome::Ok;

            // With a pattern set up, or while skipping after a failed one, a
            // blank line ends the test.
            if expectdata || skipping {
                if not_space.is_empty() {
                    // The pattern is given back at the end of its test,
                    // free_active_pattern().
                    self.compiled_code = None;
                    self.flush_callouts();
                    self.active_pattern = false;
                    skipping = false;
                } else if !skipping && !is_data_comment {
                    outcome = match self.process_data() {
                        Ok(outcome) => outcome,
                        Err(exit_code) => return exit_code,
                    };
                }
            } else if line[0] == b'#' {
                if is_pattern_comment {
                    continue;
                }
                self.test_starts.push(self.reader.line_number());
                outcome = self.process_command(line);
            } else if PATTERN_DELIMITERS.contains(&line[0]) {
                self.test_starts.push(self.reader.line_number());
                self.dfa_matched = 0;
                outcome = match self.process_pattern() {
                    Ok(outcome) => outcome,
                    Err(exit_code) => return exit_code,
                };
            } else if !not_space.is_empty() {
                self.test_starts.push(self.reader.line_number());
                let c = line[0];
                let mut message = b"** Invalid pattern delimiter '".to_vec();
                message.push(c);
                message.extend_from_slice(format!("' (x{c:x}).\n").as_bytes());
                self.cprint_bytes(colour::Clr::TestError, &message);
                outcome = Outcome::Skip;
            }

            match outcome {
                Outcome::Ok => {}
                // After an error at a terminal the next line is taken as
                // it comes.
                Outcome::Skip if self.at_terminal() => {}
                Outcome::Skip => skipping = true,
                Outcome::Endif => skipping_endif = true,
                Outcome::Abend => {
                    self.cprint(Clr::TestError, "** pcre2test run abandoned\n");
                    self.free_globals();
                    return 1;
                }
            }
        }

        if skipping_endif {
            self.cprint(Clr::TestError, "** Expected #endif\n");
            self.free_globals();
            return 1;
        }
        if self.at_terminal() {
            self.print("\n");
        }
        if self.timing.show_totals {
            for line in self.timing.totals() {
                self.cprint(colour::Clr::Profiling, &line);
            }
        }
        self.free_globals();
        0
    }

    /// The memory given back at the end of a run, `free_globals()` of
    /// pcre2test_inc.h. It shows only after a subject line that ended before
    /// it turned the showing of memory off, and only on the standard
    /// output, as the original closes a file of output before.
    fn free_globals(&mut self) {
        if self.output_to_file {
            self.memory.set_show(false);
        }
        self.locale_tables = None;
        self.match_data =
            MatchData::new_in(1, TestMemory::malloc()).expect("memory for an empty match data");
        self.compiled_code = None;
        while self.patstack.pop().is_some() {}
        // The two general contexts and the two of each other kind, made at
        // the start.
        for _ in 0..8 {
            self.memory.free_unremembered();
        }
        self.flush_callouts();
    }

    /// Gives the output so far to a streamed run, which shows it line by
    /// line.
    fn flush(&mut self) {
        if let Some(streamed) = &mut self.streamed {
            (streamed.output)(&self.out);
            self.out.clear();
            (streamed.errors)(&self.err);
            self.err.clear();
        }
    }

    /// The input comes from a terminal, `INTERACTIVE()` of the original.
    fn at_terminal(&self) -> bool {
        self.streamed.as_ref().is_some_and(|s| s.prompt.is_some())
    }
}
