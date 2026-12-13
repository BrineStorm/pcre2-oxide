//! The command line options. After `optionlist`, `usage()`, `help()`,
//! `decode_number()` and the option loop of `main()` in pcre2grep.c.

use crate::{exit, BUFSIZE, MAXPATLEN, MAX_BUFSIZE};

/// The kind of data that an option has, `OP_` of the original.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// No data.
    NoData,
    /// A string.
    Text,
    /// A string that may be absent, only after `=`.
    OptText,
    /// A number.
    Number,
    /// A number for a 32-bit setting of the library.
    U32Number,
    /// A size of a buffer.
    Size,
    /// A list of numbers, of which each may be absent.
    OptNumbers,
    /// A pattern that goes into a list.
    PatList,
    /// A file name that goes into a list.
    FileList,
    /// The value of `--binary-files`.
    BinFiles,
}

/// What an option is for. Options with a letter have it, the others a name
/// of their own, `N_` of the original.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Id {
    Letter(u8),
    Colour,
    Exclude,
    ExcludeDir,
    Help,
    Include,
    IncludeDir,
    Label,
    Lf,
    Locale,
    Null,
    LineOffsets,
    FileOffsets,
    LineBuffered,
    HeapLimit,
    MatchLimit,
    DepthLimit,
    BufferSize,
    NoJit,
    FileList,
    BinaryFiles,
    ExcludeFrom,
    IncludeFrom,
    OmSeparator,
    MaxBufferSize,
    OmCapture,
    AllowLookaroundBsk,
    PosixDigit,
    GroupSeparator,
    NoGroupSeparator,
    PosixPatternFile,
}

/// An entry of the table of options, `option_item` of the original.
pub struct Item {
    pub kind: Kind,
    pub id: Id,
    pub long_name: &'static str,
    pub help: &'static str,
}

const fn item(kind: Kind, id: Id, long_name: &'static str, help: &'static str) -> Item {
    Item {
        kind,
        id,
        long_name,
        help,
    }
}

const fn letter(c: u8) -> Id {
    Id::Letter(c)
}

use Kind::*;

/// The options in the order of `optionlist`, which `--help` follows.
pub static OPTIONS: &[Item] = &[
    item(NoData, Id::Null, "", "terminate options"),
    item(NoData, Id::Help, "help", "display this help and exit"),
    item(
        Number,
        letter(b'A'),
        "after-context=number",
        "set number of following context lines",
    ),
    item(NoData, letter(b'a'), "text", "treat binary files as text"),
    item(
        Number,
        letter(b'B'),
        "before-context=number",
        "set number of prior context lines",
    ),
    item(
        BinFiles,
        Id::BinaryFiles,
        "binary-files=word",
        "set treatment of binary files",
    ),
    item(
        Size,
        Id::BufferSize,
        "buffer-size=number",
        "set processing buffer starting size",
    ),
    item(
        Size,
        Id::MaxBufferSize,
        "max-buffer-size=number",
        "set processing buffer maximum size",
    ),
    item(
        OptText,
        Id::Colour,
        "color=option",
        "matched text color option",
    ),
    item(
        OptText,
        Id::Colour,
        "colour=option",
        "matched text colour option",
    ),
    item(
        Number,
        letter(b'C'),
        "context=number",
        "set number of context lines, before & after",
    ),
    item(
        NoData,
        letter(b'c'),
        "count",
        "print only a count of matching lines per FILE",
    ),
    item(
        Text,
        letter(b'D'),
        "devices=action",
        "how to handle devices, FIFOs, and sockets",
    ),
    item(
        Text,
        letter(b'd'),
        "directories=action",
        "how to handle directories",
    ),
    item(
        NoData,
        Id::PosixDigit,
        "posix-digit",
        "\\d always matches [0-9], even in UTF/UCP mode",
    ),
    item(
        NoData,
        letter(b'E'),
        "case-restrict",
        "restrict case matching (no mix ASCII/non-ASCII)",
    ),
    item(
        PatList,
        letter(b'e'),
        "regex(p)=pattern",
        "specify pattern (may be used more than once)",
    ),
    item(
        NoData,
        letter(b'F'),
        "fixed-strings",
        "patterns are sets of newline-separated strings",
    ),
    item(
        FileList,
        letter(b'f'),
        "file=path",
        "read patterns from file",
    ),
    item(
        NoData,
        Id::PosixPatternFile,
        "posix-pattern-file",
        "use POSIX semantics for pattern files",
    ),
    item(
        FileList,
        Id::FileList,
        "file-list=path",
        "read files to search from file",
    ),
    item(
        NoData,
        Id::FileOffsets,
        "file-offsets",
        "output file offsets, not text",
    ),
    item(
        Text,
        Id::GroupSeparator,
        "group-separator=text",
        "set separator between groups of lines",
    ),
    item(
        NoData,
        letter(b'H'),
        "with-filename",
        "force the prefixing filename on output",
    ),
    item(
        NoData,
        letter(b'h'),
        "no-filename",
        "suppress the prefixing filename on output",
    ),
    item(
        NoData,
        letter(b'I'),
        "",
        "treat binary files as not matching (ignore)",
    ),
    item(
        NoData,
        letter(b'i'),
        "ignore-case",
        "ignore case distinctions",
    ),
    item(
        NoData,
        letter(b'l'),
        "files-with-matches",
        "print only FILE names containing matches",
    ),
    item(
        NoData,
        letter(b'L'),
        "files-without-match",
        "print only FILE names not containing matches",
    ),
    item(Text, Id::Label, "label=name", "set name for standard input"),
    item(
        NoData,
        Id::LineBuffered,
        "line-buffered",
        "use line buffering",
    ),
    item(
        NoData,
        Id::Lf,
        "lf",
        if cfg!(windows) {
            "use LF line endings in output"
        } else {
            "ignored: this pcre2grep always use LF line endings"
        },
    ),
    item(
        NoData,
        Id::LineOffsets,
        "line-offsets",
        "output line numbers and offsets, not text",
    ),
    item(Text, Id::Locale, "locale=locale", "use the named locale"),
    item(
        U32Number,
        Id::HeapLimit,
        "heap-limit=number",
        "set PCRE2 heap limit option (kibibytes)",
    ),
    item(
        U32Number,
        Id::MatchLimit,
        "match-limit=number",
        "set PCRE2 match limit option",
    ),
    item(
        U32Number,
        Id::DepthLimit,
        "depth-limit=number",
        "set PCRE2 depth limit option",
    ),
    item(
        U32Number,
        Id::DepthLimit,
        "recursion-limit=number",
        "obsolete synonym for depth-limit",
    ),
    item(NoData, letter(b'M'), "multiline", "run in multiline mode"),
    item(
        Number,
        letter(b'm'),
        "max-count=number",
        "stop after <number> matched lines",
    ),
    item(
        Text,
        letter(b'N'),
        "newline=type",
        "set newline type (CR, LF, CRLF, ANYCRLF, ANY, or NUL)",
    ),
    item(
        NoData,
        letter(b'n'),
        "line-number",
        "print line number with output lines",
    ),
    item(
        NoData,
        Id::NoJit,
        "no-jit",
        "ignored: this pcre2grep does not support JIT",
    ),
    item(
        NoData,
        Id::NoGroupSeparator,
        "no-group-separator",
        "suppress separators between groups of lines",
    ),
    item(
        Text,
        letter(b'O'),
        "output=text",
        "show only this text (possibly expanded)",
    ),
    item(
        OptNumbers,
        letter(b'o'),
        "only-matching=n",
        "show only the part of the line that matched",
    ),
    item(
        Text,
        Id::OmSeparator,
        "om-separator=text",
        "set separator for multiple -o output",
    ),
    item(
        U32Number,
        Id::OmCapture,
        "om-capture=n",
        "set capture count for --only-matching",
    ),
    item(
        NoData,
        letter(b'P'),
        "no-ucp",
        "do not enable UCP mode with Unicode",
    ),
    item(
        NoData,
        letter(b'q'),
        "quiet",
        "suppress output, just set return code",
    ),
    item(
        NoData,
        letter(b'r'),
        "recursive",
        "recursively scan sub-directories",
    ),
    item(
        PatList,
        Id::Exclude,
        "exclude=pattern",
        "exclude matching files when recursing",
    ),
    item(
        PatList,
        Id::Include,
        "include=pattern",
        "include matching files when recursing",
    ),
    item(
        PatList,
        Id::ExcludeDir,
        "exclude-dir=pattern",
        "exclude matching directories when recursing",
    ),
    item(
        PatList,
        Id::IncludeDir,
        "include-dir=pattern",
        "include matching directories when recursing",
    ),
    item(
        FileList,
        Id::ExcludeFrom,
        "exclude-from=path",
        "read exclude list from file",
    ),
    item(
        FileList,
        Id::IncludeFrom,
        "include-from=path",
        "read include list from file",
    ),
    item(
        NoData,
        letter(b's'),
        "no-messages",
        "suppress error messages",
    ),
    item(
        NoData,
        letter(b't'),
        "total-count",
        "print total count of matching lines",
    ),
    item(NoData, letter(b'u'), "utf", "use UTF/Unicode"),
    item(
        NoData,
        letter(b'U'),
        "utf-allow-invalid",
        "use UTF/Unicode, allow for invalid code units",
    ),
    item(
        NoData,
        letter(b'V'),
        "version",
        "print version information and exit",
    ),
    item(
        NoData,
        letter(b'v'),
        "invert-match",
        "select non-matching lines",
    ),
    item(
        NoData,
        letter(b'w'),
        "word-regex(p)",
        "force patterns to match only as words",
    ),
    item(
        NoData,
        letter(b'x'),
        "line-regex(p)",
        "force patterns to match only whole lines",
    ),
    item(
        NoData,
        Id::AllowLookaroundBsk,
        "allow-lookaround-bsk",
        "allow \\K in lookarounds",
    ),
    item(
        NoData,
        letter(b'Z'),
        "null",
        "output 0 byte after file names",
    ),
];

/// The letters of the options, as `usage()` lists them.
fn letters() -> String {
    OPTIONS
        .iter()
        .filter_map(|op| match op.id {
            Id::Letter(c) => Some(char::from(c)),
            _ => None,
        })
        .collect()
}

/// `usage()`. Writes the short usage to the standard error and gives the
/// exit code.
pub fn usage(rc: i32) -> i32 {
    errorln!(
        "Usage: pcre2grep [-{}] [long options] [pattern] [files]",
        letters()
    );
    errorln!("Type \"pcre2grep --help\" for more information and the long options.");
    rc
}

/// The text of `help()`, as the original writes it in a build without JIT,
/// with callouts that run programs and with zlib and libbz2.
pub fn help() -> String {
    let mut text = String::from(
        "Usage: pcre2grep [OPTION]... [PATTERN] [FILE1 FILE2 ...]\n\
         Search for PATTERN in each FILE or standard input.\n\
         PATTERN must be present if neither -e nor -f is used.\n\
         All callout scripts in patterns are supported.\n\
         \"-\" can be used as a file name to mean STDIN.\n\
         Files whose names end in .gz are read using zlib.\n\
         Files whose names end in .bz2 are read using bzlib2.\n\
         Other files and the standard input are read as plain files.\n\n\
         Example: pcre2grep -i 'hello.*world' menu.h main.c\n\n\
         Options:\n",
    );
    for op in OPTIONS {
        let head = match op.id {
            Id::Letter(c) if op.long_name.is_empty() => format!("  -{}", char::from(c)),
            Id::Letter(c) => format!("  -{}, --{}", char::from(c), op.long_name),
            _ => format!("      --{}", op.long_name),
        };
        let pad = 31usize.saturating_sub(head.len()).max(1);
        text.push_str(&head);
        text.push_str(&" ".repeat(pad.min(27)));
        text.push_str(op.help);
        text.push('\n');
    }
    text.push_str(&format!(
        "\nNumbers may be followed by K or M, e.g. --max-buffer-size=100K.\n\
         The default value for --buffer-size is {BUFSIZE}.\n\
         The default value for --max-buffer-size is {MAX_BUFSIZE}.\n\
         When reading patterns or file names from a file, trailing white\n\
         space is removed and blank lines are ignored.\n\
         The maximum size of any pattern is {MAXPATLEN} bytes.\n\n\
         With no FILEs, read standard input. If fewer than two FILEs given, assume -h.\n\
         Exit status is 0 if any matches, 1 if no matches, and 2 if trouble.\n"
    ));
    // The example quotes with `QUOT`, and the lines end with `stdout_nl`.
    if cfg!(windows) {
        text = text.replace("'hello.*world'", "\"hello.*world\"");
    }
    if crate::grep::stdout_nl() == b"\r\n" {
        text = text.replace('\n', "\r\n");
    }
    text
}

/// `decode_number()`. A number may have spaces before it and K or M after
/// it. A malformed number, or one that does not fit the setting of the
/// option, ends the program. The limit is that of an `int`, or of the
/// 32-bit settings and the sizes of buffers.
pub fn decode_number(data: &[u8], op: &Item, longop: bool) -> u64 {
    let limit = match op.kind {
        Kind::U32Number => u64::from(u32::MAX),
        Kind::Size => usize::MAX as u64,
        _ => i32::MAX as u64,
    };
    let mut i = data.iter().take_while(|c| is_space(c)).count();
    let digits = i;
    let mut n: u64 = 0;
    let mut too_large = false;
    while let Some(&c) = data.get(i).filter(|c| c.is_ascii_digit()) {
        let digit = u64::from(c - b'0');
        if n > (limit - digit) / 10 {
            too_large = true;
        } else {
            n = n * 10 + digit;
        }
        i += 1;
    }
    let no_digit = i == digits;
    let multiplier = match data.get(i).map(u8::to_ascii_uppercase) {
        Some(b'K') => 1024,
        Some(b'M') => 1024 * 1024,
        _ => 1,
    };
    if multiplier != 1 {
        i += 1;
    }
    if n > limit / multiplier {
        too_large = true;
    } else {
        n *= multiplier;
    }
    let malformed = no_digit || i < data.len();
    if malformed || too_large {
        let problem = if malformed {
            "Malformed"
        } else {
            "Out-of-range"
        };
        let option = match op.id {
            Id::Letter(c) if !longop => format!("-{}", char::from(c)),
            _ => format!("--{}", op.long_name.split('=').next().unwrap_or_default()),
        };
        crate::grep::error_line(&[
            format!("pcre2grep: {problem} number \"").as_bytes(),
            data,
            format!("\" after {option}").as_bytes(),
        ]);
        exit(usage(2));
    }
    n
}

/// `isspace()` of the C locale, which counts the vertical tab too.
pub fn is_space(c: &u8) -> bool {
    matches!(c, b' ' | b'\t'..=b'\r')
}

/// Finds a long option by its name, the part of an argument after `--`.
/// Gives the entry and the data after `=`, with a flag for an `=` that was
/// there. Names like `regex(p)` match both spellings.
pub fn find_long(arg: &[u8]) -> Option<(&'static Item, Option<&[u8]>, bool)> {
    let equals_at = arg.iter().position(|&c| c == b'=');
    for op in OPTIONS {
        let name = op.long_name.as_bytes();
        let op_equals = name.iter().position(|&c| c == b'=');
        if let Some(bra) = name.iter().position(|&c| c == b'(') {
            // The original compares the argument with the start of both
            // spellings, so that an abbreviation is accepted too.
            let ket = name
                .iter()
                .position(|&c| c == b')')
                .unwrap_or(name.len() - 1);
            let short = &name[..bra];
            let long = [&name[..bra], &name[bra + 1..ket]].concat();
            let arglen = match (equals_at, op_equals) {
                (Some(at), Some(_)) => at,
                _ => arg.len(),
            };
            let prefix_of =
                |spelling: &[u8]| arglen <= spelling.len() && arg[..arglen] == spelling[..arglen];
            if prefix_of(short) || prefix_of(&long) {
                if op_equals.is_some() {
                    if let Some(at) = equals_at {
                        return Some((op, Some(&arg[at + 1..]), true));
                    }
                }
                return Some((op, None, false));
            }
        } else if let Some(op_at) = op_equals {
            let arglen = equals_at.unwrap_or(arg.len());
            if arglen == op_at && arg[..arglen] == name[..op_at] {
                return Some(match equals_at {
                    Some(at) => (op, Some(&arg[at + 1..]), true),
                    None => (op, None, false),
                });
            }
        } else if arg == name {
            return Some((op, None, false));
        }
    }
    None
}

/// Finds an option by its letter.
pub fn find_letter(c: u8) -> Option<&'static Item> {
    OPTIONS.iter().find(|op| op.id == Id::Letter(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_options_match_the_way_of_the_original() {
        let (op, data, equals) = find_long(b"after-context=3").unwrap();
        assert_eq!(
            (op.id, data, equals),
            (Id::Letter(b'A'), Some(&b"3"[..]), true)
        );
        assert_eq!(find_long(b"regexp=abc").unwrap().0.id, Id::Letter(b'e'));
        assert_eq!(find_long(b"regex").unwrap().0.id, Id::Letter(b'e'));
        assert_eq!(find_long(b"word-regexp").unwrap().0.id, Id::Letter(b'w'));
        assert_eq!(find_long(b"colour").unwrap().0.id, Id::Colour);
        assert!(find_long(b"no-such-option").is_none());
    }

    #[test]
    fn help_lines_line_up() {
        // The lines end with CRLF on Windows.
        let text = help().replace('\r', "");
        assert!(
            text.contains("  -A, --after-context=number   set number of following context lines\n")
        );
        assert!(text.contains("      --help                   display this help and exit\n"));
        assert!(text.contains(
            "  -I                           treat binary files as not matching (ignore)\n"
        ));
    }
}
