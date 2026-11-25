//! Runs the built pcre2grep on inputs that the test files of the original
//! lack.

use std::process::Command;

/// Lines before a match, when more than two thirds of the buffer lie between
/// it and the match before. The end of that match falls below the buffer
/// when the buffer moves, and the separator comes before the lines.
#[test]
fn lines_before_a_match_far_after_the_last_one() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let file = dir.join("far_matches.txt");
    let text: String = (0..4000)
        .map(|n| format!("line {n:05} filler filler filler filler\n"))
        .collect();
    std::fs::write(&file, text).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_pcre2grep"))
        .args(["-B1", "line 0[13]000"])
        .arg(&file)
        .output()
        .unwrap();
    let nl = if cfg!(windows) { "\r\n" } else { "\n" };
    let expected = format!(
        "line 00999 filler filler filler filler\n\
         line 01000 filler filler filler filler\n\
         --{nl}\
         line 02999 filler filler filler filler\n\
         line 03000 filler filler filler filler\n"
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), expected);
    assert_eq!(output.status.code(), Some(0));
}

/// `-m` on a file on the standard input. Its lines end as in text mode on
/// Windows, so `$` matches before CRLF. The file is left after the last
/// line that was searched, at a place that counts the lines as they were
/// read, which on Windows falls short by a byte for each CRLF before it, as
/// in the original.
#[test]
fn a_limit_leaves_the_standard_input_after_the_last_match() {
    use std::io::{Read, Seek};
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let path = dir.join("limit_on_stdin.txt");
    let nl = if cfg!(windows) { "\r\n" } else { "\n" };
    let text = ["one", "two match", "three", "four match", "five", ""].join(nl);
    std::fs::write(&path, &text).unwrap();
    let mut file = std::fs::File::open(&path).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_pcre2grep"))
        .args(["-m1", "match$"])
        .stdin(file.try_clone().unwrap())
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&output.stdout), "two match\n");
    assert_eq!(output.status.code(), Some(0));
    let start = text.replace(nl, "\n").find("three").unwrap() as u64;
    assert_eq!(file.stream_position().unwrap(), start);
    let mut rest = String::new();
    file.read_to_string(&mut rest).unwrap();
    assert_eq!(rest, text[start as usize..]);
}
