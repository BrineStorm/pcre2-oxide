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
