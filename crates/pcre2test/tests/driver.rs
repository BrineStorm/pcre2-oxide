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
fn subject_lines_are_read_for_a_compiled_pattern() {
    assert_eq!(
        output(
            "/abc/\n    abc\n    \\[abc]{0}\n\\= a comment\n    a\\qb\n    abc\\=offset=x\n\n\
             /abc/\n"
        ),
        "/abc/\n    abc\n 0: abc\n    \\[abc]{0}\n\
         ** Zero or negative repeat not allowed\n\\= a comment\n    a\\qb\n\
         ** Unrecognized escape sequence \"\\q\"\n    abc\\=offset=x\n\
         ** Invalid value in \"offset=x\"\n\n/abc/\n"
    );

    // A pattern that turns UTF mode on by itself wants valid UTF-8 in its
    // subject lines.
    let result = run(b"/(*UTF)abc/\n    a\xffb\n    a\\xffb\n\n/abc/\n    a\xffb\n");
    assert_eq!(
        result.output,
        b"/(*UTF)abc/\n    a\xffb\n\
          ** Failed: invalid UTF-8 string cannot be used as input in UTF mode\n    a\\xffb\n\
          Failed: error -23: UTF-8 error: illegal byte (0xfe or 0xff) at offset 1\n\n\
          /abc/\n    a\xffb\nNo match\n"
    );
}

#[test]
fn pattern_runs_over_lines_until_the_delimiter() {
    // The escaped delimiter does not end the pattern.
    let result = run(b"/a\\/b\nc\n d/i\n    data\n\n/x/\n");
    let lines: Vec<usize> = result.echoes.iter().map(|echo| echo.line).collect();
    assert_eq!(lines, [1, 2, 3, 4, 5, 6]);
    assert_eq!(result.test_starts, [1, 6]);
    let text = String::from_utf8(result.output).unwrap();
    assert_eq!(text, "/a\\/b\nc\n d/i\n    data\nNo match\n\n/x/\n");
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

#[test]
fn error_list_shows_messages_and_unknown_numbers() {
    let (output, complaint) = pcre2test::error_list("-80,-62,-2,-1,0,100,101,191,300");
    assert_eq!(complaint, None);
    assert_eq!(
        String::from_utf8(output).unwrap(),
        "Error -80: PCRE2_ERROR_BADDATA (unknown error number)\n\
         Error -62: bad serialized data\n\
         Error -2: partial match\n\
         Error -1: no match\n\
         Error 0: no error\n\
         Error 100: no error\n\
         Error 101: \\ at end of pattern\n\
         Error 191: PCRE2_EXTRA_ALLOW_SURROGATE_ESCAPES is not allowed in UTF-16 mode\n\
         Error 300: PCRE2_ERROR_BADDATA (unknown error number)\n"
    );
    // Like strtol(), the list takes white space, a sign and no number at all.
    assert_eq!(
        pcre2test::error_list(" +101,").0,
        b"Error 101: \\ at end of pattern\nError 0: no error\n"
    );
}

/// Runs the driver program and returns its exit code, standard output and
/// standard error.
fn program(arguments: &[&str]) -> (Option<i32>, String, String) {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_pcre2test"))
        .args(arguments)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    (
        output.status.code(),
        String::from_utf8(output.stdout).unwrap(),
        // On Windows the standard error stream ends lines with CRLF, as
        // the one of the original does.
        String::from_utf8(output.stderr)
            .unwrap()
            .replace("\r\n", "\n"),
    )
}

#[test]
fn error_option_of_the_program_shows_messages() {
    assert_eq!(
        program(&["-q", "-8", "-error", "-1,101"]),
        (
            Some(0),
            "Error -1: no match\nError 101: \\ at end of pattern\n".to_string(),
            String::new()
        )
    );
    // The last list is the one that counts.
    assert_eq!(
        program(&["-error", "-1", "-error", "-2"]).1,
        "Error -2: partial match\n"
    );
    assert_eq!(
        program(&["-error", "-1,x"]),
        (
            Some(1),
            "Error -1: no match\n".to_string(),
            "pcre2test: \"x\" is not a valid error number list\n".to_string()
        )
    );
    assert_eq!(
        program(&["-error"]),
        (
            Some(1),
            String::new(),
            "pcre2test: Missing value for -error\n".to_string()
        )
    );
    // The list is shown after all options are read. An unknown option
    // shows the usage text instead.
    let (code, output, _) = program(&["-error", "101", "-bogus"]);
    assert_eq!(code, Some(1));
    assert!(output.starts_with("Usage:"));
}

#[test]
fn error_list_refuses_what_is_no_list_of_numbers() {
    let (output, complaint) = pcre2test::error_list("-1,x");
    assert_eq!(output, b"Error -1: no match\n");
    assert_eq!(
        complaint.as_deref(),
        Some("pcre2test: \"x\" is not a valid error number list\n")
    );
    let (output, complaint) = pcre2test::error_list("101 ,102");
    assert!(output.is_empty());
    assert_eq!(
        complaint.as_deref(),
        Some("pcre2test: \"101 ,102\" is not a valid error number list\n")
    );
    assert!(pcre2test::error_list("2147483648").1.is_some());
    assert!(pcre2test::error_list("-2147483649").1.is_some());
    // The limits of an int are valid with a long of any size.
    assert!(pcre2test::error_list("-2147483648").1.is_none());
    assert!(pcre2test::error_list("2147483647").1.is_none());
}

#[test]
fn checks_of_a_pattern_line_run_in_the_order_of_the_original() {
    assert_eq!(
        pattern_messages("/zz/hex,tables=4"),
        "** Unexpected non-hex-digit 'z' at offset 0 in hex pattern: quote missing?\n"
    );
    assert_eq!(
        pattern_messages("/a/posix,tables=4"),
        "** 'Tables' must specify 0, 1, 2, or 3.\n"
    );
    assert_eq!(
        pattern_messages("/a/push,replace=x,tables=4"),
        "** 'Tables' must specify 0, 1, 2, or 3.\n"
    );
    assert_eq!(
        pattern_messages("/a/convert=glob,push,replace=x"),
        "** Replacement text is not supported with 'push'.\n"
    );
}

/// The output for a pattern line without the echo of the line.
fn pattern_messages(line: &str) -> String {
    let text = output(&format!("{line}\n"));
    text[line.len() + 1..].to_string()
}

/// What a pattern gives that the compiler accepts and that asks for no
/// display. It is nothing, like in the original.
const COMPILED: &str = "";

#[test]
fn pattern_modifiers_are_decoded_before_compilation() {
    assert_eq!(pattern_messages("/abc/"), COMPILED);
    assert_eq!(pattern_messages("/abc/gi,aftertext"), COMPILED);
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
    let failure = "Failed: error 101 at offset 4: \\ at end of pattern\n\
                   \x20       here: abc\\ |<--|\n";
    assert_eq!(pattern_messages("/abc/\\"), failure);
    assert_eq!(pattern_messages("/abc/\\i"), failure);
    assert_eq!(pattern_messages("/abc/i"), COMPILED);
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
    // A hex pattern for the POSIX interface compiles.
    assert_eq!(pattern_messages("/6162/posix,hex"), "");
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
fn hex_and_expanded_patterns_are_prepared() {
    assert_eq!(pattern_messages("/61 'b' 63/hex"), COMPILED);
    assert_eq!(
        pattern_messages("/61 6/hex"),
        "** Odd number of digits in hex pattern\n"
    );
    // The information about the pattern follows the expanded text.
    assert!(pattern_messages("/a\\[bc]{2}d/expand,info")
        .starts_with("Expanded: abcbcd\nCapture group count = 0\n"));
    assert_eq!(pattern_messages("/a\\[bc]{2}d/expand"), COMPILED);
    assert_eq!(
        pattern_messages("/\\[a]{0}/expand,info"),
        "** Zero repeat not allowed\n"
    );
}

#[test]
fn character_tables_are_checked() {
    assert_eq!(
        pattern_messages("/a/locale=C,tables=1"),
        "** 'Locale' and 'tables' must not both be set\n"
    );
    // The C library musl takes any name.
    #[cfg(not(target_env = "musl"))]
    assert_eq!(
        pattern_messages("/a/locale=xx_NOWHERE"),
        "** Failed to set locale \"xx_NOWHERE\"\n"
    );
    assert_eq!(pattern_messages("/a/locale=C"), COMPILED);
    assert_eq!(pattern_messages("/a/tables=2"), COMPILED);
    assert_eq!(
        pattern_messages("/a/tables=3"),
        "** 'Tables = 3' is invalid: binary tables have not been loaded\n"
    );
    assert_eq!(
        pattern_messages("/a/tables=4"),
        "** 'Tables' must specify 0, 1, 2, or 3.\n"
    );
}

#[test]
fn pushed_patterns_report_what_they_ignore() {
    // The next line is a new pattern after this message.
    assert_eq!(
        output("/a/push,replace=x\n/b/bogus\n"),
        "/a/push,replace=x\n** Replacement text is not supported with 'push'.\n\
         /b/bogus\n** Unrecognized modifier 'b' in modifier string \"bogus\"\n"
    );
    assert_eq!(
        pattern_messages("/a/push,aftertext,allvector,newline=cr"),
        format!(
            "** Ignored when compiled pattern is stacked with 'push': aftertext allvector\n\
             {COMPILED}"
        )
    );
    assert_eq!(
        pattern_messages("/a/pushcopy,jitverify,mark"),
        format!(
            "** Ignored when compiled pattern is stacked with 'push': mark\n\
             ** Applies only to compile when pattern is stacked with 'push': jitverify\n\
             JIT compilation was not successful (bad JIT option)\n{COMPILED}"
        )
    );
    assert!(pattern_messages("/a/pushtablescopy,info").starts_with("Capture group count = 0\n"));
}

#[test]
fn compile_errors_are_shown_with_their_surroundings() {
    assert_eq!(
        pattern_messages("/(*LIMIT_MATCH=)abc/"),
        "Failed: error 160 at offset 14: (*VERB) not recognized or malformed\n\
         \x20       here: ...MIT_MATCH= |<--| )abc\n"
    );
    assert_eq!(
        pattern_messages("/(*CRLF)(*LIMIT_MATCH=)abc/"),
        "Failed: error 160 at offset 21: (*VERB) not recognized or malformed\n\
         \x20       here: ...MIT_MATCH= |<--| )abc\n"
    );
    // Nothing follows the mark when the error is at the end of the pattern.
    assert_eq!(
        pattern_messages("/(*LIMIT_HEAP=12/"),
        "Failed: error 160 at offset 15: (*VERB) not recognized or malformed\n\
         \x20       here: ...IT_HEAP=12 |<--|\n"
    );
}

#[test]
fn context_of_a_compile_error_counts_characters_in_utf_mode() {
    let failure = "Failed: error 160 at offset 15: (*VERB) not recognized or malformed\n";
    let pattern = "/(*LIMIT_MATCH=1éééééééééééé/";
    assert_eq!(
        pattern_messages(&format!("{pattern}utf")),
        format!("{failure}        here: ...IT_MATCH=1 |<--| éééééééééé...\n")
    );
    assert_eq!(
        pattern_messages(&format!("{pattern}match_invalid_utf")),
        format!("{failure}        here: ...IT_MATCH=1 |<--| éééééééééé...\n")
    );
    // Without UTF the ten characters are bytes.
    assert_eq!(
        pattern_messages(pattern),
        format!("{failure}        here: ...IT_MATCH=1 |<--| ééééé...\n")
    );
}

#[test]
fn error_without_a_place_and_with_an_offset_abandons_the_run() {
    // The original does the same for this error of a pattern-start item.
    let result = run(b"/(*TURKISH_CASING)a/\n# not reached\n");
    assert_eq!(
        String::from_utf8(result.output).unwrap(),
        "/(*TURKISH_CASING)a/\n\
         Failed: error 204 at offset 17: PCRE2_EXTRA_TURKISH_CASING requires Unicode (UTF or \
         UCP) mode\n\
         ** Unexpected non-zero erroroffset 17 for error code 204\n\
         ** pcre2test run abandoned\n"
    );
    assert_eq!(result.exit_code, 1);
}

#[test]
fn compile_errors_without_a_place_have_no_context_line() {
    assert_eq!(
        pattern_messages("/abc/literal,dotall"),
        "Failed: error 192 at offset 0: invalid option bits with PCRE2_LITERAL\n"
    );
    assert_eq!(
        pattern_messages("/abcd/max_pattern_length=3"),
        "Failed: error 188 at offset 0: pattern string is longer than the limit set by the \
         application\n"
    );
    assert_eq!(pattern_messages("/abc/max_pattern_length=3"), COMPILED);
    assert_eq!(
        pattern_messages("/abc/utf,never_utf"),
        "Failed: error 174 at offset 0: using UTF is disabled by the application\n"
    );
}

#[test]
fn forbid_utf_locks_utf_and_ucp_out() {
    assert_eq!(
        output("#forbid_utf\n/abc/utf\n\n/(*UCP)abc/\n\n/abc/literal\n"),
        format!(
            "#forbid_utf\n/abc/utf\n\
             Failed: error 174 at offset 0: using UTF is disabled by the application\n\n\
             /(*UCP)abc/\n\
             Failed: error 175 at offset 6: using UCP is disabled by the application\n\
             \x20       here: (*UCP) |<--| abc\n\n\
             /abc/literal\n{COMPILED}"
        )
    );
}

#[test]
fn null_pattern_is_valid_with_a_zero_length_only() {
    let failure = "Failed: error 116 at offset 0: pattern passed as NULL with non-zero length\n";
    assert_eq!(pattern_messages("//null_pattern"), failure);
    assert_eq!(pattern_messages("/abc/null_pattern,use_length"), failure);
    assert_eq!(pattern_messages("//null_pattern,use_length"), COMPILED);
    assert_eq!(pattern_messages("//null_pattern,hex"), COMPILED);
}

#[test]
fn newline_default_and_null_context_reach_the_compiler() {
    // Without a context the limit of the context does not apply.
    assert_eq!(
        pattern_messages("/abcd/max_pattern_length=3,null_context"),
        COMPILED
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
        format!("/abc/push\n{COMPILED}\n/abc/pushcopy\n{COMPILED}")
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
            "#perltest\n/abc/gi\n{COMPILED}\n/abc/I\n\
             ** \"info\" is not allowed in a Perl-compatible test\n"
        )
    );
    assert_eq!(
        output("#perltest\n#subject mark\n#pattern info\n"),
        "#perltest\n#subject mark\n#pattern info\n\
         ** \"info\" is not allowed in a Perl-compatible test\n"
    );
}

#[test]
fn compiled_pattern_reports_jit_newline_and_unicode_items() {
    // Without JIT support its compilation fails with a bad option.
    assert_eq!(
        output("/abc/I,jit,jitverify\n"),
        "/abc/I,jit,jitverify\nJIT compilation was not successful (bad JIT option)\n\
         Capture group count = 0\nFirst code unit = 'a'\nLast code unit = 'c'\n\
         Subject length lower bound = 3\nJIT support is not available in this version of PCRE2\n"
    );
    // A newline modifier shows in the information.
    assert!(output("/^abc/Im,newline=lf\n").contains("\nForced newline is LF\n"));
    assert!(!output("/^abc/Im\n").contains("Forced newline"));
    // After #forbid_utf the Unicode items are refused, and the subject
    // lines are skipped.
    assert_eq!(
        output("#forbid_utf\n/\\X/\n    abc\n\n/x/\n"),
        "#forbid_utf\n/\\X/\n** \\P, \\p, and \\X are not allowed after the #forbid_utf command\n\
         \x20   abc\n\n/x/\n"
    );
}

#[test]
fn a_replacement_substitutes_with_callouts_and_a_size_of_the_buffer() {
    assert_eq!(
        output(
            "/a(.)/g,replace=<$1>,substitute_callout\n    abac\\=substitute_skip=2\n    \
             abac\\=replace=[x]\n    abac\\=replace=[300]y\n    abac\\=altglobal,replace=[4]$3\n    \
             ab\\=substitute_matched,substitute_subject=abc\n"
        ),
        "/a(.)/g,replace=<$1>,substitute_callout\n    abac\\=substitute_skip=2\n \
         1(2) Old 0 2 \"ab\" New 0 3 \"<b>\"\n 2(2) Old 2 4 \"ac\" New 3 6 \"<c> SKIPPED\"\n \
         2: <b>ac\n    abac\\=replace=[x]\n** Bad buffer size in replacement string\n    \
         abac\\=replace=[300]y\n** Replacement buffer setting (300) is too large (max 256)\n    \
         abac\\=altglobal,replace=[4]$3\n** Altglobal is not supported with replace: ignored\n\
         Failed: error -49 at offset 2 in replacement: unknown substring\n        here: $3 |<--|\n    \
         ab\\=substitute_matched,substitute_subject=abc\n\
         ** substitute_subject is longer than match subject buffer\n"
    );
    // The case callout of the driver has letters that grow in upper case.
    assert_eq!(
        output(
            "/a(.)/substitute_extended,substitute_case_callout\n    \
             abf\\=replace=\\U$1o\n    ab\\=replace=[3]\\Uf$1,substitute_overflow_length\n    \
             ab\\=replace=x\\U!\n"
        ),
        "/a(.)/substitute_extended,substitute_case_callout\n    abf\\=replace=\\U$1o\n \
         1: bOOf\n    ab\\=replace=[3]\\Uf$1,substitute_overflow_length\n\
         Failed: error -48: no more memory: 4 code units are needed\n    ab\\=replace=x\\U!\n\
         Failed: error -69: error performing replacement case transformation\n"
    );
}

/// The output for the subject lines of a pattern, without the echo of
/// the input.
fn results(pattern: &str, subjects: &[&str]) -> Vec<String> {
    let mut input = format!("{pattern}\n");
    for subject in subjects {
        input += &format!("    {subject}\n");
    }
    output(&input)
        .lines()
        .skip(1)
        .filter(|line| !line.starts_with("    "))
        .map(str::to_string)
        .collect()
}

#[test]
fn dfa_matches_show_all_matches_from_the_longest() {
    assert_eq!(
        results("/a*/no_auto_possess", &["aaa\\=dfa"]),
        [" 0: aaa", " 1: aa", " 2: a", " 3: "]
    );
    assert_eq!(
        results("/a*/no_auto_possess", &["aaa\\=dfa,ovector=2"]),
        [
            "Matched, but offsets vector is too small to show all matches",
            " 0: aaa",
            " 1: aa"
        ]
    );
    assert_eq!(
        results("/a*/no_auto_possess", &["aaa\\=dfa,dfa_shortest"]),
        [" 0: "]
    );
    // The modifiers for captures have no meaning for a DFA match.
    assert_eq!(
        results("/(a)|b/", &["b\\=dfa,allcaptures", "b\\=dfa,get=1"]),
        [
            "** Ignored for DFA matching: allcaptures",
            " 0: b",
            " 0: b",
            "Get substring 1 failed (-55): requested value is not set"
        ]
    );
}

#[test]
fn dfa_restart_goes_on_after_a_partial_match() {
    // The first DFA match of a pattern leaves no states for a restart.
    assert_eq!(
        results(
            "/abc\\d/",
            &[
                "xabc\\=dfa,dfa_restart",
                "xabc\\=dfa,ps",
                "4x\\=dfa,dfa_restart"
            ]
        ),
        [
            "Failed: error -38: invalid data in workspace for DFA restart",
            "Partial match: abc",
            " 0: 4"
        ]
    );
}

#[test]
fn dfa_limits_are_found_like_in_the_original() {
    // The values are the ones of the test output of the original.
    assert_eq!(
        results("/^(a(?2))(b)(?1)/", &["abbab\\=dfa,find_limits"]),
        [
            "Minimum heap limit = 0",
            "Minimum match limit = 4",
            "Minimum depth limit = 2",
            " 0: abbab"
        ]
    );
}

#[test]
fn copy_and_get_after_a_substitution_read_the_match_before_it() {
    // The answers are those of the test program of the original. A copy of
    // the subject is older than the subject of the substitution, and a
    // subject that is missing fails the match before the substitution too.
    let run = |line: &str| results("/a(b)c/", &[&format!("xabc\\=replace=z,{line}")]);
    assert_eq!(
        run("substitute_matched,copy_matched_subject,substitute_subject=xabd,getall,copy=1"),
        [
            "Failed: error -72: substitute subject differs from prior match call",
            " 1C b (1)",
            " 0L abc",
            " 1L b"
        ]
    );
    assert_eq!(
        run("substitute_matched,substitute_subject=xaqd,getall"),
        [" 1: xz", " 0L aqd", " 1L q"]
    );
    assert_eq!(
        run("substitute_matched,null_subject,getall"),
        [
            "Failed: error -51: NULL argument passed",
            "get substring list failed (-51): NULL argument passed"
        ]
    );
    assert_eq!(
        run("dfa,substitute_matched,heapframes_size"),
        [
            "** Ignored for DFA matching: heapframes_size",
            "Failed: error -41: function is not supported for DFA matching"
        ]
    );
}
