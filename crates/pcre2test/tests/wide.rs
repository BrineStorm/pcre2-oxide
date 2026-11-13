//! The modes of the driver for the 16-bit and the 32-bit library on small
//! inputs. The test files of the original cover them in full. These tests
//! show where a mode differs from the 8-bit one.

use std::path::Path;

use pcre2test::{error_list_in_mode, run_in_mode, Mode};

const WIDE: [Mode; 2] = [Mode::Bits16, Mode::Bits32];

/// What the driver writes after the echo of the input lines of one test,
/// a pattern with its subject lines.
fn results(input: &str, mode: Mode) -> String {
    let run = run_in_mode(input.as_bytes(), Path::new("."), mode);
    let output = String::from_utf8(run.output).unwrap();
    output
        .lines()
        .filter(|line| !input.lines().any(|echo| echo == *line))
        .map(|line| format!("{line}\n"))
        .collect()
}

#[test]
fn characters_above_255_need_no_utf_mode() {
    let input = "/\\x{100}b/\n    a\\x{100}b\n";
    for mode in WIDE {
        assert_eq!(results(input, mode), " 0: \\x{100}b\n");
    }
    assert_eq!(
        results(input, Mode::Bits8),
        "Failed: error 134 at offset 6: character code point value in \\x{} or \\o{} is too \
         large\n        here: \\x{100 |<--| }b\n"
    );
    // A code unit of 32 bits has every value.
    assert_eq!(
        results("/\\x{ffffffff}/\n    \\x{ffffffff}\n", Mode::Bits32),
        " 0: \\x{ffffffff}\n"
    );
}

#[test]
fn subject_characters_are_stored_by_the_width() {
    // A code unit of 16 bits has no room for the character.
    assert_eq!(
        results("/a/\n    \\x{10000}\n", Mode::Bits16),
        "** Character \\x{10000} is greater than 0xffff and UTF-16 mode is not enabled.\n\
         ** Truncation will probably give the wrong result.\nNo match\n"
    );
    assert_eq!(results("/a/\n    \\x{10000}\n", Mode::Bits32), "No match\n");
    // In UTF-16 the character is a surrogate pair, which is two code units
    // for the offsets and one character on output.
    let input = "/./g,utf,aftertext\n    \\x{10000}b\n";
    assert_eq!(
        results(input, Mode::Bits16),
        " 0: \\x{10000}\n 0+ b\n 0: b\n 0+ \n"
    );
    let input = "/b/utf,replace=x,substitute_callout\n    \\x{10000}b\n";
    let replaced = |at: usize| {
        let end = at + 1;
        format!(" 1(1) Old {at} {end} \"b\" New {at} {end} \"x\"\n 1: \\x{{10000}}x\n")
    };
    assert_eq!(results(input, Mode::Bits16), replaced(2));
    assert_eq!(results(input, Mode::Bits32), replaced(1));
    assert_eq!(results(input, Mode::Bits8), replaced(4));
    assert_eq!(
        results("/a/utf\n    \\x{110000}\n", Mode::Bits16),
        "** Failed: character \\N{U+110000} is greater than 0x10ffff and therefore cannot be \
         encoded as UTF-16\n"
    );
}

#[test]
fn utf8_input_reads_characters_without_utf_mode() {
    let input = "/é+/utf8_input\n    aéé\n";
    for mode in WIDE {
        assert_eq!(results(input, mode), " 0: \\xe9\\xe9\n");
    }
    assert_eq!(
        results(input, Mode::Bits8),
        "** The utf8_input modifier is not allowed in 8-bit mode\n"
    );
    assert_eq!(
        results("/a/utf,utf8_input\n", Mode::Bits16),
        "** The utf and utf8_input modifiers are mutually exclusive\n"
    );
    // Without the modifier the bytes of the line are the code units.
    assert_eq!(results("/é/\n    é\n", Mode::Bits16), " 0: \\xc3\\xa9\n");
    assert_eq!(
        results("/\u{10000}/utf8_input\n", Mode::Bits16),
        "** Failed: character value greater than 0xffff cannot be converted to 16-bit in \
         non-UTF mode\n"
    );
}

#[test]
fn listing_and_sizes_are_in_code_units() {
    let frame = "------------------------------------------------------------------\n";
    for mode in WIDE {
        assert_eq!(
            results("/\\x{10000}+/B,utf\n", mode),
            format!(
                "{frame}        Bra\n        \\x{{10000}}++\n        Ket\n        End\n{frame}"
            )
        );
    }
    // A link and the number of a group take one code unit.
    assert_eq!(
        results("/(a)/fullbincode\n", Mode::Bits16),
        format!("{frame}  0   9 Bra\n  2   5 CBra 1\n  5     a\n  7   5 Ket\n  9   9 Ket\n 11     End\n{frame}")
    );
    assert_eq!(
        results("/(a)/fullbincode\n", Mode::Bits8),
        format!("{frame}  0  13 Bra\n  3   7 CBra 1\n  8     a\n 10   7 Ket\n 13  13 Ket\n 16     End\n{frame}")
    );
    assert_eq!(
        results("/(?<n>a)/memory\n", Mode::Bits32),
        "Memory allocation - code size : 48\nMemory allocation - data size : 12\n"
    );
}

#[test]
fn posix_interface_is_for_the_8_bit_library_alone() {
    for mode in WIDE {
        assert_eq!(
            results("/abc/posix\n    abc\n", mode),
            "** The POSIX interface is available only in 8-bit mode\n"
        );
    }
}

#[test]
fn conditions_and_messages_know_the_width() {
    let message = |mode| String::from_utf8(error_list_in_mode("136", mode).0).unwrap();
    assert_eq!(
        message(Mode::Bits8),
        "Error 136: \\C is not allowed in a lookbehind assertion in UTF-8 mode\n"
    );
    assert_eq!(
        message(Mode::Bits16),
        "Error 136: \\C is not allowed in a lookbehind assertion in UTF-16 mode\n"
    );
    assert_eq!(
        results("/(?<=\\C)a/utf\n", Mode::Bits16),
        "Failed: error 136 at offset 0: \\C is not allowed in a lookbehind assertion in UTF-16 \
         mode\n        here: |-->| (?<=\\C)a\n"
    );
    assert_eq!(
        results("/a/utf\n    \\x{10000}a\\=offset=1\n", Mode::Bits16),
        "Error -36 (bad UTF-16 offset)\n"
    );
}
