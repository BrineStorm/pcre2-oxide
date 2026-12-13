//! Searching one file. After `match_patterns()`, `do_after_lines()`,
//! `print_match()` and `pcre2grep()` of pcre2grep.c.
//!
//! The file is read into a buffer of three thirds. The search never goes
//! into the top third, so that the bottom third stays for the lines before
//! a match and the top third for a match over several lines. When the
//! search passes two thirds, the buffer moves down by a third and is
//! filled again. Positions are offsets in the buffer.

use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};

use pcre2_oxide::raw::{
    get_error_message, match_pattern, PCRE2_ERROR_DEPTHLIMIT, PCRE2_ERROR_HEAPLIMIT,
    PCRE2_ERROR_JIT_STACKLIMIT, PCRE2_ERROR_MATCHLIMIT, PCRE2_ERROR_NOMATCH, PCRE2_ERROR_UTF8_ERR1,
    PCRE2_ERROR_UTF8_ERR21, PCRE2_NEWLINE_NUL, PCRE2_NOTEMPTY,
};

use crate::bzip2::{BzError, BzReader};
use crate::gzip::GzReader;
use crate::lines::{end_of_line, final_newline, previous_line};
use crate::{exit, note_resource_error, out, BinaryFiles, FileNames, Grep};

/// Where the data of a file comes from, `frtype` of the original.
pub enum Source<'a> {
    /// A plain file or the standard input, read with `fread()`.
    Plain(Box<dyn Read + 'a>),
    /// A file with a name that ends with `.gz`, read with `gzread()`.
    Gzip(Box<GzReader<std::fs::File>>),
    /// A file with a name that ends with `.bz2`, read with `BZ2_bzread()`.
    Bzip2(Box<BzReader<std::fs::File>>),
}

/// The data of a file, read the way `fill_buffer()` reads it.
pub struct Input<'a> {
    pub source: Source<'a>,
    /// The error of the read of a `.bz2` file that failed, which
    /// `BZ2_bzerror()` gives in the original.
    pub bzip2_error: Option<BzError>,
    /// Read one line at a time, as for a terminal.
    pub line_buffered: bool,
    at_end: bool,
    /// The standard input as a file, with its position at the start, when
    /// `-m` has to leave it after the last line that was searched.
    pub seek_back: Option<(std::fs::File, u64)>,
    /// `stream_start` of the original, the place of the standard input of
    /// the C library at the start, when `-m` has to leave it after the last
    /// line that was searched.
    pub crt_seek_back: Option<i64>,
}

impl<'a> Input<'a> {
    pub fn new(reader: Box<dyn Read + 'a>, line_buffered: bool) -> Self {
        Input {
            line_buffered,
            ..Input::from(Source::Plain(reader))
        }
    }

    /// The data of a file from a source. A compressed file is never read
    /// line by line.
    pub fn from(source: Source<'a>) -> Self {
        Input {
            source,
            bzip2_error: None,
            line_buffered: false,
            at_end: false,
            seek_back: None,
            crt_seek_back: None,
        }
    }

    /// Whether the reader came to its end.
    pub fn at_end(&self) -> bool {
        self.at_end
    }

    /// Reads one byte of a plain file, or nothing at the end or after an
    /// error.
    fn byte(&mut self) -> Option<u8> {
        let Source::Plain(reader) = &mut self.source else {
            return None;
        };
        let mut byte = [0];
        loop {
            match reader.read(&mut byte) {
                Ok(1) => return Some(byte[0]),
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                _ => {
                    self.at_end = true;
                    return None;
                }
            }
        }
    }

    /// `read_one_line()`. Reads up to a newline or until the buffer is full.
    pub fn read_one_line(&mut self, buffer: &mut [u8]) -> usize {
        let mut n = 0;
        while n < buffer.len() {
            let Some(c) = self.byte() else { break };
            buffer[n] = c;
            n += 1;
            if c == b'\n' {
                break;
            }
        }
        n
    }

    /// `fill_buffer()`. Reads a line in line mode, otherwise until the
    /// buffer is full or the data ends, like `fread()`. A compressed file
    /// is read with one call of its library, and nothing comes back when
    /// that fails.
    fn fill(&mut self, buffer: &mut [u8]) -> Option<usize> {
        let reader = match &mut self.source {
            Source::Gzip(reader) => return reader.read(buffer).ok(),
            Source::Bzip2(reader) => {
                return reader
                    .read(buffer)
                    .map_err(|error| self.bzip2_error = Some(error))
                    .ok();
            }
            Source::Plain(_) if self.line_buffered => return Some(self.read_one_line(buffer)),
            Source::Plain(reader) => reader,
        };
        let mut n = 0;
        while n < buffer.len() && !self.at_end {
            match reader.read(&mut buffer[n..]) {
                Ok(0) => self.at_end = true,
                Ok(k) => n += k,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => self.at_end = true,
            }
        }
        Some(n)
    }
}

/// Set by `--lf`.
static LF: AtomicBool = AtomicBool::new(false);

/// The line end of the lines that pcre2grep makes itself, `stdout_nl`. The
/// standard output is binary on Windows, where the original ends them with
/// CRLF without `--lf`.
pub fn stdout_nl() -> &'static [u8] {
    if cfg!(windows) && !LF.load(Ordering::Relaxed) {
        b"\r\n"
    } else {
        b"\n"
    }
}

/// Ends the lines of the output with LF on Windows too.
pub fn use_lf() {
    LF.store(true, Ordering::Relaxed);
}

/// Writes a line of parts to the standard error stream. Names and other
/// arguments go out as the bytes that they are.
pub fn error_line(parts: &[&[u8]]) {
    let mut line = parts.concat();
    line.push(b'\n');
    let _ = std::io::stderr().lock().write_all(&line);
}

/// Whether the end of the last match lies before `place`. It may lie below
/// the buffer after a move of the buffer, where it wraps.
fn below(restart: usize, place: usize) -> bool {
    (restart as isize) < place as isize
}

/// Writes bytes to the standard output. A failed write is ignored, as by
/// `FWRITE_IGNORE()`.
pub fn put(bytes: &[u8]) {
    let _ = out().write_all(bytes);
}

impl Grep {
    /// The vector of offsets of the match data in use.
    fn offsets(&self) -> &[usize] {
        self.match_data_pair[self.match_data_toggle].ovector()
    }

    /// The offsets of the whole match, in order. `\K` can put the end
    /// before the start, and the original swaps them.
    fn match_bounds(&self) -> (usize, usize) {
        let offsets = self.offsets();
        (offsets[0].min(offsets[1]), offsets[0].max(offsets[1]))
    }

    /// `print_match()`. Writes a matched text, in colour if wanted.
    pub fn print_match(&self, text: &[u8]) {
        crate::output::print_match(
            text,
            self.do_colour,
            &self.colour_string,
            self.console_colour,
        );
    }

    /// Writes a file name and the character after it, which is a zero
    /// with `-Z`.
    fn print_name(&self, printname: Option<&[u8]>, after: u8) {
        if let Some(name) = printname {
            put(name);
            put(&[after]);
        }
    }

    /// Writes a file name on a line of its own, or with a zero after it.
    fn print_name_line(&self, printname: &[u8]) {
        put(printname);
        put(self.printname_nl.unwrap_or(b"\0"));
    }

    /// `match_patterns()`. Tries the patterns on a subject. When all
    /// matches are wanted, it finds the earliest one, and the longest of
    /// those. Gives whether there was a match with its return code. After
    /// an error it gives `invert`, so that the line is not shown again.
    pub fn match_patterns(
        &mut self,
        subject: &[u8],
        options: u32,
        startoffset: usize,
    ) -> (bool, i32) {
        let mut first: Option<(usize, i32)> = None;
        for i in 0..self.patterns.len() {
            let toggle = self.match_data_toggle;
            let Some(code) = self.patterns[i].code.as_ref() else {
                continue;
            };
            let md = &mut self.match_data_pair[toggle];
            let rc = match_pattern(
                code,
                subject,
                startoffset,
                options,
                md,
                Some(&self.match_context),
            );
            if rc == PCRE2_ERROR_NOMATCH {
                continue;
            }
            if rc >= 0 {
                if !self.all_matches {
                    return (true, rc);
                }
                let this = self.match_data_pair[toggle].ovector();
                let better = match first {
                    None => true,
                    Some((f, _)) => {
                        let best = self.match_data_pair[f].ovector();
                        this[0] < best[0] || (this[0] == best[0] && this[1] > best[1])
                    }
                };
                if better {
                    first = Some((toggle, rc));
                    self.match_data_toggle ^= 1;
                }
                continue;
            }
            self.match_error(subject, rc, i);
            return (self.invert, 0);
        }
        match first {
            Some((toggle, rc)) if self.all_matches => {
                self.match_data_toggle = toggle;
                (true, rc)
            }
            _ => (false, 0),
        }
    }

    /// Reports an error of a match on the standard error.
    fn match_error(&mut self, subject: &[u8], rc: i32, index: usize) {
        let (slen, msg) = if subject.len() > 200 {
            (200, "text that starts:\n\n")
        } else {
            (subject.len(), "this text:\n\n")
        };
        let mut err = std::io::stderr().lock();
        let _ = write!(
            err,
            "pcre2grep: pcre2_match() gave error {rc} while matching "
        );
        if self.patterns.len() > 1 {
            let _ = write!(err, "pattern number {} to ", index + 1);
        }
        let _ = err.write_all(msg.as_bytes());
        let _ = err.write_all(&subject[..slen]);
        let _ = err.write_all(b"\n\n");
        if (PCRE2_ERROR_UTF8_ERR21..=PCRE2_ERROR_UTF8_ERR1).contains(&rc) {
            let mut buffer = [0u8; 256];
            let n = get_error_message(rc, &mut buffer).max(0) as usize;
            let startchar = self.match_data_pair[self.match_data_toggle].startchar();
            let _ = err.write_all(&buffer[..n]);
            let _ = write!(err, " at offset {startchar}\n\n");
        }
        if matches!(
            rc,
            PCRE2_ERROR_MATCHLIMIT
                | PCRE2_ERROR_DEPTHLIMIT
                | PCRE2_ERROR_HEAPLIMIT
                | PCRE2_ERROR_JIT_STACKLIMIT
        ) {
            note_resource_error();
        }
        self.error_count += 1;
        if self.error_count > 21 {
            let _ = writeln!(err, "pcre2grep: Too many errors - abandoned.");
            drop(err);
            exit(2);
        }
    }

    /// `do_after_lines()`. Prints the lines after the last match that are
    /// still due.
    fn do_after_lines(
        &mut self,
        buffer: &[u8],
        mut lastmatchnumber: u64,
        mut restart: usize,
        end: usize,
        printname: Option<&[u8]>,
    ) {
        if self.after_context == 0 || lastmatchnumber == 0 {
            return;
        }
        let bufsize = 3 * self.bufthird;
        let mut count = 0;
        let mut ellength = 0;
        while restart < end && count < self.after_context {
            let (pp, length) = end_of_line(buffer, restart, end, self.endlinetype, self.utf);
            ellength = length;
            if ellength == 0 && pp == bufsize {
                break;
            }
            self.print_name(printname, self.printname_hyphen);
            if self.number {
                put(format!("{lastmatchnumber}-").as_bytes());
                lastmatchnumber += 1;
            }
            put(&buffer[restart..pp]);
            restart = pp;
            count += 1;
        }
        if count > 0 {
            self.hyphenpending = true;
            if ellength == 0 && restart >= end {
                put(final_newline(self.endlinetype));
            }
        }
    }

    /// `pcre2grep()`. Searches one file. Returns 0 after a match, 1
    /// without one and 2 after an error.
    pub fn grep_file(
        &mut self,
        input: &mut Input,
        filename: &[u8],
        printname: Option<&[u8]>,
    ) -> i32 {
        // The buffer stays for the next file, with the size it grew to.
        let mut buffer = std::mem::take(&mut self.buffer);
        let rc = self.grep_buffer(&mut buffer, input, filename, printname);
        self.buffer = buffer;
        rc
    }

    fn grep_buffer(
        &mut self,
        buffer: &mut Vec<u8>,
        input: &mut Input,
        filename: &[u8],
        printname: Option<&[u8]>,
    ) -> i32 {
        let mut rc = 1;
        let mut filepos: usize = 0;
        let mut linenumber: u64 = 1;
        let mut lastmatchnumber: u64 = 0;
        let mut count: u64 = 0;
        let mut count_matched_lines: i64 = 0;
        let mut lastmatchrestart = 0;
        let mut ptr = 0;
        let mut endhyphenpending = false;
        let mut lines_printed = false;

        let mut bufsize = 3 * self.bufthird;
        if buffer.len() < bufsize {
            buffer.resize(bufsize, 0);
        }
        // A read of a compressed file that fails ends the search with 3,
        // which the caller reports.
        let Some(mut bufflength) = input.fill(&mut buffer[..bufsize]) else {
            return 3;
        };
        let mut endptr = bufflength;

        // A binary zero near the start makes a binary file, as in GNU grep,
        // unless zero is the newline.
        let mut binary = false;
        if self.binary_files != BinaryFiles::Text {
            if self.endlinetype != PCRE2_NEWLINE_NUL {
                binary = buffer[..bufflength.min(1024)].contains(&0);
            }
            if binary && self.binary_files == BinaryFiles::NoMatch {
                return 1;
            }
        }

        while ptr < endptr {
            let mut options = 0;
            let mut line_matched = false;
            let mut startoffset = 0;

            if self.count_limit >= 0 && count_matched_lines >= self.count_limit {
                // The standard input of a file stays after the lines that
                // were searched, for the next reader.
                if let Some((file, start)) = &mut input.seek_back {
                    use std::io::Seek;
                    // A seek ends the end of the file, as fseek() does,
                    // so that a later `-` reads the rest.
                    if file
                        .seek(std::io::SeekFrom::Start(*start + filepos as u64))
                        .is_ok()
                    {
                        input.at_end = false;
                    }
                }
                // The original adds the place as a `long int`.
                if let Some(start) = input.crt_seek_back.filter(|&start| start >= 0) {
                    pcre2_oxide_sys::c_stdin_seek(start + i64::from(filepos as i32));
                }
                rc = if self.count_limit == 0 { 1 } else { 0 };
                break;
            }

            // The subject is the rest of the data in multiline mode and the
            // line without its newline otherwise.
            let (t, mut endlinelength) =
                end_of_line(buffer, ptr, endptr, self.endlinetype, self.utf);
            let mut linelength = t - ptr - endlinelength;
            let mut length = if self.multiline {
                endptr - ptr
            } else {
                linelength
            };

            // A line that reaches the end of a full buffer is too long for
            // it. The buffer grows up to its limit.
            if endlinelength == 0 && t == bufsize {
                if self.bufthird < self.max_bufthird {
                    self.bufthird = (2 * self.bufthird).min(self.max_bufthird);
                    bufsize = 3 * self.bufthird;
                    buffer.resize(bufsize, 0);
                    let Some(more) = input.fill(&mut buffer[bufflength..bufsize]) else {
                        return 3;
                    };
                    bufflength += more;
                    endptr = bufflength;
                    continue;
                }
                let of_file: &[u8] = if filename.is_empty() {
                    b""
                } else {
                    b" of file "
                };
                let line = format!("pcre2grep: line {linenumber}");
                let rest = format!(
                    " is too long for the internal buffer\n\
                     pcre2grep: the maximum buffer size is {}\n\
                     pcre2grep: use the --max-buffer-size option to change it",
                    self.bufthird
                );
                error_line(&[line.as_bytes(), of_file, filename, rest.as_bytes()]);
                return 2;
            }

            let mut endmatch_line = None;
            'only_matching: loop {
                let subject = &buffer[ptr..ptr + length];
                let (matched, mut mrc) = self.match_patterns(subject, options, startoffset);
                options = PCRE2_NOTEMPTY;

                if matched == self.invert {
                    endmatch_line = Some(matched);
                    break 'only_matching;
                }

                if self.filenames == FileNames::NoMatchOnly {
                    return 1;
                }
                line_matched = true;
                if self.quiet {
                    return 0;
                }
                if self.count_only || self.show_total_count {
                    count += 1;
                } else if binary {
                    put(b"Binary file ");
                    put(filename);
                    put(b" matches");
                    put(stdout_nl());
                    return 0;
                } else if self.filenames == FileNames::MatchOnly {
                    self.print_name_line(printname.unwrap_or_default());
                    return 0;
                } else if self.only_matching_count != 0 {
                    if !self.invert {
                        self.print_name(printname, self.printname_colon);
                        if self.number {
                            put(format!("{linenumber}:").as_bytes());
                        }
                        let (start, end) = self.match_bounds();
                        if self.line_offsets {
                            put(format!("{},{}", start, end - start).as_bytes());
                            put(stdout_nl());
                        } else if self.file_offsets {
                            put(format!("{},{}", filepos + start, end - start).as_bytes());
                            put(stdout_nl());
                        } else if let Some(text) = self.output_text.clone() {
                            let offsets = self.offsets().to_vec();
                            self.display_output_text(&text, false, subject, &offsets, mrc);
                            put(stdout_nl());
                        } else {
                            let mut printed = false;
                            let offsets = self.offsets().to_vec();
                            for &n in &self.only_matching {
                                if n == 0 || (n as i32) < mrc {
                                    // The original doubles the number as an
                                    // `int`, so 2^31 wraps to group 0. Where it
                                    // reads before the vector, nothing shows.
                                    let Ok(index) = usize::try_from((n as i32).wrapping_mul(2))
                                    else {
                                        continue;
                                    };
                                    let (a, b) = (offsets[index], offsets[index + 1]);
                                    let (start, end) = (a.min(b), a.max(b));
                                    if end > start {
                                        if printed {
                                            if let Some(separator) = &self.om_separator {
                                                put(separator);
                                            }
                                        }
                                        self.print_match(&subject[start..end]);
                                        printed = true;
                                    }
                                }
                            }
                            if printed || printname.is_some() || self.number {
                                put(stdout_nl());
                            }
                        }
                        if self.line_buffered {
                            let _ = out().flush();
                        }
                        rc = 0;

                        // Go on after the match. A match that ends at or
                        // before its start, through `\K` in a lookbehind,
                        // moves on by one character.
                        startoffset = self.offsets()[1];
                        let oldstartoffset =
                            self.match_data_pair[self.match_data_toggle].startchar();
                        if startoffset <= oldstartoffset {
                            if oldstartoffset >= length {
                                break 'only_matching;
                            }
                            startoffset = oldstartoffset + 1;
                            if self.utf {
                                while startoffset < length
                                    && buffer[ptr + startoffset] & 0xc0 == 0x80
                                {
                                    startoffset += 1;
                                }
                            }
                        }
                        // A match that ended in a later line, in multiline
                        // mode, moves the search to that line.
                        while endlinelength != 0 && startoffset >= linelength + endlinelength {
                            ptr += linelength + endlinelength;
                            filepos += linelength + endlinelength;
                            linenumber += 1;
                            startoffset -= linelength + endlinelength;
                            let (t, el) =
                                end_of_line(buffer, ptr, endptr, self.endlinetype, self.utf);
                            endlinelength = el;
                            linelength = t - ptr - endlinelength;
                            length = endptr - ptr;
                        }
                        continue 'only_matching;
                    }
                } else {
                    lines_printed = true;
                    self.print_context_and_line(
                        buffer,
                        printname,
                        &mut ptr,
                        &mut filepos,
                        &mut linenumber,
                        &mut lastmatchnumber,
                        &mut lastmatchrestart,
                        &mut linelength,
                        &mut endlinelength,
                        &mut length,
                        endptr,
                        &mut endhyphenpending,
                        &mut mrc,
                    );
                }

                if self.line_buffered {
                    let _ = out().flush();
                }
                rc = 0;
                lastmatchrestart = ptr + linelength + endlinelength;
                lastmatchnumber = linenumber + 1;
                if lines_printed && lastmatchrestart >= endptr && endlinelength == 0 {
                    put(final_newline(self.endlinetype));
                }
                endmatch_line = Some(matched);
                break 'only_matching;
            }

            // In inverted multiline mode, a match moves the search to the
            // end of the line in which it ends.
            if let Some(true) = endmatch_line.filter(|_| self.multiline && self.invert) {
                let endmatch = ptr + self.offsets()[1];
                let mut t = ptr;
                while t < endmatch {
                    t = end_of_line(buffer, t, endptr, self.endlinetype, self.utf).0;
                    if t <= endmatch {
                        linenumber += 1;
                    } else {
                        break;
                    }
                }
                let (e, ellength) =
                    end_of_line(buffer, endmatch, endptr, self.endlinetype, self.utf);
                linelength = e - ptr - ellength;
            }

            ptr += linelength + endlinelength;
            filepos += linelength + endlinelength;
            linenumber += 1;
            if line_matched {
                count_matched_lines += 1;
            }

            // A terminal gives one more line when there is room.
            if input.line_buffered && bufflength < bufsize {
                let add = input.read_one_line(&mut buffer[ptr..bufsize]);
                bufflength += add;
                endptr += add;
            }

            // In the top third of a full buffer, move the buffer down by a
            // third and fill it again, after the lines after the last match
            // that would be lost.
            if bufflength >= bufsize && ptr > 2 * self.bufthird {
                let third = self.bufthird;
                if self.after_context > 0 && lastmatchnumber > 0 && lastmatchrestart < third {
                    self.do_after_lines(
                        buffer,
                        lastmatchnumber,
                        lastmatchrestart,
                        endptr,
                        printname,
                    );
                    lastmatchnumber = 0;
                }
                buffer.copy_within(third..3 * third, 0);
                ptr -= third;
                let Some(more) = input.fill(&mut buffer[2 * third..3 * third]) else {
                    return 3;
                };
                bufflength = 2 * third + more;
                endptr = bufflength;
                // Without lines after a match the place may fall below the
                // buffer, as the pointer of the original does. It then
                // counts as below every line.
                if lastmatchnumber > 0 {
                    lastmatchrestart = lastmatchrestart.wrapping_sub(third);
                }
            }
        }

        if self.only_matching_count == 0 && !(self.count_only || self.show_total_count) {
            self.do_after_lines(buffer, lastmatchnumber, lastmatchrestart, endptr, printname);
            self.hyphenpending |= endhyphenpending;
        }

        if self.filenames == FileNames::NoMatchOnly {
            self.print_name_line(printname.unwrap_or_default());
            return 0;
        }

        if self.count_only && !self.quiet && (count > 0 || !self.omit_zero_count) {
            if self.filenames != FileNames::None {
                self.print_name(printname, self.printname_colon);
            }
            put(format!("{count}").as_bytes());
            put(stdout_nl());
            self.counts_printed += 1;
        }
        self.total_count += count;
        rc
    }

    /// Prints the lines of context before a matching line, the separators
    /// and the line itself, with the further matches in it in colour or
    /// multiline mode. The default case of the original.
    #[allow(clippy::too_many_arguments)]
    fn print_context_and_line(
        &mut self,
        buffer: &[u8],
        printname: Option<&[u8]>,
        ptr: &mut usize,
        filepos: &mut usize,
        linenumber: &mut u64,
        lastmatchnumber: &mut u64,
        lastmatchrestart: &mut usize,
        linelength: &mut usize,
        endlinelength: &mut usize,
        length: &mut usize,
        endptr: usize,
        endhyphenpending: &mut bool,
        mrc: &mut i32,
    ) {
        let (nl, utf) = (self.endlinetype, self.utf);
        let mut hyphenprinted = false;

        // The lines after an earlier match that come before this one, with
        // no overlap.
        if self.after_context > 0 && *lastmatchnumber > 0 {
            let mut p = *lastmatchrestart;
            let mut linecount = 0;
            while p < *ptr && linecount < self.after_context {
                p = end_of_line(buffer, p, *ptr, nl, utf).0;
                linecount += 1;
            }
            while *lastmatchrestart < p {
                self.print_name(printname, self.printname_hyphen);
                if self.number {
                    put(format!("{}-", *lastmatchnumber).as_bytes());
                    *lastmatchnumber += 1;
                }
                let pp = end_of_line(buffer, *lastmatchrestart, endptr, nl, utf).0;
                put(&buffer[*lastmatchrestart..pp]);
                *lastmatchrestart = pp;
            }
            if *lastmatchrestart != *ptr {
                self.hyphenpending = true;
            }
        } else if self.hyphenpending {
            // A new file after output from an earlier one.
            if let Some(separator) = &self.group_separator {
                put(separator);
                put(stdout_nl());
            }
            self.hyphenpending = false;
            hyphenprinted = true;
        }

        // The lines before this match, with no overlap.
        if self.before_context > 0 {
            let mut linecount: u64 = 0;
            let mut p = *ptr;
            while p > 0
                && (*lastmatchnumber == 0 || below(*lastmatchrestart, p))
                && linecount < self.before_context as u64
            {
                linecount += 1;
                p = previous_line(buffer, p, 0, nl, utf);
            }
            if *lastmatchnumber > 0 && below(*lastmatchrestart, p) && !hyphenprinted {
                if let Some(separator) = &self.group_separator {
                    put(separator);
                    put(stdout_nl());
                }
            }
            self.hyphenpending = false;
            while p < *ptr {
                self.print_name(printname, self.printname_hyphen);
                if self.number {
                    put(format!("{}-", *linenumber - linecount).as_bytes());
                    linecount = linecount.wrapping_sub(1);
                }
                let pp = end_of_line(buffer, p, endptr, nl, utf).0;
                put(&buffer[p..pp]);
                p = pp;
            }
        } else if self.hyphenpending {
            if let Some(separator) = &self.group_separator {
                put(separator);
                put(stdout_nl());
            }
            self.hyphenpending = false;
        }

        if self.after_context > 0 || self.before_context > 0 {
            *endhyphenpending = true;
        }

        self.print_name(printname, self.printname_colon);
        if self.number {
            put(format!("{}:", *linenumber).as_bytes());
        }

        if !((self.multiline || self.do_colour) && !self.invert) {
            put(&buffer[*ptr..*ptr + *linelength + *endlinelength]);
            return;
        }

        // Split the line up at the further matches, which can reach into
        // later lines in multiline mode.
        let (start, end) = self.match_bounds();
        put(&buffer[*ptr..*ptr + start]);
        self.print_match(&buffer[*ptr + start..*ptr + end]);
        let mut endprevious;
        loop {
            let oldstartoffset = self.match_data_pair[self.match_data_toggle].startchar();
            endprevious = self.match_bounds().1;
            let mut startoffset = endprevious;
            if startoffset <= oldstartoffset {
                if oldstartoffset >= *length {
                    break;
                }
                startoffset = oldstartoffset + 1;
                if utf {
                    while startoffset < *length && buffer[*ptr + startoffset] & 0xc0 == 0x80 {
                        startoffset += 1;
                    }
                }
            }
            while startoffset > *linelength + *endlinelength {
                let lineadvance = *linelength + *endlinelength;
                if endprevious < lineadvance {
                    put(&buffer[*ptr + endprevious..*ptr + lineadvance]);
                    endprevious = 0;
                } else {
                    endprevious -= lineadvance;
                }
                *ptr += lineadvance;
                *filepos += lineadvance;
                *linenumber += 1;
                startoffset -= lineadvance;
                let (t, el) = end_of_line(buffer, *ptr, endptr, nl, utf);
                *endlinelength = el;
                *linelength = t - *ptr - el;
                *length = endptr - *ptr;
            }
            if startoffset == *linelength + *endlinelength {
                break;
            }
            let subject = &buffer[*ptr..*ptr + *length];
            let (matched, rc) = self.match_patterns(subject, PCRE2_NOTEMPTY, startoffset);
            if !matched {
                break;
            }
            *mrc = rc;
            let (start, end) = self.match_bounds();
            put(&subject[endprevious..start.max(endprevious)]);
            self.print_match(&subject[start..end]);
        }
        let total = *linelength + *endlinelength;
        if total > endprevious {
            put(&buffer[*ptr + endprevious..*ptr + total]);
        }
    }
}
