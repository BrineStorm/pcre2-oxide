//! Printing of library error messages. After `print_error_message_file()`
//! in pcre2test_inc.h and the `-error` option in pcre2test.c.

use pcre2_rs::{get_error_message, PCRE2_ERROR_BADDATA};

use crate::modifiers::strtol;

/// Appends the message of a library error between `before` and `after`.
/// Returns false when the library gave no usable message. With
/// `badcode_ok`, an unknown error number is shown as such instead.
pub(crate) fn print_error_message(
    out: &mut Vec<u8>,
    errorcode: i32,
    before: &str,
    after: &str,
    badcode_ok: bool,
) -> bool {
    let mut buffer = [0u8; 128];
    let length = get_error_message(errorcode, &mut buffer);
    if length == PCRE2_ERROR_BADDATA && badcode_ok {
        out.extend_from_slice(
            format!("{before}PCRE2_ERROR_BADDATA (unknown error number){after}").as_bytes(),
        );
    } else if length < 0 {
        out.extend_from_slice(
            format!(
                "\n** pcre2test internal error: cannot interpret error number\n\
                 ** Unexpected return ({length}) from pcre2_get_error_message()\n"
            )
            .as_bytes(),
        );
    } else {
        let message_length = buffer.iter().position(|&c| c == 0);
        if message_length != Some(length as usize) {
            out.extend_from_slice(
                format!(
                    "\n** pcre2test: unexpected length {length} from pcre2_get_error_message()\n"
                )
                .as_bytes(),
            );
            return false;
        }
        // The messages are printable ASCII, which the original shows as it
        // is.
        out.extend_from_slice(before.as_bytes());
        out.extend_from_slice(&buffer[..length as usize]);
        out.extend_from_slice(after.as_bytes());
    }
    length >= 0
}

/// Shows the messages for a list of error numbers with commas between them,
/// which is what the `-error` option does. Returns the output and, for a
/// list that is no such list, the complaint about the element at which the
/// output stops.
pub fn error_list(list: &str) -> (Vec<u8>, Option<String>) {
    let mut out = Vec::new();
    let mut rest = list.as_bytes();
    loop {
        let (number, used) = strtol(rest);
        let after = rest.get(used).copied();
        let errorcode = match i32::try_from(number) {
            Ok(errorcode) if matches!(after, None | Some(b',')) => errorcode,
            _ => {
                let rest = String::from_utf8_lossy(rest);
                let complaint = format!("pcre2test: \"{rest}\" is not a valid error number list\n");
                return (out, Some(complaint));
            }
        };
        out.extend_from_slice(format!("Error {errorcode}: ").as_bytes());
        print_error_message(&mut out, errorcode, "", "\n", true);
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
        let ok = print_error_message(&mut out, errorcode, " (", ")\n", badcode_ok);
        (ok, String::from_utf8(out).unwrap())
    }

    #[test]
    fn message_goes_between_the_given_texts() {
        assert_eq!(printed(-1, false), (true, " (no match)\n".to_string()));
        assert_eq!(printed(-1, true), (true, " (no match)\n".to_string()));
    }

    #[test]
    fn unknown_number_is_named_only_where_it_is_expected() {
        assert_eq!(
            printed(0, true),
            (
                false,
                " (PCRE2_ERROR_BADDATA (unknown error number))\n".to_string()
            )
        );
        assert_eq!(
            printed(0, false),
            (
                false,
                "\n** pcre2test internal error: cannot interpret error number\n\
                 ** Unexpected return (-29) from pcre2_get_error_message()\n"
                    .to_string()
            )
        );
    }
}
