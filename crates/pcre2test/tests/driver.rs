//! Behaviour of the main loop on small inputs.

use pcre2test::run;

fn output(input: &str) -> String {
    String::from_utf8(run(input.as_bytes()).output).unwrap()
}

#[test]
fn comments_and_blank_lines_are_echoed() {
    let input = "# comment\n#! another\n#\n\n   \n";
    let result = run(input.as_bytes());
    assert_eq!(result.output, input.as_bytes());
    assert_eq!(result.exit_code, 0);
    assert!(result.test_starts.is_empty());
    assert_eq!(result.echoes.len(), 5);
}

#[test]
fn false_if_drops_lines_up_to_endif() {
    let input = "#if ebcdic\n/abc/\n    abc\n#endif\n# kept\n";
    assert_eq!(output(input), "#if ebcdic\n#endif\n# kept\n");
}

#[test]
fn inverted_false_condition_keeps_lines() {
    let input = "#if !ebcdic\n# kept\n#endif\n";
    let result = run(input.as_bytes());
    assert_eq!(result.output, input.as_bytes());
    assert_eq!(result.test_starts, [1, 3]);
}

#[test]
fn true_condition_with_trailing_space() {
    let input = "#if  pcre2-8  \n# kept\n#endif\n";
    assert_eq!(output(input), input);
}

#[test]
fn if_errors_abandon_the_run() {
    assert_eq!(
        output("#if bogus\n"),
        "#if bogus\n** Unknown condition: #if bogus\n\n** pcre2test run abandoned\n"
    );
    assert_eq!(
        output("#if pcre2-8\n#if pcre2-8\n"),
        "#if pcre2-8\n#if pcre2-8\n** Nested #if not supported\n** pcre2test run abandoned\n"
    );
    assert_eq!(
        output("#endif\n"),
        "#endif\n** Unexpected #endif\n** pcre2test run abandoned\n"
    );
    let unterminated = run(b"#if ebcdic\n# dropped\n");
    assert_eq!(unterminated.output, b"#if ebcdic\n** Expected #endif\n");
    assert_eq!(unterminated.exit_code, 1);
}

#[test]
fn unknown_command_is_reported_and_the_run_goes_on() {
    assert_eq!(
        output("#bogus\n# next\n"),
        "#bogus\n** Unknown command: #bogus\n# next\n"
    );
}

#[test]
fn perltest_restricts_commands_and_delimiters() {
    assert_eq!(
        output("#perltest\n#forbid_utf\n"),
        "#perltest\n#forbid_utf\n** #forbid_utf is not allowed after #perltest\n\
         ** pcre2test run abandoned\n"
    );
    // The original names the last command of its table for an unknown one.
    assert_eq!(
        output("#perltest\n#bogus\n"),
        "#perltest\n#bogus\n** #subject is not allowed after #perltest\n\
         ** pcre2test run abandoned\n"
    );
    assert_eq!(
        output("#perltest\n!abc!\n"),
        "#perltest\n!abc!\n** The only allowed delimiter after #perltest is '/'\n\
         ** pcre2test run abandoned\n"
    );
}

#[test]
fn invalid_delimiter_skips_to_the_blank_line() {
    let result = run(b"abc\n    data\n\n# next\n");
    assert_eq!(
        result.output,
        b"abc\n** Invalid pattern delimiter 'a' (x61).\n    data\n\n# next\n"
    );
    assert_eq!(result.test_starts, [1]);
    assert_eq!(result.exit_code, 0);
}

#[test]
fn pattern_runs_over_lines_until_the_delimiter() {
    // The escaped delimiter does not end the pattern.
    let result = run(b"/a\\/b\nc\n d/i\n    data\n\n/x/\n");
    let lines: Vec<usize> = result.echoes.iter().map(|echo| echo.line).collect();
    assert_eq!(lines, [1, 2, 3, 4, 5, 6]);
    assert_eq!(result.test_starts, [1, 6]);
    let text = String::from_utf8(result.output).unwrap();
    assert!(text.starts_with("/a\\/b\nc\n d/i\n** Not implemented"));
}

#[test]
fn unterminated_pattern_abandons_the_run() {
    let result = run(b"/abc\ndef");
    assert_eq!(
        result.output,
        b"/abc\ndef** Unexpected EOF\n** pcre2test run abandoned\n"
    );
    assert_eq!(result.exit_code, 1);
}

#[test]
fn binary_zero_abandons_the_run() {
    let result = run(b"# ok\n/a\0b/\n");
    assert_eq!(
        result.output,
        b"# ok\n** Binary zero encountered in input\n** pcre2test run abandoned\n"
    );
    assert_eq!(result.exit_code, 1);
}

#[test]
fn echo_offsets_point_at_the_echoed_lines() {
    let input = b"# one\n#bogus\n# two\n";
    let result = run(input);
    for echo in &result.echoes {
        let line = input.split_inclusive(|&b| b == b'\n').nth(echo.line - 1);
        assert!(result.output[echo.offset..].starts_with(line.unwrap()));
    }
}

#[test]
fn white_space_includes_vertical_tab_and_form_feed() {
    // A line of white space only is no pattern and ends the skipping.
    let result = run(b"abc\n \t\x0b\x0c\r\n#bogus\n");
    assert_eq!(
        result.output,
        b"abc\n** Invalid pattern delimiter 'a' (x61).\n \t\x0b\x0c\r\n#bogus\n\
          ** Unknown command: #bogus\n"
    );
    assert_eq!(result.test_starts, [1, 3]);
    // The same characters separate a comment mark from its text.
    assert_eq!(
        output("#\x0bcomment\n#\x0ccomment\n"),
        "#\x0bcomment\n#\x0ccomment\n"
    );
}

#[test]
fn endif_inside_a_false_if_needs_a_word_end() {
    let input = "#if ebcdic\n#endifx\n#endif \n# kept\n";
    assert_eq!(output(input), "#if ebcdic\n#endif \n# kept\n");
}

#[test]
fn condition_names_are_matched_whole() {
    assert_eq!(
        output("#if pcre2-8x\n"),
        "#if pcre2-8x\n** Unknown condition: #if pcre2-8x\n\n** pcre2test run abandoned\n"
    );
    let input = "#if ! ebcdic\n# kept\n#endif\n";
    assert_eq!(output(input), input);
    // The longer name is found although a shorter one is its prefix.
    assert_eq!(
        output("#if ebcdic-io\n# dropped\n#endif\n"),
        "#if ebcdic-io\n#endif\n"
    );
}

#[test]
fn command_names_are_matched_whole() {
    assert_eq!(
        output("#forbid_utfx\n#popcopyx\n"),
        "#forbid_utfx\n** Unknown command: #forbid_utfx\n\
         #popcopyx\n** Unknown command: #popcopyx\n"
    );
    let input = "#forbid_utf\n#newline_default lf\n";
    assert_eq!(output(input), input);
}

#[test]
fn invalid_delimiter_is_shown_as_a_character_and_in_hex() {
    assert_eq!(
        output("  abc\n"),
        "  abc\n** Invalid pattern delimiter ' ' (x20).\n"
    );
    assert_eq!(
        run(b"\xe9\n").output,
        b"\xe9\n** Invalid pattern delimiter '\xe9' (xe9).\n"
    );
}

#[test]
fn every_delimiter_starts_a_pattern() {
    for delimiter in "/!\"'`%&-=_:;,@~".chars() {
        let input = format!("{delimiter}abc{delimiter}\n");
        let result = run(input.as_bytes());
        assert_eq!(result.test_starts, [1], "delimiter {delimiter}");
        assert!(!String::from_utf8(result.output)
            .unwrap()
            .contains("Invalid"));
    }
}

#[test]
fn last_line_may_lack_a_newline() {
    assert_eq!(
        output("# one\n#bogus"),
        "# one\n#bogus** Unknown command: #bogus"
    );
    assert_eq!(output("#if ebcdic\n#endif"), "#if ebcdic\n#endif");
    assert_eq!(output("# one\n#"), "# one\n#");
}

#[test]
fn binary_zero_in_a_last_line_without_newline_cuts_the_line() {
    let result = run(b"# ok\nabc\0def");
    assert_eq!(
        result.output,
        b"# ok\nabc** Invalid pattern delimiter 'a' (x61).\n"
    );
    assert_eq!(result.exit_code, 0);
    let result = run(b"# ok\n\0def");
    assert_eq!(result.output, b"# ok\n");
    assert_eq!(result.exit_code, 0);
}
