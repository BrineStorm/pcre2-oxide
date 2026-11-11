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

/// The output for a pattern line without the echo of the line.
fn pattern_messages(line: &str) -> String {
    let text = output(&format!("{line}\n"));
    text[line.len() + 1..].to_string()
}

const NO_COMPILER: &str = "** Not implemented: pattern compilation\n";

#[test]
fn pattern_modifiers_are_decoded_before_compilation() {
    assert_eq!(pattern_messages("/abc/"), NO_COMPILER);
    assert_eq!(pattern_messages("/abc/gi,aftertext"), NO_COMPILER);
    assert_eq!(
        pattern_messages("/abc/bogus"),
        "** Unrecognized modifier 'b' in modifier string \"bogus\"\n"
    );
    assert_eq!(
        pattern_messages("/abc/i,offset=2"),
        "** \"offset\" is not valid here\n"
    );
}

#[test]
fn backslash_after_the_delimiter_belongs_to_the_pattern() {
    assert_eq!(pattern_messages("/abc/\\"), NO_COMPILER);
    assert_eq!(pattern_messages("/abc/\\i"), NO_COMPILER);
    assert_eq!(
        pattern_messages("/abc/\\\\"),
        "** Unrecognized modifier '\\' in modifier string \"\\\"\n"
    );
}

#[test]
fn exclusive_pattern_modifiers_are_refused() {
    assert_eq!(
        pattern_messages("/abc/push,pushcopy"),
        "** Not allowed together: push pushcopy\n"
    );
    assert_eq!(
        pattern_messages("/abc/posix_nosub,pushtablescopy"),
        "** Not allowed together: posix pushtablescopy\n"
    );
    assert_eq!(
        pattern_messages("/abc/hex,expand"),
        "** Not allowed together: expand hex\n"
    );
    assert_eq!(pattern_messages("/abc/posix,hex"), NO_COMPILER);
    assert_eq!(
        pattern_messages("/abc/utf8_input"),
        "** The utf8_input modifier is not allowed in 8-bit mode\n"
    );
    assert_eq!(
        pattern_messages("/abc/convert=glob,posix"),
        "** The convert and posix modifiers are mutually exclusive\n"
    );
}

#[test]
fn a_failed_pattern_line_skips_its_subject_lines() {
    assert_eq!(
        output("/abc/bogus\n    abc\n\n# next\n"),
        "/abc/bogus\n** Unrecognized modifier 'b' in modifier string \"bogus\"\n    abc\n\n# next\n"
    );
}

#[test]
fn default_modifiers_apply_to_later_patterns() {
    // The default pushcopy meets the push of the pattern.
    assert_eq!(
        output("#pattern pushcopy\n/abc/push\n"),
        "#pattern pushcopy\n/abc/push\n** Not allowed together: push pushcopy\n"
    );
    // A pattern starts from the defaults again, its own modifiers are gone.
    assert_eq!(
        output("/abc/push\n\n/abc/pushcopy\n"),
        format!("/abc/push\n{NO_COMPILER}\n/abc/pushcopy\n{NO_COMPILER}")
    );
    // Modifiers before an error in #pattern stay set.
    assert_eq!(
        output("#pattern pushcopy,bogus\n/abc/push\n"),
        "#pattern pushcopy,bogus\n\
         ** Unrecognized modifier 'b' in modifier string \"bogus\"\n\
         /abc/push\n** Not allowed together: push pushcopy\n"
    );
}

#[test]
fn default_modifier_commands_report_misplaced_modifiers() {
    assert_eq!(
        output("#pattern offset=1\n#subject caseless\n#subject offset=1,mark\n"),
        "#pattern offset=1\n** \"offset\" is not valid here\n\
         #subject caseless\n** \"caseless\" is not valid here\n\
         #subject offset=1,mark\n"
    );
}

#[test]
fn perltest_restricts_modifiers() {
    assert_eq!(
        output("#perltest\n/abc/gi\n\n/abc/I\n"),
        format!(
            "#perltest\n/abc/gi\n{NO_COMPILER}\n/abc/I\n\
             ** \"info\" is not allowed in a Perl-compatible test\n"
        )
    );
    assert_eq!(
        output("#perltest\n#subject mark\n#pattern info\n"),
        "#perltest\n#subject mark\n#pattern info\n\
         ** \"info\" is not allowed in a Perl-compatible test\n"
    );
}
