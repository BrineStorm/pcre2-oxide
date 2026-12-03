//! Printing of library error messages. After `print_error_message_file()`
//! in pcre2test_inc.h and the `-error` option in pcre2test.c.

use pcre2_oxide::raw::{get_error_message, CodeUnit, PCRE2_ERROR_BADDATA, PCRE2_ERROR_CALLOUT_MAX};

use crate::colour::{cout, Clr};
use crate::info::pchars_in;
use crate::modifiers::{s32_overflow, strtol};
use crate::Mode;

/// Appends the message of a library error between `before` and `after`.
/// The library of the code unit `U` gives the message. Returns false when
/// the library gave no usable message. With `badcode_ok`, an unknown error
/// number is shown as such instead.
pub(crate) fn print_error_message<U: CodeUnit>(
    out: &mut Vec<u8>,
    errorcode: i32,
    before: &str,
    after: &str,
    badcode_ok: bool,
) -> bool {
    // Callouts may return their own error codes, which have no message.
    if errorcode <= PCRE2_ERROR_CALLOUT_MAX {
        cout(
            out,
            Clr::ApiError,
            format!("{before}callout-defined error{after}").as_bytes(),
        );
        return true;
    }
    let mut buffer = [U::default(); 128];
    let length = get_error_message(errorcode, &mut buffer);
    if length == PCRE2_ERROR_BADDATA && badcode_ok {
        cout(
            out,
            Clr::ApiError,
            format!("{before}PCRE2_ERROR_BADDATA (unknown error number){after}").as_bytes(),
        );
    } else if length < 0 {
        cout(
            out,
            Clr::TestError,
            format!(
                "\n** pcre2test internal error: cannot interpret error number\n\
                 ** Unexpected return ({length}) from pcre2_get_error_message()\n"
            )
            .as_bytes(),
        );
    } else {
        let message_length = buffer.iter().position(|&c| c == U::default());
        if message_length != Some(length as usize) {
            cout(
                out,
                Clr::TestError,
                format!(
                    "\n** pcre2test: unexpected length {length} from pcre2_get_error_message()\n"
                )
                .as_bytes(),
            );
            return false;
        }
        cout(out, Clr::ApiError, before.as_bytes());
        pchars_in(out, Clr::ApiError, &buffer[..length as usize], false);
        cout(out, Clr::ApiError, after.as_bytes());
    }
    length >= 0
}

/// Shows the messages for a list of error numbers with commas between them,
/// which is what the `-error` option does. Returns the output and, for a
/// list that is no such list, the complaint about the element at which the
/// output stops.
pub fn error_list(list: &str) -> (Vec<u8>, Option<String>) {
    error_list_in_mode(list, Mode::Bits8)
}

/// Shows the messages for a list of error numbers like `error_list()`,
/// with the messages of the library of a mode.
pub fn error_list_in_mode(list: &str, mode: Mode) -> (Vec<u8>, Option<String>) {
    match mode {
        Mode::Bits8 => error_list_of::<u8>(list),
        Mode::Bits16 => error_list_of::<u16>(list),
        Mode::Bits32 => error_list_of::<u32>(list),
    }
}

fn error_list_of<U: CodeUnit>(list: &str) -> (Vec<u8>, Option<String>) {
    let mut out = Vec::new();
    let mut rest = list.as_bytes();
    loop {
        let (number, used, range) = strtol(rest);
        let after = rest.get(used).copied();
        let errorcode = match number {
            number if !s32_overflow(number, range) && matches!(after, None | Some(b',')) => {
                number as i32
            }
            _ => {
                let rest = String::from_utf8_lossy(rest);
                let complaint = format!("pcre2test: \"{rest}\" is not a valid error number list\n");
                return (out, Some(complaint));
            }
        };
        out.extend_from_slice(format!("Error {errorcode}: ").as_bytes());
        print_error_message::<U>(&mut out, errorcode, "", "\n", true);
        if after.is_none() {
            return (out, None);
        }
        rest = &rest[used + 1..];
    }
}

#[cfg(test)]
mod tests {
    use super::print_error_message;

    fn printed(errorcode: i32, badcode_ok: bool) -> (bool, String) {
        let mut out = Vec::new();
        let ok = print_error_message::<u8>(&mut out, errorcode, " (", ")\n", badcode_ok);
        (ok, String::from_utf8(out).unwrap())
    }

    #[test]
    fn message_goes_between_the_given_texts() {
        assert_eq!(printed(-1, false), (true, " (no match)\n".to_string()));
        assert_eq!(printed(-1, true), (true, " (no match)\n".to_string()));
    }

    #[test]
    fn unknown_number_is_named_only_where_it_is_expected() {
        assert_eq!(printed(0, false), (true, " (no error)\n".to_string()));
        assert_eq!(
            printed(1, true),
            (
                false,
                " (PCRE2_ERROR_BADDATA (unknown error number))\n".to_string()
            )
        );
        assert_eq!(
            printed(1, false),
            (
                false,
                "\n** pcre2test internal error: cannot interpret error number\n\
                 ** Unexpected return (-29) from pcre2_get_error_message()\n"
                    .to_string()
            )
        );
    }
}
