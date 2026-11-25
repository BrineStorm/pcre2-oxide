//! Files and directories. After `test_incexc()`, `read_one_line()`,
//! `read_pattern()` and `grep_or_recurse()` of pcre2grep.c.
//!
//! Paths are joined with `/`, as in the original built for Unix. Files with
//! names that end with `.gz` or `.bz2` are decompressed, as in a build of the
//! original with zlib and libbz2.

use std::io::{IsTerminal, Read};
use std::path::{Path, PathBuf};

use pcre2_oxide::raw::{match_pattern, MatchData};

use crate::bzip2::{BzError, BzReader};
use crate::grep::{Input, Source};
use crate::gzip::{GzError, GzReader};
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

/// The next line of the standard input as `fgets()` reads it into a buffer
/// of `size` bytes, so that a search of `-` gets the rest of it.
pub fn stdin_fgets(size: usize) -> Option<Vec<u8>> {
    let mut line = Vec::new();
    if pcre2_oxide_sys::c_stdin_eof().is_some() {
        while line.len() + 1 < size {
            let Some(byte) = pcre2_oxide_sys::c_stdin_byte() else {
                break;
            };
            line.push(byte);
            if byte == b'\n' {
                break;
            }
        }
    } else {
        use std::io::BufRead;
        let mut stdin = std::io::stdin().lock();
        while line.len() + 1 < size {
            let Ok(buffer) = stdin.fill_buf() else {
                break;
            };
            if buffer.is_empty() {
                STDIN_ENDED.store(true, std::sync::atomic::Ordering::Relaxed);
                break;
            }
            let room = buffer.len().min(size - 1 - line.len());
            let (length, done) = match buffer[..room].iter().position(|&c| c == b'\n') {
                Some(i) => (i + 1, true),
                None => (room, false),
            };
            line.extend_from_slice(&buffer[..length]);
            stdin.consume(length);
            if done {
                break;
            }
        }
    }
    (!line.is_empty()).then_some(line)
}

/// The whole of a file, or of the standard input for `-`.
///
/// On Windows the original reads the standard input in text mode, and a
/// file too when `text` is set, as for the files of patterns.
pub fn read_whole(name: &[u8], text: bool) -> std::io::Result<Vec<u8>> {
    if name == b"-" {
        let mut content = Vec::new();
        // The original reads it with the stream functions of the C library,
        // which then find the standard input at its end for a search of it.
        if pcre2_oxide_sys::c_stdin_eof().is_some() {
            CrtStdin { ended: false }.read_to_end(&mut content)?;
        } else {
            TextMode::new(std::io::stdin().lock()).read_to_end(&mut content)?;
            STDIN_ENDED.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        return Ok(content);
    }
    let content = std::fs::read(path_of(name))?;
    if text && cfg!(windows) {
        let mut converted = Vec::new();
        TextMode::new(&content[..]).read_to_end(&mut converted)?;
        return Ok(converted);
    }
    Ok(content)
}

/// A reader in the text mode of the C library of Windows: a carriage return
/// before a line feed goes, and Ctrl-Z ends the input. Elsewhere it passes
/// everything.
pub struct TextMode<R> {
    inner: R,
    /// Converted bytes that wait to be read.
    ready: Vec<u8>,
    at: usize,
    /// A carriage return at the end of the last chunk, which the next byte
    /// decides on.
    pending_cr: bool,
    ended: bool,
}

impl<R: Read> TextMode<R> {
    pub fn new(inner: R) -> Self {
        TextMode {
            inner,
            ready: Vec::new(),
            at: 0,
            pending_cr: false,
            ended: false,
        }
    }

    /// Converts the next chunk of the input.
    fn fill(&mut self) -> std::io::Result<()> {
        self.ready.clear();
        self.at = 0;
        while self.ready.is_empty() && !self.ended {
            let mut raw = [0u8; 8192];
            let count = self.inner.read(&mut raw)?;
            if count == 0 {
                self.ended = true;
            }
            for &c in &raw[..count] {
                if c == 0x1a {
                    self.ended = true;
                    break;
                }
                if std::mem::take(&mut self.pending_cr) && c != b'\n' {
                    self.ready.push(b'\r');
                }
                if c == b'\r' {
                    self.pending_cr = true;
                } else {
                    self.ready.push(c);
                }
            }
            if self.ended && std::mem::take(&mut self.pending_cr) {
                self.ready.push(b'\r');
            }
        }
        Ok(())
    }
}

impl<R: Read> Read for TextMode<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if !cfg!(windows) {
            return self.inner.read(buf);
        }
        if self.at == self.ready.len() {
            self.fill()?;
        }
        let count = buf.len().min(self.ready.len() - self.at);
        buf[..count].copy_from_slice(&self.ready[self.at..self.at + count]);
        self.at += count;
        Ok(count)
    }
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

/// `feof(stdin)` without the C library, set when the standard input was
/// read to its end.
static STDIN_ENDED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The standard input of the C library. `fill_buffer()` of the original
/// reads it with `fread()`, and `read_one_line()` with `fgetc()`.
struct CrtStdin {
    ended: bool,
}

impl Read for CrtStdin {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.ended || buf.is_empty() {
            return Ok(0);
        }
        if let [byte] = buf {
            return Ok(match pcre2_oxide_sys::c_stdin_byte() {
                Some(c) => {
                    *byte = c;
                    1
                }
                None => 0,
            });
        }
        // One call of fread() gives all there is, as in fill_buffer().
        let count = pcre2_oxide_sys::c_stdin_read(buf);
        self.ended = count < buf.len();
        Ok(count)
    }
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
        // `isatty()` of the C library, which on Windows takes a pipe of a
        // terminal emulator such as mintty for a pipe.
        let tty = pcre2_oxide_sys::c_isatty(0);
        let line_buffered = self.line_buffered || tty;
        let limited = self.count_limit >= 0;
        // Where the C library is at hand, the standard input is read with
        // its stream functions, in text mode on Windows, as the original
        // reads it. With -m it has no buffer, and a file on it is left
        // after the lines that were searched.
        if let Some(eof) = pcre2_oxide_sys::c_stdin_eof() {
            if limited {
                pcre2_oxide_sys::c_stdin_unbuffer();
            }
            if eof {
                return 1;
            }
            let mut input = Input::new(Box::new(CrtStdin { ended: false }), line_buffered);
            if limited && !tty {
                input.crt_seek_back = Some(pcre2_oxide_sys::c_stdin_tell());
            }
            let name = self.stdin_name.clone();
            return self.grep_file(&mut input, &name, printname);
        }
        if STDIN_ENDED.load(std::sync::atomic::Ordering::Relaxed) {
            return 1;
        }
        // Elsewhere -m reads the standard input without a buffer, from a
        // handle of its own, and seeks a file on it back after the lines
        // that were searched.
        let unbuffered = (limited && !tty).then(stdin_file).flatten();
        let mut input = match unbuffered.and_then(|file| Some((file.try_clone().ok()?, file))) {
            Some((reader, mut file)) => {
                use std::io::Seek;
                // A file is read as it is, so that the place to seek back
                // to counts its bytes.
                let start = file.stream_position().ok();
                let mut input = match start {
                    Some(_) => Input::new(Box::new(reader), line_buffered),
                    None => Input::new(Box::new(TextMode::new(reader)), line_buffered),
                };
                input.seek_back = start.map(|start| (file, start));
                input
            }
            None => Input::new(Box::new(TextMode::new(stdin.lock())), line_buffered),
        };
        let name = self.stdin_name.clone();
        let rc = self.grep_file(&mut input, &name, printname);
        if input.at_end() {
            STDIN_ENDED.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        rc
    }

    /// Reports a file that cannot be opened, with the text of the C library
    /// for the reason where it is at hand.
    fn open_failed(&self, pathname: &[u8], path: &Path, error: Option<&std::io::Error>) -> i32 {
        if !self.silent {
            let reason = pcre2_oxide_sys::fopen_error(path, false)
                .or_else(|| error.map(strerror))
                .unwrap_or_default();
            errorln!(
                "pcre2grep: Failed to open {}: {reason}",
                String::from_utf8_lossy(pathname)
            );
        }
        2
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

        // Inclusion and exclusion look at the last part of the path, after
        // the last `/`, which is `FILESEP` on Windows too.
        let lastcomp = pathname.rsplit(|&c| c == b'/').next().unwrap_or(pathname);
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
                            errorln!(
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
                    // The name of a child goes into a buffer of FNBUFSIZ
                    // bytes, pcre2grep.c, grep_or_recurse().
                    if child.len() + 1 > 2048 {
                        errorln!("pcre2grep: recursive filename is too long");
                        rc = 2;
                        break;
                    }
                    let frc = self.grep_or_recurse(&child, false);
                    if frc > 1 {
                        rc = frc;
                    } else if frc == 0 && rc == 1 {
                        rc = 0;
                    }
                }
                return rc;
            }
            // Reading a directory as a file gives no data on Unix. On
            // Windows the C library cannot open it. There the original
            // first tests it as a file that is not regular, since the test
            // follows that for a name with wildcards.
            if cfg!(windows) {
                if self.devices_skip
                    || !test_incexc(lastcomp, &self.include_patterns, &self.exclude_patterns)
                {
                    return -1;
                }
                return self.open_failed(pathname, &path, None);
            }
            let printname = self.printname(pathname, only_one_at_top);
            let mut input = Input::new(Box::new(std::io::empty()), false);
            return self.grep_file(&mut input, pathname, printname);
        }

        // On Windows a name with `*` or `?` stands for the files that
        // FindFirstFile() finds for it, in the directory of the name. A
        // search that finds nothing gives a success without output.
        if cfg!(windows) && pathname.iter().any(|&c| c == b'*' || c == b'?') {
            let Some(names) = pcre2_oxide_sys::find_files(&path) else {
                return 0;
            };
            let directory = pathname
                .iter()
                .rposition(|&c| c == b'/' || c == b'\\')
                .map_or(0, |i| i + 1);
            let mut rc = 1;
            for name in names {
                let mut child = pathname[..directory].to_vec();
                child.extend(name_bytes(name));
                let frc = self.grep_or_recurse(&child, false);
                if frc > 1 {
                    rc = frc;
                } else if frc == 0 && rc == 1 {
                    rc = 0;
                }
            }
            return rc;
        }

        // On Windows anything that is no directory counts as a regular
        // file, as the original cannot tell them apart there.
        let regular = if cfg!(windows) {
            true
        } else {
            metadata.as_ref().is_ok_and(|m| m.is_file())
        };
        if (!regular && self.devices_skip)
            || !test_incexc(lastcomp, &self.include_patterns, &self.exclude_patterns)
        {
            return -1;
        }

        let file = match std::fs::File::open(&path) {
            Ok(file) => file,
            Err(error) => return self.open_failed(pathname, &path, Some(&error)),
        };
        let printname = self.printname(pathname, only_one_at_top);
        let name = String::from_utf8_lossy(pathname);

        // A name that ends with .gz is read with zlib, which reads a file
        // without a gzip header as it is.
        if pathname.len() > 3 && pathname.ends_with(b".gz") {
            let mut input = Input::from(Source::Gzip(Box::new(GzReader::new(file))));
            let rc = self.grep_file(&mut input, pathname, printname);
            if rc != 3 {
                return rc;
            }
            if !self.silent {
                // zlib puts the name of the file before its message.
                let message = match &input.source {
                    Source::Gzip(reader) => match reader.error() {
                        Some(GzError::Message(text)) => (*text).to_string(),
                        Some(GzError::Io(error)) => strerror(error),
                        None => String::new(),
                    },
                    _ => String::new(),
                };
                errorln!("pcre2grep: Failed to read {name} using zlib: {name}: {message}");
            }
            return 2;
        }

        // A name that ends with .bz2 is read with bzlib2. When the first
        // read finds no bzip2 file, the file is read again as a plain one.
        let file = if pathname.len() > 4 && pathname.ends_with(b".bz2") {
            let mut input = Input::from(Source::Bzip2(Box::new(BzReader::new(file))));
            let rc = self.grep_file(&mut input, pathname, printname);
            if rc != 3 {
                return rc;
            }
            match input.bzip2_error {
                Some(BzError::DataMagic) => {}
                error => {
                    if !self.silent {
                        let text = error.map_or("", BzError::name);
                        errorln!("pcre2grep: Failed to read {name} using bzlib: {text}");
                    }
                    return 2;
                }
            }
            match std::fs::File::open(&path) {
                Ok(file) => file,
                Err(error) => return self.open_failed(pathname, &path, Some(&error)),
            }
        } else {
            file
        };

        let line_buffered = self.line_buffered || file.is_terminal();
        let mut input = Input::new(Box::new(file), line_buffered);
        self.grep_file(&mut input, pathname, printname)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn text_mode_drops_the_return_of_a_line_end_and_stops_at_ctrl_z() {
        let read = |input: &[u8], chunk: usize| {
            let mut reader = TextMode::new(input);
            let mut out = Vec::new();
            let mut buf = vec![0; chunk];
            loop {
                let n = reader.read(&mut buf).unwrap();
                if n == 0 {
                    return out;
                }
                out.extend_from_slice(&buf[..n]);
            }
        };
        for chunk in [1, 2, 3, 64] {
            assert_eq!(read(b"a\r\nb\rc\r\r\nd\r", chunk), b"a\nb\rc\r\nd\r");
            assert_eq!(read(b"ab\x1acd\r\n", chunk), b"ab");
        }
    }

    #[test]
    fn pattern_lines_keep_empty_lines() {
        assert_eq!(pattern_lines(b"a\n\nb", 100, false), [&b"a"[..], b"", b"b"]);
        assert_eq!(pattern_lines(b"a\r\n", 100, true), [&b"a"[..]]);
        assert_eq!(pattern_lines(b"abcdef\n", 4, false), [&b"abcd"[..], b"ef"]);
    }
}
