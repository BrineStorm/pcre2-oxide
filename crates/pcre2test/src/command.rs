//! Command lines, which start with `#`. After `process_command()` in
//! pcre2test_inc.h.

use crate::colour::Clr;
use crate::TestCode;
use pcre2_oxide::raw::config::NEWLINE_DEFAULT;

use crate::errors::print_error_message;
use crate::input::{is_space, skip_space};
use crate::modifiers::PatCtl;
use crate::modifiers::{Ctx, CTL_JITVERIFY, JIT_DEFAULT};
use crate::{Outcome, Session, PATSTACKSIZE};
use pcre2_oxide::raw::internal::TABLES_LENGTH;
use pcre2_oxide::raw::{
    serialize_decode_in, serialize_encode, serialize_get_number_of_codes, CodeUnit, PCRE2_UTF,
};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

/// `newlines` in pcre2test.c. The index is the value of `PCRE2_NEWLINE_xx`.
pub(crate) const NEWLINES: &[&str] = &["DEFAULT", "CR", "LF", "CRLF", "ANY", "ANYCRLF", "NUL"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Command {
    Endif,
    ForbidUtf,
    If,
    Load,
    LoadTables,
    NewlineDefault,
    Pattern,
    Perltest,
    Pop,
    PopCopy,
    Save,
    Subject,
}

/// `cmdlist` in pcre2test.c.
const COMMANDS: &[(&str, Command)] = &[
    ("endif", Command::Endif),
    ("forbid_utf", Command::ForbidUtf),
    ("if", Command::If),
    ("load", Command::Load),
    ("loadtables", Command::LoadTables),
    ("newline_default", Command::NewlineDefault),
    ("pattern", Command::Pattern),
    ("perltest", Command::Perltest),
    ("pop", Command::Pop),
    ("popcopy", Command::PopCopy),
    ("save", Command::Save),
    ("subject", Command::Subject),
];

/// The conditions that `#if` can test with their values in this build. They
/// are the entries of `coptlist` in pcre2test.c that give a boolean or a
/// number. The link size is the effective one of the width, in bytes. All
/// three widths are supported, as in a build of the original with all of
/// its libraries.
fn conditions<U: CodeUnit>() -> [(&'static str, usize); 10] {
    [
        ("backslash-C", 1),
        ("ebcdic", 0),
        ("ebcdic-io", 0),
        ("ebcdic-nl25", 0),
        ("jit", 0),
        ("linksize", U::LINK_SIZE * (U::WIDTH as usize / 8)),
        ("pcre2-16", 1),
        ("pcre2-32", 1),
        ("pcre2-8", 1),
        ("unicode", 1),
    ]
}

impl<U: CodeUnit> Session<'_, U> {
    pub(crate) fn process_command(&mut self, line: &[u8]) -> Outcome {
        let found = COMMANDS.iter().find(|(name, _)| {
            line[1..].starts_with(name.as_bytes())
                && line.get(name.len() + 1).is_none_or(|&c| is_space(c))
        });

        // For an unknown command the original goes on with the name of the
        // last entry of its table.
        let (name, command) = match found {
            Some(&(name, command)) => (name, Some(command)),
            None => (COMMANDS[COMMANDS.len() - 1].0, None),
        };
        let argument = line.get(name.len() + 1..).unwrap_or_default();

        // With -E only the commands for conditions are obeyed,
        // pcre2test_inc.h, process_command().
        if self.preprocess_only && !matches!(command, Some(Command::If | Command::Endif)) {
            return Outcome::Ok;
        }

        if self.restrict_for_perl_test
            && !matches!(
                command,
                Some(Command::Pattern | Command::Subject | Command::If | Command::Endif)
            )
        {
            self.cprint(
                Clr::TestError,
                &format!("** #{name} is not allowed after #perltest\n"),
            );
            return Outcome::Abend;
        }

        let Some(command) = command else {
            let mut message = b"** Unknown command: ".to_vec();
            message.extend_from_slice(line);
            self.cprint_bytes(Clr::TestError, &message);
            return Outcome::Ok;
        };

        match command {
            Command::ForbidUtf => self.forbid_utf = true,
            Command::Perltest => self.restrict_for_perl_test = true,
            Command::NewlineDefault => self.local_newline_default = forced_newline(argument),
            Command::If => return self.command_if(argument, line),
            Command::Endif => {
                if !self.inside_if {
                    self.cprint(Clr::TestError, "** Unexpected #endif\n");
                    return Outcome::Abend;
                }
                self.inside_if = false;
            }
            // Set the default pattern modifiers. An error is reported, and
            // the modifiers before it stay set.
            Command::Pattern => {
                self.decode_modifiers(argument, Ctx::DefPat);
                let defaults = &mut self.def_patctl;
                if defaults.jit == 0 && defaults.shared.control & CTL_JITVERIFY != 0 {
                    defaults.jit = JIT_DEFAULT;
                }
            }
            // Set the default subject modifiers.
            Command::Subject => {
                self.decode_modifiers(argument, Ctx::DefDat);
            }
            Command::LoadTables => return self.load_tables(argument),
            Command::Pop | Command::PopCopy => {
                return self.pop_pattern(argument, command == Command::PopCopy)
            }
            Command::Save => return self.save_patterns(argument),
            Command::Load => return self.load_patterns(argument),
        }
        Outcome::Ok
    }

    /// `#pop` and `#popcopy`, which take the pattern on the top of the
    /// stack, or a copy of it, for the subject lines. Only the modifiers
    /// that leave the compiled pattern as it is are allowed.
    fn pop_pattern(&mut self, argument: &[u8], copy: bool) -> Outcome {
        if self.patstack.is_empty() {
            self.cprint(Clr::TestError, "** Can't pop off an empty stack\n");
            return Outcome::Skip;
        }
        self.pat_patctl = PatCtl::default();
        if !self.decode_modifiers(argument, Ctx::PopPat) {
            return Outcome::Skip;
        }
        let code = if copy {
            let top = self.patstack.last().expect("a pattern on the stack");
            match top.copy() {
                Some(code) => Rc::new(code),
                None => return Outcome::Abend,
            }
        } else {
            self.patstack.pop().expect("a pattern on the stack")
        };
        self.flush_callouts();
        self.show_pattern_info(&code);
        self.pattern_utf = code.real_code().overall_options & PCRE2_UTF != 0;
        self.compiled_code = Some(code);
        self.active_pattern = true;
        Outcome::Ok
    }

    /// Reports an error of a function for serialized patterns.
    /// `serial_error()` of pcre2test_inc.h.
    fn serial_error(&mut self, rc: i32, function: &str) -> Outcome {
        self.cprint(Clr::ApiError, &format!("{function} failed: error {rc}: "));
        if print_error_message::<U>(&mut self.out, rc, "", "\n", false) {
            Outcome::Ok
        } else {
            Outcome::Abend
        }
    }

    /// `#save`, which writes the patterns of the stack to a file and
    /// empties the stack. The file starts with the length of the data in
    /// four bytes, the lowest first.
    fn save_patterns(&mut self, argument: &[u8]) -> Outcome {
        if self.patstack.is_empty() {
            self.cprint(Clr::TestError, "** No stacked patterns to save\n");
            return Outcome::Ok;
        }
        let (name, path) = match self.file_name(argument, "#save") {
            Ok(file) => file,
            Err(outcome) => return outcome,
        };
        let codes: Vec<&TestCode<U>> = self.patstack.iter().map(|code| &**code).collect();
        let data = match serialize_encode(&codes) {
            Ok(data) => data,
            Err(rc) => return self.serial_error(rc, "Serialization"),
        };
        let mut file = (data.len() as u32).to_le_bytes().to_vec();
        file.extend_from_slice(&data);
        if let Err(error) = std::fs::write(&path, file) {
            return self.file_error(&name, &error);
        }
        self.patstack.clear();
        self.compiled_code = None;
        Outcome::Ok
    }

    /// `#load`, which reads patterns that `#save` wrote onto the stack.
    fn load_patterns(&mut self, argument: &[u8]) -> Outcome {
        let (name, path) = match self.file_name(argument, "#load") {
            Ok(file) => file,
            Err(outcome) => return outcome,
        };
        let file = match std::fs::read(&path) {
            Ok(file) => file,
            Err(error) => return self.file_error(&name, &error),
        };
        let Some((length, data)) = file.split_first_chunk() else {
            self.cprint(Clr::TestError, "** Unexpected end of file in #load\n");
            return Outcome::Abend;
        };
        let length = u32::from_le_bytes(*length);
        if length > 1024 * 1024 * 1024 {
            self.cprint(
                Clr::TestError,
                "** Serialized data is too large for #load\n",
            );
            return Outcome::Abend;
        }
        let Some(data) = data.get(..length as usize) else {
            self.cprint(Clr::TestError, "** Wrong return from fread()\n");
            return Outcome::Abend;
        };

        let mut count = serialize_get_number_of_codes::<U>(data);
        if count < 0 {
            return self.serial_error(count, "Get number of codes");
        }
        let room = (PATSTACKSIZE - self.patstack.len()) as i32;
        let plural = |count: i32| if count == 1 { "" } else { "s" };
        if count > room {
            self.cprint(
                Clr::TestError,
                &format!(
                    "** Not enough space on pattern stack for {count} pattern{}\n",
                    plural(count)
                ),
            );
            count = room;
            self.cprint(
                Clr::TestError,
                &format!("** Decoding {count} pattern{}\n", plural(count)),
            );
        }
        match serialize_decode_in(data, count.max(0) as usize, &self.memory) {
            Ok(codes) => self.patstack.extend(codes.into_iter().map(Rc::new)),
            Err(rc) => return self.serial_error(rc, "Deserialization"),
        }
        Outcome::Ok
    }

    /// The file name in the argument of a command, with the path to it.
    /// After `open_file()` of pcre2test.c, which reports a missing name.
    pub(crate) fn file_name(
        &mut self,
        argument: &[u8],
        command: &str,
    ) -> Result<(String, PathBuf), Outcome> {
        let start = argument.iter().position(|&c| !is_space(c));
        let end = argument.iter().rposition(|&c| !is_space(c));
        let (Some(start), Some(end)) = (start, end) else {
            self.cprint(
                Clr::TestError,
                &format!("** File name expected after {command}\n"),
            );
            return Err(Outcome::Abend);
        };
        let name = String::from_utf8_lossy(&argument[start..=end]).into_owned();
        let path = self.files.join(&name);
        Ok((name, path))
    }

    /// Reports a file that cannot be opened, with the message of the C
    /// library.
    pub(crate) fn file_error(&mut self, name: &str, error: &std::io::Error) -> Outcome {
        let reason = match error.kind() {
            std::io::ErrorKind::NotFound => "No such file or directory".to_string(),
            std::io::ErrorKind::PermissionDenied => "Permission denied".to_string(),
            _ => error.to_string(),
        };
        self.cprint(
            Clr::TestError,
            &format!("** Failed to open \"{name}\": {reason}\n"),
        );
        Outcome::Abend
    }

    /// `#loadtables`, which loads a set of character tables from a file
    /// for the `tables=3` modifier.
    fn load_tables(&mut self, argument: &[u8]) -> Outcome {
        let (name, path) = match self.file_name(argument, "#loadtables") {
            Ok(file) => file,
            Err(outcome) => return outcome,
        };
        let data = match std::fs::read(&path) {
            Ok(data) => data,
            Err(error) => return self.file_error(&name, &error),
        };
        match data
            .get(..TABLES_LENGTH)
            .and_then(|data| data.try_into().ok())
        {
            Some(tables) => {
                self.tables3 = Some(Arc::new(tables));
                Outcome::Ok
            }
            None => {
                self.cprint(Clr::TestError, "** Wrong return from fread()\n");
                Outcome::Abend
            }
        }
    }

    fn command_if(&mut self, argument: &[u8], line: &[u8]) -> Outcome {
        if self.inside_if {
            self.cprint(Clr::TestError, "** Nested #if not supported\n");
            return Outcome::Abend;
        }

        let mut argument = skip_space(argument);
        let inverted = argument.first() == Some(&b'!');
        if inverted {
            argument = skip_space(&argument[1..]);
        }

        let conditions = conditions::<U>();
        let found = conditions.iter().find(|(name, _)| {
            argument.starts_with(name.as_bytes()) && skip_space(&argument[name.len()..]).is_empty()
        });
        let Some(&(_, value)) = found else {
            let mut message = b"** Unknown condition: ".to_vec();
            message.extend_from_slice(line);
            message.push(b'\n');
            self.cprint_bytes(Clr::TestError, &message);
            return Outcome::Abend;
        };

        self.inside_if = true;
        if (value != 0) == inverted {
            // The condition is false.
            Outcome::Endif
        } else {
            Outcome::Ok
        }
    }
}

/// Checks the default newline of the build against the list given to
/// `#newline_default`. Returns 0 when the default is listed or the list is
/// empty. Otherwise returns the first listed convention, which later
/// patterns then get.
fn forced_newline(mut argument: &[u8]) -> u32 {
    let mut first_listed = 0;
    loop {
        argument = skip_space(argument);
        if argument.is_empty() {
            return first_listed;
        }
        for (value, name) in NEWLINES.iter().enumerate().skip(1) {
            // The name must be followed by white space, so the last word of a
            // line that lacks a newline is never recognized.
            let matches = argument.len() > name.len()
                && argument[..name.len()].eq_ignore_ascii_case(name.as_bytes())
                && is_space(argument[name.len()]);
            if matches {
                if value as u32 == NEWLINE_DEFAULT {
                    return 0;
                }
                if first_listed == 0 {
                    first_listed = value as u32;
                }
            }
        }
        let word = argument
            .iter()
            .position(|&c| is_space(c))
            .unwrap_or(argument.len());
        argument = &argument[word..];
    }
}

#[cfg(test)]
mod tests {
    use super::forced_newline;

    #[test]
    fn listed_default_forces_nothing() {
        assert_eq!(forced_newline(b" lf any anycrlf\n"), 0);
        assert_eq!(forced_newline(b" CR LF\n"), 0);
    }

    #[test]
    fn first_listed_convention_is_forced() {
        assert_eq!(forced_newline(b" cr\n"), 1);
        assert_eq!(forced_newline(b" CRLF any\n"), 3);
        assert_eq!(forced_newline(b"\tAnyCRLF NUL\n"), 5);
    }

    #[test]
    fn unknown_words_and_empty_lists_force_nothing() {
        assert_eq!(forced_newline(b"\n"), 0);
        assert_eq!(forced_newline(b""), 0);
        assert_eq!(forced_newline(b" bogus crx\n"), 0);
        assert_eq!(forced_newline(b" bogus nul\n"), 6);
    }

    #[test]
    fn last_word_without_white_space_is_not_recognized() {
        assert_eq!(forced_newline(b" cr"), 0);
        assert_eq!(forced_newline(b" cr crlf"), 1);
    }
}
