//! The `-C` option, which shows how the library is built. After
//! `c_option()` of pcre2test.c.

use pcre2_oxide::raw::config::{
    BSR_DEFAULT, HEAP_LIMIT, LINK_SIZE, MATCH_LIMIT, MATCH_LIMIT_DEPTH, NEWLINE_DEFAULT,
    PARENS_NEST_LIMIT, UNICODE_VERSION,
};
use pcre2_oxide::raw::{PCRE2_BSR_ANYCRLF, PCRE2_DATE, PCRE2_MAJOR, PCRE2_MINOR};

use crate::Mode;

/// The names of the newline conventions, `newlines` of the original.
const NEWLINES: [&str; 7] = ["DEFAULT", "CR", "LF", "CRLF", "ANY", "ANYCRLF", "NUL"];

/// What `-C` gives: the standard output, the standard error and the exit
/// code.
pub struct Config {
    pub output: String,
    pub error: String,
    pub exit_code: u8,
}

/// The link size in bytes, `PCRE2_CONFIG_EFFECTIVE_LINKSIZE`, which is a
/// whole code unit in the 32-bit library.
fn effective_link_size(mode: Mode) -> usize {
    match mode {
        Mode::Bits8 | Mode::Bits16 => LINK_SIZE,
        Mode::Bits32 => 4,
    }
}

fn newline_name(newline: u32) -> String {
    NEWLINES.get(newline as usize).map_or_else(
        || format!("a non-standard value: {newline}"),
        |name| name.to_string(),
    )
}

/// `-C` with one name gives that setting and has it as the exit code when
/// it is a number. Without a name, or with one that starts with `-`, it
/// lists all settings.
pub fn c_option(argument: Option<&str>, mode: Mode) -> Config {
    let mut config = Config {
        output: String::new(),
        error: String::new(),
        exit_code: 0,
    };
    let bsr = if BSR_DEFAULT == PCRE2_BSR_ANYCRLF {
        "ANYCRLF"
    } else {
        "ANY"
    };
    if let Some(name) = argument.filter(|name| !name.starts_with('-')) {
        let number = match name {
            "backslash-C" | "pcre2-8" | "pcre2-16" | "pcre2-32" | "unicode" => Some(1),
            "ebcdic" | "ebcdic-io" | "ebcdic-nl25" | "jit" => Some(0),
            "linksize" => Some(effective_link_size(mode)),
            // Without JIT the test compile fails with a bad option.
            "jitusable" => Some(3),
            "bsr" => {
                config.output = format!("{bsr}\n");
                None
            }
            "newline" => {
                config.output = format!("{}\n", newline_name(NEWLINE_DEFAULT));
                None
            }
            _ => {
                config.error = format!("pcre2test: Unknown -C option \"{name}\"\n");
                None
            }
        };
        if let Some(number) = number {
            config.output = format!("{number}\n");
            config.exit_code = number as u8;
        }
        return config;
    }
    let bsr = if bsr == "ANYCRLF" {
        "CR, LF, or CRLF only"
    } else {
        "all Unicode newlines"
    };
    config.output = format!(
        "PCRE2 version {PCRE2_MAJOR}.{PCRE2_MINOR} {PCRE2_DATE}\n\
         Compiled with\n  8-bit support\n  16-bit support\n  32-bit support\n\
         \x20 UTF and UCP support (Unicode version {UNICODE_VERSION})\n\
         \x20 No just-in-time compiler support\n\
         \x20 Default newline sequence is {}\n\
         \x20 \\R matches {bsr}\n\
         \x20 \\C is supported\n\
         \x20 Internal link size\n    Requested = {LINK_SIZE}\n    Effective = {}\n\
         \x20 Parentheses nest limit = {PARENS_NEST_LIMIT}\n\
         \x20 Default heap limit = {HEAP_LIMIT} kibibytes\n\
         \x20 Default match limit = {MATCH_LIMIT}\n\
         \x20 Default depth limit = {MATCH_LIMIT_DEPTH}\n\
         \x20 pcre2test has neither libreadline nor libedit support\n",
        newline_name(NEWLINE_DEFAULT),
        effective_link_size(mode),
    );
    config
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_settings_give_their_value_as_exit_code() {
        let unicode = c_option(Some("unicode"), Mode::Bits8);
        assert_eq!((unicode.output.as_str(), unicode.exit_code), ("1\n", 1));
        let jit = c_option(Some("jit"), Mode::Bits8);
        assert_eq!((jit.output.as_str(), jit.exit_code), ("0\n", 0));
        assert_eq!(c_option(Some("newline"), Mode::Bits8).output, "LF\n");
        assert_eq!(c_option(Some("linksize"), Mode::Bits32).output, "4\n");
        let unknown = c_option(Some("colour"), Mode::Bits8);
        assert_eq!(unknown.error, "pcre2test: Unknown -C option \"colour\"\n");
    }

    #[test]
    fn listing_has_every_setting() {
        let listing = c_option(None, Mode::Bits8).output;
        assert!(listing.starts_with("PCRE2 version 10.49 "));
        assert!(listing.contains("  Default newline sequence is LF\n"));
        assert!(listing.ends_with("nor libedit support\n"));
    }
}
