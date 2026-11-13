//! Files and directories. After `test_incexc()`, `read_one_line()`,
//! `read_pattern()` and `grep_or_recurse()` of pcre2grep.c.
//!
//! Paths are joined with `/`, as in the original built for Unix.

use std::io::{IsTerminal, Read};
use std::path::PathBuf;

use pcre2_rs::{match_pattern, MatchData};

use crate::grep::Input;
use crate::{Directories, FileNames, Grep, Pattern};

/// A path of the command line or of a directory as a path of the system.
fn path_of(name: &[u8]) -> PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        PathBuf::from(std::ffi::OsStr::from_bytes(name))
    }
    #[cfg(not(unix))]
    {
        PathBuf::from(String::from_utf8_lossy(name).into_owned())
    }
}

/// The bytes of a file name in a directory.
fn name_bytes(name: std::ffi::OsString) -> Vec<u8> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        name.into_vec()
    }
    #[cfg(not(unix))]
    {
        name.to_string_lossy().into_owned().into_bytes()
    }
}

/// The standard input as a file of its own, which shares the position in
/// the file with it.
fn stdin_file() -> Option<std::fs::File> {
    #[cfg(unix)]
    let owned = {
        use std::os::fd::AsFd;
        std::io::stdin().as_fd().try_clone_to_owned().ok()?
    };
    #[cfg(windows)]
    let owned = {
        use std::os::windows::io::AsHandle;
        std::io::stdin().as_handle().try_clone_to_owned().ok()?
    };
    #[cfg(not(any(unix, windows)))]
    return None;
    #[cfg(any(unix, windows))]
    Some(std::fs::File::from(owned))
}

/// The message of `strerror()` for an error of the system.
pub fn strerror(error: &std::io::Error) -> String {
    match error.kind() {
        std::io::ErrorKind::NotFound => "No such file or directory".to_string(),
        std::io::ErrorKind::PermissionDenied => "Permission denied".to_string(),
        std::io::ErrorKind::IsADirectory => "Is a directory".to_string(),
        _ => error.to_string(),
    }
}

/// The whole of a file, or of the standard input for `-`.
pub fn read_whole(name: &[u8]) -> std::io::Result<Vec<u8>> {
    if name == b"-" {
        let mut content = Vec::new();
        std::io::stdin().lock().read_to_end(&mut content)?;
        return Ok(content);
    }
    std::fs::read(path_of(name))
}

/// The patterns of a file, as `read_pattern()` gives them one after the
/// other. A line longer than the buffer is cut into pieces. The newline
/// goes, and with POSIX semantics a carriage return before it too.
pub fn pattern_lines(content: &[u8], room: usize, posix: bool) -> Vec<&[u8]> {
    let mut patterns = Vec::new();
    let mut at = 0;
    while at < content.len() {
        let line_end = content[at..]
            .iter()
            .take(room)
            .position(|&c| c == b'\n')
            .map_or((at + room).min(content.len()), |i| at + i + 1);
        let mut line = &content[at..line_end];
        at = line_end;
        let newline = line.last() == Some(&b'\n');
        if newline {
            line = &line[..line.len() - 1];
        }
        if posix && line.last() == Some(&b'\r') {
            line = &line[..line.len() - 1];
            if line.is_empty() {
                patterns.push(line);
                continue;
            }
        }
        if !line.is_empty() || newline {
            patterns.push(line);
        } else {
            break;
        }
    }
    patterns
}

/// `test_incexc()`. A path is out when an exclude pattern matches it, and
/// in when there are no include patterns or one of them matches it.
fn test_incexc(path: &[u8], include: &[Pattern], exclude: &[Pattern]) -> bool {
    let mut data = MatchData::new(1);
    let matches = |pattern: &Pattern| {
        pattern
            .code
            .as_ref()
            .is_some_and(|code| match_pattern(code, path, 0, 0, &mut data, None) >= 0)
    };
    if exclude.iter().any(matches) {
        return false;
    }
    include.is_empty()
        || include.iter().any(|pattern| {
            let mut data = MatchData::new(1);
            pattern
                .code
                .as_ref()
                .is_some_and(|code| match_pattern(code, path, 0, 0, &mut data, None) >= 0)
        })
}

impl Grep {
    /// The name for the output of a file, when names are shown.
    fn printname<'a>(&self, name: &'a [u8], only_one_at_top: bool) -> Option<&'a [u8]> {
        (self.filenames > FileNames::Default
            || (self.filenames == FileNames::Default && !only_one_at_top))
            .then_some(name)
    }

    /// Searches the standard input.
    pub fn grep_stdin(&mut self, printname: Option<&[u8]>) -> i32 {
        let stdin = std::io::stdin();
        let tty = stdin.is_terminal();
        let line_buffered = self.line_buffered || tty;
        // With -m the original reads a file on the standard input without a
        // buffer and leaves it after the lines it searched.
        let seekable = (self.count_limit >= 0 && !tty)
            .then(stdin_file)
            .flatten()
            .and_then(|mut file| {
                use std::io::Seek;
                let start = file.stream_position().ok()?;
                Some((file, start))
            });
        let mut input = match seekable {
            Some((file, start)) => {
                let reader = file.try_clone().ok();
                let mut input = match reader {
                    Some(reader) => Input::new(Box::new(reader), line_buffered),
                    None => Input::new(Box::new(stdin.lock()), line_buffered),
                };
                input.seek_back = Some((file, start));
                input
            }
            None => Input::new(Box::new(stdin.lock()), line_buffered),
        };
        let name = self.stdin_name.clone();
        self.grep_file(&mut input, &name, printname)
    }

    /// `grep_or_recurse()`. Searches a file, or the files of a directory
    /// when recursing. Returns -1 for a file that is skipped, 0 after a
    /// match, 1 without one and 2 after an error.
    pub fn grep_or_recurse(&mut self, pathname: &[u8], only_one_at_top: bool) -> i32 {
        if pathname == b"-" {
            let name = self.stdin_name.clone();
            let printname = self.printname(&name, only_one_at_top).map(<[u8]>::to_vec);
            return self.grep_stdin(printname.as_deref());
        }

        // Inclusion and exclusion look at the last part of the path.
        let separator = |c: &u8| *c == b'/' || (cfg!(windows) && *c == b'\\');
        let lastcomp = pathname.rsplit(separator).next().unwrap_or(pathname);
        let path = path_of(pathname);
        let metadata = std::fs::metadata(&path);

        if metadata.as_ref().is_ok_and(|m| m.is_dir()) {
            if self.dee_action == Directories::Skip
                || !test_incexc(
                    lastcomp,
                    &self.include_dir_patterns,
                    &self.exclude_dir_patterns,
                )
            {
                return -1;
            }
            if self.dee_action == Directories::Recurse {
                let entries = match std::fs::read_dir(&path) {
                    Ok(entries) => entries,
                    Err(error) => {
                        if !self.silent {
                            eprintln!(
                                "pcre2grep: Failed to open directory {}: {}",
                                String::from_utf8_lossy(pathname),
                                strerror(&error)
                            );
                        }
                        return 2;
                    }
                };
                let mut rc = 1;
                for entry in entries.flatten() {
                    let mut child = pathname.to_vec();
                    child.push(b'/');
                    child.extend(name_bytes(entry.file_name()));
                    let frc = self.grep_or_recurse(&child, false);
                    if frc > 1 {
                        rc = frc;
                    } else if frc == 0 && rc == 1 {
                        rc = 0;
                    }
                }
                return rc;
            }
            // Reading a directory as a file gives no data on Unix.
            let printname = self.printname(pathname, only_one_at_top);
            let mut input = Input::new(Box::new(std::io::empty()), false);
            return self.grep_file(&mut input, pathname, printname);
        }

        let regular = metadata.as_ref().is_ok_and(|m| m.is_file());
        if (!regular && self.devices_skip)
            || !test_incexc(lastcomp, &self.include_patterns, &self.exclude_patterns)
        {
            return -1;
        }

        let file = match std::fs::File::open(&path) {
            Ok(file) => file,
            Err(error) => {
                if !self.silent {
                    eprintln!(
                        "pcre2grep: Failed to open {}: {}",
                        String::from_utf8_lossy(pathname),
                        strerror(&error)
                    );
                }
                return 2;
            }
        };
        let line_buffered = self.line_buffered || file.is_terminal();
        let mut input = Input::new(Box::new(file), line_buffered);
        let printname = self.printname(pathname, only_one_at_top);
        self.grep_file(&mut input, pathname, printname)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pattern_lines_keep_empty_lines() {
        assert_eq!(pattern_lines(b"a\n\nb", 100, false), [&b"a"[..], b"", b"b"]);
        assert_eq!(pattern_lines(b"a\r\n", 100, true), [&b"a"[..]]);
        assert_eq!(pattern_lines(b"abcdef\n", 4, false), [&b"abcd"[..], b"ef"]);
    }
}
